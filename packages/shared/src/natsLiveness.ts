import * as Effect from "effect/Effect";

import type { NatsTunnelRequest } from "./natsFrames.ts";

const START_TIMEOUT = "15 seconds";
const CHECK_INTERVAL = "15 seconds";
// Counted in checks, not time, so a machine waking from sleep gets a chance to hear the other side.
// Two minutes: a hidden browser tab may run its own timer only once a minute.
const MAX_SILENT_CHECKS = 8;
// Five minutes in which nothing but pings moved.
const MAX_IDLE_CHECKS = 20;

/** Notices a tunnel that never starts, whose other side is gone, or that only holds a place. */
export class TunnelLiveness {
  #silentChecks = 0;
  #idleChecks = 0;
  #otherSideClosed = false;
  #endsWhenIdle = false;

  /** An HTTP exchange has to move. A socket may be quiet for days. */
  carries(kind: NatsTunnelRequest["kind"]): void {
    this.#endsWhenIdle = kind === "http";
  }

  /** The other side sent something, if only a ping. */
  heard(): void {
    this.#silentChecks = 0;
  }

  /** Something other than a ping was sent or arrived. */
  moved(): void {
    this.#idleChecks = 0;
  }

  /** It will not answer pings any more, while what it sent may still wait to be read. */
  otherSideClosed(input: { readonly endsWhenIdle: boolean }): void {
    this.#otherSideClosed = true;
    this.#endsWhenIdle = input.endsWhenIdle;
  }

  /** Runs until the tunnel is dead, and succeeds with the reason. Untraced: that can take days. */
  readonly watch = Effect.fnUntraced(
    { self: this },
    function* (input: {
      readonly started: Effect.Effect<unknown>;
      readonly ping: Effect.Effect<void>;
    }) {
      const inTime = yield* input.started.pipe(
        Effect.as(true),
        Effect.timeoutOrElse({ duration: START_TIMEOUT, orElse: () => Effect.succeed(false) }),
      );
      if (!inTime) return "The connection was not started in time.";
      while (true) {
        yield* Effect.sleep(CHECK_INTERVAL);
        this.#silentChecks += 1;
        this.#idleChecks += 1;
        if (this.#endsWhenIdle && this.#idleChecks > MAX_IDLE_CHECKS) {
          return "Nothing moved over NATS for five minutes.";
        }
        if (this.#otherSideClosed) continue;
        if (this.#silentChecks > MAX_SILENT_CHECKS) {
          return "The other side stopped answering over NATS.";
        }
        yield* input.ping;
      }
    },
  );
}
