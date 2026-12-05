import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import * as NodeServices from "@effect/platform-node/NodeServices";
import { assert, it } from "@effect/vitest";
import {
  BrokerSandboxResourceId,
  CommandId,
  ProjectId,
  ProviderInstanceId,
} from "@t3tools/contracts";
import * as NodeSqliteClient from "@t3tools/shared/nodeSqliteClient";
import * as ConfigProvider from "effect/ConfigProvider";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import * as FileSystem from "effect/FileSystem";
import * as Layer from "effect/Layer";
import * as Path from "effect/Path";
import { ChildProcessSpawner } from "effect/process";
import * as TestClock from "effect/testing/TestClock";
import * as SqlClient from "effect/sql/SqlClient";

import { runForkMigrations } from "../persistence/ForkMigrations.ts";
import * as ProcessRunner from "../processRunner.ts";
import * as BrokerSandboxes from "./BrokerSandboxes.ts";

const leaseId = "00000000000000000000000001";
const otherLeaseId = "00000000000000000000000002";
const deadline = { secs_since_epoch: 4_000_000_000 };
const createInput = { requestId: CommandId.make("request"), name: "Linux workspace" };
const fixtures = Layer.mergeAll(
  NodeServices.layer,
  NodeCrypto.layer,
  NodeSqliteClient.layer({ filename: ":memory:" }),
);
const output = (stdout: string, code = 0, stderr = ""): ProcessRunner.ProcessRunOutput => ({
  stdout,
  stderr,
  code: ChildProcessSpawner.ExitCode(code),
  timedOut: false,
  stdoutTruncated: false,
  stderrTruncated: false,
  stdoutInvalidUtf8: false,
  stderrInvalidUtf8: false,
});
const setup = Effect.gen(function* () {
  const fs = yield* FileSystem.FileSystem;
  const path = yield* Path.Path;
  const sql = yield* SqlClient.SqlClient;
  yield* runForkMigrations();
  yield* sql`CREATE TABLE orchestration_v2_projection_threads (thread_id TEXT PRIMARY KEY,project_id TEXT NOT NULL,deleted_at TEXT,payload_json TEXT NOT NULL)`;
  yield* sql`CREATE TABLE orchestration_v2_projection_runs (run_id TEXT PRIMARY KEY,thread_id TEXT NOT NULL,status TEXT NOT NULL)`;
  const tmp = yield* fs.makeTempDirectoryScoped({ prefix: "t3-broker-test-" });
  const operator = path.join(tmp, "operator.json");
  yield* fs.writeFileString(
    operator,
    '{"binary":"/bin/sandbox-test","profile":"demo","provider":"e2b","image":"docker.io/base:latest"}',
  );
  const calls: ProcessRunner.ProcessRunInput[] = [];
  const state = {
    allocated: false,
    brokerName: "",
    createFails: false,
    unavailable: false,
    grantId: leaseId,
    lookupId: leaseId,
    deletionId: leaseId,
    writeExitReceipt: true,
    guestCode: 0,
    recordedCode: 0,
    truncated: false,
    getGate: Effect.void,
    deadlineSeconds: deadline.secs_since_epoch,
  };
  const runner = Layer.succeed(ProcessRunner.ProcessRunner, {
    run: (input) =>
      Effect.gen(function* () {
        calls.push(input);
        const command = input.args[3];
        if (command === "create") {
          const rows = yield* sql<{ state: string }>`SELECT state FROM broker_sandboxes`;
          assert.equal(rows.length, 1);
          assert.equal(rows[0]?.state, "creating");
          state.allocated = true;
          state.brokerName = input.args[input.args.indexOf("--name") + 1]!;
          if (state.createFails) return output("", 1, "broker credential diagnostic");
          return output(JSON.stringify({ lease_id: state.grantId, provider: "e2b", deadline }));
        }
        if (command === "get") {
          yield* state.getGate;
          if (state.unavailable) return output("", 1, "broker credential diagnostic");
          if (!state.allocated)
            return output("", 1, `sandbox with name "${state.brokerName}" not found`);
          return output(
            JSON.stringify({
              lease_id: state.lookupId,
              provider: "e2b",
              name: state.brokerName,
              status: "running",
              deadline: { secs_since_epoch: state.deadlineSeconds },
            }),
          );
        }
        if (command === "remove") {
          state.allocated = false;
          return output(JSON.stringify({ lease_id: state.deletionId, outcome: "deleted" }));
        }
        if (command === "exec") {
          if (state.writeExitReceipt) {
            const receiptPath = input.args[input.args.indexOf("--exit-receipt") + 1]!;
            yield* fs.writeFileString(
              receiptPath,
              JSON.stringify({ exit_code: state.recordedCode }),
            );
          }
          return {
            ...output("guest output", state.guestCode, "guest stderr"),
            stdoutTruncated: state.truncated,
          };
        }
        return output("", 1, "unexpected command");
      }).pipe(Effect.orDie),
  });
  const layer = BrokerSandboxes.layer.pipe(
    Layer.provide(runner),
    Layer.provide(
      ConfigProvider.layer(ConfigProvider.fromUnknown({ T3CODE_SANDBOX_CONFIG: operator })),
    ),
  );
  const service = yield* BrokerSandboxes.BrokerSandboxes.pipe(Effect.provide(layer));
  return { service, state, calls, operator, layer };
});

