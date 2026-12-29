import { assert, it } from "@effect/vitest";
import { MessageId, NodeId, RunId, ThreadId, TurnItemId } from "@t3tools/contracts/baseSchemas";
import {
  type OrchestrationV2DomainEvent,
  type OrchestrationV2ThreadShell,
  type OrchestrationV2ServerCommand,
  type OrchestrationV2Subagent,
  type OrchestrationV2ConversationMessage,
} from "@t3tools/contracts/orchestrationV2";
import * as DateTime from "effect/DateTime";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Queue from "effect/Queue";
import * as Stream from "effect/Stream";
import * as TestClock from "effect/testing/TestClock";

import * as ServerSettings from "../serverSettings.ts";
import * as CommandOutputHub from "./CommandOutputHub.ts";
import * as DelegatedTaskProcessEvidence from "./DelegatedTaskProcessEvidence.ts";
import * as DelegatedTaskActivity from "./DelegatedTaskActivity.ts";
import * as DelegatedTaskStallWorker from "./DelegatedTaskStallWorker.ts";
import * as Orchestrator from "./Orchestrator.ts";
import * as ProjectionStore from "./ProjectionStore.ts";

const MIN = 60_000;
const T0 = Date.parse("2026-12-10T12:00:00.000Z");
const threshold = 15 * MIN;
const parentId = ThreadId.make("thread:parent");
const childRunId = RunId.make("run:child");
const task = {
  id: NodeId.make("node:task"),
  threadId: parentId,
  childThreadId: ThreadId.make("thread:child"),
  origin: "app_owned",
  status: "running",
  title: "Build it",
  prompt: "Build it",
} as unknown as OrchestrationV2Subagent;

const makeHarness = (initial: OrchestrationV2Subagent) =>
  Effect.gen(function* () {
    const commands: Array<OrchestrationV2ServerCommand> = [];
    const events = yield* Queue.unbounded<OrchestrationV2DomainEvent>();
    const cancelled = yield* Deferred.make<void>();
    const messages = new Map<MessageId, OrchestrationV2ConversationMessage>();
    let row = initial;
    let cancelFails = false;
    let parentWorkedAtMs: number | undefined;
    const parentShell = {
      id: parentId,
      activeRunId: RunId.make("run:parent"),
      activityRunStatus: "running",
      activityRunStartedAt: null,
    };
    let parentThread: object = { creationSource: "web", lineage: { relationshipToParent: null } };
    let evaluation: DelegatedTaskActivity.DelegatedTaskEvaluation = {
      state: "quiet",
      evidence: { kind: "command_record" },
      reason: "command",
      sinceMs: T0,
      lastProgressAtMs: T0,
      thresholdMs: threshold,
      open: true,
      childRunId,
      label: "pnpm test",
      outputTail: "still compiling",
    };
    const wakes = () => commands.filter((command) => command.type === "message.dispatch");
    const layer = Layer.mergeAll(
      Layer.mock(ProjectionStore.ProjectionStoreV2)({
        listOpenDelegatedTasks: () => Effect.succeed([row]),
        getShellSnapshot: () =>
          Effect.sync(
            () =>
              ({
                threads: parentWorkedAtMs === undefined ? [] : [parentShell],
                archivedThreads: [],
              }) as never,
          ),
        getRunningTurnContext: () =>
          Effect.sync(
            () => (parentWorkedAtMs === undefined ? {} : { run: { id: "run:parent" } }) as never,
          ),
        getRunOwnActivity: () =>
          Effect.sync(() => ({
            lastItemAt: undefined,
            lastWorkAt: DateTime.makeUnsafe(parentWorkedAtMs!),
            toolOpen: false,
          })),
        getThreadShell: () =>
          Effect.succeed({
            id: row.childThreadId,
            activeRunId: childRunId,
            activityRunStatus: "running",
          } as never),
        findThread: () =>
          Effect.succeed({ archivedAt: null, deletedAt: null, ...parentThread } as never),
        getMessagesById: (_thread, ids) =>
          Effect.succeed(
            new Map(ids.flatMap((id) => (messages.has(id) ? [[id, messages.get(id)!]] : []))),
          ),
        getThreadRecords: () =>
          Effect.succeed({
            runs: [
              {
                id: RunId.make("run:queued"),
                status: "queued",
                userMessageId: [...messages.keys()].at(-1),
              },
            ],
          } as never),
      }),
      Layer.mock(Orchestrator.OrchestratorV2)({
        streamDomainEvents: Stream.fromQueue(events),
        dispatch: (command) =>
          Effect.gen(function* () {
            if (cancelFails && command.type === "queued-run.cancel") {
              return yield* new Orchestrator.OrchestratorDispatchError({
                commandId: command.commandId,
                commandType: command.type,
                cause: "the store is busy",
              });
            }
            commands.push(command);
            if (command.type === "queued-run.cancel") yield* Deferred.succeed(cancelled, undefined);
            if (command.type === "message.dispatch") {
              const now = yield* DateTime.now;
              messages.set(command.messageId, { createdAt: now } as never);
            }
            return { sequence: 0 } as never;
          }),
      }),
      ServerSettings.layerTest(),
      Layer.mock(CommandOutputHub.CommandOutputHub)({ latestOutput: () => Effect.undefined }),
      Layer.succeed(DelegatedTaskActivity.DelegatedTaskActivity, {
        evaluate: () => Effect.sync(() => evaluation),
      }),
    );
    // A fresh sweep per step, since an idle hint would hide the time that passed.
    const sweep = Effect.gen(function* () {
      const run = yield* DelegatedTaskStallWorker.makeSweep;
      yield* run();
    }).pipe(Effect.scoped, Effect.provide(layer));
    return {
      commands,
      wakes,
      sweep,
      layer,
      events,
      cancelled,
      at: (minutes: number) => TestClock.setTime(T0 + minutes * MIN),
      setEvaluation: (next: Partial<typeof evaluation>) => {
        evaluation = { ...evaluation, ...next };
      },
      setRow: (next: OrchestrationV2Subagent) => {
        row = next;
      },
      setParentWorkedAt: (minutes: number) => {
        parentWorkedAtMs = T0 + minutes * MIN;
      },
      setCancelFails: (next: boolean) => {
        cancelFails = next;
      },
      setParentThread: (next: object) => {
        parentThread = next;
      },
    };
  });

