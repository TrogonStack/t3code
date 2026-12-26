import { nuid, wsconnect, type NatsConnection } from "@nats-io/nats-core";
import {
  isNatsRouteHost,
  NATS_ROUTE_HOST_SUFFIX,
  natsAuthenticator,
  natsRouteHost,
  type NatsRoute,
} from "./natsRoute.ts";
import {
  decodeNatsTunnelOpenReply,
  NATS_TUNNEL_VERSION,
  NatsTunnel,
  NatsTunnelError,
  natsTunnelSubjects,
  type NatsTunnelHandlers,
  type NatsTunnelHead,
  type NatsTunnelOpen,
} from "./natsTunnel.ts";
import * as Predicate from "effect/Predicate";

const CONNECT_TIMEOUT_MS = 10_000;
const OPEN_TIMEOUT_MS = 10_000;
const IDLE_DISCONNECT_MS = 60_000;
const MAX_REDIRECTS = 5;
const UPLOAD_SLICE_BYTES = 256 * 1024;

type Fetch = typeof globalThis.fetch;

interface BrokerLink {
  readonly connection: Promise<NatsConnection>;
  readonly tunnels: Set<NatsTunnel>;
  idleTimer: ReturnType<typeof setTimeout> | undefined;
}

const routes = new Map<string, NatsRoute>();
const links = new Map<string, BrokerLink>();

/** Makes requests to `natsRouteBaseUrl(route)` travel over this route. */
export const registerNatsRoute = (route: NatsRoute): void => {
  installNatsGlobals();
  routes.set(natsRouteHost(route), route);
};

interface LocalFile {
  readonly mimeType: string;
  readonly read: () => Promise<ArrayBuffer>;
}

const localFiles = new Map<string, LocalFile>();

/** For runtimes whose `fetch` cannot read the files that downloads over NATS are saved to. */
export const serveNatsFile = (url: string, file: LocalFile): void => {
  installNatsGlobals();
  localFiles.set(url, file);
};

export const forgetNatsFile = (url: string): void => {
  localFiles.delete(url);
};

const linkKey = (route: NatsRoute) => JSON.stringify([route.server, route.auth]);

function dropLink(key: string, link: BrokerLink): void {
  if (links.get(key) === link) links.delete(key);
  clearTimeout(link.idleTimer);
  for (const tunnel of link.tunnels) tunnel.disconnect();
}

function brokerLink(route: NatsRoute): BrokerLink {
  const key = linkKey(route);
  const existing = links.get(key);
  if (existing !== undefined) return existing;
  const authenticator = natsAuthenticator(route.auth);
  const link: BrokerLink = {
    // The connection supervisor owns retries, and a reconnected socket has already lost frames.
    connection: wsconnect({
      servers: route.server,
      reconnect: false,
      ignoreClusterUpdates: true,
      timeout: CONNECT_TIMEOUT_MS,
      ...(authenticator === undefined ? {} : { authenticator }),
    }),
    tunnels: new Set(),
    idleTimer: undefined,
  };
  links.set(key, link);
  link.connection.then(
    (connection) => void connection.closed().then(() => dropLink(key, link)),
    () => dropLink(key, link),
  );
  return link;
}

/** Lets a short-lived process exit without waiting out the idle timer. */
export const closeNatsConnections = async (): Promise<void> => {
  const open = [...links];
  for (const [key, link] of open) dropLink(key, link);
  await Promise.allSettled(
    open.map(([, link]) => link.connection.then((connection) => connection.close())),
  );
};

function releaseWhenIdle(route: NatsRoute, link: BrokerLink): void {
  if (link.tunnels.size > 0) return;
  clearTimeout(link.idleTimer);
  // oxlint-disable-next-line effecttsgo/global-timers -- Runs under fetch and WebSocket, outside any Effect.
  link.idleTimer = setTimeout(() => {
    if (link.tunnels.size > 0) return;
    dropLink(linkKey(route), link);
    void link.connection.then((connection) => connection.close()).catch(() => {});
  }, IDLE_DISCONNECT_MS);
}

