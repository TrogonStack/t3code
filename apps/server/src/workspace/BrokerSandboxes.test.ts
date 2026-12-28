// oxlint-disable effecttsgo/node-builtin-import -- Runs a real broker.
import * as NodeChildProcess from "node:child_process";
import * as NodeFSP from "node:fs/promises";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";

import * as NodeCrypto from "@effect/platform-node/NodeCrypto";
import * as NodeServices from "@effect/platform-node/NodeServices";
import { connect, nkeys } from "@nats-io/transport-node";
import { assert, describe, it } from "@effect/vitest";
import { ThreadId, CommandId, ProjectId } from "@t3tools/contracts/baseSchemas";
import {
  BrokerSandboxResourceId,
  BrokerSandboxListConversationsInput,
} from "@t3tools/contracts/brokerSandbox";
import { ProviderInstanceId } from "@t3tools/contracts/providerInstance";
import { SecretProviderId } from "@t3tools/contracts/secretReference";
import * as NodeSqliteClient from "@t3tools/shared/nodeSqliteClient";
import * as ConfigProvider from "effect/ConfigProvider";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Fiber from "effect/Fiber";
import * as FileSystem from "effect/FileSystem";
import * as Layer from "effect/Layer";
import * as Path from "effect/Path";
import * as Schema from "effect/Schema";
import * as Stream from "effect/Stream";
import * as ChildProcessSpawner from "effect/process/ChildProcessSpawner";
import * as TestClock from "effect/testing/TestClock";
import * as SqlClient from "effect/sql/SqlClient";

import { runForkMigrations } from "../persistence/ForkMigrations.ts";
import * as ProcessRunner from "../processRunner.ts";
import { layerTest as layerSecretResolverTest } from "../secrets/SecretResolver.testkit.ts";
import * as ProjectStore from "../orchestration-v2/ProjectStore.ts";
import * as ThreadManagement from "../orchestration-v2/ThreadManagementService.ts";
import * as ServerSettings from "../serverSettings.ts";
import { liveThreadShell } from "../mcp/McpToolAccess.testkit.ts";
import * as SandboxConversations from "./SandboxConversations.ts";
import * as BrokerSandboxes from "./BrokerSandboxes.ts";
import * as ManagedWorkspaceSlots from "./ManagedWorkspaceSlots.ts";
import * as SandboxService from "./SandboxService.ts";
import { resolveSandboxSpec } from "./SandboxSpec.ts";

const decodeConversationsInput = Schema.decodeEffect(BrokerSandboxListConversationsInput);

const leaseId = "00000000000000000000000001";
const otherLeaseId = "00000000000000000000000002";
const deadline = { secs_since_epoch: 4_000_000_000 };
const createInput = { requestId: CommandId.make("request"), name: "Linux workspace" };
const fixtures = Layer.mergeAll(
  NodeServices.layer,
  NodeCrypto.layer,
  NodeSqliteClient.layer({ filename: ":memory:" }),
);
const dependencies = Layer.merge(layerSecretResolverTest(), ServerSettings.layerTest());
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
          state.brokerName = input.args[input.args.indexOf("--name") + 1]!;
          const rows = yield* sql<{
            state: string;
          }>`SELECT state FROM broker_sandboxes WHERE broker_name = ${state.brokerName}`;
          assert.equal(rows.length, 1);
          assert.equal(rows[0]?.state, "creating");
          state.allocated = true;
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
    Layer.provide(dependencies),
    Layer.provide(
      ConfigProvider.layer(ConfigProvider.fromUnknown({ T3CODE_SANDBOX_CONFIG: operator })),
    ),
  );
  const service = yield* BrokerSandboxes.BrokerSandboxes.pipe(Effect.provide(layer));
  return { service, state, calls, operator, layer, runner };
});