it.effect("wakes once per episode with backoff, caps at three, and cancels on resume", () =>
  Effect.gen(function* () {
    const h = yield* makeHarness(task);
    const id = (n: number) => `server:delegated-task-stall:${task.id}:${childRunId}:${n}`;

    yield* h.at(10);
    h.setEvaluation({ state: "active" });
    yield* h.sweep;
    assert.equal(h.wakes().length, 0);

    // Quiet at the threshold wakes once, and a repeat sweep does not wake again.
    h.setEvaluation({ state: "quiet" });
    yield* h.at(15);
    yield* h.sweep;
    yield* h.sweep;
    assert.deepEqual(
      h.wakes().map((command) => command.commandId),
      [id(1)],
    );
    const first = h.wakes()[0];
    assert.equal(
      first?.type === "message.dispatch" && first.dispatchMode.type,
      "queue_after_active",
    );
    assert.include(first?.type === "message.dispatch" ? first.text : "", "still compiling");

    assert.include(first?.type === "message.dispatch" ? first.text : "", "process is unconfirmed");
    assert.notInclude(first?.type === "message.dispatch" ? first.text : "", "running for");

    // The second wake waits 2x the threshold after the first, the third 4x.
    yield* h.at(44);
    yield* h.sweep;
    assert.equal(h.wakes().length, 1);
    yield* h.at(45);
    yield* h.sweep;
    assert.equal(h.wakes().length, 2);
    yield* h.at(104);
    yield* h.sweep;
    assert.equal(h.wakes().length, 2);
    yield* h.at(105);
    yield* h.sweep;
    assert.equal(h.wakes().length, 3);
    yield* h.at(600);
    yield* h.sweep;
    assert.equal(h.wakes().length, 3);

    // A child that resumes cancels the wake still queued, and never the task itself.
    h.setRow({
      ...task,
      activity: { state: "quiet", since: DateTime.makeUnsafe(T0) },
    } as OrchestrationV2Subagent);
    h.setEvaluation({ state: "active", lastProgressAtMs: T0 + 600 * MIN });
    yield* h.sweep;
    // The second and third wakes each replaced the one before.
    const cancels = h.commands.filter((command) => command.type === "queued-run.cancel");
    assert.equal(cancels.length, 3);
    assert.isFalse(
      h.commands.some((command) =>
        ["subagent.stop", "run.interrupt", "thread.stop"].includes(command.type),
      ),
    );
  }),
);