async function openTunnel(
  url: URL,
  request: Pick<NatsTunnelOpen, "kind" | "method" | "headers">,
  handlers: NatsTunnelHandlers,
  // Before the reply is awaited: the environment's first frame can arrive in the same read as it.
  onCreated: (tunnel: NatsTunnel) => void,
): Promise<NatsTunnel> {
  const route = routes.get(url.hostname);
  if (route === undefined) {
    throw new NatsTunnelError("This NATS connection is not set up on this device.");
  }
  const link = brokerLink(route);
  const connection = await link.connection;
  const subjects = natsTunnelSubjects(route.environmentId);
  const id = nuid.next();
  const tunnel = new NatsTunnel({
    connection,
    sendSubject: subjects.up(id),
    receiveSubject: subjects.down(id),
    handlers: {
      ...handlers,
      onClose: (close) => {
        link.tunnels.delete(tunnel);
        releaseWhenIdle(route, link);
        handlers.onClose(close);
      },
    },
  });
  link.tunnels.add(tunnel);
  onCreated(tunnel);
  clearTimeout(link.idleTimer);
  try {
    const open: NatsTunnelOpen = {
      version: NATS_TUNNEL_VERSION,
      id,
      host: url.hostname,
      path: `${url.pathname}${url.search}`,
      ...request,
    };
    const reply = decodeNatsTunnelOpenReply(
      (
        await connection.request(subjects.open, JSON.stringify(open), { timeout: OPEN_TIMEOUT_MS })
      ).string(),
    );
    if (!reply.accepted) {
      throw new NatsTunnelError(reply.reason ?? "The environment refused the connection.");
    }
    return tunnel;
  } catch (cause) {
    tunnel.abort("The connection was not opened.");
    throw cause;
  }
}

const abortReason = (signal: AbortSignal): unknown =>
  signal.reason ?? new NatsTunnelError("The request was canceled.");

