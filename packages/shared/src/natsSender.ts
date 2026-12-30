import type { NatsConnection } from "@nats-io/nats-core";
import * as Effect from "effect/Effect";

import { natsMaxPayload } from "./natsBroker.ts";
import { NatsTunnelError } from "./natsErrors.ts";
import { MAX_CHUNK_BYTES, SendWindow } from "./natsFlow.ts";
import {
  FRAME_OVERHEAD_BYTES,
  FrameType,
  MAX_FRAMES,
  type NatsTunnelHead,
  type NatsTunnelRequest,
  sealFrame,
  writeClose,
  writeHead,
  writeRequest,
} from "./natsFrames.ts";
import type { NoiseKeys } from "./natsNoise.ts";

const EMPTY = new Uint8Array(0);

/** Where the other side listens, and what only it can open. Without keys, anyone can. */
export interface NatsTunnelPeer {
  readonly subject: string;
  readonly keys: NoiseKeys | null;
}

/** One side's half of a tunnel: numbers its frames, and holds data back while the reader is behind. */
export class TunnelSender {
  readonly #connection: NatsConnection;
  readonly #onMoved: () => void;
  readonly #onLost: () => void;
  /** Unknown until the tunnel starts; nothing is sent before. */
  #peer: NatsTunnelPeer | undefined;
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
    return this.#peer !== undefined;
  }

  get closed(): boolean {
    return this.#closed;
  }

  start(peer: NatsTunnelPeer): void {
    this.#peer = peer;
  }

  publish(type: number, payload: Uint8Array = EMPTY): void {
    if (this.#closed || this.#peer === undefined) return;
    if (type !== FrameType.Ping) this.#onMoved();
    try {
      if (this.#sequence === MAX_FRAMES) throw new Error("This tunnel has no numbers left.");
      const frame = sealFrame(this.#peer.keys?.send ?? null, {
        type,
        sequence: this.#sequence,
        payload,
      });
      this.#sequence += 1;
      this.#connection.publish(this.#peer.subject, frame);
    } catch {
      // Closed for good: NATS reopens a dropped connection itself, and keeps what is sent meanwhile.
      this.#closed = true;
      this.#onLost();
    }
  }

  request(request: NatsTunnelRequest): Effect.Effect<void, NatsTunnelError> {
    return this.#headers(FrameType.Request, "request", () => writeRequest(request));
  }

  head(head: NatsTunnelHead): Effect.Effect<void, NatsTunnelError> {
    return this.#headers(FrameType.Head, "response", () => writeHead(head));
  }

  #headers(
    type: number,
    name: string,
    write: () => Uint8Array,
  ): Effect.Effect<void, NatsTunnelError> {
    return Effect.suspend(() => {
      const payload = write();
      const limit = natsMaxPayload(this.#connection);
      if (payload.byteLength + FRAME_OVERHEAD_BYTES > limit) {
        return Effect.fail(
          new NatsTunnelError({
            reason: `The ${name} headers do not fit the NATS broker's limit of ${String(limit)} bytes.`,
          }),
        );
      }
      return Effect.sync(() => this.publish(type, payload));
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
        const limit = natsMaxPayload(this.#connection) - FRAME_OVERHEAD_BYTES;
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