it.effect("wakes the parent of a quiet provider-native subagent", () =>
  Effect.gen(function* () {
    const native = {
      ...task,
      origin: "provider_native",
      startedAt: DateTime.makeUnsafe(T0),
    } as OrchestrationV2Subagent;
    const h = yield* makeHarness(native);
    // A native child never has a run of its own.
    h.setEvaluation({ childRunId: null });
    yield* h.at(15);
    yield* h.sweep;
    yield* h.sweep;
    assert.equal(h.wakes().length, 1);
    const wake = h.wakes()[0];
    assert.include(wake?.type === "message.dispatch" ? wake.text : "", "do not work on it");

    // The next wake waits until the one it replaces is off the queue.
    yield* h.at(45);
    h.setCancelFails(true);
    yield* h.sweep;
    assert.equal(h.wakes().length, 1);
    h.setCancelFails(false);
    yield* h.sweep;
    assert.equal(h.wakes().length, 2);
    assert.equal(h.commands.filter((command) => command.type === "queued-run.cancel").length, 1);

    // A native subagent cannot receive messages, so its own children wake nobody.
    const nested = yield* makeHarness(native);
    nested.setEvaluation({ childRunId: null });
    nested.setParentThread({
      creationSource: "provider",
      lineage: { relationshipToParent: "subagent" },
    });
    yield* nested.at(15);
    yield* nested.sweep;
    assert.equal(nested.wakes().length, 0);
  }),
);

it.effect("marks the parent for the user once it ignores a wake, until it works again", () =>
  Effect.gen(function* () {
    const h = yield* makeHarness(task);
    const marks = () =>
      h.commands.flatMap((command) =>
        command.type === "thread.activity.record" && command.threadId === parentId
          ? [command.workActivity.stuckSubagent?.since]
          : [],
      );
    const at = (minutes: number) => DateTime.formatIso(DateTime.makeUnsafe(T0 + minutes * MIN));
    h.setParentWorkedAt(0);
    yield* h.at(15);
    yield* h.sweep;
    yield* h.at(29);
    yield* h.sweep;
    assert.equal(h.wakes().length, 1);
    assert.isTrue(marks().every((since) => since === undefined));

    yield* h.at(30);
    yield* h.sweep;
    assert.equal(marks().at(-1), at(30));

    h.setParentWorkedAt(31);
    yield* h.at(32);
    yield* h.sweep;
    assert.isUndefined(marks().at(-1));

    // Still marked after the last wake, so a parent that stalls again asks again.
    yield* h.at(200);
    yield* h.sweep;
    yield* h.sweep;
    assert.equal(marks().at(-1), at(46));
  }),
);

it.effect("cancels a queued wake when the task settles", () =>
  Effect.gen(function* () {
    const h = yield* makeHarness(task);
    h.setEvaluation({ evidence: { kind: "unknown" } });
    yield* h.at(15);
    yield* h.sweep;
    assert.equal(h.wakes().length, 1);
    const wake = h.wakes()[0];
    const text = wake?.type === "message.dispatch" ? wake.text : "";
    assert.include(text, "No running command");
    assert.notInclude(text, "still compiling");

    yield* Effect.gen(function* () {
      yield* DelegatedTaskStallWorker.makeSweep;
      yield* Queue.offer(h.events, {
        type: "subagent.updated",
        payload: { ...task, status: "cancelled" },
      } as OrchestrationV2DomainEvent);
      yield* Deferred.await(h.cancelled);
    }).pipe(Effect.scoped, Effect.provide(h.layer));

    assert.equal(h.commands.filter((command) => command.type === "queued-run.cancel").length, 1);
  }),
);

it.effect("a live process is evidence of a command, not of forward progress", () =>
  Effect.gen(function* () {
    const h = yield* makeHarness(task);
    yield* h.at(30);
    h.setEvaluation({
      label: "build --target private-argument",
      evidence: {
        kind: "command_process",
        firstSeenAt: DateTime.formatIso(DateTime.makeUnsafe(T0)),
        sampledAt: DateTime.formatIso(DateTime.makeUnsafe(T0 + 30 * MIN)),
      },
    });
    yield* h.sweep;
    const wake = h.wakes()[0];
    const text = wake?.type === "message.dispatch" ? wake.text : "";
    assert.include(text, "process was observed");
    assert.notInclude(text, "private-argument");
    assert.notInclude(text, "still compiling");
    assert.include(text, "30 minutes");
    assert.notInclude(text, "process is unconfirmed");
    const record = h.commands.find((command) => command.type === "subagent.activity.record");
    assert.equal(record?.activity.evidence?.kind, "command_process");
  }),
);