function sendRequest(
  url: URL,
  init: {
    readonly method: string;
    readonly headers: Headers;
    readonly body: Uint8Array | null;
    readonly signal: AbortSignal | null;
    readonly onUploadProgress?: ((fraction: number) => void) | undefined;
  },
): Promise<Response> {
  return new Promise((resolve, reject) => {
    const { signal } = init;
    if (signal?.aborted) return reject(abortReason(signal));
    let tunnel: NatsTunnel | undefined;
    let ended = false;
    let output: ReadableStreamDefaultController<Uint8Array> | undefined;
    let wakeSender: (() => void) | undefined;
    const fail = (cause: unknown) => {
      signal?.removeEventListener("abort", onAbort);
      if (ended) return;
      ended = true;
      reject(cause);
      output?.error(cause);
      wakeSender?.();
    };
    const onAbort = () => {
      fail(abortReason(signal!));
      tunnel?.abort("The request was canceled.");
    };
    signal?.addEventListener("abort", onAbort, { once: true });

    // React Native's Response takes no stream and Nitro UI has none, so they get the whole body.
    const streams =
      typeof Response === "function" &&
      typeof ReadableStream === "function" &&
      "body" in Response.prototype;
    let head: NatsTunnelHead | undefined;
    const chunks: Array<Uint8Array> = [];

    const onHead = (received: NatsTunnelHead) => {
      if (!streams) {
        head = received;
        return;
      }
      const body = new ReadableStream<Uint8Array>(
        {
          start: (controller) => {
            output = controller;
          },
          pull: () => wakeSender?.(),
          cancel: () => {
            ended = true;
            wakeSender?.();
            tunnel?.abort("The response was canceled.");
          },
        },
        { highWaterMark: 1 },
      );
      const bodyless =
        received.status === 204 || received.status === 205 || received.status === 304;
      resolve(
        new Response(bodyless ? null : body, {
          status: received.status,
          headers: received.headers.map(([name, value]): [string, string] => [name, value]),
        }),
      );
    };

    openTunnel(
      url,
      { kind: "http", method: init.method, headers: [...init.headers] },
      {
        onHead,
        onData: async (data) => {
          if (ended || typeof data === "string") return;
          if (!streams) {
            chunks.push(data);
            return;
          }
          if (output === undefined) return;
          output.enqueue(data);
          if ((output.desiredSize ?? 1) > 0) return;
          await new Promise<void>((wake) => {
            wakeSender = wake;
          });
          wakeSender = undefined;
        },
        onEnd: () => {
          signal?.removeEventListener("abort", onAbort);
          if (ended) return;
          ended = true;
          if (head === undefined) output?.close();
          else resolve(bufferedResponse(url, head.status, head.headers, concatBytes(chunks)));
          void tunnel?.close();
        },
        onClose: (close) =>
          fail(new NatsTunnelError(close.reason || "The connection closed before the response.")),
      },
      (created) => {
        tunnel = created;
      },
    ).then(async (opened) => {
      if (signal?.aborted) return opened.abort("The request was canceled.");
      const total = init.body?.byteLength ?? 0;
      for (let offset = 0; offset < total && !opened.closed; offset += UPLOAD_SLICE_BYTES) {
        const slice = init.body!.subarray(offset, offset + UPLOAD_SLICE_BYTES);
        await opened.send(slice);
        init.onUploadProgress?.((offset + slice.byteLength) / total);
      }
      await opened.end();
    }, fail);
  });
}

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
  const read = async <A>(body: () => A): Promise<A> => {
    if (used) throw new TypeError("Response body has already been consumed.");
    used = true;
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
      return (stream ??= new ReadableStream<Uint8Array>({
        start: (controller) => {
          if (bytes.byteLength > 0) controller.enqueue(bytes.slice());
          controller.close();
        },
      }));
    },
    get bodyUsed() {
      return used;
    },
    arrayBuffer: () => read(() => bytes.buffer),
    text: () => read(text),
    json: () => read(() => JSON.parse(text()) as unknown),
    blob: () => read(() => new Blob([bytes])),
    clone: () => bufferedResponse(url, status, headers, bytes.slice()),
  } as unknown as Response;
}

interface OutgoingRequest {
  readonly url: URL;
  readonly method: string;
  readonly headers: Headers;
  readonly body: Uint8Array | null;
  readonly signal: AbortSignal | null;
  readonly redirect: RequestRedirect | undefined;
}

