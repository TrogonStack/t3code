import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";

import { TaskClock } from "../TaskClock.ts";
import * as Transport from "./Transport.ts";

/** With the task service keeping timed tasks, nothing in this database may come due. */
export const layer = Layer.effect(
  TaskClock,
  Effect.gen(function* () {
    const local = yield* TaskClock;
    const config = yield* Transport.readConfig;
    if (!config) return local;
    const register = Effect.fn("TaskClock.register")(function* () {});
    return TaskClock.of({ ...local, register });
  }),
);