it.effect("persists ownership before create, replays the same request, and deletes only once", () =>
  Effect.gen(function* () {
    const { service, state, calls } = yield* setup;
    const first = yield* service.create(createInput);
    assert.equal(first.state, "running");
    assert.equal(first.leaseId, leaseId);
    assert.equal(first.deadlineMs, deadline.secs_since_epoch * 1000);
    assert.isNotNull(first.observedAtMs);
    assert.equal((yield* service.create(createInput)).id, first.id);
    assert.equal(calls.filter((call) => call.args[3] === "create").length, 1);
    assert.equal(
      (yield* service.create({ ...createInput, name: "different" }).pipe(Effect.flip)).category,
      "conflict",
    );
    const created = calls.find((call) => call.args[3] === "create")!;
    assert.equal(created.timeout, "120 seconds");
    assert.include(created.args, "deny-all");
    assert.equal(created.args[created.args.indexOf("--timeout") + 1], "900000");
    const removed = yield* service.remove(first.id);
    assert.equal(removed.state, "stopped");
    assert.isFalse(state.allocated);
    assert.equal((yield* service.remove(first.id)).state, "stopped");
    assert.equal(calls.filter((call) => call.args[3] === "remove").length, 1);
    assert.equal((yield* service.list).resources[0]?.state, "stopped");
  }).pipe(Effect.provide(fixtures)),
);

it.effect(
  "reconciles an uncertain create by its persisted broker name without allocating again",
  () =>
    Effect.gen(function* () {
      const { service, state, calls, layer } = yield* setup;
      state.createFails = true;
      assert.equal((yield* service.create(createInput).pipe(Effect.flip)).category, "unavailable");
      const restarted = yield* BrokerSandboxes.BrokerSandboxes.pipe(Effect.provide(layer));
      const listed = yield* restarted.list;
      assert.equal(listed.resources[0]?.state, "running");
      assert.equal(listed.resources[0]?.leaseId, leaseId);
      assert.equal((yield* restarted.create(createInput)).id, listed.resources[0]?.id);
      assert.equal(calls.filter((call) => call.args[3] === "create").length, 1);
      const observedAtMs = listed.resources[0]?.observedAtMs;
      state.unavailable = true;
      const unavailable = (yield* restarted.list).resources[0];
      assert.equal(unavailable?.state, "unknown");
      assert.equal(unavailable?.observedAtMs, observedAtMs);
      assert.equal(
        (yield* restarted.remove(listed.resources[0]!.id).pipe(Effect.flip)).category,
        "unavailable",
      );
      assert.equal(calls.filter((call) => call.args[3] === "remove").length, 0);
    }).pipe(Effect.provide(fixtures)),
);

