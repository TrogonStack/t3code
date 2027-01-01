import { jetstream } from "@nats-io/jetstream";
import { ScheduledTaskError } from "@t3tools/contracts/scheduledTask";
import type { SecretResolver } from "@t3tools/secret-provider-core/server/SecretResolver";
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import type * as Scope from "effect/Scope";
import * as Stream from "effect/Stream";

import { makeTaskWire, type TaskWire } from "./TaskWire.ts";
import * as Transport from "./Transport.ts";

const error = (message: string) => new ScheduledTaskError({ message });

/** One connection to the broker, closed with its scope. */
export type Connection = {
  readonly wire: TaskWire;
  /** Completes when the broker connection drops. */
  readonly disconnected: Effect.Effect<unknown, ScheduledTaskError>;
  /** Hands each due message to `onDelivery`, which answers whether to acknowledge it. */
  readonly deliveries: <E, R>(
    onDelivery: (delivery: Transport.Delivery) => Effect.Effect<boolean, E, R>,
  ) => Effect.Effect<never, ScheduledTaskError, R>;
  /** Runs `onEvent` for each task event. An event only says that something changed. */
  readonly events: <R>(
    onEvent: Effect.Effect<void, never, R>,
  ) => Effect.Effect<never, ScheduledTaskError, R | Scope.Scope>;
};

const connect = Effect.fn("TaskBroker.connect")(function* (config: Transport.Config) {
  const nc = yield* Transport.connect(config);
  return {
    wire: makeTaskWire(nc, config.owner),
    disconnected: Effect.tryPromise({
      try: async () => {
        for await (const { type } of nc.status()) if (type === "disconnect") break;
      },
      catch: () => error("Lost the connection."),
    }),
    deliveries: (onDelivery) => Transport.consume(nc, config, onDelivery),
    events: Effect.fnUntraced(function* <R>(onEvent: Effect.Effect<void, never, R>) {
      const messages = yield* Effect.acquireRelease(
        Effect.tryPromise({
          try: async () => {
            const consumer = await jetstream(nc).consumers.get("T3CODE_TASK_EVENTS", {
              filter_subjects: [`t3code.tasks.events.v1.service.${config.owner}.*`],
              deliver_policy: "new",
            });
            return consumer.consume();
          },
          catch: () => error("Could not follow task events."),
        }),
        (messages) => Effect.promise(async () => void (await messages.close())),
      );
      yield* Stream.fromAsyncIterable(messages, () => error("Task events were interrupted.")).pipe(
        Stream.runForEach(() => onEvent),
      );
      return yield* error("Task events closed.");
    }),
  } satisfies Connection;
});

/** How the task service is reached. Tests stand in for the broker here. */
export class TaskBroker extends Context.Reference<{
  readonly connect: (
    config: Transport.Config,
  ) => Effect.Effect<Connection, ScheduledTaskError, Scope.Scope | SecretResolver>;
}>("t3/scheduledTasks/trogon/TaskBroker", { defaultValue: () => ({ connect }) }) {}
