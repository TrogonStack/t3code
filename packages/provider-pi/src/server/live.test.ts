// Opt in with T3_PI_LIVE_MODEL=<provider/model> and a real Pi login.
// The turn uses that account and can incur charges.
import { assert, describe, it } from "@effect/vitest";
import * as AdapterHarness from "@t3tools/provider-testing/adapterHarness";
import { ProviderInstanceId } from "@t3tools/contracts/providerInstance";
import { ProviderSessionId, ThreadId } from "@t3tools/contracts/baseSchemas";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";

import { makePiAdapter } from "./adapter.ts";
import { checkPiProviderStatus } from "./status.ts";

const MODEL = process.env.T3_PI_LIVE_MODEL?.trim() ?? "";
const INSTANCE_ID = ProviderInstanceId.make("pi-live");
const THREAD_ID = ThreadId.make("thread-pi-live");
const SESSION_ID = ProviderSessionId.make("provider-session-pi-live");
const layerTest = AdapterHarness.testLayer();

const quoteCliArg = (value: string) => `"${value.replaceAll(/([\\"$`])/g, "\\$1")}"`;

const makeLiveWorkspace = Effect.gen(function* () {
  const fs = yield* FileSystem.FileSystem;
  const cwd = yield* fs.makeTempDirectoryScoped({ prefix: "t3-pi-live-workspace-" });
  const sessionDir = yield* fs.makeTempDirectoryScoped({ prefix: "t3-pi-live-sessions-" });
  return {
    cwd,
    settings: {
      enabled: true,
      binaryPath: "pi",
      launchArgs: `--session-dir ${quoteCliArg(sessionDir)}`,
      customModels: [],
    },
  };
});

describe.runIf(MODEL.length > 0)("Pi provider against a real Pi", () => {
  it.live("discovers the configured model", () =>
    Effect.gen(function* () {
      const { settings, cwd } = yield* makeLiveWorkspace;
      const snapshot = yield* checkPiProviderStatus(settings, process.env, cwd);
      assert.equal(snapshot.status, "ready");
      assert.isDefined(snapshot.models.find((model) => model.slug === MODEL));
    }).pipe(Effect.scoped, Effect.provide(layerTest)),
  );

  it.live("runs a real turn through the adapter harness", () =>
    Effect.gen(function* () {
      const { settings, cwd } = yield* makeLiveWorkspace;
      const adapter = yield* makePiAdapter({
        instanceId: INSTANCE_ID,
        settings,
        environment: process.env,
      });
      const harness = yield* AdapterHarness.open(adapter, {
        threadId: THREAD_ID,
        providerSessionId: SESSION_ID,
        modelSelection: { instanceId: INSTANCE_ID, model: MODEL },
        runtimePolicy: { runtimeMode: "approval-required", interactionMode: "default", cwd },
      });
      const thread = yield* harness.ensureThread();
      const turn = yield* thread.startTurn(
        "Run `echo t3-live-ok` with bash, then reply with exactly t3-live-ok.",
      );
      const { turnItem } = yield* harness.awaitEventOf(
        "turn_item.updated",
        (event) => event.turnItem.type === "approval_request",
      );
      if (turnItem.type !== "approval_request") assert.fail("Expected Pi to ask for approval");
      assert.equal(turnItem.title, "Allow bash?");
      const parsed: unknown = JSON.parse(turnItem.prompt ?? "");
      if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
        assert.fail(`Expected JSON object prompt, got: ${turnItem.prompt}`);
      }
      const entries = Object.entries(parsed);
      assert.deepEqual(
        entries.filter(([key]) => key !== "timeout"),
        [["command", "echo t3-live-ok"]],
      );
      const timeout = entries.find(([key]) => key === "timeout")?.[1];
      if (timeout !== undefined) {
        assert.isTrue(typeof timeout === "number" && Number.isFinite(timeout));
      }
      yield* turn.respond({ requestId: turnItem.requestId, decision: "accept" });
      assert.equal((yield* turn.awaitTerminal()).status, "completed");
      assert.include(harness.assistantText(turn), "t3-live-ok");
    }).pipe(Effect.scoped, Effect.provide(layerTest)),
  );
});