it.effect("rejects unowned IDs, unsafe grant IDs, and mismatched live/deletion receipts", () =>
  Effect.gen(function* () {
    const { service, state, calls } = yield* setup;
    const foreign = BrokerSandboxResourceId.make("foreign-resource");
    assert.equal((yield* service.remove(foreign).pipe(Effect.flip)).category, "not-found");
    assert.equal(
      (yield* service.exec({ id: foreign, command: "true" }).pipe(Effect.flip)).category,
      "not-found",
    );
    assert.equal(calls.length, 0);
    state.grantId = "--workspace-reservation=/tmp/foreign";
    assert.equal(
      (yield* service.create(createInput).pipe(Effect.flip)).category,
      "invalid-receipt",
    );
    assert.equal(calls.length, 1);
    const first = (yield* service.list).resources[0]!;
    state.lookupId = otherLeaseId;
    assert.equal(
      (yield* service.exec({ id: first.id, command: "true" }).pipe(Effect.flip)).category,
      "invalid-receipt",
    );
    assert.equal((yield* service.remove(first.id).pipe(Effect.flip)).category, "invalid-receipt");
    assert.equal(
      calls.filter((call) => call.args[3] === "exec" || call.args[3] === "remove").length,
      0,
    );
    state.lookupId = leaseId;
    state.deletionId = otherLeaseId;
    assert.equal((yield* service.remove(first.id).pipe(Effect.flip)).category, "invalid-receipt");
    const sql = yield* SqlClient.SqlClient;
    const rows = yield* sql<{ state: string }>`SELECT state FROM broker_sandboxes`;
    assert.equal(rows[0]?.state, "stopping");
  }).pipe(Effect.provide(fixtures)),
);

it.effect(
  "returns guest failures only with a matching exit receipt and caps command execution",
  () =>
    Effect.gen(function* () {
      const { service, state, calls } = yield* setup;
      const first = yield* service.create(createInput);
      state.guestCode = 7;
      state.recordedCode = 7;
      state.truncated = true;
      assert.deepEqual(yield* service.exec({ id: first.id, command: "exit 7" }), {
        stdout: "guest output",
        stderr: "guest stderr",
        exitCode: 7,
        truncated: true,
      });
      const command = calls.find((call) => call.args[3] === "exec")!;
      assert.equal(command.timeout, "30 seconds");
      assert.equal(command.maxOutputBytes, 16 * 1024);
      assert.equal(command.args[command.args.indexOf("--timeout") + 1], "20");
      assert.notInclude(command.args, "--stdio");
      state.recordedCode = 0;
      assert.equal(
        (yield* service.exec({ id: first.id, command: "false" }).pipe(Effect.flip)).category,
        "invalid-receipt",
      );
      state.writeExitReceipt = false;
      const error = yield* service.exec({ id: first.id, command: "false" }).pipe(Effect.flip);
      assert.equal(error.category, "unavailable");
      assert.notInclude(error.message, "guest stderr");
    }).pipe(Effect.provide(fixtures)),
);

it.effect("changed operator configuration leaves old custody unknown and blocks mutations", () =>
  Effect.gen(function* () {
    const { service, state, operator, layer, calls } = yield* setup;
    const first = yield* service.create(createInput);
    const fs = yield* FileSystem.FileSystem;
    yield* fs.writeFileString(
      operator,
      '{"binary":"/bin/sandbox-test","profile":"other","provider":"e2b","image":"docker.io/base:latest"}',
    );
    const restarted = yield* BrokerSandboxes.BrokerSandboxes.pipe(Effect.provide(layer));
    const before = calls.length;
    assert.equal((yield* restarted.list).resources[0]?.state, "unknown");
    assert.equal((yield* restarted.remove(first.id).pipe(Effect.flip)).category, "configuration");
    assert.equal(
      (yield* restarted.exec({ id: first.id, command: "true" }).pipe(Effect.flip)).category,
      "configuration",
    );
    assert.equal(calls.length, before);
    assert.isTrue(state.allocated);
  }).pipe(Effect.provide(fixtures)),
);

