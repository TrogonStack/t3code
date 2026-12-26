import * as Effect from "effect/Effect";
import * as Latch from "effect/Latch";

// Core NATS has no way to slow a sender down, so the two sides agree on one: a sender may be this
// far ahead of the reader, and waits for the reader's credit to go on.
// Part of the protocol: both sides must use the same value, or a transfer waits forever.
const WINDOW_BYTES = 1024 * 1024;
const CREDIT_STEP_BYTES = WINDOW_BYTES / 4;
// Counted for every frame by both sides, about what holding one takes, so that empty ones cannot
// queue without limit.
const FRAME_COST_BYTES = 256;
// Smaller than most brokers allow, so one transfer does not hold up the others on a connection.
export const MAX_CHUNK_BYTES = 256 * 1024;
const MAX_MESSAGE_BYTES = 64 * 1024 * 1024;

const cost = (payload: Uint8Array): number => payload.byteLength + FRAME_COST_BYTES;

/** How far the sender is ahead of the reader. */
export class SendWindow {
  #ahead = 0;
  readonly #room = Latch.makeUnsafe();

  /** Waits until the reader has room, then counts the data as sent. */
  waitForRoom(payload: Uint8Array): Effect.Effect<void> {
    return Effect.suspend(() => {
      if (this.#ahead === 0 || this.#ahead + cost(payload) <= WINDOW_BYTES) {
        this.#ahead += cost(payload);
        return Effect.void;
      }
      this.#room.closeUnsafe();
      return Effect.andThen(this.#room.await, this.waitForRoom(payload));
    });
  }

  /** False when the reader claims to have read more than it was sent. */
  credit(bytes: number): boolean {
    if (bytes === 0 || bytes > this.#ahead) return false;
    this.#ahead -= bytes;
    this.#room.openUnsafe();
    return true;
  }
}

/** How much has arrived that nobody has read yet. */
export class ReceiveWindow {
  #unread = 0;
  #uncredited = 0;

  /** False when the sender went past the window: it may not be a T3 Code client, so it is checked. */
  arrived(payload: Uint8Array): boolean {
    this.#unread += cost(payload);
    return this.#unread <= WINDOW_BYTES + MAX_CHUNK_BYTES;
  }

  /** The credit to send now, or zero while there is too little to be worth a message. */
  read(payload: Uint8Array): number {
    this.#unread -= cost(payload);
    this.#uncredited += cost(payload);
    if (this.#uncredited < CREDIT_STEP_BYTES) return 0;
    const credit = this.#uncredited;
    this.#uncredited = 0;
    return credit;
  }
}

/** Puts a message back together that was sent in parts. */
export class MessageParts {
  #parts: Array<Uint8Array> = [];
  #bytes = 0;

  /** False when the message is larger than any that T3 Code sends. */
  add(part: Uint8Array): boolean {
    this.#parts.push(part);
    this.#bytes += cost(part);
    return this.#bytes <= MAX_MESSAGE_BYTES;
  }

  finish(last: Uint8Array): Uint8Array {
    const parts = [...this.#parts, last];
    this.#parts = [];
    this.#bytes = 0;
    if (parts.length === 1) return last;
    const whole = new Uint8Array(parts.reduce((total, part) => total + part.byteLength, 0));
    let offset = 0;
    for (const part of parts) {
      whole.set(part, offset);
      offset += part.byteLength;
    }
    return whole;
  }
}
