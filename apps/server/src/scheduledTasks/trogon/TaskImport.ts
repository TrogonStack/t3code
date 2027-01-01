/**
 * Moves the timed tasks of this database into the task service. Every step is safe to repeat, so an
 * interrupted import starts over. The local clock never runs beside the task service, and a
 * delivery from an old timer names no task there, so no order of failures fires a task twice.
 */
import * as Clock from "effect/Clock";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import * as SqlClient from "effect/sql/SqlClient";
import { ScheduledTaskId } from "@t3tools/contracts/baseSchemas";
import {
  ScheduledTaskError,
  scheduledTaskEffectiveIntervalMs,
  scheduledTaskThreadMode,
  type ScheduledTask,
} from "@t3tools/contracts/scheduledTask";
// oxlint-disable-next-line effecttsgo/node-builtin-import -- a command id only has to be unique
import * as NodeCrypto from "node:crypto";

import { CATCHUP_WINDOW_MS } from "../Schedule.ts";
import type { ScheduledTaskService } from "../ScheduledTaskService.ts";
import * as Occurrence from "./Occurrence.ts";
import * as Codec from "./TaskCodec.ts";
import { encodeCommand, type TaskWire } from "./TaskWire.ts";

const failed = (message: string, cause?: unknown) =>
  new ScheduledTaskError({ message, ...(cause === undefined ? {} : { cause }) });

const encodeScheduleId = Schema.encodeSync(Occurrence.ScheduleId);

/** A one-time task that already ran, or is too late to run, must not come due again. */
const spent = (task: ScheduledTask, now: number) =>
  task.schedule.type === "once" &&
  ((task.lastRunAt !== null && Date.parse(task.lastRunAt) >= Date.parse(task.schedule.runAt)) ||
    Date.parse(task.schedule.runAt) < now - CATCHUP_WINDOW_MS);

export const importLocalTasks = Effect.fn("ScheduledTasks.import")(
  function* (input: {
    readonly local: ScheduledTaskService["Service"];
    readonly wire: TaskWire;
    readonly owner: string;
  }) {
    const sql = yield* SqlClient.SqlClient;
    const rows = yield* sql<{ task_id: string }>`
      SELECT task_id FROM scheduled_tasks
      WHERE json_extract(schedule_json, '$.type') <> 'webhook'`;
    const removeTimers = Effect.fnUntraced(function* (taskId: string) {
      const bindings = yield* sql<{ schedule_id: string }>`
        SELECT schedule_id FROM trogon_task_schedules
        WHERE task_id = ${taskId} AND owner = ${input.owner}`;
      for (const { schedule_id: scheduleId } of bindings) {
        yield* Effect.tryPromise({
          try: () =>
            input.wire.removeSchedule(encodeScheduleId(scheduleId), NodeCrypto.randomUUID()),
          catch: (cause) => failed("Could not remove an old scheduler timer.", cause),
        });
        yield* sql`DELETE FROM trogon_task_schedules WHERE schedule_id = ${scheduleId}`;
      }
    });

    for (const { task_id: key } of rows) {
      const task = yield* input.local.find(ScheduledTaskId.make(key)).pipe(
        // Only a row that cannot be decoded is left behind. Anything else is tried again.
        Effect.catchIf(
          (error) => Schema.isSchemaError(error.cause),
          (cause) =>
            Effect.logWarning("Could not read a task to import", { taskId: key, cause }).pipe(
              Effect.as(null),
            ),
        ),
      );
      if (task === null || task.schedule.type === "webhook") continue;
      // The scheduler refuses the shorter intervals older tasks can still hold.
      const schedule =
        task.schedule.type === "interval"
          ? { ...task.schedule, everyMs: scheduledTaskEffectiveIntervalMs(task.schedule.everyMs) }
          : task.schedule;
      const definition = Codec.definitionOf(
        { ...task, threadMode: scheduledTaskThreadMode(task), schedule },
        undefined,
        // The old timer counted from the next run, so the cadence carries over.
        task.nextRunAt ?? undefined,
      );
      const now = yield* Clock.currentTimeMillis;
      const answer = yield* Effect.promise(() =>
        input.wire.decide(
          encodeCommand({
            command: Codec.createTask(key, definition, task.enabled && !spent(task, now)),
            commandId: NodeCrypto.randomUUID(),
          }),
        ),
      );
      if (answer._tag === "Unknown") return yield* failed("Could not import scheduled tasks.");
      if (
        answer._tag === "Refused" &&
        answer.reason !== "TASK_ALREADY_EXISTS" &&
        answer.reason !== "TASK_REMOVED"
      ) {
        // The row and its timer stay as they are; neither can fire a run from here.
        yield* Effect.logError("The task service refused a scheduled task", {
          taskId: key,
          reason: answer.reason,
        });
        continue;
      }
      yield* removeTimers(key);
      yield* sql`UPDATE scheduled_tasks
        SET enabled = 0, next_run_at = NULL,
          pending_outcome_thread_id = NULL, pending_outcome_message_id = NULL
        WHERE task_id = ${key}`;
    }

    // Timers of tasks that were deleted or became webhooks before they could be removed.
    const orphans = yield* sql<{ task_id: string }>`
      SELECT DISTINCT task_id FROM trogon_task_schedules
      WHERE owner = ${input.owner} AND task_id NOT IN (
        SELECT task_id FROM scheduled_tasks
        WHERE json_extract(schedule_json, '$.type') <> 'webhook')`;
    for (const { task_id: taskId } of orphans) yield* removeTimers(taskId);
  },
  Effect.catchTags({
    SqlError: (cause) => failed("Could not import scheduled tasks.", cause),
  }),
);
