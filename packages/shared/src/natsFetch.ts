import * as Cause from "effect/Cause";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Latch from "effect/Latch";

import { isNatsRequest, NatsClient, natsRuntime } from "./natsClient.ts";
import { type NatsTunnelClosed, NatsTunnelError } from "./natsErrors.ts";
import { type NatsTunnelHead } from "./natsFrames.ts";
import { type NatsTunnel } from "./natsTunnel.ts";

const MAX_REDIRECTS = 5;
const REDIRECT_STATUSES: ReadonlySet<number> = new Set([301, 302, 303, 307, 308]);
const UPLOAD_SLICE_BYTES = 256 * 1024;

type Fetch = typeof globalThis.fetch;

interface LocalFile {
  readonly mimeType: string;
  readonly read: () => Promise<ArrayBuffer>;
}

const localFiles = new Map<string, LocalFile>();

/** For runtimes whose `fetch` cannot read the files that downloads over NATS are saved to. */
export const serveNatsFile = (url: string, file: LocalFile): void => {
  localFiles.set(url, file);
};

export const forgetNatsFile = (url: string): void => {
  localFiles.delete(url);
};

interface OutgoingRequest {
  readonly url: URL;
  readonly method: string;
  readonly headers: Headers;
  readonly body: Uint8Array | null;
  readonly signal: AbortSignal | null;
  readonly onUploadProgress?: ((fraction: number) => void) | undefined;
}

/** Turns what arrives into a `Response`. */
interface Answer {
  readonly head: (head: NatsTunnelHead) => void;
  /** Waits while the reader is behind. */
  readonly data: (data: Uint8Array) => Effect.Effect<void>;
  readonly end: () => void;
  readonly fail: (cause: unknown) => void;
  /** Ends once the reader wants no more. */
  readonly canceled: Effect.Effect<void>;
}

type Settle = (response: Exit.Exit<Response, NatsTunnelError | NatsTunnelClosed>) => void;

/** Settles at the headers; the body follows as it is read. */
const streamedAnswer = (url: URL, settle: Settle): Answer => {
  const wanted = Latch.makeUnsafe();
  const canceled = Latch.makeUnsafe();
  let output: ReadableStreamDefaultController<Uint8Array> | undefined;
  return {
    head: ({ status, headers }) => {
      const body = new ReadableStream<Uint8Array>(
        {
          start: (controller) => {
            output = controller;
          },
          pull: () => void wanted.openUnsafe(),
          cancel: () => void canceled.openUnsafe(),
        },
        { highWaterMark: 1 },
      );
      const bodyless = status === 204 || status === 205 || status === 304;
      const response = new Response(bodyless ? null : body, {
        status,
        headers: headers.map(([name, value]): [string, string] => [name, value]),
      });
      // A response that was not fetched has no address of its own.
      Object.defineProperty(response, "url", { value: url.href });
      settle(Exit.succeed(response));
    },
    data: (data) =>
      Effect.suspend(() => {
        wanted.closeUnsafe();
        output?.enqueue(data);
        return (output?.desiredSize ?? 1) > 0 ? Effect.void : wanted.await;
      }),
    end: () => output?.close(),
    fail: (cause) => output?.error(cause),
    canceled: canceled.await,
  };
};

/** Settles once everything is there, for runtimes whose `Response` takes no stream. */
const bufferedAnswer = (url: URL, settle: Settle): Answer => {
  const chunks: Array<Uint8Array> = [];
  let head: NatsTunnelHead | undefined;
  return {
    head: (received) => {
      head = received;
    },
    data: (data) => Effect.sync(() => void chunks.push(data)),
    end: () => {
      if (head === undefined) return;
      settle(Exit.succeed(bufferedResponse(url, head.status, head.headers, concatBytes(chunks))));
    },
    fail: () => {},
    canceled: Effect.never,
  };
};

const upload = Effect.fnUntraced(function* (
  tunnel: NatsTunnel,
  { body, onUploadProgress }: OutgoingRequest,
) {
  const total = body?.byteLength ?? 0;
  for (let offset = 0; offset < total; offset += UPLOAD_SLICE_BYTES) {
    const slice = body!.subarray(offset, offset + UPLOAD_SLICE_BYTES);
    yield* tunnel.send(slice);
    onUploadProgress?.((offset + slice.byteLength) / total);
  }
  yield* tunnel.end;
});

