import { expect, it } from "@effect/vitest";
import { fromBinary } from "@bufbuild/protobuf";
import { anyUnpack } from "@bufbuild/protobuf/wkt";
import { ScheduledTaskError, ScheduledTaskUpsertInput } from "@t3tools/contracts/scheduledTask";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Schema from "effect/Schema";
import * as SqlClient from "effect/sql/SqlClient";
import * as TestClock from "effect/testing/TestClock";

import { DecideRequestSchema } from "../../_generated/proto/trogonai/decider/v1/decide_request_pb.ts";
import { CreateTaskSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/create_task_pb.ts";
import { makeScheduledTaskServiceLayer } from "../../../testkit/ScheduledTaskHarness.ts";
import * as ScheduledTaskService from "../ScheduledTaskService.ts";
import * as Codec from "./TaskCodec.ts";
import { importLocalTasks } from "./TaskImport.ts";
import type { TaskWire } from "./TaskWire.ts";

const decodeInput = Schema.decodeUnknownSync(ScheduledTaskUpsertInput);
const save = (commandId: string, schedule: unknown, enabled = true) =>
  decodeInput({
    commandId,
    title: commandId,
    prompt: "Review the open pull requests.",
    enabled,
    schedule,
    projectId: "project-import",
    workspaceStrategy: { type: "root" },
    modelSelection: { instanceId: "codex", model: "gpt-5.4" },
    runtimeMode: "full-access",
    interactionMode: "default",
  });

/** A task service that keeps keys, and loses its connection at the `failAt`th request. */
function fakeService(failAt: number) {
  const created = new Map<string, boolean>();
  const anchors = new Map<string, string>();
  const timers = new Set(["sch_00000000-0000-0000-0000-000000000001"]);
  let requests = 0;
  const lost = () => ++requests === failAt;
  const wire: TaskWire = {
    decide: async (bytes) => {
      const create = anyUnpack(fromBinary(DecideRequestSchema, bytes).command!, CreateTaskSchema)!;
      const existed = created.has(create.taskKey);
      if (!existed) created.set(create.taskKey, create.enabled);
      const kind = create.definition!.trigger!.kind;
      if (!existed && kind.case === "interval") {
        anchors.set(create.taskKey, Codec.instant(kind.value.startsAt!));
      }
      // The command is recorded and only its reply is lost.
      if (lost()) return { _tag: "Unknown", unreachable: true };
      return existed ? { _tag: "Refused", reason: "TASK_ALREADY_EXISTS" } : { _tag: "Accepted" };
    },
    removeSchedule: async (scheduleId) => {
      // A timer is only removed once its task is in the service.
      expect(created.has("scheduled-task:interval")).toBe(true);
      timers.delete(scheduleId);
      if (lost()) throw new Error("lost");
    },
    get: () => Promise.reject(new Error("unused")),
    list: () => Promise.reject(new Error("unused")),
    nextRunAt: () => Promise.reject(new Error("unused")),
  };
  return { wire, created, anchors, timers };
}

it.effect.each([1, 2, 3, 4])("finishes an import whose request %i lost its reply", (failAt) =>
  Effect.gen(function* () {
    // The layer starts at this instant, so its poll loop has no years to catch up on.
    yield* TestClock.setTime(Date.parse("2026-07-01T00:00:00Z"));
    yield* Effect.gen(function* () {
      const local = yield* ScheduledTaskService.ScheduledTaskService;
      const sql = yield* SqlClient.SqlClient;
      yield* local.upsert(save("interval", { type: "interval", everyMs: 3_600_000 }));
      yield* local.upsert(save("paused", { type: "interval", everyMs: 3_600_000 }, false));
      yield* local.upsert(save("past", { type: "once", runAt: "2026-07-01T00:00:30Z" }));
      yield* sql`INSERT INTO trogon_task_schedules
        (task_id, owner, schedule_id, definition, created_at, state, command_id)
        VALUES ('scheduled-task:interval', 'west', '00000000000000000000000000000001',
          '{}', '2026-07-01T00:00:00.000Z', 'active', 'command')`;
      // The one-time task is now long past.
      yield* TestClock.setTime(Date.parse("2026-07-01T00:11:00Z"));

      const [before] = yield* sql<{ next_run_at: string }>`
        SELECT next_run_at FROM scheduled_tasks WHERE task_id = 'scheduled-task:interval'`;

      const service = fakeService(failAt);
      const run = importLocalTasks({ local, wire: service.wire, owner: "west" });
      expect(Exit.isFailure(yield* Effect.exit(run))).toBe(true);
      yield* run;
      yield* run;

      expect([...service.created].toSorted()).toEqual([
        ["scheduled-task:interval", true],
        ["scheduled-task:past", false],
        ["scheduled-task:paused", false],
      ]);
      // The cadence carries over: the first run stays where the old timer had it.
      expect(service.anchors.get("scheduled-task:interval")).toBe(before!.next_run_at);
      expect(service.timers.size).toBe(0);
      expect(
        yield* sql`SELECT COUNT(*) AS rows, SUM(enabled) AS enabled FROM scheduled_tasks`,
      ).toEqual([{ rows: 3, enabled: 0 }]);
      expect(yield* sql`SELECT * FROM trogon_task_schedules`).toEqual([]);
    }).pipe(Effect.provide(makeScheduledTaskServiceLayer()));
  }),
);

it.effect("fails the import when a row cannot be read, and skips one that cannot be decoded", () =>
  Effect.gen(function* () {
    yield* TestClock.setTime(Date.parse("2026-07-01T00:00:00Z"));
    yield* Effect.gen(function* () {
      const local = yield* ScheduledTaskService.ScheduledTaskService;
      const sql = yield* SqlClient.SqlClient;
      yield* local.upsert(save("interval", { type: "interval", everyMs: 3_600_000 }));
      const service = fakeService(0);
      const run = (find: typeof local.find) =>
        importLocalTasks({ local: { ...local, find }, wire: service.wire, owner: "west" });

      const busy = new ScheduledTaskError({
        message: "Could not load schedule task.",
        cause: new Error("database is locked"),
      });
      expect(Exit.isFailure(yield* Effect.exit(run(() => Effect.fail(busy))))).toBe(true);
      expect(yield* sql`SELECT enabled FROM scheduled_tasks`).toEqual([{ enabled: 1 }]);

      yield* sql`UPDATE scheduled_tasks SET model_selection_json = '{}'`;
      yield* run(local.find);
      expect(service.created.size).toBe(0);
    }).pipe(Effect.provide(makeScheduledTaskServiceLayer()));
  }),
);
