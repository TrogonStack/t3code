import * as Cause from "effect/Cause";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Latch from "effect/Latch";
import * as Predicate from "effect/Predicate";
import * as Queue from "effect/Queue";

import { isNatsRequest, NatsClient, natsRuntime } from "./natsClient.ts";
import { isNatsTunnelClosed, NatsTunnelClosed, NatsTunnelError } from "./natsErrors.ts";
import { type NatsTunnel } from "./natsTunnel.ts";

const CLOSE_TIMEOUT = "10 seconds";

type SocketListener = (event: never) => void;
interface ListenerEntry {
  readonly listener: SocketListener | { readonly handleEvent: SocketListener };
  readonly once: boolean;
}

interface SocketClose {
  readonly code: number;
  readonly reason: string;
}

type Outgoing =
  | { readonly type: "message"; readonly data: string | Uint8Array; readonly size: number }
  | ({ readonly type: "close" } & SocketClose);

/** Reports what a listener throws and goes on, as a browser does. */
const callListener = (listener: ListenerEntry["listener"], event: never): void => {
  try {
    if (typeof listener === "function") listener(event);
    else listener.handleEvent(event);
  } catch (cause) {
    queueMicrotask(() => {
      throw cause;
    });
  }
};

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
  readonly #closing = Latch.makeUnsafe();
  #stop: () => void = () => {};
  readonly #outgoing = Effect.runSync(Queue.unbounded<Outgoing>());

  constructor(url: URL, headers: Readonly<Record<string, string>>) {
    this.url = url.href;
    const request = { kind: "websocket", method: "GET", headers: Object.entries(headers) } as const;
    const run = NatsClient.use((client) =>
      client.withTunnel(url, request, (tunnel) =>
        Effect.raceFirst(this.#read(tunnel), this.#write(tunnel)),
      ),
    ).pipe(Effect.raceFirst(this.#closeInTime));
    const running = natsRuntime.runFork(run);
    this.#stop = () => running.interruptUnsafe();
    running.addObserver((exit) => this.#closed(exit));
  }

  /** Gives up on a close that waits behind data the other side does not take. */
  readonly #closeInTime = Effect.suspend(() => this.#closing.await).pipe(
    Effect.andThen(Effect.sleep(CLOSE_TIMEOUT)),
    Effect.andThen(
      Effect.fail(
        new NatsTunnelClosed({
          code: 1006,
          reason: "The other side did not take what was left to send.",
          clean: false,
        }),
      ),
    ),
  );

  // Both run as long as the socket is open, so neither is traced.
  readonly #read = Effect.fnUntraced({ self: this }, function* (tunnel: NatsTunnel) {
    while (true) {
      const event = yield* tunnel.next;
      if (event.type === "head" && this.readyState === 0) {
        this.readyState = 1;
        this.#emit("open", {});
      } else if (event.type === "data" && this.readyState === 1) {
        this.#emit("message", { data: this.#incoming(event.data) });
      }
    }
  });

  /** Sends one message after the other, and ends with the close. */
  readonly #write = Effect.fnUntraced({ self: this }, function* (tunnel: NatsTunnel) {
    while (true) {
      const outgoing = yield* Queue.take(this.#outgoing);
      if (outgoing.type === "close") {
        yield* tunnel.close(outgoing.code, outgoing.reason);
        return outgoing;
      }
      yield* tunnel.send(outgoing.data);
      this.bufferedAmount -= outgoing.size;
    }
  });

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

  #closed(exit: Exit.Exit<SocketClose, unknown>): void {
    this.readyState = 3;
    if (Exit.isSuccess(exit)) {
      const { code, reason } = exit.value;
      return this.#emit("close", { code, reason, wasClean: true });
    }
    const error = Cause.hasInterruptsOnly(exit.cause)
      ? new NatsTunnelError({ reason: "The connection was closed before it opened." })
      : Cause.squash(exit.cause);
    const { code, reason, clean } = isNatsTunnelClosed(error)
      ? error
      : { code: 1006, reason: error instanceof Error ? error.message : "", clean: false };
    if (!clean) this.#emit("error", { message: reason });
    this.#emit("close", { code, reason, wasClean: clean });
  }

  #emit(type: "open" | "message" | "close" | "error", detail: object): void {
    const event = { type, target: this, ...detail } as never;
    const handler = this[`on${type}`];
    if (handler !== null) callListener(handler, event);
    // Adding or removing a listener replaces the array, so this walk is not affected.
    for (const entry of this.#listeners.get(type) ?? []) {
      if (entry.once) this.removeEventListener(type, entry.listener);
      callListener(entry.listener, event);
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
    if (this.readyState === 0)
      throw new NatsTunnelError({ reason: "The connection is not open yet." });
    if (this.readyState !== 1) return;
    if (typeof data === "string") return this.#sendCounted(data, data.length);
    if (ArrayBuffer.isView(data)) {
      const bytes = new Uint8Array(data.buffer, data.byteOffset, data.byteLength).slice();
      return this.#sendCounted(bytes, bytes.byteLength);
    }
    if (data instanceof ArrayBuffer) {
      return this.#sendCounted(new Uint8Array(data.slice(0)), data.byteLength);
    }
    throw new NatsTunnelError({ reason: "Blobs cannot be sent over NATS." });
  }

  #sendCounted(data: string | Uint8Array, size: number): void {
    this.bufferedAmount += size;
    Queue.offerUnsafe(this.#outgoing, { type: "message", data, size });
  }

  close(code = 1000, reason = ""): void {
    if (this.readyState >= 2) return;
    const connecting = this.readyState === 0;
    this.readyState = 2;
    if (connecting) return this.#stop();
    this.#closing.openUnsafe();
    Queue.offerUnsafe(this.#outgoing, { type: "close", code, reason });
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
    isNatsRequest(url)
      ? (new NatsWebSocket(new URL(url), socketHeaders(options)) as unknown as Socket)
      : base(url, options);