const download = Effect.fnUntraced(function* (tunnel: NatsTunnel, answer: Answer) {
  const first = yield* tunnel.next;
  if (first.type !== "head") {
    return yield* new NatsTunnelError({ reason: "The answer had no headers." });
  }
  answer.head(first.head);
  while (true) {
    const event = yield* tunnel.next;
    if (event.type === "end") return answer.end();
    if (event.type === "data" && typeof event.data !== "string") yield* answer.data(event.data);
  }
});

/** Fails as `fetch` does, with the very reason the caller gave: a defect keeps it as it is. */
const aborted = (signal: AbortSignal) =>
  Effect.callback<never>((resume) => {
    const abort = () =>
      resume(
        Effect.die(signal.reason ?? new NatsTunnelError({ reason: "The request was canceled." })),
      );
    if (signal.aborted) return abort();
    signal.addEventListener("abort", abort, { once: true });
    return Effect.sync(() => signal.removeEventListener("abort", abort));
  });

/** Returns at the headers, while a fiber of its own goes on with the body. */
const exchange = Effect.fn("NatsFetch.exchange")(function* (request: OutgoingRequest) {
  const { url, method, headers, signal } = request;
  const client = yield* NatsClient;
  const response = yield* Deferred.make<Response, NatsTunnelError | NatsTunnelClosed>();
  const settle: Settle = (settled) => void Deferred.doneUnsafe(response, settled);
  // React Native's Response takes no stream and Nitro UI has none, so they get the whole body.
  const streams =
    typeof Response === "function" &&
    typeof ReadableStream === "function" &&
    "body" in Response.prototype;
  const answer = streams ? streamedAnswer(url, settle) : bufferedAnswer(url, settle);
  yield* client
    .withTunnel(url, { kind: "http", method, headers: [...headers] }, (tunnel) =>
      // The answer can come before the upload is done, and then the rest of it is not sent.
      Effect.forkChild(upload(tunnel, request)).pipe(Effect.andThen(download(tunnel, answer))),
    )
    .pipe(
      Effect.raceFirst(answer.canceled),
      Effect.raceFirst(signal === null ? Effect.never : aborted(signal)),
      Effect.catchCause((failure) =>
        Effect.sync(() => {
          settle(Exit.failCause(failure));
          answer.fail(Cause.squash(failure));
        }),
      ),
      Effect.forkDetach,
    );
  return yield* Deferred.await(response);
});

