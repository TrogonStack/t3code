import type { NatsConnection } from "@nats-io/nats-core";
import * as Effect from "effect/Effect";

import { natsMaxPayload } from "./natsBroker.ts";
import { NatsTunnelError } from "./natsErrors.ts";
import { MAX_CHUNK_BYTES, SendWindow } from "./natsFlow.ts";
import {
  FRAME_HEADER_BYTES,
  FrameType,
  type NatsTunnelHead,
  nextSequence,
  writeClose,
  writeFrame,
  writeHead,
} from "./natsFrames.ts";

const EMPTY = new Uint8Array(0);

/** One side's half of a tunnel: numbers its frames, and holds data back while the reader is behind. */
export class TunnelSender {
  readonly #connection: NatsConnection;
  readonly #onMoved: () => void;
  readonly #onLost: () => void;
  /** Unknown until the tunnel starts; nothing is sent before. */
  #subject: string | undefined;
  #sequence = 0;
  /** Either side closed the tunnel, so nothing more is sent. */
  #closed = false;
  readonly window = new SendWindow();

  constructor(input: {
    readonly connection: NatsConnection;
    /** Called for everything but pings. */
    readonly onMoved: () => void;
    readonly onLost: () => void;
  }) {
    this.#connection = input.connection;
    this.#onMoved = input.onMoved;
    this.#onLost = input.onLost;
  }

  get started(): boolean {
    return this.#subject !== undefined;
  }

  get closed(): boolean {
    return this.#closed;
  }

  start(subject: string): void {
    this.#subject = subject;
  }

  publish(type: number, payload: Uint8Array = EMPTY): void {
    if (this.#closed || this.#subject === undefined) return;
    if (type !== FrameType.Ping) this.#onMoved();
    const frame = writeFrame({ type, sequence: this.#sequence, payload });
    this.#sequence = nextSequence(this.#sequence);
    try {
      this.#connection.publish(this.#subject, frame);
    } catch {
      // Closed for good: NATS reopens a dropped connection itself, and keeps what is sent meanwhile.
      this.#closed = true;
      this.#onLost();
    }
  }

  head(head: NatsTunnelHead): Effect.Effect<void, NatsTunnelError> {
    return Effect.suspend(() => {
      const payload = writeHead(head);
      const limit = natsMaxPayload(this.#connection);
      if (payload.byteLength + FRAME_HEADER_BYTES > limit) {
        return Effect.fail(
          new NatsTunnelError({
            reason: `The response headers do not fit the NATS broker's limit of ${String(limit)} bytes.`,
          }),
        );
      }
      return Effect.sync(() => this.publish(FrameType.Head, payload));
    });
  }

  message(data: string | Uint8Array): Effect.Effect<void> {
    return typeof data === "string"
      ? this.#cut(new TextEncoder().encode(data), FrameType.Text, FrameType.TextPart)
      : this.#cut(data, FrameType.Binary, FrameType.BinaryPart);
  }

  /** Cuts the message to what the broker takes. Only its last frame has the type `last`. */
  // Untraced: it runs for every message.
  readonly #cut = Effect.fnUntraced(
    { self: this },
    function* (message: Uint8Array, last: number, part: number) {
      let offset = 0;
      do {
        const limit = natsMaxPayload(this.#connection) - FRAME_HEADER_BYTES;
        const chunk = message.subarray(offset, offset + Math.min(MAX_CHUNK_BYTES, limit));
        offset += chunk.byteLength;
        yield* this.window.waitForRoom(chunk);
        this.publish(offset < message.byteLength ? part : last, chunk);
      } while (offset < message.byteLength);
    },
  );

  close(code: number, reason: string): void {
    this.publish(FrameType.Close, writeClose(code, reason));
    this.#closed = true;
  }

  /** The other side closed first and reads nothing more. */
  stop(): void {
    this.#closed = true;
  }
}
