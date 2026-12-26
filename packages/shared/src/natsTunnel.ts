import type { Msg, NatsConnection, Subscription } from "@nats-io/nats-core";
import * as Schema from "effect/Schema";

export const NATS_TUNNEL_VERSION = 1;

const SUBJECT_ROOT = "t3code.env.v1";
const SUBJECT_TOKEN = /^[A-Za-z0-9_-]{1,128}$/;
const TUNNEL_ID = /^[A-Za-z0-9_-]{16,64}$/;

const FRAME_HEADER_BYTES = 5;
const MAX_CHUNK_BYTES = 256 * 1024;
const WINDOW_BYTES = 1024 * 1024;
const CREDIT_STEP_BYTES = WINDOW_BYTES / 4;
const MAX_MESSAGE_BYTES = 64 * 1024 * 1024;
const PING_INTERVAL_MS = 15_000;
// Counted in checks, not time, so a machine waking from sleep gets a chance to hear the other side.
const MAX_SILENT_CHECKS = 3;

/** Subjects of one environment. A broker can grant a client exactly these and its inbox. */
export interface NatsTunnelSubjects {
  readonly open: string;
  readonly up: (tunnelId: string) => string;
  readonly down: (tunnelId: string) => string;
}

export const natsTunnelSubjects = (environmentId: string): NatsTunnelSubjects => {
  if (!SUBJECT_TOKEN.test(environmentId)) {
    throw new NatsTunnelError("This environment's ID cannot be used in a NATS subject.");
  }
  const prefix = `${SUBJECT_ROOT}.${environmentId}`;
  return {
    open: `${prefix}.open`,
    up: (tunnelId) => `${prefix}.up.${tunnelId}`,
    down: (tunnelId) => `${prefix}.down.${tunnelId}`,
  };
};

// oxlint-disable-next-line effecttsgo/extends-native-error -- Rejects a fetch promise, never an Effect.
export class NatsTunnelError extends Error {
  override readonly name = "NatsTunnelError";
}

const HeaderList = Schema.Array(Schema.Tuple([Schema.String, Schema.String]));

export const NatsTunnelOpen = Schema.Struct({
  version: Schema.Literal(NATS_TUNNEL_VERSION),
  id: Schema.String.check(Schema.isPattern(TUNNEL_ID)),
  kind: Schema.Literals(["http", "websocket"]),
  method: Schema.String.check(Schema.isPattern(/^[A-Z]{1,16}$/)),
  host: Schema.String.check(Schema.isPattern(/^[a-z0-9.-]{1,253}$/)),
  // One leading slash: `//host` would name another authority.
  path: Schema.String.check(Schema.isPattern(/^\/(?!\/)[\x21-\x7e]*$/)),
  headers: HeaderList,
});
export type NatsTunnelOpen = typeof NatsTunnelOpen.Type;

export const NatsTunnelOpenReply = Schema.Struct({
  accepted: Schema.Boolean,
  reason: Schema.optionalKey(Schema.String),
});

export const NatsTunnelHead = Schema.Struct({
  status: Schema.Int,
  headers: HeaderList,
});
export type NatsTunnelHead = typeof NatsTunnelHead.Type;

export const decodeNatsTunnelOpen = Schema.decodeUnknownSync(Schema.fromJsonString(NatsTunnelOpen));
export const decodeNatsTunnelOpenReply = Schema.decodeUnknownSync(
  Schema.fromJsonString(NatsTunnelOpenReply),
);
const decodeHead = Schema.decodeUnknownSync(Schema.fromJsonString(NatsTunnelHead));

const Frame = {
  Head: 0,
  Binary: 1,
  Text: 2,
  BinaryPart: 3,
  TextPart: 4,
  End: 5,
  Close: 6,
  Credit: 7,
  Ping: 8,
} as const;

const encoder = new TextEncoder();
const EMPTY = new Uint8Array(0);

export interface NatsTunnelClose {
  readonly code: number;
  readonly reason: string;
  /** False when the tunnel broke instead of being closed by the other side. */
  readonly clean: boolean;
}

export interface NatsTunnelHandlers {
  readonly onHead?: (head: NatsTunnelHead) => void;
  /** The sender may continue once the returned promise settles. */
  readonly onData: (data: string | Uint8Array) => void | Promise<void>;
  /** The other side finished sending; this side may still send. */
  readonly onEnd?: () => void;
  readonly onClose: (close: NatsTunnelClose) => void;
}