const concatBytes = (chunks: ReadonlyArray<Uint8Array>): Uint8Array<ArrayBuffer> => {
  const whole = new Uint8Array(chunks.reduce((total, chunk) => total + chunk.byteLength, 0));
  let offset = 0;
  for (const chunk of chunks) {
    whole.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return whole;
};

/** The part of `Response` that T3 Code reads, over a body that has already arrived. */
function bufferedResponse(
  url: URL,
  status: number,
  headers: ReadonlyArray<readonly [string, string]>,
  bytes: Uint8Array<ArrayBuffer>,
): Response {
  let used = false;
  let stream: ReadableStream<Uint8Array> | null = null;
  const consume = () => {
    if (used) throw new TypeError("Response body has already been consumed.");
    used = true;
  };
  const read = async <A>(body: () => A): Promise<A> => {
    consume();
    return body();
  };
  const text = () => new TextDecoder().decode(bytes);
  return {
    url: url.href,
    status,
    statusText: "",
    ok: status >= 200 && status < 300,
    redirected: false,
    type: "basic",
    headers: new Headers(headers.map(([name, value]): [string, string] => [name, value])),
    // Bounded file previews read through a reader.
    get body() {
      if (typeof ReadableStream !== "function") return null;
      return (stream ??= new ReadableStream<Uint8Array>(
        {
          // Runs at the first read, which is what uses up the body.
          pull: (controller) => {
            consume();
            if (bytes.byteLength > 0) controller.enqueue(bytes.slice());
            controller.close();
          },
        },
        { highWaterMark: 0 },
      ));
    },
    get bodyUsed() {
      return used;
    },
    arrayBuffer: () => read(() => bytes.buffer),
    text: () => read(text),
    json: () => read(() => JSON.parse(text()) as unknown),
    blob: () => read(() => new Blob([bytes])),
    clone: () => {
      if (used) throw new TypeError("Response body has already been consumed.");
      return bufferedResponse(url, status, headers, bytes.slice());
    },
  } as unknown as Response;
}

/** Reads bytes and strings without `Request`, which Nitro UI lacks. */
async function readRequest(
  input: RequestInfo | URL,
  init: RequestInit | undefined,
): Promise<OutgoingRequest & { readonly redirect: RequestRedirect | undefined }> {
  const body = init?.body;
  const isAddress = typeof input === "string" || input instanceof URL;
  const isBytes = body instanceof ArrayBuffer || ArrayBuffer.isView(body);
  if (isAddress && (body === undefined || body === null || typeof body === "string" || isBytes)) {
    const headers = new Headers(init?.headers);
    if (typeof body === "string" && !headers.has("content-type")) {
      headers.set("content-type", "text/plain;charset=UTF-8");
    }
    return {
      url: new URL(input),
      method: (init?.method ?? "GET").toUpperCase(),
      headers,
      body:
        body === undefined || body === null
          ? null
          : typeof body === "string"
            ? new TextEncoder().encode(body)
            : ArrayBuffer.isView(body)
              ? new Uint8Array(body.buffer, body.byteOffset, body.byteLength).slice()
              : new Uint8Array((body as ArrayBuffer).slice(0)),
      signal: init?.signal ?? null,
      redirect: init?.redirect,
    };
  }
  if (typeof Request !== "function") {
    throw new NatsTunnelError({ reason: "This kind of request cannot be sent over NATS." });
  }
  const request = new Request(input, init);
  const { method } = request;
  return {
    url: new URL(request.url),
    method,
    headers: new Headers(request.headers),
    body:
      method === "GET" || method === "HEAD" ? null : new Uint8Array(await request.arrayBuffer()),
    signal: init?.signal ?? request.signal,
    redirect: init?.redirect ?? request.redirect,
  };
}

const natsFetch = Effect.fn("NatsFetch.fetch")(function* (
  input: RequestInfo | URL,
  init?: RequestInit,
) {
  // What it rejects with is for whoever called `fetch`, and passes through as a defect.
  const canceledBy =
    init?.signal ?? (typeof input === "object" && "signal" in input ? input.signal : null);
  const first = yield* Effect.promise(() => readRequest(input, init)).pipe(
    Effect.raceFirst(canceledBy === null ? Effect.never : aborted(canceledBy)),
  );
  const { headers, signal, redirect } = first;
  let { method, body, url } = first;
  for (let hops = 0; ; hops += 1) {
    const response = yield* exchange({ url, method, headers, body, signal });
    const location = response.headers.get("location");
    if (location === null || !REDIRECT_STATUSES.has(response.status)) return response;
    if (redirect === "manual") return response;
    yield* Effect.promise(async () => response.body?.cancel());
    const next = new URL(location, url);
    // Following it elsewhere would hand this environment's credentials to another host.
    if (redirect === "error" || hops >= MAX_REDIRECTS || next.origin !== url.origin) {
      return yield* new NatsTunnelError({ reason: "The environment answered with a redirect." });
    }
    url = next;
    if (
      (response.status === 303 && method !== "HEAD") ||
      (response.status < 303 && method === "POST")
    ) {
      method = "GET";
      body = null;
      headers.delete("content-type");
    }
  }
});

/** Sends requests for NATS routes over NATS and every other request with `base`. */
export const withNatsFetch = (base: Fetch): Fetch =>
  Object.assign((input: RequestInfo | URL, init?: RequestInit) => {
    if (localFiles.size > 0 && typeof input === "string") {
      const file = localFiles.get(input);
      if (file !== undefined) return fetchLocalFile(input, file);
    }
    return isNatsRequest(input)
      ? natsRuntime.runPromise(natsFetch(input, init))
      : base(input, init);
  }, base);

const fetchLocalFile = async (url: string, file: LocalFile) =>
  bufferedResponse(
    new URL(url),
    200,
    [["content-type", file.mimeType]],
    new Uint8Array(await file.read()),
  );

/**
 * A POST that reports how much of its body has been handed to the broker, which `fetch` cannot.
 * The URL must be a NATS route.
 */
export const sendNatsUpload = (
  url: string,
  input: {
    readonly headers: Readonly<Record<string, string>>;
    readonly body: Uint8Array;
    readonly signal: AbortSignal;
    readonly onProgress?: (fraction: number) => void;
  },
): Promise<Response> =>
  natsRuntime.runPromise(
    exchange({
      url: new URL(url),
      method: "POST",
      headers: new Headers(input.headers),
      body: input.body,
      signal: input.signal,
      onUploadProgress: input.onProgress,
    }),
  );