it.effect("an inventory observation cannot overwrite a completed deletion", () =>
  Effect.gen(function* () {
    const { service, state } = yield* setup;
    const first = yield* service.create(createInput);
    const entered = yield* Deferred.make<void>();
    const release = yield* Deferred.make<void>();
    state.getGate = Effect.gen(function* () {
      yield* Deferred.succeed(entered, undefined);
      yield* Deferred.await(release);
    });
    const listing = yield* Effect.forkChild(service.list);
    yield* Deferred.await(entered);
    const deleting = yield* Effect.forkChild(service.remove(first.id));
    yield* Deferred.succeed(release, undefined);
    yield* Fiber.join(listing);
    assert.equal((yield* Fiber.join(deleting)).state, "stopped");
    assert.equal((yield* service.list).resources[0]?.state, "stopped");
  }).pipe(Effect.provide(fixtures)),
);

const conversationConfig =
  '{"binary":"/bin/sandbox-test","profile":"demo","provider":"e2b","image":"docker.io/base:latest","conversation":{"projectId":"control-project","modelSelection":{"instanceId":"sandbox-agent","model":"local-model"}}}';
const configuredConversation = Effect.gen(function* () {
  const fixture = yield* setup;
  const fs = yield* FileSystem.FileSystem;
  yield* fs.writeFileString(fixture.operator, conversationConfig);
  const service = yield* BrokerSandboxes.BrokerSandboxes.pipe(Effect.provide(fixture.layer));
  const controlRoot = yield* fs.realPath(
    yield* fs.makeTempDirectoryScoped({ prefix: "t3-sandbox-control-" }),
  );
  const sandbox = yield* fixture.service.create(createInput);
  const binding = yield* service.prepareConversation({
    id: sandbox.id,
    requestId: CommandId.make("conversation"),
    controlRoot,
  });
  return { ...fixture, service, controlRoot, sandbox, binding };
});
const acceptConversation = (binding: BrokerSandboxes.ConversationBinding) =>
  Effect.gen(function* () {
    const sql = yield* SqlClient.SqlClient;
    yield* sql`INSERT INTO orchestration_v2_projection_threads (thread_id,project_id,payload_json) VALUES (${binding.threadId},${binding.projectId},'{"runtimeMode":"full-access","interactionMode":"default","modelSelection":{"instanceId":"sandbox-agent"}}')`;
  });