const concat = (parts: ReadonlyArray<Uint8Array>): Uint8Array => {
  if (parts.length === 1) return parts[0]!;
  const whole = new Uint8Array(parts.reduce((total, part) => total + part.byteLength, 0));
  let offset = 0;
  for (const part of parts) {
    whole.set(part, offset);
    offset += part.byteLength;
  }
  return whole;
};

/**
 * One ordered, flow-controlled byte or message stream over two Core NATS subjects.
 *
 * Core NATS drops messages for a slow or briefly disconnected subscriber without telling either
 * side. Frames are numbered so that a loss ends the tunnel, and the connection owner reconnects,
 * instead of a reader seeing a stream with a hole in it.
 */
export class NatsTunnel {
  readonly #connection: NatsConnection;
  readonly #sendSubject: string;
  readonly #handlers: NatsTunnelHandlers;
  readonly #subscription: Subscription;
  readonly #chunkBytes: number;
  readonly #timer: ReturnType<typeof setInterval>;
  #sendSequence = 0;
  #receiveSequence = 0;
  #inFlight = 0;
  #uncredited = 0;
  #parts: Array<Uint8Array> = [];
  #partBytes = 0;
  #silentChecks = 0;
  #closed = false;
  #creditWaiters: Array<() => void> = [];
  #sending: Promise<void> = Promise.resolve();
  #receiving: Promise<void> = Promise.resolve();

