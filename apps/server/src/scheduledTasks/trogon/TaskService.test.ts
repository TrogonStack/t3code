import { expect, it } from "@effect/vitest";
import { ScheduledTaskId, ThreadId } from "@t3tools/contracts/baseSchemas";
import { ScheduledTaskUpsertInput } from "@t3tools/contracts/scheduledTask";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import * as SqlClient from "effect/sql/SqlClient";
import * as Stream from "effect/Stream";
import * as TestClock from "effect/testing/TestClock";
import { vi } from "vite-plus/test";

import { makeTaskServiceLayer } from "../../../testkit/TaskServiceHarness.ts";
import * as ScheduledTaskService from "../ScheduledTaskService.ts";
import { UNREACHABLE } from "./TaskService.ts";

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