it.effect("samples regular and runless native threads once without sharing arguments", () =>
  Effect.gen(function* () {
    yield* TestClock.setTime(T0 + 30 * MIN);
    const startedAt = DateTime.makeUnsafe(T0);
    const regular = {
      id: parentId,
      activeRunId: RunId.make("regular"),
      activityRunStatus: "running",
      activityRunStartedAt: startedAt,
      updatedAt: startedAt,
      pendingRuntimeRequest: null,
      creationSource: "user",
      lineage: { relationshipToParent: null },
    } as unknown as OrchestrationV2ThreadShell;
    const native = {
      ...regular,
      id: task.childThreadId!,
      activeRunId: null,
      creationSource: "provider",
      lineage: { relationshipToParent: "subagent", parentThreadId: parentId },
    } as OrchestrationV2ThreadShell;
    const item = {
      id: TurnItemId.make("native-command"),
      type: "command_execution",
      status: "running",
      startedAt,
      updatedAt: startedAt,
      input: "build --private",
      runId: null,
    };
    const commands: Array<OrchestrationV2ServerCommand> = [];
    const observed: string[] = [];
    const parentReads: string[] = [];
    const services = Layer.mergeAll(
      ServerSettings.layerTest(),
      Layer.mock(CommandOutputHub.CommandOutputHub)({ latestOutput: () => Effect.undefined }),
      Layer.mock(DelegatedTaskProcessEvidence.DelegatedTaskProcessEvidence)({
        observe: (id, atMs) =>
          Effect.sync(() => {
            observed.push(id);
            return id === regular.id
              ? {
                  atMs,
                  progressAtMs: undefined,
                  command: { label: "run --private", sinceMs: T0 },
                }
              : undefined;
          }),
      }),
      Layer.mock(ProjectionStore.ProjectionStoreV2)({
        listOpenDelegatedTasks: () =>
          Effect.succeed([{ ...task, origin: "provider_native" as const, startedAt }]),
        getShellSnapshot: () =>
          Effect.succeed({
            threads: [
              regular,
              native,
              { ...regular, id: ThreadId.make("queued"), activityRunStatus: null },
            ],
            archivedThreads: [],
          } as never),
        // The parent is gone, so this sweep only records.
        findThread: (id) =>
          Effect.sync(() => {
            parentReads.push(id);
            return null;
          }),
        getThreadRecords: (id) =>
          Effect.succeed({ subagents: [], turnItems: id === native.id ? [item] : [] } as never),
      }),
      Layer.mock(Orchestrator.OrchestratorV2)({
        streamDomainEvents: Stream.never,
        dispatch: (command) =>
          Effect.sync(() => {
            commands.push(command);
            return { sequence: 0 } as never;
          }),
      }),
    );
    yield* Effect.gen(function* () {
      const sweep = yield* DelegatedTaskStallWorker.makeSweep;
      yield* sweep();
    }).pipe(
      Effect.scoped,
      Effect.provide(DelegatedTaskActivity.layer.pipe(Layer.provideMerge(services))),
    );
    assert.sameMembers(observed, [regular.id, native.id]);
    assert.deepEqual(parentReads, [parentId]);
    const records = commands.filter((command) => command.type === "thread.activity.record");
    assert.equal(records.length, 2);
    const parent = records.find((record) => record.threadId === parentId)?.workActivity;
    assert.equal(parent?.state, "quiet");
    assert.equal(parent?.evidence.kind, "command_process");
    assert.equal(parent?.lastProgressAt, DateTime.formatIso(startedAt));
    const child = records.find((record) => record.threadId === native.id)?.workActivity;
    assert.equal(child?.runId, null);
    assert.equal(child?.evidence.kind, "command_record");
    assert.equal(
      commands.find((command) => command.type === "subagent.activity.record")?.activity.evidence
        ?.kind,
      "command_record",
    );
    assert.notInclude(JSON.stringify(commands), "--private");
    assert.isFalse(commands.some((command) => command.type === "message.dispatch"));
  }),
);