  constructor(input: {
    readonly connection: NatsConnection;
    readonly sendSubject: string;
    readonly receiveSubject: string;
    readonly handlers: NatsTunnelHandlers;
  }) {
    this.#connection = input.connection;
    this.#sendSubject = input.sendSubject;
    this.#handlers = input.handlers;
    const maxPayload = input.connection.info?.max_payload ?? MAX_CHUNK_BYTES;
    this.#chunkBytes = Math.max(1024, Math.min(MAX_CHUNK_BYTES, maxPayload - 1024));
    this.#subscription = input.connection.subscribe(input.receiveSubject, {
      callback: (error, message) => {
        if (error) this.#fail(`NATS refused the subscription: ${error.message}`);
        else this.#receive(message);
      },
    });
    // oxlint-disable-next-line effecttsgo/global-timers -- Runs under fetch and WebSocket, outside any Effect.
    this.#timer = setInterval(() => this.#checkLiveness(), PING_INTERVAL_MS);
  }

  get closed(): boolean {
    return this.#closed;
  }

  sendHead(head: NatsTunnelHead): void {
    this.#publish(Frame.Head, encoder.encode(JSON.stringify(head)));
  }

  /** Resolves once the data is handed to NATS, which waits while the other side is behind. */
  send(data: string | Uint8Array): Promise<void> {
    const text = typeof data === "string";
    const bytes = text ? encoder.encode(data) : data;
    const next = this.#sending.then(() => this.#sendChunks(bytes, text));
    this.#sending = next;
    return next;
  }

  end(): Promise<void> {
    this.#sending = this.#sending.then(() => this.#publish(Frame.End, EMPTY));
    return this.#sending;
  }

  /** Sends what is queued, then closes both directions. */
  async close(code = 1000, reason = ""): Promise<void> {
    await this.#sending;
    this.#closeNow(code, reason);
  }

  /** Drops queued data and closes both directions. */
  abort(reason: string): void {
    this.#closeNow(1011, reason);
  }

  #closeNow(code: number, reason: string): void {
    if (this.#closed) return;
    this.#publish(Frame.Close, encoder.encode(JSON.stringify({ code, reason })));
    this.#finish({ code, reason, clean: true });
  }

  /** The connection to the broker went away, so nothing more can be sent. */
  disconnect(): void {
    this.#finish({ code: 1006, reason: "The NATS connection was lost.", clean: false });
  }

  async #sendChunks(bytes: Uint8Array, text: boolean): Promise<void> {
    let offset = 0;
    do {
      const chunk = bytes.subarray(offset, offset + this.#chunkBytes);
      offset += chunk.byteLength;
      const last = offset >= bytes.byteLength;
      while (
        !this.#closed &&
        this.#inFlight > 0 &&
        this.#inFlight + chunk.byteLength > WINDOW_BYTES
      ) {
        await new Promise<void>((resolve) => this.#creditWaiters.push(resolve));
      }
      if (this.#closed) return;
      this.#inFlight += chunk.byteLength;
      this.#publish(
        last ? (text ? Frame.Text : Frame.Binary) : text ? Frame.TextPart : Frame.BinaryPart,
        chunk,
      );
    } while (offset < bytes.byteLength);
  }

  #publish(type: number, payload: Uint8Array): void {
    if (this.#closed) return;
    const frame = new Uint8Array(FRAME_HEADER_BYTES + payload.byteLength);
    frame[0] = type;
    new DataView(frame.buffer).setUint32(1, this.#sendSequence);
    this.#sendSequence = (this.#sendSequence + 1) >>> 0;
    frame.set(payload, FRAME_HEADER_BYTES);
    try {
      this.#connection.publish(this.#sendSubject, frame);
    } catch {
      this.disconnect();
    }
  }

  #receive(message: Msg): void {
    if (this.#closed) return;
    const { data } = message;
    if (data.byteLength < FRAME_HEADER_BYTES) return this.#fail("A NATS frame was malformed.");
    const sequence = new DataView(data.buffer, data.byteOffset, data.byteLength).getUint32(1);
    if (sequence !== this.#receiveSequence) return this.#fail("NATS dropped part of the stream.");
    this.#receiveSequence = (this.#receiveSequence + 1) >>> 0;
    this.#silentChecks = 0;
    const type = data[0];
    // The client reuses its read buffer, and a consumer may keep the bytes.
    const payload = data.slice(FRAME_HEADER_BYTES);
    if (type === Frame.Ping) return;
    if (type === Frame.Credit) {
      if (payload.byteLength !== 4) return this.#fail("A NATS frame was malformed.");
      this.#inFlight = Math.max(0, this.#inFlight - new DataView(payload.buffer).getUint32(0));
      const waiters = this.#creditWaiters;
      this.#creditWaiters = [];
      for (const wake of waiters) wake();
      return;
    }
    this.#receiving = this.#receiving
      .then(() => this.#deliver(type, payload))
      .catch((cause: unknown) => {
        this.#fail(cause instanceof Error ? cause.message : "The NATS stream could not be read.");
      });
  }

  async #deliver(type: number | undefined, payload: Uint8Array): Promise<void> {
    if (this.#closed) return;
    switch (type) {
      case Frame.Head:
        return this.#handlers.onHead?.(decodeHead(new TextDecoder().decode(payload)));
      case Frame.BinaryPart:
      case Frame.TextPart:
        this.#parts.push(payload);
        this.#partBytes += payload.byteLength;
        if (this.#partBytes > MAX_MESSAGE_BYTES) return this.#fail("A NATS message was too large.");
        // Parts are held until their message is whole, so credit cannot wait for the consumer.
        return this.#credit(payload.byteLength);
      case Frame.Binary:
      case Frame.Text: {
        this.#parts.push(payload);
        const whole = concat(this.#parts);
        this.#parts = [];
        this.#partBytes = 0;
        await this.#handlers.onData(type === Frame.Text ? new TextDecoder().decode(whole) : whole);
        return this.#credit(payload.byteLength);
      }
      case Frame.End:
        return this.#handlers.onEnd?.();
      case Frame.Close: {
        const { code, reason } = JSON.parse(new TextDecoder().decode(payload)) as {
          readonly code?: unknown;
          readonly reason?: unknown;
        };
        return this.#finish({
          code: typeof code === "number" ? code : 1011,
          reason: typeof reason === "string" ? reason : "",
          clean: true,
        });
      }
      default:
        this.#fail("A NATS frame had an unknown type.");
    }
  }

  #credit(bytes: number): void {
    this.#uncredited += bytes;
    if (this.#uncredited < CREDIT_STEP_BYTES) return;
    const payload = new Uint8Array(4);
    new DataView(payload.buffer).setUint32(0, this.#uncredited);
    this.#uncredited = 0;
    this.#publish(Frame.Credit, payload);
  }

  #checkLiveness(): void {
    this.#silentChecks += 1;
    if (this.#silentChecks > MAX_SILENT_CHECKS) {
      this.#fail("The other side stopped answering over NATS.");
    } else {
      this.#publish(Frame.Ping, EMPTY);
    }
  }

  #fail(reason: string): void {
    if (this.#closed) return;
    this.#publish(Frame.Close, encoder.encode(JSON.stringify({ code: 1011, reason })));
    this.#finish({ code: 1006, reason, clean: false });
  }

  #finish(close: NatsTunnelClose): void {
    if (this.#closed) return;
    this.#closed = true;
    clearInterval(this.#timer);
    this.#subscription.unsubscribe();
    this.#parts = [];
    const waiters = this.#creditWaiters;
    this.#creditWaiters = [];
    for (const wake of waiters) wake();
    this.#handlers.onClose(close);
  }
}