it.effect(
  "binds before the thread exists and confines live execution to its exact owner and mode",
  () =>
    Effect.gen(function* () {
      const { service, binding, sandbox, controlRoot, calls, state } =
        yield* configuredConversation;
      assert.equal((yield* service.list).conversationConfigured, true);
      assert.isNull((yield* service.list).resources[0]?.boundThreadId);
      assert.equal(
        (yield* service
          .execForThread({
            threadId: binding.threadId,
            providerInstanceId: binding.providerInstanceId,
            command: "true",
          })
          .pipe(Effect.flip)).category,
        "not-found",
      );
      yield* acceptConversation(binding);
      assert.equal((yield* service.list).resources[0]?.boundThreadId, binding.threadId);
      assert.equal(
        (yield* service.prepareConversation({
          id: sandbox.id,
          requestId: CommandId.make("retry"),
          controlRoot,
        })).threadId,
        binding.threadId,
      );
      const policy = {
        threadId: binding.threadId,
        projectId: binding.projectId,
        cwd: controlRoot,
        providerInstanceId: binding.providerInstanceId,
        runtimeMode: "full-access" as const,
        interactionMode: "default" as const,
      };
      assert.isTrue(yield* service.assertConversationRuntime(policy));
      assert.equal(
        (yield* service
          .assertConversationRuntime({
            ...policy,
            providerInstanceId: ProviderInstanceId.make("other-agent"),
          })
          .pipe(Effect.flip)).category,
        "configuration",
      );
      assert.equal(
        (yield* service
          .assertConversationRuntime({ ...policy, projectId: ProjectId.make("other-project") })
          .pipe(Effect.flip)).category,
        "configuration",
      );
      assert.equal(
        (yield* service
          .assertConversationRuntime({ ...policy, runtimeMode: "approval-required" })
          .pipe(Effect.flip)).category,
        "unsupported-mode",
      );
      assert.equal(
        (yield* service
          .assertConversationRuntime({ ...policy, interactionMode: "plan" })
          .pipe(Effect.flip)).category,
        "unsupported-mode",
      );
      assert.equal(
        (yield* service
          .execForThread({
            threadId: binding.threadId,
            providerInstanceId: ProviderInstanceId.make("other-agent"),
            command: "true",
          })
          .pipe(Effect.flip)).category,
        "not-found",
      );
      const before = calls.filter((call) => call.args[3] === "exec").length;
      const sql = yield* SqlClient.SqlClient;
      yield* sql`UPDATE orchestration_v2_projection_threads SET payload_json = '{"runtimeMode":"approval-required","interactionMode":"default","modelSelection":{"instanceId":"sandbox-agent"}}' WHERE thread_id = ${binding.threadId}`;
      assert.equal(
        (yield* service
          .execForThread({
            threadId: binding.threadId,
            providerInstanceId: binding.providerInstanceId,
            command: "true",
          })
          .pipe(Effect.flip)).category,
        "unsupported-mode",
      );
      assert.equal(calls.filter((call) => call.args[3] === "exec").length, before);
      state.deadlineSeconds = 1;
      yield* TestClock.adjust("2 seconds");
      assert.equal(
        (yield* service.assertConversationRuntime(policy).pipe(Effect.flip)).category,
        "not-running",
      );
    }).pipe(Effect.provide(fixtures)),
);

it.effect(
  "refuses deletion during active work, preserves idle conversation history, and rejects future execution",
  () =>
    Effect.gen(function* () {
      const { service, binding, sandbox, controlRoot, calls } = yield* configuredConversation;
      yield* acceptConversation(binding);
      const sql = yield* SqlClient.SqlClient;
      yield* sql`INSERT INTO orchestration_v2_projection_runs (run_id,thread_id,status) VALUES ('run',${binding.threadId},'running')`;
      assert.equal((yield* service.remove(sandbox.id).pipe(Effect.flip)).category, "in-use");
      assert.equal(calls.filter((call) => call.args[3] === "remove").length, 0);
      yield* sql`UPDATE orchestration_v2_projection_runs SET status = 'completed'`;
      assert.equal((yield* service.remove(sandbox.id)).state, "stopped");
      assert.equal((yield* service.list).resources[0]?.boundThreadId, binding.threadId);
      const policy = {
        threadId: binding.threadId,
        projectId: binding.projectId,
        cwd: controlRoot,
        providerInstanceId: binding.providerInstanceId,
        runtimeMode: "full-access" as const,
        interactionMode: "default" as const,
      };
      assert.equal(
        (yield* service.assertConversationRuntime(policy).pipe(Effect.flip)).category,
        "not-running",
      );
      assert.equal(
        (yield* service
          .execForThread({
            threadId: binding.threadId,
            providerInstanceId: binding.providerInstanceId,
            command: "true",
          })
          .pipe(Effect.flip)).category,
        "not-running",
      );
    }).pipe(Effect.provide(fixtures)),
);
