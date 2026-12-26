import * as Cause from "effect/Cause";
import * as Effect from "effect/Effect";
import * as Queue from "effect/Queue";

import { NatsTunnelClosed } from "./natsErrors.ts";
import { MessageParts, ReceiveWindow } from "./natsFlow.ts";
import {
  type Frame,
  FrameType,
  type NatsTunnelHead,
  nextSequence,
  readClose,
  readFrame,
  readHead,
} from "./natsFrames.ts";

export type NatsTunnelEvent =
  | { readonly type: "head"; readonly head: NatsTunnelHead }
  | { readonly type: "data"; readonly data: string | Uint8Array }
  /** The other side finished sending; this side may still send. */
  | { readonly type: "end" };

type Arrived =
  | Exclude<NatsTunnelEvent, { readonly type: "data" }>
  | {
      readonly type: "chunk";
      readonly payload: Uint8Array;
      readonly text: boolean;
      readonly last: boolean;
    };

/**
 * The other side's half of a tunnel. `accept` checks a frame the moment it arrives, since the sender
 * may not be a T3 Code client, and `next` hands the frames over in turn.
 */
export class TunnelReceiver {
  readonly #streamed: boolean;
  readonly #acceptsData: () => boolean;
  readonly #sendCredit: (bytes: number) => void;
  readonly #arrived = Effect.runSync(Queue.unbounded<Arrived, NatsTunnelClosed>());
  readonly #window = new ReceiveWindow();
  readonly #parts = new MessageParts();
  #sequence = 0;
  #headReceived = false;
  #endReceived = false;
  /** Handed over by the last `next`, and credited once the reader comes back for more. */
  #reading: Uint8Array | undefined;

  constructor(input: {
    readonly streamed: boolean;
    readonly acceptsData: () => boolean;
    readonly sendCredit: (bytes: number) => void;
  }) {
    this.#streamed = input.streamed;
    this.#acceptsData = input.acceptsData;
    this.#sendCredit = input.sendCredit;
  }

  /** The next frame, or what is wrong with it. */
  read(data: Uint8Array): Frame | string {
    const frame = readFrame(data);
    if (frame === null) return "A NATS frame was malformed.";
    // NATS can lose a message without telling anyone.
    if (frame.sequence !== this.#sequence) return "NATS dropped part of the stream.";
    this.#sequence = nextSequence(this.#sequence);
    return frame;
  }

  /** Keeps a frame for `next`. Returns what the other side did wrong, or null. */
  accept({ type, payload }: Frame): string | null {
    try {
      // Fails `next` once everything before it is read.
      if (type === FrameType.Close) return this.#close(payload);
      // Else repeating the end would count as moving, and hold a place on the host for good.
      if (this.#endReceived) return "The other side sent more after its end.";
      if (type === FrameType.End) {
        this.#endReceived = true;
        Queue.offerUnsafe(this.#arrived, { type: "end" });
        return null;
      }
      if (type === FrameType.Head) {
        if (this.#headReceived) return "The headers arrived twice.";
        this.#headReceived = true;
        Queue.offerUnsafe(this.#arrived, { type: "head", head: readHead(payload) });
        return null;
      }
    } catch {
      return "A NATS frame was malformed.";
    }
    return this.#acceptChunk(type, payload);
  }

  #close(payload: Uint8Array): null {
    const closed = new NatsTunnelClosed({ ...readClose(payload), clean: true });
    Queue.failCauseUnsafe(this.#arrived, Cause.fail(closed));
    return null;
  }

  #acceptChunk(type: number, payload: Uint8Array): string | null {
    const text = type === FrameType.Text || type === FrameType.TextPart;
    const last = type === FrameType.Text || type === FrameType.Binary;
    if (!text && !last && type !== FrameType.BinaryPart) return "A NATS frame had an unknown type.";
    if (!this.#acceptsData()) return "Data arrived before the socket opened.";
    if (!this.#window.arrived(payload)) return "The other side broke flow control.";
    Queue.offerUnsafe(this.#arrived, { type: "chunk", payload, text, last });
    return null;
  }

  #credit(payload: Uint8Array): void {
    const credit = this.#window.read(payload);
    if (credit > 0) this.#sendCredit(credit);
  }

  /** Puts messages back together. Null when one is larger than any that T3 Code sends. */
  // Untraced: it runs for every message.
  readonly next = Effect.fnUntraced({ self: this }, function* (): Effect.fn.Return<
    NatsTunnelEvent | null,
    NatsTunnelClosed
  > {
    if (this.#reading !== undefined) this.#credit(this.#reading);
    this.#reading = undefined;
    while (true) {
      const event = yield* Queue.take(this.#arrived);
      if (event.type !== "chunk") return event;
      const { payload, text, last } = event;
      if (last || this.#streamed) {
        this.#reading = payload;
        const message = last ? this.#parts.finish(payload) : payload;
        return {
          type: "data",
          data: last && text ? new TextDecoder().decode(message) : message,
        };
      }
      if (!this.#parts.add(payload)) return null;
      // Held until the message is whole, so its credit cannot wait for the reader.
      this.#credit(payload);
    }
  });
}