/** Reads bytes and strings without `Request`, which Nitro UI lacks. */
async function readRequest(
  input: RequestInfo | URL,
  init: RequestInit | undefined,
): Promise<OutgoingRequest> {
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
              : new Uint8Array(body as ArrayBuffer),
      signal: init?.signal ?? null,
      redirect: init?.redirect,
    };
  }
  if (typeof Request !== "function") {
    throw new NatsTunnelError("This kind of request cannot be sent over NATS.");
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

async function natsFetch(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  const outgoing = await readRequest(input, init);
  const { headers, signal, redirect } = outgoing;
  let { method, body, url } = outgoing;
  for (let hops = 0; ; hops += 1) {
    const response = await sendRequest(url, { method, headers, body, signal });
    const location = response.headers.get("location");
    if (location === null || response.status < 301 || response.status > 308) return response;
    if (redirect === "manual") return response;
    await response.body?.cancel();
    const next = new URL(location, url);
    // Following it elsewhere would hand this environment's credentials to another host.
    if (redirect === "error" || hops >= MAX_REDIRECTS || next.origin !== url.origin) {
      throw new NatsTunnelError("The environment answered with a redirect.");
    }
    url = next;
    if (response.status === 303 || (response.status < 303 && method === "POST")) {
      method = "GET";
      body = null;
      headers.delete("content-type");
    }
  }
}

const requestHostname = (input: RequestInfo | URL): string => {
  const value = typeof input === "string" ? input : "href" in input ? input.href : input.url;
  // Every other request skips parsing, and a `data:` URL can be large.
  if (!value.includes(NATS_ROUTE_HOST_SUFFIX)) return "";
  try {
    return new URL(value).hostname;
  } catch {
    // Relative, so it names the page's own origin.
    return "";
  }
};

/** Sends requests for NATS routes over NATS and every other request with `base`. */
export const withNatsFetch = (base: Fetch): Fetch =>
  Object.assign((input: RequestInfo | URL, init?: RequestInit) => {
    if (localFiles.size > 0 && typeof input === "string") {
      const file = localFiles.get(input);
      if (file !== undefined) return fetchLocalFile(input, file);
    }
    return isNatsRouteHost(requestHostname(input)) ? natsFetch(input, init) : base(input, init);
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
  sendRequest(new URL(url), {
    method: "POST",
    headers: new Headers(input.headers),
    body: input.body,
    signal: input.signal,
    onUploadProgress: input.onProgress,
  });

type SocketListener = (event: never) => void;
interface ListenerEntry {
  readonly listener: SocketListener | { readonly handleEvent: SocketListener };
  readonly once: boolean;
}

/** The part of `WebSocket` that T3 Code uses, over a NATS tunnel. React Native has no EventTarget. */
class NatsWebSocket {
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;
  readonly CONNECTING = 0;
  readonly OPEN = 1;
  readonly CLOSING = 2;
  readonly CLOSED = 3;

  readonly url: string;
  readonly protocol = "";
  readonly extensions = "";
  binaryType: BinaryType = "blob";
  readyState = 0;
  bufferedAmount = 0;
  onopen: SocketListener | null = null;
  onmessage: SocketListener | null = null;
  onclose: SocketListener | null = null;
  onerror: SocketListener | null = null;
  readonly #listeners = new Map<string, Array<ListenerEntry>>();
  #tunnel: NatsTunnel | undefined;

  constructor(url: URL, headers: Readonly<Record<string, string>>) {
    this.url = url.href;
    openTunnel(
      url,
      { kind: "websocket", method: "GET", headers: Object.entries(headers) },
      {
        onHead: () => {
          if (this.readyState !== 0) return;
          this.readyState = 1;
          this.#emit("open", {});
        },
        onData: (data) => {
          if (this.readyState !== 1) return;
          this.#emit("message", { data: this.#incoming(data) });
        },
        onClose: (close) => this.#closed(close.code, close.reason, close.clean),
      },
      (tunnel) => {
        this.#tunnel = tunnel;
      },
    ).then(
      (tunnel) => {
        if (this.readyState >= 2) void tunnel.close();
      },
      (cause: unknown) => {
        this.#closed(1006, cause instanceof Error ? cause.message : "", false);
      },
    );
  }

  #incoming(data: string | Uint8Array): unknown {
    if (typeof data === "string") return data;
    const bytes = new Uint8Array(data);
    if (this.binaryType === "arraybuffer") return bytes.buffer;
    try {
      return new Blob([bytes]);
    } catch {
      // React Native cannot make a Blob from bytes, and Nitro UI has none.
      return bytes.buffer;
    }
  }

  #closed(code: number, reason: string, wasClean: boolean): void {
    if (this.readyState === 3) return;
    this.readyState = 3;
    if (!wasClean) this.#emit("error", { message: reason });
    this.#emit("close", { code, reason, wasClean });
  }

  #emit(type: "open" | "message" | "close" | "error", detail: object): void {
    const event = { type, target: this, ...detail } as never;
    this[`on${type}`]?.(event);
    // Adding or removing a listener replaces the array, so this walk is not affected.
    for (const entry of this.#listeners.get(type) ?? []) {
      if (entry.once) this.removeEventListener(type, entry.listener);
      if (typeof entry.listener === "function") entry.listener(event);
      else entry.listener.handleEvent(event);
    }
  }

  addEventListener(
    type: string,
    listener: ListenerEntry["listener"] | null,
    options?: boolean | { readonly once?: boolean },
  ): void {
    if (listener === null) return;
    const entries = this.#listeners.get(type) ?? [];
    if (entries.some((entry) => entry.listener === listener)) return;
    const once = typeof options === "object" && options.once === true;
    this.#listeners.set(type, [...entries, { listener, once }]);
  }

  removeEventListener(type: string, listener: ListenerEntry["listener"] | null): void {
    const entries = this.#listeners.get(type) ?? [];
    this.#listeners.set(
      type,
      entries.filter((entry) => entry.listener !== listener),
    );
  }

  send(data: string | ArrayBuffer | ArrayBufferView | Blob): void {
    if (this.readyState === 0) throw new NatsTunnelError("The connection is not open yet.");
    if (this.readyState !== 1 || this.#tunnel === undefined) return;
    if (typeof data === "string") return this.#sendCounted(data, data.length);
    if (ArrayBuffer.isView(data)) {
      const bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength).slice();
      return this.#sendCounted(bytes, bytes.byteLength);
    }
    if (data instanceof ArrayBuffer) {
      return this.#sendCounted(new Uint8Array(data.slice(0)), data.byteLength);
    }
    throw new NatsTunnelError("Blobs cannot be sent over NATS.");
  }

  #sendCounted(data: string | Uint8Array, size: number): void {
    this.bufferedAmount += size;
    void this.#tunnel!.send(data).then(() => {
      this.bufferedAmount -= size;
    });
  }

  close(code = 1000, reason = ""): void {
    if (this.readyState >= 2) return;
    this.readyState = 2;
    if (this.#tunnel !== undefined) void this.#tunnel.close(code, reason);
  }
}