it.effect(
  "checks each sandbox profile once without observing resources and sanitizes status receipts",
  () =>
    Effect.gen(function* () {
      const calls: ProcessRunner.ProcessRunInput[] = [];
      let receipt = output(
        JSON.stringify({
          version: 1,
          connection: "connected",
          providers: [
            { kind: "e2b", live_workers: 1 },
            { kind: "darwin_vm", live_workers: 0 },
          ],
        }),
      );
      const target = { binary: "/bin/sandbox-test", profile: "demo" };
      const workspaceTargets = [
        { ...target, provider: "darwin_vm" as const },
        { ...target, provider: "darwin_vm" as const },
      ];
      const service = yield* SandboxService.SandboxService.pipe(
        Effect.provide(
          SandboxService.layer.pipe(
            Layer.provide(
              Layer.mergeAll(
                Layer.mock(BrokerSandboxes.BrokerSandboxes)({
                  conversationConfiguration: undefined,
                  providerNames: Effect.succeed(new Map<string, string>()),
                  statusSnapshot: Effect.succeed({
                    broker: {
                      configured: true,
                      configurationStatus: "ready",
                      configuration: { provider: "e2b", profile: "demo" },
                      recordedResourceCount: 17,
                    },
                    targets: [{ ...target, provider: "e2b" }],
                  }),
                }),
                Layer.mock(ManagedWorkspaceSlots.ManagedWorkspaceSlots)({
                  statusSnapshot: Effect.succeed({
                    inventory: {
                      configured: true,
                      configurationStatus: "ready",
                      configuredPoolCount: 2,
                      configuredSlotCount: 4,
                      executionModes: ["darwin_vm"],
                      profiles: ["demo"],
                      recordedReservationCount: 3,
                      recordedHostReservationCount: 0,
                      recordedVmReservationCount: 3,
                      expiredReservationCount: 0,
                    },
                    targets: workspaceTargets,
                  }),
                }),
                Layer.succeed(ProcessRunner.ProcessRunner, {
                  run: (input) =>
                    Effect.sync(() => {
                      calls.push(input);
                      return receipt;
                    }),
                }),
              ),
            ),
          ),
        ),
      );
      const first = yield* service.status;
      assert.equal(calls.length, 1);
      assert.deepEqual(calls[0]?.args, ["--profile", "demo", "--json", "status"]);
      assert.equal(calls[0]?.timeout, "5 seconds");
      assert.deepEqual(
        first.profiles.map(({ provider, connection, workerHeartbeat }) => ({
          provider,
          connection,
          workerHeartbeat,
        })),
        [
          { provider: "e2b", connection: "connected", workerHeartbeat: "seen" },
          { provider: "darwin_vm", connection: "connected", workerHeartbeat: "missing" },
        ],
      );
      assert.notInclude(JSON.stringify(first), target.binary);
      assert.equal(first.broker?.recordedResourceCount, 17);
      for (const [connection, code] of [
        ["configuration-error", 2],
        ["unreachable", 1],
        ["unsupported", 2],
      ] as const) {
        receipt = output(
          JSON.stringify({ version: 1, connection, providers: [] }),
          code,
          "private diagnostic",
        );
        const checked = yield* service.status;
        assert.equal(checked.profiles[0]?.connection, connection);
        assert.equal(checked.profiles[0]?.workerHeartbeat, "unknown");
        assert.notInclude(JSON.stringify(checked), "private diagnostic");
      }
      for (const malformed of [
        "old CLI usage",
        JSON.stringify({ version: 2, connection: "connected", providers: [] }),
        JSON.stringify({
          version: 1,
          connection: "connected",
          providers: [{ kind: "e2b", live_workers: -1 }],
        }),
        JSON.stringify({
          version: 1,
          connection: "connected",
          providers: [],
          endpoint: "private endpoint",
        }),
        JSON.stringify({
          version: 1,
          connection: "unreachable",
          providers: [{ kind: "e2b", live_workers: 1 }],
        }),
        JSON.stringify({
          version: 1,
          connection: "connected",
          providers: [
            { kind: "e2b", live_workers: 1 },
            { kind: "e2b", live_workers: 1 },
          ],
        }),
      ]) {
        receipt = output(malformed, 0, "private diagnostic");
        const checked = yield* service.status;
        assert.equal(checked.profiles[0]?.connection, "unsupported");
        assert.equal(checked.profiles[0]?.workerHeartbeat, "unknown");
        assert.notInclude(JSON.stringify(checked), "private");
      }
      receipt = {
        ...output(JSON.stringify({ version: 1, connection: "connected", providers: [] })),
        timedOut: true,
      };
      assert.equal((yield* service.status).profiles[0]?.connection, "unreachable");
      receipt = {
        ...output(JSON.stringify({ version: 1, connection: "connected", providers: [] })),
        stdoutTruncated: true,
      };
      assert.equal((yield* service.status).profiles[0]?.connection, "unsupported");
      workspaceTargets.push(
        ...Array.from({ length: 10 }, (_, index) => ({
          ...target,
          profile: `demo-${index}`,
          provider: "darwin_vm" as const,
        })),
      );
      calls.length = 0;
      const limited = yield* service.status;
      assert.equal(calls.length, 4);
      assert.isAtMost(limited.profiles.length, 8);
      assert.include(limited.issues, "profile-limit");
    }),
);

