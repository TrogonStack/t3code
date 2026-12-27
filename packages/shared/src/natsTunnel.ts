import type { NatsConnection } from "@nats-io/nats-core";
import * as Cause from "effect/Cause";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";

import { isNatsTunnelError, NatsTunnelClosed, type NatsTunnelError } from "./natsErrors.ts";
import { FrameType, type NatsTunnelHead, readCredit, writeCredit } from "./natsFrames.ts";
import { TunnelLiveness } from "./natsLiveness.ts";
import { type NatsTunnelEvent, TunnelReceiver } from "./natsReceiver.ts";
import { TunnelSender } from "./natsSender.ts";

export interface NatsTunnelInput {
  readonly connection: NatsConnection;
  readonly receiveSubject: string;
  /** On the host, which waits to be picked: where it answers once it is. */
  readonly answerSubject?: string;
  /** An HTTP exchange: parts are handed over as they arrive, and it ends when nothing moves. */
  readonly streamed?: boolean;
  /** Asked for each frame; data that arrives while it is false ends the tunnel. */
  readonly acceptsData?: () => boolean;
}

/** Once the tunnel breaks, whatever `use` is doing is interrupted, so it never has to check. */
export interface NatsTunnel {
  /** The device picks the host that listens on `subject`, by sending the first frame. */
  readonly start: (subject: string) => Effect.Effect<void>;
  /**
   * The host waits for that, and may act and answer only then: a copy of it, or its own dead
   * connection, can have offered itself for the same tunnel.
   */
  readonly picked: Effect.Effect<void>;
  /**
   * What the other side sent next, for one reader at a time. Asking for it is what lets the sender go
   * on, so a reader that is done with one event before it takes another never falls behind.
   */
  readonly next: Effect.Effect<NatsTunnelEvent, NatsTunnelClosed>;
  // One sender at a time, or the parts of two messages would mix.
  readonly sendHead: (head: NatsTunnelHead) => Effect.Effect<void, NatsTunnelError>;
  /** Waits while the other side is behind. */
  readonly send: (data: string | Uint8Array) => Effect.Effect<void>;
  readonly end: Effect.Effect<void>;
  /** Closes with a code of its own. Every other way out closes too, by how `use` ended. */
  readonly close: (code: number, reason: string) => Effect.Effect<void>;
}

/**
 * One request or one socket, as an ordered stream in both directions over two NATS subjects. It lasts
 * as long as `use` runs, and `use` runs no longer than the tunnel lasts.
 */
export const withNatsTunnel = <A, E, R>(
  input: NatsTunnelInput,
  use: (tunnel: NatsTunnel) => Effect.Effect<A, E, R>,
) =>
  makeTunnel(input).pipe(
    Effect.flatMap(({ tunnel, broken }) => Effect.raceFirst(use(tunnel), broken)),
    Effect.scoped,
  );

// Untraced, like all of this: a span would be per message, or last as long as a socket is open.
const makeTunnel = Effect.fnUntraced(function* (input: NatsTunnelInput) {
  const { connection, answerSubject, streamed = false } = input;
  const started = yield* Deferred.make<void>();
  const broken = yield* Deferred.make<never, NatsTunnelClosed>();
  const breakOff = (reason: string) => {
    const closed = new NatsTunnelClosed({ code: 1006, reason, clean: false });
    Deferred.doneUnsafe(broken, Exit.fail(closed));
  };
  const fail = (reason: string) => {
    sender.close(1011, reason);
    breakOff(reason);
  };

  const liveness = new TunnelLiveness(streamed);
  const sender = new TunnelSender({
    connection,
    onMoved: () => liveness.moved(),
    onLost: () => breakOff("The NATS connection was lost."),
  });
  const receiver = new TunnelReceiver({
    streamed,
    acceptsData: input.acceptsData ?? (() => true),
    sendCredit: (bytes) => sender.publish(FrameType.Credit, writeCredit(bytes)),
  });

  const begin = (subject: string) => {
    sender.start(subject);
    Deferred.doneUnsafe(started, Exit.void);
  };

  const receive = (data: Uint8Array) => {
    if (sender.closed) return;
    if (!sender.started) {
      if (answerSubject === undefined) return fail("A NATS frame came too early.");
      // Comes before the checks, so a device whose first frame was lost is told at once.
      begin(answerSubject);
    }
    const frame = receiver.read(data);
    if (typeof frame === "string") return fail(frame);
    liveness.heard();
    if (frame.type === FrameType.Ping) return;
    liveness.moved();
    if (frame.type === FrameType.Credit) {
      if (!sender.window.credit(readCredit(frame.payload))) {
        fail("The other side broke flow control.");
      }
      return;
    }
    const problem = receiver.accept(frame);
    if (problem !== null) return fail(problem);
    if (frame.type !== FrameType.Close) return;
    sender.stop();
    // A slow reader may finish, but on the host it holds a place, so there it has to move.
    liveness.otherSideClosed({ endsWhenIdle: answerSubject !== undefined });
  };

  yield* Effect.acquireRelease(
    Effect.sync(() =>
      connection.subscribe(input.receiveSubject, {
        callback: (error, message) => {
          if (error) fail(`NATS refused the subscription: ${error.message}`);
          else receive(message.data);
        },
      }),
    ),
    (subscription) => Effect.sync(() => subscription.unsubscribe()),
  );
  yield* Effect.addFinalizer((exit) =>
    Effect.sync(() => {
      if (Exit.isSuccess(exit)) return sender.close(1000, "");
      const error = Cause.squash(exit.cause);
      sender.close(1011, isNatsTunnelError(error) ? error.reason : "The other side went away.");
    }),
  );
  yield* liveness
    .watch({
      started: Deferred.await(started),
      ping: Effect.sync(() => sender.publish(FrameType.Ping)),
    })
    .pipe(Effect.map(fail), Effect.forkScoped);

  const tunnel: NatsTunnel = {
    start: (subject) =>
      Effect.sync(() => {
        begin(subject);
        sender.publish(FrameType.Ping);
      }),
    picked: Deferred.await(started),
    next: receiver.next().pipe(
      Effect.flatMap((event) => {
        if (event !== null) return Effect.succeed(event);
        fail("A NATS message was too large.");
        return Deferred.await(broken);
      }),
    ),
    sendHead: (head) => sender.head(head),
    send: (data) => sender.message(data),
    end: Effect.sync(() => sender.publish(FrameType.End)),
    close: (code, reason) => Effect.sync(() => sender.close(code, reason)),
  };
  return { tunnel, broken: Deferred.await(broken) };
});