const socketHeaders = (options: unknown): Readonly<Record<string, string>> =>
  Predicate.hasProperty(options, "headers") && Predicate.isObject(options.headers)
    ? (options.headers as Readonly<Record<string, string>>)
    : {};

/** Opens sockets for NATS routes over NATS and every other socket with `base`. */
export const withNatsWebSocket =
  <Options, Socket>(base: (url: string, options?: Options) => Socket) =>
  (url: string, options?: Options): Socket =>
    isNatsRouteHost(requestHostname(url))
      ? (new NatsWebSocket(new URL(url), socketHeaders(options)) as unknown as Socket)
      : base(url, options);

let globalsInstalled = false;

/**
 * Code that calls `fetch` or `new WebSocket` itself reaches NATS routes too. Installed with the
 * first route, so a client without one keeps the platform's own.
 */
function installNatsGlobals(): void {
  if (globalsInstalled) return;
  globalsInstalled = true;
  const platformFetch = globalThis.fetch;
  // oxlint-disable-next-line effecttsgo/global-fetch -- Wraps the platform's own, under any Effect.
  globalThis.fetch = withNatsFetch((input, init) => platformFetch(input, init));
  const PlatformWebSocket = globalThis.WebSocket;
  if (typeof PlatformWebSocket !== "function") return;
  function NatsAwareWebSocket(...args: ConstructorParameters<typeof WebSocket>) {
    const url = String(args[0]);
    return isNatsRouteHost(requestHostname(url))
      ? new NatsWebSocket(new URL(url), socketHeaders((args as ReadonlyArray<unknown>)[2]))
      : new PlatformWebSocket(...args);
  }
  // Keeps `WebSocket.OPEN` and `instanceof` working.
  Object.setPrototypeOf(NatsAwareWebSocket, PlatformWebSocket);
  NatsAwareWebSocket.prototype = PlatformWebSocket.prototype;
  globalThis.WebSocket = NatsAwareWebSocket as unknown as typeof WebSocket;
}
