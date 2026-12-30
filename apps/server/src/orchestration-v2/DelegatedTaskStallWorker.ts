import { CommandId, MessageId, type ThreadId } from "@t3tools/contracts/baseSchemas";
import {
  isProviderNativeSubagentThread,
  type OrchestrationV2DomainEvent,
  type OrchestrationV2Subagent,
  type OrchestrationV2ThreadShell,
} from "@t3tools/contracts/orchestrationV2";
import { reportLabel } from "@t3tools/provider-core/server/notification";
import { routineSpan } from "@t3tools/shared/observability";
import * as DateTime from "effect/DateTime";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Stream from "effect/Stream";

import * as DueHint from "../scheduling/DueHint.ts";
import * as Scheduler from "../scheduling/Scheduler.ts";
import { forkParked } from "../serverActivation.ts";
import * as ServerSettings from "../serverSettings.ts";
import * as CommandOutputHub from "./CommandOutputHub.ts";
import * as DelegatedTaskActivity from "./DelegatedTaskActivity.ts";
import * as DelegatedTaskProcessEvidence from "./DelegatedTaskProcessEvidence.ts";
import * as Orchestrator from "./Orchestrator.ts";
import * as ProjectionStore from "./ProjectionStore.ts";

/** Wakes per child run, or per start of a provider-native child; later ones back off to 2x then 4x the threshold after the previous. */
const MAX_STALL_WAKES = 3;
// The row records activity on a transition, and progress at most this often while active.
const ACTIVITY_REFRESH_MS = 60_000;

const wakeKey = (task: OrchestrationV2Subagent, scope: string, episode: number) =>
  `${task.id}:${scope}:${episode}`;
const stallWakeMessageId = (task: OrchestrationV2Subagent, scope: string, n: number) =>
  MessageId.make(`message:delegated-task-stall:${wakeKey(task, scope, n)}`);
const stallWakePrefix = (taskId: string) => `message:delegated-task-stall:${taskId}:`;

// A provider-native child has no run of its own, so each start is its own set of wakes.
const wakeScope = (
  task: OrchestrationV2Subagent,
  evaluation: DelegatedTaskActivity.DelegatedTaskEvaluation,
) =>
  task.origin === "app_owned"
    ? evaluation.childRunId
    : `native-${task.startedAt === null ? 0 : DateTime.toEpochMillis(task.startedAt)}`;

type StuckSubagent = NonNullable<
  NonNullable<OrchestrationV2ThreadShell["workActivity"]>["stuckSubagent"]
>;

const minutes = (ms: number) => Math.max(1, Math.round(ms / 60_000));

function stallWakeText(
  task: OrchestrationV2Subagent,
  evaluation: DelegatedTaskActivity.DelegatedTaskEvaluation,
  nowMs: number,
): string {
  const title = task.title?.trim() || reportLabel(task.prompt) || task.id;
  const lines = [
    `Delegated task "${title}" (${task.id}) has shown no output or events since ${DateTime.formatIso(DateTime.makeUnsafe(evaluation.lastProgressAtMs))} (about ${minutes(nowMs - evaluation.lastProgressAtMs)} minutes). Its child thread is ${task.childThreadId}.`,
  ];
  if (evaluation.progressSource !== undefined) {
    lines.push(
      `Last recorded activity came from ${evaluation.progressSource.replaceAll("_", " ")}.`,
    );
  }
  const { evidence, label } = evaluation;
  switch (evidence.kind) {
    case "command_process":
      // The sampled command line may contain private arguments. Wakes enter the parent conversation.
      lines.push(
        `A command process was observed at ${evidence.sampledAt}, first seen about ${minutes(nowMs - Date.parse(evidence.firstSeenAt))} minutes ago. It may be waiting on I/O. Process presence alone does not prove progress.`,
      );
      break;
    case "command_record":
      lines.push(`The provider lists a command, but its process is unconfirmed: ${label}.`);
      if (evaluation.outputTail !== undefined) lines.push(`Last output:\n${evaluation.outputTail}`);
      break;
    case "dependency":
      lines.push(
        `Waiting on ${evaluation.reason === "child_task" ? "a subtask" : "a background task"}: ${label}.`,
      );
      break;
    case "stop_unresponsive":
      lines.push(`The provider did not acknowledge Stop by ${evidence.detectedAt}.`);
      break;
    case "progress":
    case "unknown":
      lines.push(
        "The turn is still open. No running command, background work, or pending input was observed. The provider's current state is unknown.",
      );
      break;
  }
  lines.push(
    task.origin === "provider_native"
      ? "Nothing was cancelled or interrupted, and the subagent may still finish on its own. It is your provider's own subagent, so task_status, task_cancel and t3_thread_send do not work on it. Read it with t3_thread_read. If it is stuck, stop it with your own subagent tools if they allow it, continue its work yourself, or tell the user it is stuck. Elapsed time alone is not a reason to stop it."
      : "Nothing was cancelled or interrupted, and the task may still finish on its own. Inspect it with task_status or t3_thread_read, message the child with t3_thread_send, cancel it with task_cancel only if inspection shows it is stuck, or ask the user how to proceed. Elapsed time alone is not a reason to cancel.",
  );
  return lines.join("\n");
}