it.effect("persists ownership before create, replays the same request, and deletes only once", () =>
  Effect.gen(function* () {
    const { service, state, calls } = yield* setup;
    assert.deepEqual(yield* service.list, {
      configured: true,
      conversationConfigured: false,
      configurationStatus: "ready",
      configuration: { provider: "e2b", providerName: "E2B", profile: "demo" },
      connection: "unsupported",
      offerings: [{ provider: "e2b", displayName: "E2B", shell: true }],
      resources: [],
    });
    assert.deepEqual(
      calls.map((call) => call.args[3]),
      ["describe"],
    );
    const first = yield* service.create(createInput);
    assert.equal(first.state, "running");
    assert.equal(first.leaseId, leaseId);
    assert.equal(first.deadlineMs, deadline.secs_since_epoch * 1000);
    assert.isNotNull(first.observedAtMs);
    const beforeSnapshot = calls.length;
    assert.equal((yield* service.statusSnapshot).broker.recordedResourceCount, 1);
    assert.equal(calls.length, beforeSnapshot);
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

it.effect("resends a lease request only while the broker confirms it never took effect", () =>
  Effect.gen(function* () {
    const { service, state, calls } = yield* setup;
    const creates = () => calls.filter((call) => call.args[3] === "create").length;
    state.createFails = true;
    yield* service.create(createInput).pipe(Effect.flip);
    state.allocated = false;
    state.unavailable = true;
    assert.equal((yield* service.create(createInput).pipe(Effect.flip)).category, "unavailable");
    assert.equal(creates(), 1);
    state.unavailable = false;
    state.createFails = false;
    const resent = yield* service.create(createInput);
    assert.equal(resent.leaseId, leaseId);
    assert.equal(creates(), 2);
    const [first, second] = calls.filter((call) => call.args[3] === "create");
    assert.deepEqual(second?.args, first?.args);

    // Neither a deleted sandbox nor a request past its lifetime starts another.
    yield* service.remove(resent.id);
    assert.equal((yield* service.create(createInput)).state, "stopped");
    state.createFails = true;
    const late = { requestId: CommandId.make("late"), name: "late" };
    yield* service.create(late).pipe(Effect.flip);
    state.allocated = false;
    yield* TestClock.adjust("15 minutes");
    assert.equal((yield* service.create(late).pipe(Effect.flip)).category, "not-running");
    assert.equal(creates(), 3);

    // A delete whose confirmation was lost still counts, even without a recorded lease.
    const dropped = { requestId: CommandId.make("dropped"), name: "dropped" };
    yield* service.create(dropped).pipe(Effect.flip);
    state.deletionId = otherLeaseId;
    const sql = yield* SqlClient.SqlClient;
    const [row] = yield* sql<{
      id: string;
    }>`SELECT id FROM broker_sandboxes WHERE name = 'dropped' AND lease_id IS NULL`;
    yield* service.remove(BrokerSandboxResourceId.make(row!.id)).pipe(Effect.flip);
    assert.equal((yield* service.create(dropped).pipe(Effect.flip)).category, "not-running");
    assert.equal(creates(), 4);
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
    assert.deepEqual(
      calls.map((call) => call.args[3]),
      ["describe", "create"],
    );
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
    const { service, state, operator, layer, calls, runner } = yield* setup;
    const first = yield* service.create(createInput);
    const fs = yield* FileSystem.FileSystem;
    yield* fs.writeFileString(
      operator,
      '{"binary":"/bin/sandbox-test","profile":"other","provider":"e2b","image":"docker.io/base:latest"}',
    );
    const restarted = yield* BrokerSandboxes.BrokerSandboxes.pipe(Effect.provide(layer));
    let before = calls.length;
    assert.equal((yield* restarted.list).resources[0]?.state, "unknown");
    assert.equal((yield* restarted.remove(first.id).pipe(Effect.flip)).category, "configuration");
    assert.equal(
      (yield* restarted.exec({ id: first.id, command: "true" }).pipe(Effect.flip)).category,
      "configuration",
    );
    assert.deepEqual(
      calls.slice(before).map((call) => call.args[3]),
      ["describe"],
    );
    assert.isTrue(state.allocated);
    before = calls.length;
    yield* fs.writeFileString(operator, "invalid configuration");
    const invalid = yield* BrokerSandboxes.BrokerSandboxes.pipe(Effect.provide(layer));
    const invalidList = yield* invalid.list;
    assert.isFalse(invalidList.configured);
    assert.equal(invalidList.configurationStatus, "error");
    assert.isUndefined(invalidList.configuration);
    assert.deepEqual((yield* invalid.statusSnapshot).targets, []);
    assert.equal((yield* invalid.statusSnapshot).broker.configurationStatus, "error");
    const absent = yield* BrokerSandboxes.BrokerSandboxes.pipe(
      Effect.provide(
        BrokerSandboxes.layer.pipe(
          Layer.provide(runner),
          Layer.provide(dependencies),
          Layer.provide(ConfigProvider.layer(ConfigProvider.fromUnknown({}))),
        ),
      ),
    );
    const absentList = yield* absent.list;
    assert.isFalse(absentList.configured);
    assert.equal(absentList.configurationStatus, "not-configured");
    assert.isUndefined(absentList.configuration);
    assert.deepEqual((yield* absent.statusSnapshot).targets, []);
    assert.equal((yield* absent.statusSnapshot).broker.configurationStatus, "not-configured");
    assert.equal(calls.length, before);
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

// A real executable, so argument order, exit codes and output handling are exercised too.
const fakeSandbox = `#!/usr/bin/env node
const [, , , profile, , command, ...rest] = process.argv;
const fs = require("node:fs");
const state = __filename + ".state";
const offering = (provider, extra) => ({
  provider,
  display_name: provider.toUpperCase(),
  image: { kinds: ["new_kind"], default: "guest:base" },
  network: { deny_all: true, enforcement: "new_level" },
  actions: { shell: true, teleport: true },
  future_field: 1,
  ...extra,
});
const print = (value) => process.stdout.write(JSON.stringify(value));
const flag = (name) => rest[rest.indexOf(name) + 1];
const deadline = { secs_since_epoch: 4000000000 };
if (command === "describe") {
  print({
    version: 1,
    connection: "connected",
    future_field: true,
    offerings: [
      offering("firecracker"),
      offering("open", { network: { deny_all: false } }),
      offering("blind", { actions: { files: true } }),
      offering("bare", { image: { kinds: [], default: null } }),
      offering("brief", { limits: { max_lifetime_seconds: 600 } }),
      offering("instant", { limits: { max_lifetime_seconds: 59 } }),
      offering("loose", { limits: { max_lifetime_seconds: "never" } }),
    ],
  });
} else if (command === "create") {
  fs.writeFileSync(state, JSON.stringify([flag("--name"), flag("--provider")]));
  print({ lease_id: "00000000000000000000000001", provider: flag("--provider"), deadline });
} else if (command === "get") {
  const [name, provider] = JSON.parse(fs.readFileSync(state, "utf8"));
  print({ lease_id: "00000000000000000000000001", provider, name, status: "running", deadline });
} else {
  process.exit(2);
}
`;

it.effect("offers what the platform describes without loosening the network policy", () =>
  Effect.gen(function* () {
    const { operator } = yield* setup;
    const fs = yield* FileSystem.FileSystem;
    const path = yield* Path.Path;
    const binary = path.join(path.dirname(operator), "sandbox");
    yield* fs.writeFileString(binary, fakeSandbox);
    yield* fs.chmod(binary, 0o755);
    yield* fs.writeFileString(operator, JSON.stringify({ binary, profile: "demo" }));
    const layer = BrokerSandboxes.layer.pipe(
      Layer.provide(ProcessRunner.layer),
      Layer.provide(dependencies),
      Layer.provide(
        ConfigProvider.layer(ConfigProvider.fromUnknown({ T3CODE_SANDBOX_CONFIG: operator })),
      ),
    );
    const service = yield* BrokerSandboxes.BrokerSandboxes.pipe(Effect.provide(layer));
    assert.deepEqual((yield* service.list).offerings, [
      { provider: "firecracker", displayName: "FIRECRACKER", shell: true },
      { provider: "open", displayName: "OPEN", shell: true, unavailableReason: "network-policy" },
      { provider: "blind", displayName: "BLIND", shell: false },
      { provider: "bare", displayName: "BARE", shell: true, unavailableReason: "no-image" },
      { provider: "brief", displayName: "BRIEF", shell: true, maxLifetimeSeconds: 600 },
      {
        provider: "instant",
        displayName: "INSTANT",
        shell: true,
        maxLifetimeSeconds: 59,
        unavailableReason: "lifetime-too-short",
      },
      { provider: "loose", displayName: "LOOSE", shell: true },
    ]);
    for (const [provider, reason] of [
      ["open", "network-policy"],
      ["bare", "no-image"],
      ["instant", "lifetime-too-short"],
      ["e2b", "not-offered"],
    ] as const) {
      const error = yield* service.create({ ...createInput, provider }).pipe(Effect.flip);
      assert.equal(error.reason, reason);
    }
    const brief = { requestId: CommandId.make("brief"), name: "brief", provider: "brief" };
    assert.equal(
      (yield* service.create({ ...brief, timeoutMs: 600_001 }).pipe(Effect.flip)).reason,
      "lifetime-exceeded",
    );
    const sql = yield* SqlClient.SqlClient;
    assert.deepEqual(yield* sql`SELECT id FROM broker_sandboxes`, []);
    const shortened = yield* service.create(brief);
    assert.deepEqual(yield* sql`SELECT timeout_ms AS "timeoutMs" FROM broker_sandboxes`, [
      { timeoutMs: 600_000 },
    ]);
    assert.equal((yield* service.create(brief)).id, shortened.id);
    const blind = yield* service.create({ ...createInput, provider: "blind" });
    assert.equal(blind.provider, "blind");
    assert.isFalse(blind.shell);
    assert.equal(
      (yield* service.exec({ id: blind.id, command: "true" }).pipe(Effect.flip)).reason,
      "no-shell",
    );
    assert.equal((yield* service.create({ ...createInput, provider: "blind" })).id, blind.id);
    assert.equal(
      (yield* service.create({ ...createInput, provider: "firecracker" }).pipe(Effect.flip))
        .category,
      "conflict",
    );
    const released = BrokerSandboxes.legacyList(yield* service.list);
    assert.isFalse(released.configured);
    assert.deepEqual(released.resources, []);
    assert.notProperty(released, "offerings");
    yield* fs.writeFileString(
      operator,
      JSON.stringify({ binary, profile: "demo", image: "guest:pinned" }),
    );
    const ignoredImage = yield* BrokerSandboxes.BrokerSandboxes.pipe(Effect.provide(layer));
    assert.equal((yield* ignoredImage.list).configurationStatus, "error");
  }).pipe(Effect.provide(fixtures)),
);

const hasBroker =
  NodeChildProcess.spawnSync("nats-server", ["--version"], { stdio: "ignore" }).status === 0;

const spawnNats = async (directory: string, listen: string) => {
  const config = NodePath.join(directory, "nats.conf");
  await NodeFSP.writeFile(
    config,
    `listen: "${listen}"
no_auth_user: t3
authorization { users: [
  { user: broker, password: b }
  { user: t3, password: t, permissions: {
    publish: ["sandbox.capability.list", "sandbox.operation.capabilities", "sandbox.lease.request", "sandbox.lease.get_by_name",
      "sandbox.lease.run_command.*"]
    subscribe: ["_INBOX.>"] } }
] }
`,
  );
  const server = NodeChildProcess.spawn(
    "nats-server",
    ["-c", config, "--ports_file_dir", directory],
    { stdio: "ignore" },
  );
  const portsFile = NodePath.join(directory, `nats-server_${String(server.pid)}.ports`);
  let url = "";
  for await (const _ of NodeFSP.watch(directory)) {
    url = await NodeFSP.readFile(portsFile, "utf8").then(
      (ports) => JSON.parse(ports).nats[0] as string,
      () => "",
    );
    if (url !== "") break;
  }
  return { server, url };
};

/** A real broker whose default user may do all but delete, and whose other user answers. */
const startNats = Effect.acquireRelease(
  Effect.promise(async () => {
    const directory = await NodeFSP.mkdtemp(NodePath.join(NodeOS.tmpdir(), "t3-sandbox-nats-"));
    const { server, url } = await spawnNats(directory, "127.0.0.1:-1");
    const broker = await connect({
      servers: url,
      user: "broker",
      pass: "b",
      maxReconnectAttempts: -1,
      reconnectTimeWait: 50,
    });
    const nats = {
      url,
      broker,
      server,
      restart: async () => {
        const exited = new Promise((resolve) => nats.server.once("exit", resolve));
        nats.server.kill();
        await exited;
        nats.server = (await spawnNats(directory, new URL(url).host)).server;
      },
      stop: async () => {
        await broker.close();
        nats.server.kill();
        await NodeFSP.rm(directory, { recursive: true, force: true });
      },
    };
    return nats;
  }),
  (nats) => Effect.promise(nats.stop),
);

// Needs `nats-server` on PATH, which CI does not have.
describe.skipIf(!hasBroker)("sandboxes over NATS", () => {
  it.live("drives sandboxes over NATS without the CLI", () =>
    Effect.gen(function* () {
      const { operator, calls, runner } = yield* setup;
      const fs = yield* FileSystem.FileSystem;
      const path = yield* Path.Path;
      const nats = yield* startNats;
      const apiKeyFile = path.join(path.dirname(operator), "api-key");
      yield* fs.writeFileString(apiKeyFile, "test-api-key\n");

      const requests: Array<{ subject: string; body: any; authorization: string | undefined }> = [];
      const script = {
        launching: 1,
        createReply: undefined as unknown,
        keyRefused: false,
        tag: "base",
        run: { exit_code: 7, timed_out: false },
      };
      let name = "";
      const spec = (reference: object) => ({
        image: { kind: "registry", reference },
        cpu_seconds: 60,
        memory_mib: 1908,
        boot_mode: "entrypoint_default",
      });
      const offering = (provider: string, create_spec: object | null) => ({
        provider,
        live_workers: 1,
        display_name: provider.toUpperCase(),
        isolation_tier: "microvm",
        image: { kinds: ["container"], default: `guest:${script.tag}` },
        network: { deny_all: true, enforcement: "host" },
        limits: {},
        actions: { shell: true },
        create_spec,
      });
      const lease = { lease_id: leaseId, provider: "firecracker", deadline };
      const reply = (subject: string, body: any): unknown => {
        if (subject === "sandbox.operation.capabilities") {
          return script.keyRefused
            ? { outcome: "denied", kind: "unauthorized", reason: "UnknownKey" }
            : { cancel: true };
        }
        if (subject === "sandbox.capability.list") {
          return {
            profiles: [],
            offerings: [
              offering("firecracker", {
                ...spec({ registry: "docker.io", repository: "guest", tag: script.tag }),
                // None of these may reach the broker.
                network_policy: "allow_all",
                env: { SECRET: "1" },
                workspace: { snapshot: {} },
              }),
              offering("templated", spec({ registry: "", repository: "base" })),
              offering("specless", null),
            ],
          };
        }
        if (subject === "sandbox.lease.request") {
          if (script.createReply !== undefined) return script.createReply;
          if (script.launching-- > 0)
            return {
              outcome: "denied",
              kind: "lease_launching",
              lease_id: leaseId,
              retry_after_ms: 1,
            };
          name = body.name;
          return { outcome: "granted", ...lease, sandbox_id: "guest", evidence_subject: "e" };
        }
        if (subject === "sandbox.lease.get_by_name") {
          return body.name === name
            ? { outcome: "found", row: { ...lease, tenant: "acme", status: "running", name } }
            : { outcome: "not_found" };
        }
        return {
          outcome: "completed",
          stdout: [...new TextEncoder().encode("out")],
          stderr: [],
          ...script.run,
        };
      };
      const responder = nats.broker.subscribe("sandbox.>", {
        callback: (_, message) => {
          const body = JSON.parse(message.string()) as unknown;
          requests.push({
            subject: message.subject,
            body,
            authorization: message.headers?.get("Authorization"),
          });
          const answer = reply(message.subject, body);
          message.respond(typeof answer === "string" ? answer : JSON.stringify(answer));
        },
      });
      yield* Effect.promise(() => nats.broker.flush());

      const layer = BrokerSandboxes.layer.pipe(
        Layer.provide(runner),
        Layer.provide(dependencies),
        Layer.provide(
          ConfigProvider.layer(ConfigProvider.fromUnknown({ T3CODE_SANDBOX_CONFIG: operator })),
        ),
      );
      const configure = (config: object) =>
        fs
          .writeFileString(operator, JSON.stringify(config))
          .pipe(Effect.andThen(BrokerSandboxes.BrokerSandboxes.pipe(Effect.provide(layer))));
      const service = yield* configure({
        nats: { tenant: "acme", url: nats.url, apiKey: apiKeyFile },
      });

      const listed = yield* service.list;
      assert.deepEqual(listed.configuration, { profile: "acme", transport: "nats" });
      assert.equal(listed.connection, "connected");
      assert.equal((yield* service.providerNames).get("firecracker"), "FIRECRACKER");
      assert.deepEqual(
        listed.offerings?.map((entry) => entry.unavailableReason),
        [undefined, undefined, "no-image"],
      );
      const target = (yield* service.statusSnapshot).targets[0]!;
      assert.deepEqual(yield* target.nats!, {
        connection: "connected",
        providers: ["firecracker", "templated", "specless"].map((kind) => ({
          kind,
          live_workers: 1,
        })),
      });

      script.keyRefused = true;
      assert.equal((yield* service.list).connection, "configuration-error");
      assert.equal((yield* target.nats!).connection, "configuration-error");
      assert.deepEqual(requests.at(-1)?.authorization, "Bearer test-api-key");
      script.keyRefused = false;
      yield* fs.remove(apiKeyFile);
      assert.equal((yield* service.list).connection, "configuration-error");
      yield* fs.writeFileString(apiKeyFile, "test-api-key\n");

      const input = { ...createInput, provider: "firecracker" };
      const first = yield* service.create(input);
      assert.equal(first.state, "running");
      assert.equal(first.leaseId, leaseId);
      assert.equal((yield* service.create(input)).id, first.id);
      const creates = requests.filter((request) => request.subject === "sandbox.lease.request");
      // One retry while the lease launched, with the same request, and none for the replay.
      assert.equal(creates.length, 2);
      assert.deepEqual(creates[0]?.body, creates[1]?.body);
      assert.equal(creates[0]?.authorization, "Bearer test-api-key");
      assert.equal(creates[0]?.body.idempotency_key, creates[0]?.body.name);
      assert.isFalse(creates[0]?.body.persistent);
      assert.isFalse(creates[0]?.body.prewarm);
      assert.deepEqual(creates[0]?.body.spec, {
        ...spec({ registry: "docker.io", repository: "guest", tag: "base" }),
        network_policy: "deny_all",
        env: {},
        workspace: { empty: {} },
      });

      assert.deepEqual(yield* service.exec({ id: first.id, command: "exit 7" }), {
        stdout: "out",
        stderr: "",
        exitCode: 7,
        truncated: false,
      });
      script.run = { exit_code: -1, timed_out: true };
      assert.isNull((yield* service.exec({ id: first.id, command: "sleep 30" })).exitCode);

      // The NATS user may not publish deletes.
      const refused = yield* service.remove(first.id).pipe(Effect.flip);
      assert.equal(refused.reason, "denied");
      assert.notInclude(refused.message, "test-api-key");

      const other = { requestId: CommandId.make("other"), name: "other", provider: "firecracker" };
      script.createReply = { outcome: "denied", kind: "unauthorized", reason: "bad key" };
      assert.equal((yield* service.create(other).pipe(Effect.flip)).reason, "denied");
      script.createReply = "not json";
      assert.equal(
        (yield* service
          .create({ ...other, requestId: CommandId.make("garbled") })
          .pipe(Effect.flip)).category,
        "invalid-receipt",
      );
      // Nothing was allocated for `other`, so its replay asks again under the same name, and
      // for the same image even though the provider's default has changed.
      script.createReply = undefined;
      script.tag = "next";
      const sentBefore = requests.filter((entry) => entry.subject === "sandbox.lease.request");
      assert.equal((yield* service.create(other)).leaseId, leaseId);
      const resent = requests.filter((entry) => entry.subject === "sandbox.lease.request");
      assert.equal(resent.length, sentBefore.length + 1);
      const original = sentBefore.find((entry) => entry.body.name === resent.at(-1)?.body.name);
      assert.deepEqual(resent.at(-1)?.body, original?.body);
      assert.isTrue(
        requests
          .filter((entry) => entry.subject === "sandbox.capability.list")
          .every((entry) => entry.authorization === undefined),
      );
      assert.equal(calls.length, 0);

      // An operator's image replaces only the reference, in the form the platform uses.
      const pinned = yield* configure({
        nats: { tenant: "acme", url: nats.url },
        images: { templated: "custom", specless: "ghcr.io/acme/guest:1" },
      });
      for (const provider of ["templated", "specless"]) {
        yield* pinned
          .create({ requestId: CommandId.make(provider), name: provider, provider })
          .pipe(Effect.flip);
      }
      const [templated, specless] = requests
        .filter((request) => request.subject === "sandbox.lease.request")
        .slice(-2);
      assert.deepEqual(templated?.body.spec.image.reference, {
        registry: "",
        repository: "custom",
      });
      assert.equal(templated?.body.spec.memory_mib, 1908);
      assert.deepEqual(specless?.body.spec.image.reference, {
        registry: "ghcr.io",
        repository: "acme/guest",
        tag: "1",
      });
      assert.equal(specless?.body.spec.memory_mib, 512);

      const cli = yield* configure({ binary: "/bin/sandbox-test", profile: "demo" });
      const foreign = yield* cli.remove(first.id).pipe(Effect.flip);
      assert.equal(foreign.category, "configuration");
      assert.isTrue(
        calls.every((call) => call.args[3] === "describe"),
        "another transport's row is never acted on",
      );
      const literal = yield* configure({
        nats: { tenant: "acme", url: nats.url, apiKey: "test-api-key" },
      });
      assert.equal((yield* literal.list).configurationStatus, "error");

      responder.unsubscribe();
      yield* Effect.promise(() => nats.broker.flush());
      const silent = yield* configure({ nats: { tenant: "acme", url: nats.url } });
      assert.equal((yield* silent.list).connection, "unreachable");
      assert.equal((yield* silent.list).resources[0]?.state, "unknown");
      assert.equal((yield* silent.remove(first.id).pipe(Effect.flip)).reason, "unreachable");
    }).pipe(Effect.scoped, Effect.provide(fixtures)),
  );

  it.live("never follows a changed Settings address with a request or a key", () =>
    Effect.gen(function* () {
      const { operator, runner } = yield* setup;
      const fs = yield* FileSystem.FileSystem;
      const path = yield* Path.Path;
      const nats = yield* startNats;
      const settings = yield* ServerSettings.ServerSettingsService.pipe(
        Effect.provide(ServerSettings.layerTest()),
      );
      const saveHost = (url: string, method: "none" | "token") =>
        settings.updateSettings({
          nats: {
            enabled: true,
            host: {
              url,
              method,
              ...(method === "token"
                ? {
                    secret: {
                      provider: SecretProviderId.make("onepassword"),
                      reference: "op://v/i/f",
                    },
                  }
                : {}),
            },
          },
        });
      const elsewhere = nats.url.replace("127.0.0.1", "localhost");
      const requests: Array<{ subject: string; authorization: string | undefined }> = [];
      let moveDuringDescribe = false;
      const subscription = nats.broker.subscribe("sandbox.>");
      yield* Stream.fromAsyncIterable(subscription, (cause) => cause).pipe(
        Stream.runForEach((message) =>
          Effect.gen(function* () {
            requests.push({
              subject: message.subject,
              authorization: message.headers?.get("Authorization"),
            });
            if (moveDuringDescribe && message.subject === "sandbox.capability.list") {
              moveDuringDescribe = false;
              yield* saveHost(elsewhere, "none");
            }
            message.respond(
              JSON.stringify({
                profiles: [],
                offerings: [
                  {
                    provider: "firecracker",
                    image: { default: "guest:base" },
                    network: { deny_all: true },
                    actions: { shell: true },
                    create_spec: { cpu_seconds: 1 },
                  },
                ],
              }),
            );
          }),
        ),
        Effect.forkScoped,
      );
      yield* Effect.promise(() => nats.broker.flush());
      const configure = (config: object, environment: Record<string, string> = {}) =>
        fs.writeFileString(operator, JSON.stringify({ nats: config })).pipe(
          Effect.andThen(
            BrokerSandboxes.BrokerSandboxes.pipe(
              Effect.provide(
                BrokerSandboxes.layer.pipe(
                  Layer.provide(runner),
                  Layer.provide(layerSecretResolverTest()),
                  Layer.provide(Layer.succeed(ServerSettings.ServerSettingsService, settings)),
                  Layer.provide(
                    ConfigProvider.layer(
                      ConfigProvider.fromUnknown({
                        T3CODE_SANDBOX_CONFIG: operator,
                        ...environment,
                      }),
                    ),
                  ),
                ),
              ),
            ),
          ),
        );

      yield* saveHost(nats.url, "none");
      const service = yield* configure({ tenant: "acme" });
      moveDuringDescribe = true;
      const moved = yield* service
        .create({ ...createInput, provider: "firecracker" })
        .pipe(Effect.flip);
      assert.equal(moved.category, "configuration");
      assert.notInclude(
        requests.map((entry) => entry.subject),
        "sandbox.lease.request",
      );
      const sql = yield* SqlClient.SqlClient;
      assert.deepEqual(
        yield* sql`SELECT json_extract(configuration, '$.endpoint') AS endpoint FROM broker_sandboxes`,
        [{ endpoint: new URL(nats.url).href }],
      );

      const apiKeyFile = path.join(path.dirname(operator), "api-key");
      yield* fs.writeFileString(apiKeyFile, "test-api-key");
      const redirectable = yield* configure({ tenant: "acme", apiKey: apiKeyFile });
      requests.length = 0;
      assert.equal((yield* redirectable.list).connection, "configuration-error");
      assert.deepEqual(requests, []);
      const fromEnvironment = yield* configure(
        { tenant: "acme", apiKey: apiKeyFile },
        { T3CODE_NATS_URL: nats.url },
      );
      assert.equal((yield* fromEnvironment.list).connection, "connected");
      assert.include(
        requests.map((entry) => entry.authorization),
        "Bearer test-api-key",
      );

      // Its own credentials replace the saved sign-in, which therefore is never read.
      const credentials = path.join(path.dirname(operator), "sandbox.creds");
      yield* fs.writeFileString(
        credentials,
        [
          "-----BEGIN NATS USER JWT-----",
          "eyJhbGciOiJlZDI1NTE5LW5rZXkifQ.e30.c2ln",
          "------END NATS USER JWT------",
          "",
          "-----BEGIN USER NKEY SEED-----",
          new TextDecoder().decode(nkeys.createUser().getSeed()),
          "------END USER NKEY SEED------",
          "",
        ].join("\n"),
      );
      yield* saveHost(nats.url, "token");
      const ownCredentials = yield* configure({ tenant: "acme", credentials });
      assert.equal((yield* ownCredentials.list).connection, "connected");
    }).pipe(Effect.scoped, Effect.provide(fixtures)),
  );

  it.live("times out on a silent broker and recovers after nats-server restarts", () =>
    Effect.gen(function* () {
      const { operator, runner } = yield* setup;
      const fs = yield* FileSystem.FileSystem;
      const nats = yield* startNats;
      let silent = true;
      nats.broker.subscribe("sandbox.capability.list", {
        callback: (_, message) => {
          if (!silent) message.respond(JSON.stringify({ profiles: [], offerings: [] }));
        },
      });
      yield* Effect.promise(() => nats.broker.flush());
      yield* fs.writeFileString(
        operator,
        JSON.stringify({ nats: { tenant: "acme", url: nats.url } }),
      );
      const service = yield* BrokerSandboxes.BrokerSandboxes.pipe(
        Effect.provide(
          BrokerSandboxes.layer.pipe(
            Layer.provide(runner),
            Layer.provide(dependencies),
            Layer.provide(
              ConfigProvider.layer(ConfigProvider.fromUnknown({ T3CODE_SANDBOX_CONFIG: operator })),
            ),
          ),
        ),
      );
      assert.equal((yield* service.list).connection, "unreachable");
      silent = false;
      assert.equal((yield* service.list).connection, "connected");

      const reconnected = Effect.promise(async () => {
        for await (const status of nats.broker.status()) {
          if (status.type === "reconnect") break;
        }
        await nats.broker.flush();
      });
      const listening = yield* Effect.forkChild(reconnected, { startImmediately: true });
      yield* Effect.promise(() => nats.restart());
      yield* Fiber.join(listening);
      // A request sent before the server's own connection is back may be lost and time out.
      const recovered = yield* service.list.pipe(
        Effect.repeat({ until: (listed) => listed.connection === "connected", times: 3 }),
      );
      assert.equal(recovered.connection, "connected");
    }).pipe(Effect.scoped, Effect.provide(fixtures)),
  );
});

it("overrides only the image reference, keeping the offered registry unless named", () => {
  const override = (reference: object, image: string) =>
    resolveSandboxSpec({ image: { kind: "registry", reference }, memory_mib: 1 }, image) as {
      image: { kind: string; reference: object };
      memory_mib: number;
    };
  const docker = { registry: "", repository: "alpine", tag: "3.20" };
  assert.deepEqual(override(docker, "ghcr.io/org/image:1").image.reference, {
    registry: "ghcr.io",
    repository: "org/image",
    tag: "1",
  });
  assert.deepEqual(override(docker, "ubuntu:24.04"), {
    image: { kind: "registry", reference: { registry: "", repository: "ubuntu", tag: "24.04" } },
    memory_mib: 1,
  });
  assert.deepEqual(
    override({ registry: "", repository: "guest", tag: "base" }, "guest:other").image.reference,
    { registry: "", repository: "guest", tag: "other" },
  );
  assert.deepEqual(
    override({ registry: "", repository: "base" }, "team/custom:2").image.reference,
    { registry: "", repository: "team/custom:2" },
  );
});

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
      assert.equal((yield* service.list).resources[0]?.conversationCount, 0);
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
      assert.equal((yield* service.list).resources[0]?.conversationCount, 1);
      assert.equal(
        (yield* service.prepareConversation({
          id: sandbox.id,
          requestId: binding.requestId,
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
      assert.equal((yield* service.list).resources[0]?.conversationCount, 1);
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

const conversationStarts = Effect.gen(function* () {
  const fixture = yield* configuredConversation;
  const sql = yield* SqlClient.SqlClient;
  const shells = new Map<string, ReturnType<typeof liveThreadShell>>();
  const dependencies = Layer.mergeAll(
    Layer.succeed(BrokerSandboxes.BrokerSandboxes, fixture.service),
    Layer.mock(ThreadManagement.ThreadManagementService)({
      getThreadShell: (id) => Effect.succeed(shells.get(id) ?? null),
      dispatch: (command) =>
        Effect.gen(function* () {
          if (command.type !== "thread.create") return yield* Effect.die("unexpected command");
          const payload = JSON.stringify({
            title: command.title,
            runtimeMode: command.runtimeMode,
            interactionMode: command.interactionMode,
            modelSelection: command.modelSelection,
          });
          yield* sql`INSERT INTO orchestration_v2_projection_threads (thread_id,project_id,payload_json) VALUES (${command.threadId},${command.projectId},${payload})`.pipe(
            Effect.orDie,
          );
          shells.set(command.threadId, {
            ...liveThreadShell(command.threadId, { activeRunId: null }),
            projectId: command.projectId,
            providerInstanceId: command.modelSelection.instanceId,
          });
          return { sequence: shells.size, storedEvents: [] };
        }),
    }),
    Layer.mock(ProjectStore.ProjectStoreV2)({
      get: () =>
        Effect.succeedSome({
          projectId: fixture.binding.projectId,
          title: "Control",
          workspaceRoot: fixture.controlRoot,
          defaultModelSelection: null,
          defaultThreadEnvMode: null,
          hasCustomTitle: false,
          autoPull: false,
          faviconPath: null,
          projectIcon: null,
          scripts: [],
          trackedFolders: [],
          pinnedAt: null,
          archivedAt: null,
          createdAt: "2026-01-01T00:00:00.000Z",
          updatedAt: "2026-01-01T00:00:00.000Z",
          deletedAt: null,
        }),
    }),
    ServerSettings.layerTest(),
  );
  const starts = yield* SandboxConversations.SandboxConversations.pipe(
    Effect.provide(SandboxConversations.layer.pipe(Layer.provide(dependencies))),
  );
  return { ...fixture, starts };
});

it.effect(
  "creates a new independently scoped conversation per request and retries only the same request",
  () =>
    Effect.gen(function* () {
      const { starts, sandbox, service } = yield* conversationStarts;
      const input = { id: sandbox.id, requestId: CommandId.make("conversation") };
      const first = yield* starts.start(input);
      assert.equal((yield* starts.start(input)).threadId, first.threadId);
      const second = yield* starts.start({
        ...input,
        requestId: CommandId.make("second-conversation"),
      });
      assert.notEqual(second.threadId, first.threadId);
      assert.equal(
        (yield* starts.start({ ...input, requestId: CommandId.make("second-conversation") }))
          .threadId,
        second.threadId,
      );
      const sql = yield* SqlClient.SqlClient;
      const rows = yield* sql<{
        resourceId: string;
        count: number;
      }>`SELECT resource_id AS "resourceId",count(*) AS count FROM broker_sandbox_conversations GROUP BY resource_id`;
      assert.deepEqual(rows, [{ resourceId: sandbox.id, count: 2 }]);
      assert.equal((yield* service.list).resources[0]?.conversationCount, 2);
      assert.equal((yield* service.create(createInput)).conversationCount, 2);
      const firstExec = yield* service.execForThread({
        threadId: first.threadId,
        providerInstanceId: ProviderInstanceId.make("sandbox-agent"),
        command: "printf shared",
      });
      const secondExec = yield* service.execForThread({
        threadId: second.threadId,
        providerInstanceId: ProviderInstanceId.make("sandbox-agent"),
        command: "cat shared-file",
      });
      assert.equal(firstExec.exitCode, 0);
      assert.equal(secondExec.exitCode, 0);
    }).pipe(Effect.provide(fixtures)),
);

it.effect.each(["queued", "running", "waiting"] as const)(
  "refuses sandbox deletion when a non-first attached conversation is %s",
  (status) =>
    Effect.gen(function* () {
      const { starts, sandbox, service, calls } = yield* conversationStarts;
      const first = yield* starts.start({
        id: sandbox.id,
        requestId: CommandId.make("conversation"),
      });
      const second = yield* starts.start({
        id: sandbox.id,
        requestId: CommandId.make("second-conversation"),
      });
      assert.notEqual(first.threadId, second.threadId);
      const sql = yield* SqlClient.SqlClient;
      yield* sql`UPDATE broker_sandbox_conversations SET created_at_ms = CASE WHEN thread_id = ${first.threadId} THEN 0 ELSE 1 END`;
      yield* sql`INSERT INTO orchestration_v2_projection_runs (run_id,thread_id,status) VALUES ('second-run',${second.threadId},${status})`;
      const result = yield* Effect.exit(service.remove(sandbox.id));
      assert.equal(result._tag, "Failure");
      assert.equal(calls.filter((call) => call.args[3] === "remove").length, 0);
    }).pipe(Effect.provide(fixtures)),
);

it.effect(
  "conflicts on a request ID already owned by another resource and scopes every history cursor",
  () =>
    Effect.gen(function* () {
      const { starts, sandbox, service } = yield* conversationStarts;
      const first = yield* starts.start({
        id: sandbox.id,
        requestId: CommandId.make("conversation"),
      });
      const secondResource = yield* service.create({
        requestId: CommandId.make("second-resource"),
        name: "Second sandbox",
      });
      assert.equal(secondResource.conversationCount, 0);
      const second = yield* starts.start({
        id: secondResource.id,
        requestId: CommandId.make("second-resource-conversation"),
      });
      assert.equal(
        (yield* starts
          .start({ id: secondResource.id, requestId: CommandId.make("conversation") })
          .pipe(Effect.flip)).category,
        "conflict",
      );
      assert.equal(
        (yield* service
          .listConversations({ id: sandbox.id, cursor: second.threadId })
          .pipe(Effect.flip)).category,
        "not-found",
      );
      assert.equal(
        (yield* service
          .listConversations({ id: secondResource.id, cursor: first.threadId })
          .pipe(Effect.flip)).category,
        "not-found",
      );
      assert.equal(
        (yield* service
          .listConversations({ id: BrokerSandboxResourceId.make("unowned") })
          .pipe(Effect.flip)).category,
        "not-found",
      );
      assert.deepEqual(
        (yield* service.listConversations({ id: secondResource.id })).conversations.map(
          (conversation) => conversation.threadId,
        ),
        [second.threadId],
      );
      assert.deepEqual(
        (yield* service.listConversations({ id: sandbox.id })).conversations.map(
          (conversation) => conversation.threadId,
        ),
        [first.threadId],
      );
    }).pipe(Effect.provide(fixtures)),
);

it.effect(
  "pages metadata newest first with stable equal-time ties and retains deleted cursor anchors",
  () =>
    Effect.gen(function* () {
      const { starts, sandbox, service, operator, layer, calls } = yield* conversationStarts;
      const threads = [];
      for (const request of ["conversation", "second", "third", "fourth"])
        threads.push(
          (yield* starts.start({ id: sandbox.id, requestId: CommandId.make(request) })).threadId,
        );
      const sql = yield* SqlClient.SqlClient;
      for (const [index, threadId] of threads.entries()) {
        yield* sql`UPDATE broker_sandbox_conversations SET created_at_ms = ${index < 2 ? 30 : index === 2 ? 20 : 10} WHERE thread_id = ${threadId}`;
        yield* sql`UPDATE orchestration_v2_projection_threads SET payload_json = json_set(payload_json,'$.title',${`Conversation ${index + 1}`}) WHERE thread_id = ${threadId}`;
      }
      const ordered = [...threads.slice(0, 2).sort().reverse(), ...threads.slice(2)];
      yield* sql`INSERT INTO orchestration_v2_projection_runs (run_id,thread_id,status) VALUES ('waiting',${ordered[0]!},'waiting'),('queued',${ordered[1]!},'queued')`;
      const before = calls.length;
      const first = yield* service.listConversations({ id: sandbox.id, limit: 1 });
      assert.equal(first.conversations.length, 1);
      assert.deepEqual(first.conversations[0], {
        threadId: ordered[0],
        title: `Conversation ${threads.indexOf(ordered[0]!) + 1}`,
        active: true,
        createdAtMs: 30,
      });
      assert.equal(first.nextCursor, ordered[0]);
      yield* sql`UPDATE orchestration_v2_projection_threads SET deleted_at = 'deleted' WHERE thread_id = ${first.nextCursor}`;
      const second = yield* service.listConversations({
        id: sandbox.id,
        limit: 1,
        cursor: first.nextCursor!,
      });
      assert.equal(second.conversations[0]?.threadId, ordered[1]);
      assert.isTrue(second.conversations[0]?.active);
      assert.equal(second.nextCursor, ordered[1]);
      const last = yield* service.listConversations({
        id: sandbox.id,
        limit: 2,
        cursor: second.nextCursor!,
      });
      assert.deepEqual(
        last.conversations.map((conversation) => ({
          id: conversation.threadId,
          active: conversation.active,
        })),
        ordered.slice(2).map((id) => ({ id, active: false })),
      );
      assert.isNull(last.nextCursor);
      assert.equal(calls.length, before);
      assert.equal((yield* service.list).resources[0]?.conversationCount, 3);
      yield* sql`UPDATE orchestration_v2_projection_runs SET status = 'completed'`;
      const removed = yield* service.remove(sandbox.id);
      assert.equal(removed.conversationCount, 3);
      assert.equal((yield* service.remove(sandbox.id)).conversationCount, 3);
      const fs = yield* FileSystem.FileSystem;
      yield* fs.writeFileString(operator, "invalid configuration");
      const unavailable = yield* BrokerSandboxes.BrokerSandboxes.pipe(Effect.provide(layer));
      assert.deepEqual(
        (yield* unavailable.listConversations({ id: sandbox.id })).conversations.map(
          (conversation) => conversation.threadId,
        ),
        ordered.slice(1),
      );
      for (const limit of [0, 51, 1.5]) {
        assert.equal(
          (yield* decodeConversationsInput({
            id: sandbox.id,
            limit,
          }).pipe(Effect.flip))._tag,
          "SchemaError",
        );
      }
      assert.equal(
        (yield* service
          .listConversations({ id: sandbox.id, cursor: ThreadId.make("missing") })
          .pipe(Effect.flip)).category,
        "not-found",
      );
    }).pipe(Effect.provide(fixtures)),
);
