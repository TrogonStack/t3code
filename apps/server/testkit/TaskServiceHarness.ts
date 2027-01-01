import * as Layer from "effect/Layer";

import * as ScheduledTaskService from "../src/scheduledTasks/ScheduledTaskService.ts";
import * as TrogonClock from "../src/scheduledTasks/trogon/Clock.ts";
import * as TrogonTaskService from "../src/scheduledTasks/trogon/TaskService.ts";
import * as SecretResolverTestkit from "../src/secrets/SecretResolver.testkit.ts";
import {
  makeScheduledTaskDepsLayer,
  type ScheduledTaskDepsOptions,
} from "./ScheduledTaskHarness.ts";

/** The scheduled task service as the server composes it; the environment picks the backend. */
export function makeTaskServiceLayer(options: ScheduledTaskDepsOptions = {}) {
  return TrogonTaskService.layer.pipe(
    Layer.provide(
      ScheduledTaskService.layer.pipe(
        Layer.provide(TrogonClock.layer.pipe(Layer.provide(ScheduledTaskService.layerLocalClock))),
      ),
    ),
    Layer.provide(SecretResolverTestkit.layerTest()),
    Layer.provideMerge(makeScheduledTaskDepsLayer(options)),
  );
}
