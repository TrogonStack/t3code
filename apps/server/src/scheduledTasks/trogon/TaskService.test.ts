import * as NodeServices from "@effect/platform-node/NodeServices";
import { expect, it } from "@effect/vitest";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { anyUnpack, timestampFromMs } from "@bufbuild/protobuf/wkt";
import { CommandId, ProjectId, ScheduledTaskId, ThreadId } from "@t3tools/contracts/baseSchemas";
import { ScheduledTaskUpsertInput } from "@t3tools/contracts/scheduledTask";
import * as DateTime from "effect/DateTime";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";
import * as SqlClient from "effect/sql/SqlClient";
import * as Stream from "effect/Stream";
import * as TestClock from "effect/testing/TestClock";
import { vi } from "vite-plus/test";

import { DecideRequestSchema } from "../../_generated/proto/trogonai/decider/v1/decide_request_pb.ts";
import { TaskSummarySchema } from "../../_generated/proto/trogonai/t3code/tasks/queries/v1alpha1/task_summary_pb.ts";
import {
  TaskViewSchema,
  type TaskView,
} from "../../_generated/proto/trogonai/t3code/tasks/queries/v1alpha1/task_view_pb.ts";
import { EnableTaskSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/enable_task_pb.ts";
import { FinishTaskRunSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/finish_task_run_pb.ts";
import { RemoveTaskSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/remove_task_pb.ts";
import { TaskRunSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/task_run_pb.ts";
import { RunOutcome } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/run_outcome_pb.ts";
import { StartTaskRunSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/start_task_run_pb.ts";
import { makeTaskServiceLayer } from "../../../testkit/TaskServiceHarness.ts";
import { makeScheduledTaskServiceLayer } from "../../../testkit/ScheduledTaskHarness.ts";
import * as ProjectService from "../../project/ProjectService.ts";
import * as ScheduledTaskService from "../ScheduledTaskService.ts";
import { TaskBroker } from "./TaskBroker.ts";
import * as Codec from "./TaskCodec.ts";
import { UNREACHABLE } from "./TaskService.ts";
import type { TaskWire } from "./TaskWire.ts";

const input = Schema.decodeSync(ScheduledTaskUpsertInput)({
  commandId: "unreachable",
  title: "Review",
  prompt: "Review the open pull requests.",
  enabled: true,
  schedule: { type: "interval", everyMs: 3_600_000 },
  projectId: "project-unreachable",
  workspaceStrategy: { type: "root" },
  modelSelection: { instanceId: "codex", model: "gpt-5.4" },
  runtimeMode: "full-access",
  interactionMode: "default",
});

it.effect("fails every timed task operation while the task service is unreachable", () =>
  Effect.gen(function* () {
    vi.stubEnv("T3CODE_TASK_CLOCK", "trogon");
    vi.stubEnv("T3CODE_TROGON_OWNER", "west");
    // Nothing listens on the discard port.
    vi.stubEnv("T3CODE_TROGON_NATS_URL", "nats://127.0.0.1:9");
    yield* Effect.gen(function* () {
      const tasks = yield* ScheduledTaskService.ScheduledTaskService;
      const sql = yield* SqlClient.SqlClient;
      const id = ScheduledTaskId.make("tsk_0b84cdde-fedb-579c-8851-72e59ce00dab");
      for (const operation of [
        tasks.list(),
        tasks.find(id),
        tasks.upsert(input),
        tasks.upsert({ ...input, id }),
        tasks.setEnabled({ id, enabled: false }),
        tasks.delete({ id }),
        tasks.runNow({ id }),
        tasks.deleteForThread(ThreadId.make("thread-unreachable")),
        tasks.subscribeList().pipe(Stream.runHead),
      ]) {
        const error = yield* Effect.flip(operation);
        expect(error.message).toBe(UNREACHABLE);
      }
      expect(yield* sql`SELECT task_id FROM scheduled_tasks`).toEqual([]);
    }).pipe(Effect.provide(makeTaskServiceLayer()));
  }).pipe(Effect.ensuring(Effect.sync(() => vi.unstubAllEnvs())), TestClock.withLive),
);

const trogon = () => {
  vi.stubEnv("T3CODE_TASK_CLOCK", "trogon");
  vi.stubEnv("T3CODE_TROGON_OWNER", "west");
  vi.stubEnv("T3CODE_TROGON_NATS_URL", "nats://127.0.0.1:9");
};

/** A task service holding one one-time task. */
function oneTimeTask(runAt: number) {
  const id = "tsk_0b84cdde-fedb-579c-8851-72e59ce00dab";
  const { gateScript: _, ...fields } = input;
  const state = {
    view: create(TaskViewSchema, {
      identity: { id, key: "scheduled-task:once", version: 1 },
      definition: Codec.definitionOf({
        ...fields,
        threadId: null,
        threadMode: "new_thread",
        sendMode: "queue",
        schedule: { type: "once", runAt: DateTime.formatIso(DateTime.makeUnsafe(runAt)) },
        createdBy: "user",
        creationSource: "web",
        createdAt: "2026-01-01T00:00:00.000Z",
        updatedAt: "2026-01-01T00:00:00.000Z",
        projectId: ProjectId.make("project:once"),
      }),
      enabled: true,
      scheduleId: "sch_00000000-0000-0000-0000-000000000001",
      timerStatus: { kind: { case: "armed", value: {} } },
      runCount: 0n,
      revision: 1n,
    }) as TaskView,
    finished: [] as Array<{ outcome: RunOutcome; error: string }>,
    removed: false,
    /** Completes with the first finished run's removal decision: the read that follows it. */
    readAfterFinish: Deferred.makeUnsafe<void>(),
    failed: Deferred.makeUnsafe<void>(),
    turnEnds: Deferred.makeUnsafe<void>(),
    awaitingDelivery: Deferred.makeUnsafe<void>(),
    /** Runs once a run is recorded as finished, before anything reads the task again. */
    afterFinish: () => {},
  };
  const wire: TaskWire = {
    decide: async (bytes) => {
      const any = fromBinary(DecideRequestSchema, bytes).command!;
      const start = anyUnpack(any, StartTaskRunSchema);
      const finish = anyUnpack(any, FinishTaskRunSchema);
      if (start) {
        state.view.activeRun = create(TaskRunSchema, {
          runId: start.runId,
          startedAt: start.startedAt!,
        });
      } else if (finish) {
        state.finished.push({ outcome: finish.outcome, error: finish.error });
        state.view.lastRun = create(TaskRunSchema, {
          ...state.view.activeRun!,
          outcome: finish.outcome,
        });
        delete state.view.activeRun;
        state.afterFinish();
        if (finish.outcome === RunOutcome.FAILED) Deferred.doneUnsafe(state.failed, Effect.void);
      } else if (anyUnpack(any, RemoveTaskSchema)) {
        state.removed = true;
      } else if (anyUnpack(any, EnableTaskSchema)) {
        state.view.enabled = true;
      }
      return { _tag: "Accepted" };
    },
    get: async () => {
      if (state.finished.length > 0) Deferred.doneUnsafe(state.readAfterFinish, Effect.void);
      return state.removed
        ? null
        : fromBinary(TaskViewSchema, toBinary(TaskViewSchema, state.view));
    },
    list: async () => [],
    nextRunAt: async () => null,
    removeSchedule: async () => {},
  };
  return { id: ScheduledTaskId.make(id), state, wire };
}

type Turn = "completes" | "ignores the steer";

const standIn = (wire: TaskWire) =>
  Layer.succeed(TaskBroker, {
    connect: () =>
      Effect.succeed({
        wire,
        disconnected: Effect.never,
        deliveries: () => Effect.never,
        events: () => Effect.never,
      }),
  });

/** Runs the task by hand, ends its turn at `endsAt`, and waits until the service was told. */
const runByHand = (task: ReturnType<typeof oneTimeTask>, turn: Turn, endsAt: number) => {
  let ended = false;
  const layer = makeTaskServiceLayer({
    decorateLaunch: (real) => ({ ...real, isNonGitProject: () => Effect.succeed(false) }),
    decorateThreadManagement: (real) => ({
      ...real,
      getProjectThreadRecords: (thread, fields, filter) =>
        real.getProjectThreadRecords(thread, fields, filter).pipe(
          Effect.map((read) => {
            const records = read as typeof read & { runs?: ReadonlyArray<object> };
            // A steered message sits in a run that another message started.
            const steered = turn === "ignores the steer";
            return {
              ...read,
              ...(records.runs && {
                runs: records.runs.map((run) => ({
                  ...run,
                  ...(ended && { status: "completed" as const }),
                  ...(steered && { userMessageId: "another" as never }),
                })),
              }),
              ...(steered &&
                fields.includes("turnItems" as never) && {
                  turnItems: [
                    {
                      type: "user_message",
                      status: "pending",
                      messageId: `scheduled-task-message:${task.state.view.activeRun?.runId}`,
                    },
                  ] as never,
                }),
            } as typeof read;
          }),
        ),
      waitForThread: () =>
        Deferred.await(task.state.turnEnds).pipe(
          Effect.andThen(
            Effect.sync(() => {
              ended = true;
              return { run: { id: "run", status: "completed" } } as never;
            }),
          ),
        ),
      awaitActiveSteerDelivery: () => Effect.void,
      // Nothing ever settles the unread steer.
      streamStoredEventsFrom: (input) =>
        input?.eventType === "turn-item.updated"
          ? Stream.fromEffect(Deferred.succeed(task.state.awaitingDelivery, undefined)).pipe(
              Stream.flatMap(() => Stream.never),
            )
          : Stream.never,
    }),
  });
  return Effect.gen(function* () {
    const fs = yield* FileSystem.FileSystem;
    const projects = yield* ProjectService.ProjectService;
    yield* projects.create({
      commandId: CommandId.make("command:once-project"),
      projectId: ProjectId.make("project:once"),
      title: "Once",
      workspaceRoot: yield* fs.makeTempDirectoryScoped(),
    });
    const tasks = yield* ScheduledTaskService.ScheduledTaskService;
    // The service connects in the background.
    yield* tasks.subscribeClock().pipe(
      Stream.filter((status) => status.kind === "trogon" && status.connection === "connected"),
      Stream.runHead,
    );
    yield* tasks.runNow({ id: task.id });
    yield* TestClock.setTime(endsAt);
    yield* Deferred.succeed(task.state.turnEnds, undefined);
    if (turn === "completes") {
      // A successful run is read again, to decide whether to remove the task.
      yield* Deferred.await(task.state.readAfterFinish);
    } else {
      yield* Deferred.await(task.state.awaitingDelivery);
      yield* TestClock.adjust("31 seconds");
      yield* Deferred.await(task.state.failed);
    }
    // Lets a removal that follows the read happen before the test looks.
    yield* TestClock.adjust("1 second");
  }).pipe(
    Effect.scoped,
    Effect.provide(
      Layer.mergeAll(layer.pipe(Layer.provide(standIn(task.wire))), NodeServices.layer),
    ),
  );
};

/** Starts at a fixed instant, before any layer, so poll loops have no years to catch up on. */
const NOW = Date.parse("2026-07-01T00:00:00Z");
const atNow = <A, E, R>(effect: Effect.Effect<A, E, R>) =>
  Effect.sync(trogon).pipe(
    Effect.andThen(TestClock.setTime(NOW)),
    Effect.andThen(effect),
    Effect.ensuring(Effect.sync(() => vi.unstubAllEnvs())),
  );

it.effect("removes a one-time task only when its run used the time it is still set to", () =>
  atNow(
    Effect.gen(function* () {
      // Started before its time and finished after it.
      const early = oneTimeTask(NOW + 1_500);
      yield* runByHand(early, "completes", NOW + 2_000);
      expect(early.state.finished).toEqual([{ outcome: RunOutcome.SUCCEEDED, error: "" }]);
      expect(early.state.removed).toBe(false);

      const rescheduled = oneTimeTask(NOW);
      rescheduled.state.afterFinish = () => {
        rescheduled.state.view.scheduleId = "sch_00000000-0000-0000-0000-000000000002";
        rescheduled.state.view.definition!.trigger!.kind = {
          case: "once",
          value: { runAt: timestampFromMs(NOW + 3_600_000) } as never,
        };
      };
      yield* runByHand(rescheduled, "completes", NOW + 5_000);
      expect(rescheduled.state.removed).toBe(false);

      const used = oneTimeTask(NOW);
      yield* runByHand(used, "completes", NOW + 10_000);
      expect(used.state.removed).toBe(true);
    }),
  ),
);

/** Lets another writer change the task just before the first write to it arrives. */
const racing = (task: ReturnType<typeof oneTimeTask>, write: (view: TaskView) => void) => {
  let raced = false;
  const wire: TaskWire = {
    ...task.wire,
    // A save waits for an enabled task's next run.
    nextRunAt: async () => DateTime.formatIso(DateTime.makeUnsafe(NOW + 60_000)),
    list: async () => [
      create(TaskSummarySchema, { identity: task.state.view.identity!, threadId: "thread:old" }),
    ],
    decide: async (bytes) => {
      if (!raced) {
        raced = true;
        write(task.state.view);
        task.state.view.revision += 1n;
      }
      const { expectedRevision } = fromBinary(DecideRequestSchema, bytes);
      // Zero means the command did not name a revision.
      return expectedRevision && expectedRevision !== task.state.view.revision
        ? { _tag: "Refused", reason: "CONFLICT" }
        : task.wire.decide(bytes);
    },
  };
  return makeTaskServiceLayer().pipe(Layer.provide(standIn(wire)));
};

const connected = Effect.gen(function* () {
  const tasks = yield* ScheduledTaskService.ScheduledTaskService;
  yield* tasks.subscribeClock().pipe(
    Stream.filter((status) => status.kind === "trogon" && status.connection === "connected"),
    Stream.runHead,
  );
  return tasks;
});

it.effect("keeps what another writer changed while a thread was deleted or a task saved", () =>
  atNow(
    Effect.gen(function* () {
      const rebound = oneTimeTask(NOW + 60_000);
      rebound.state.view.definition!.threadId = "thread:old";
      yield* Effect.gen(function* () {
        const tasks = yield* connected;
        yield* tasks.deleteForThread(ThreadId.make("thread:old"));
      }).pipe(
        Effect.provide(
          racing(rebound, (view) => {
            view.definition!.threadId = "thread:new";
          }),
        ),
      );
      expect(rebound.state.removed).toBe(false);

      // Its time has passed, so enabling it again would be refused.
      const paused = oneTimeTask(NOW - 60_000);
      yield* Effect.gen(function* () {
        const tasks = yield* connected;
        const { task } = yield* tasks.upsert({
          ...input,
          id: paused.id,
          schedule: {
            type: "once",
            runAt: DateTime.formatIso(DateTime.makeUnsafe(NOW - 60_000)),
          },
        });
        expect(task.enabled).toBe(false);
      }).pipe(
        Effect.provide(
          racing(paused, (view) => {
            view.enabled = false;
          }),
        ),
      );
    }),
  ),
);

it.effect("fails a run whose steered prompt the turn never read", () =>
  atNow(
    Effect.gen(function* () {
      const task = oneTimeTask(NOW);
      yield* runByHand(task, "ignores the steer", NOW + 2_000);
      expect(task.state.finished).toEqual([
        { outcome: RunOutcome.FAILED, error: "The turn ended without reading this prompt." },
      ]);
    }),
  ),
);

it.effect("counts a message queued under the task's old id as unfinished", () =>
  Effect.gen(function* () {
    const launch = yield* ScheduledTaskService.ScheduledTaskLaunch;
    const occurrence = yield* launch.unfinishedOccurrence(
      ScheduledTaskId.make("tsk_new"),
      ThreadId.make("thread:queued"),
      false,
      ScheduledTaskId.make("scheduled-task:old"),
    );
    expect(occurrence?.state).toBe("queued");
  }).pipe(
    Effect.provide(
      makeScheduledTaskServiceLayer({
        decorateThreadManagement: (real) => ({
          ...real,
          getThreadRecords: () =>
            Effect.succeed({
              runs: [{ id: "run:1", status: "queued", ordinal: 1, userMessageId: "message:1" }],
              messages: [
                { id: "message:1", scheduledTaskId: "scheduled-task:old", text: "Review." },
              ],
            } as never),
        }),
      }),
    ),
  ),
);