const sameActivity = (
  previous: OrchestrationV2Subagent["activity"] | OrchestrationV2ThreadShell["workActivity"],
  next: DelegatedTaskActivity.DelegatedTaskActivityResult,
) =>
  previous?.state === next.state &&
  previous.evidence?.kind === next.evidence.kind &&
  (next.evidence.kind !== "command_process" ||
    (previous.evidence.kind === "command_process" &&
      previous.evidence.firstSeenAt === next.evidence.firstSeenAt &&
      Date.parse(next.evidence.sampledAt) - Date.parse(previous.evidence.sampledAt) <
        ACTIVITY_REFRESH_MS)) &&
  (next.evidence.kind !== "stop_unresponsive" ||
    (previous.evidence.kind === "stop_unresponsive" &&
      previous.evidence.detectedAt === next.evidence.detectedAt)) &&
  previous.reason === next.reason;

interface SweepState {
  readonly observed: Array<{
    readonly thread: OrchestrationV2ThreadShell;
    readonly evaluation: DelegatedTaskActivity.DelegatedTaskEvaluation;
  }>;
  /** The longest-ignored stuck child of each parent. */
  readonly stuck: Map<ThreadId, StuckSubagent>;
}

export const makeSweep = Effect.gen(function* () {
  const projections = yield* ProjectionStore.ProjectionStoreV2;
  const orchestrator = yield* Orchestrator.OrchestratorV2;
  const settings = yield* ServerSettings.ServerSettingsService;
  const activity = yield* DelegatedTaskActivity.DelegatedTaskActivity;
  const outputs = yield* CommandOutputHub.CommandOutputHub;
  const due = DueHint.make();

  const cancelQueuedWakes = Effect.fnUntraced(function* (parentThreadId: ThreadId, taskId: string) {
    const { runs } = yield* projections.getThreadRecords(parentThreadId, ["runs"], {
      runStatuses: ["queued"],
    });
    const prefix = stallWakePrefix(taskId);
    for (const run of runs) {
      if (run.status !== "queued" || !run.userMessageId?.startsWith(prefix)) continue;
      yield* orchestrator.dispatch({
        type: "queued-run.cancel",
        commandId: CommandId.make(`server:delegated-task-stall-cancel:${run.userMessageId}`),
        threadId: parentThreadId,
        runId: run.id,
      });
    }
  });

  yield* forkParked(
    Stream.runForEach(orchestrator.streamDomainEvents, (event: OrchestrationV2DomainEvent) => {
      if (event.cleanup === true) return Effect.void;
      if (event.type !== "subagent.updated") {
        if (
          event.type === "run.created" ||
          event.type === "run.updated" ||
          event.type === "runtime-request.updated" ||
          (event.type === "node.updated" &&
            event.payload.kind === "root_turn" &&
            event.payload.runId === null) ||
          (event.type === "turn-item.updated" &&
            (event.payload.type === "command_execution" ||
              event.payload.type === "run_interrupt_request" ||
              event.payload.type === "run_interrupt_result"))
        )
          return due.invalidate;
        return Effect.void;
      }
      const task = event.payload;
      // A settled task cannot be nudged, so a wake still queued for it is stale.
      const settled = ["completed", "failed", "cancelled", "interrupted"].includes(task.status);
      return (
        settled
          ? cancelQueuedWakes(task.threadId, task.id).pipe(
              Effect.catchCause((cause) =>
                Effect.logWarning("cancelling a stale delegated task stall wake failed", {
                  taskId: task.id,
                  cause,
                }),
              ),
            )
          : Effect.void
      ).pipe(Effect.andThen(due.invalidate));
    }),
  );
  yield* forkParked(Stream.runForEach(settings.streamChanges, () => due.invalidate));

  const recordThread = Effect.fnUntraced(function* (
    thread: OrchestrationV2ThreadShell,
    evaluation: DelegatedTaskActivity.DelegatedTaskEvaluation,
    nowMs: number,
    stuckSubagent: StuckSubagent | undefined,
  ) {
    const previous = thread.workActivity;
    if (
      thread.activityRunStatus == null ||
      (previous !== undefined &&
        sameActivity(previous, evaluation) &&
        previous.stuckSubagent?.subagentId === stuckSubagent?.subagentId &&
        previous.stuckSubagent?.since === stuckSubagent?.since &&
        evaluation.lastProgressAtMs - Date.parse(previous.lastProgressAt) < ACTIVITY_REFRESH_MS)
    )
      return;
    yield* orchestrator.dispatch({
      type: "thread.activity.record",
      commandId: CommandId.make(`server:thread-activity:${thread.id}:${nowMs}`),
      threadId: thread.id,
      workActivity: {
        runId: thread.activeRunId,
        startedAt:
          thread.activityRunStartedAt == null
            ? null
            : DateTime.formatIso(thread.activityRunStartedAt),
        state: evaluation.state,
        reason: evaluation.reason,
        evidence: evaluation.evidence,
        progressSource: evaluation.progressSource,
        since: DateTime.formatIso(DateTime.makeUnsafe(evaluation.sinceMs)),
        lastProgressAt: DateTime.formatIso(DateTime.makeUnsafe(evaluation.lastProgressAtMs)),
        ...(stuckSubagent === undefined ? {} : { stuckSubagent }),
      },
    });
  });

  /** When a parent that was told of a quiet child and does no work of its own needs the user. */
  const ignoredSinceMs = Effect.fnUntraced(function* (
    parentThreadId: ThreadId,
    toldAtMs: number,
    threshold: number,
  ) {
    const { run } = yield* projections.getRunningTurnContext(parentThreadId);
    // An idle parent starts a turn for the wake, so it is never the one that is blocked.
    if (run === undefined) return Infinity;
    const own = yield* projections.getRunOwnActivity(parentThreadId, run.id);
    const output = yield* outputs.latestOutput(parentThreadId, 0);
    const lastWorkMs = Math.max(
      DateTime.toEpochMillis(own.lastWorkAt ?? run.startedAt ?? run.requestedAt),
      output?.atMs ?? 0,
    );
    return Math.max(toldAtMs, lastWorkMs) + threshold;
  });

  const sweepThread = Effect.fnUntraced(function* (
    threadId: ThreadId,
    shell: OrchestrationV2ThreadShell | undefined,
    nowMs: number,
    sweep: SweepState,
    task?: OrchestrationV2Subagent,
  ) {
    // A delegate may still have background work after its foreground run ends.
    const thread = shell ?? (yield* projections.getThreadShell(threadId));
    if (thread === null) return { acted: false, dueAtMs: Infinity };
    const evaluation = yield* activity.evaluate(thread, task);
    if (evaluation === undefined) return { acted: false, dueAtMs: Infinity };
    sweep.observed.push({ thread, evaluation });
    const nextBoundary =
      evaluation.thresholdMs === null ||
      evaluation.state === "quiet" ||
      evaluation.reason === "approval" ||
      evaluation.reason === "question"
        ? Infinity
        : evaluation.lastProgressAtMs + evaluation.thresholdMs;
    if (task === undefined) return { acted: false, dueAtMs: nextBoundary };
    const rowProgressMs =
      task.lastProgressAt === undefined ? undefined : DateTime.toEpochMillis(task.lastProgressAt);
    let acted = false;
    const taskLabel = task.origin === "app_owned" ? evaluation.label : undefined;
    const changed = !sameActivity(task.activity, evaluation) || task.activity?.label !== taskLabel;
    const moved = evaluation.lastProgressAtMs - (rowProgressMs ?? 0) >= ACTIVITY_REFRESH_MS;
    if (changed || moved) {
      acted = true;
      yield* orchestrator.dispatch({
        type: "subagent.activity.record",
        commandId: CommandId.make(`server:delegated-task-activity:${task.id}:${nowMs}`),
        threadId: task.threadId,
        subagentId: task.id,
        lastProgressAt: DateTime.makeUnsafe(evaluation.lastProgressAtMs),
        activity: {
          state: evaluation.state,
          evidence: evaluation.evidence,
          progressSource: evaluation.progressSource,
          ...(evaluation.reason === undefined ? {} : { reason: evaluation.reason }),
          ...(taskLabel === undefined ? {} : { label: taskLabel }),
          since: DateTime.makeUnsafe(evaluation.sinceMs),
        },
      });
    }

    if (task.activity?.state === "quiet" && evaluation.state !== "quiet") {
      acted = true;
      yield* cancelQueuedWakes(task.threadId, task.id);
    }

    const threshold = evaluation.thresholdMs;
    if (threshold === null) return { acted, dueAtMs: Infinity };
    // The next possible change is the quiet boundary; quiet tasks wait for their next wake.
    let dueAtMs = nextBoundary;
    const scope = wakeScope(task, evaluation);
    if (evaluation.state !== "quiet" || !evaluation.open || scope === null) {
      return { acted, dueAtMs };
    }
    const parent = yield* projections.findThread(task.threadId);
    if (
      parent === null ||
      parent.archivedAt !== null ||
      parent.deletedAt !== null ||
      isProviderNativeSubagentThread(parent)
    ) {
      return { acted, dueAtMs: Infinity };
    }
    const ids = Array.from({ length: MAX_STALL_WAKES }, (_, index) =>
      stallWakeMessageId(task, scope, index + 1),
    );
    const existing = yield* projections.getMessagesById(task.threadId, ids);
    const delivered = ids.filter((id) => existing.has(id)).length;
    const told = existing.get(ids[0]!);
    if (told !== undefined) {
      const sinceMs = yield* ignoredSinceMs(
        task.threadId,
        DateTime.toEpochMillis(told.createdAt),
        threshold,
      );
      const earlier = sweep.stuck.get(task.threadId);
      if (sinceMs <= nowMs && (earlier === undefined || sinceMs < Date.parse(earlier.since))) {
        sweep.stuck.set(task.threadId, {
          subagentId: task.id,
          childThreadId: threadId,
          title: task.title?.trim() || reportLabel(task.prompt) || task.id,
          since: DateTime.formatIso(DateTime.makeUnsafe(sinceMs)),
        });
      }
    }
    if (delivered >= MAX_STALL_WAKES) return { acted, dueAtMs: Infinity };
    const episode = delivered + 1;
    const previous = delivered === 0 ? undefined : existing.get(ids[delivered - 1]!);
    dueAtMs =
      previous === undefined
        ? evaluation.lastProgressAtMs + threshold
        : Math.max(
            evaluation.lastProgressAtMs + threshold,
            DateTime.toEpochMillis(previous.createdAt) + threshold * 2 ** (episode - 1),
          );
    if (dueAtMs > nowMs) return { acted, dueAtMs };

    const label = reportLabel(task.title?.trim() || task.prompt);
    // This wake replaces any earlier one still queued. Cancelling first means a failure here is
    // retried by the next sweep, since this episode is not sent yet.
    if (episode > 1) yield* cancelQueuedWakes(task.threadId, task.id);
    yield* orchestrator.dispatch({
      type: "message.dispatch",
      commandId: CommandId.make(`server:delegated-task-stall:${wakeKey(task, scope, episode)}`),
      threadId: task.threadId,
      messageId: ids[episode - 1]!,
      text: stallWakeText(task, evaluation, nowMs),
      notification: {
        source: {
          kind: "delegated_task",
          taskIds: [task.id],
          childThreadId: task.childThreadId!,
        },
        outcome: "updated",
        summary: `Delegated task${label === undefined ? "" : ` "${label}"`} has gone quiet`,
      },
      attachments: [],
      dispatchMode: { type: "queue_after_active" },
      createdBy: "agent",
      creationSource: "server",
    });
    return { acted: true, dueAtMs: Infinity };
  });

  return Effect.fn("DelegatedTaskStallWorker.sweep", { attributes: routineSpan })(function* () {
    const nowMs = yield* Effect.map(DateTime.now, DateTime.toEpochMillis);
    if (yield* due.isIdle(nowMs)) return;
    const readVersion = yield* due.version;
    const open = yield* projections
      .listOpenDelegatedTasks()
      .pipe(
        Effect.catch((error) =>
          Effect.logWarning("listing active subagents failed", { error }).pipe(
            Effect.as(undefined),
          ),
        ),
      );
    const snapshot = yield* projections
      .getShellSnapshot({ activityCandidatesOnly: true })
      .pipe(
        Effect.catch((cause) =>
          Effect.logWarning("listing active threads failed", { cause }).pipe(Effect.as(undefined)),
        ),
      );
    const live = new Map<ThreadId, OrchestrationV2ThreadShell>();
    if (snapshot !== undefined) {
      for (const thread of [...snapshot.threads, ...snapshot.archivedThreads]) {
        if (thread.activityRunStatus != null) live.set(thread.id, thread);
      }
    }
    const state: SweepState = { observed: [], stuck: new Map() };
    let acted = snapshot === undefined || open === undefined;
    let dueAtMs = open?.length === 0 && live.size === 0 ? Infinity : nowMs + ACTIVITY_REFRESH_MS;
    const inspect = Effect.fnUntraced(function* (id: ThreadId, task?: OrchestrationV2Subagent) {
      const result = yield* sweepThread(id, live.get(id), nowMs, state, task).pipe(
        Effect.catchCause((cause) =>
          Effect.logWarning("checking thread activity failed", { threadId: id, cause }).pipe(
            Effect.as({ acted: true, dueAtMs: Infinity }),
          ),
        ),
      );
      acted ||= result.acted;
      dueAtMs = Math.min(dueAtMs, result.dueAtMs);
    });
    for (const task of open ?? []) {
      if (task.childThreadId === null) continue;
      yield* inspect(task.childThreadId, task);
      live.delete(task.childThreadId);
    }
    for (const id of live.keys()) yield* inspect(id);
    // A parent's record waits until every child was read, because a stuck child marks its parent.
    for (const { thread, evaluation } of state.observed) {
      yield* recordThread(thread, evaluation, nowMs, state.stuck.get(thread.id)).pipe(
        Effect.catchCause((cause) =>
          Effect.logWarning("recording thread activity failed", { threadId: thread.id, cause }),
        ),
      );
    }
    // A sweep that acted, or failed to, re-checks on the next tick.
    if (acted) return;
    yield* due.record(readVersion, dueAtMs, nowMs);
  });
});

export const layer = Layer.effectDiscard(
  Effect.gen(function* () {
    const sweep = yield* makeSweep;
    const scheduler = yield* Scheduler.Scheduler;
    yield* scheduler.register("delegated-task-stall", sweep());
  }),
).pipe(
  Layer.provide(
    DelegatedTaskActivity.layer.pipe(Layer.provide(DelegatedTaskProcessEvidence.layer)),
  ),
);
