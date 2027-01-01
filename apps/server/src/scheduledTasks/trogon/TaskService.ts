/**
 * Timed tasks while the task service keeps them. Webhook tasks stay with the local service, which
 * this wraps. Nothing here caches a task: every read asks the service, and fails when it cannot.
 * Follows trogonai's docs/how-to/run-t3code-tasks.md.
 */
import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { anyPack, type Any } from "@bufbuild/protobuf/wkt";
import {
  CommandId,
  MessageId,
  ProjectId,
  ScheduledTaskId,
  ThreadId,
} from "@t3tools/contracts/baseSchemas";
import { managedRuntimeModeDenial } from "@t3tools/contracts/managedPolicy";
import {
  ScheduledTaskError,
  scheduledTaskEffectiveSendMode,
  scheduledTaskThreadMode,
  type ScheduledTask,
  type ScheduledTaskClockStatus,
  type ScheduledTaskListResult,
  type ScheduledTaskUpsertInput,
} from "@t3tools/contracts/scheduledTask";
import { SecretResolver } from "@t3tools/secret-provider-core/server/SecretResolver";
import { isSlashCommand } from "@t3tools/shared/composerTrigger";
import { latestRootProviderFailure } from "@t3tools/shared/orchestrationV2ThreadError";
import * as Clock from "effect/Clock";
import * as SecureRandom from "effect/crypto/SecureRandom";
import * as DateTime from "effect/DateTime";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as PubSub from "effect/PubSub";
import * as Schema from "effect/Schema";
import * as Schedule from "effect/Schedule";
import * as Stream from "effect/Stream";
import * as SubscriptionRef from "effect/SubscriptionRef";
import * as SqlClient from "effect/sql/SqlClient";

import { BindTaskThreadSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/bind_task_thread_pb.ts";
import { DisableTaskSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/disable_task_pb.ts";
import { EnableTaskSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/enable_task_pb.ts";
import { FinishTaskRunSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/finish_task_run_pb.ts";
import { RemoveTaskSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/remove_task_pb.ts";
import { RunOutcome } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/run_outcome_pb.ts";
import { SkipTaskOccurrenceSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/skip_task_occurrence_pb.ts";
import { StartTaskRunSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/start_task_run_pb.ts";
import { UpdateTaskSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/update_task_pb.ts";
import type { TaskSummary } from "../../_generated/proto/trogonai/t3code/tasks/queries/v1alpha1/task_summary_pb.ts";
import type { TaskView } from "../../_generated/proto/trogonai/t3code/tasks/queries/v1alpha1/task_view_pb.ts";
import * as ThreadManagementService from "../../orchestration-v2/ThreadManagementService.ts";
import * as ManagedPolicy from "../../policy/ManagedPolicy.ts";
import { forkParked } from "../../serverActivation.ts";
import { CATCHUP_WINDOW_MS } from "../Schedule.ts";
import * as Local from "../ScheduledTaskService.ts";
import * as Occurrence from "./Occurrence.ts";
import { TaskBroker } from "./TaskBroker.ts";
import * as Codec from "./TaskCodec.ts";
import { importLocalTasks } from "./TaskImport.ts";
import { encodeCommand, type Answer, type TaskRef, type TaskWire } from "./TaskWire.ts";
import * as Transport from "./Transport.ts";

type TrogonStatus = Extract<ScheduledTaskClockStatus, { readonly kind: "trogon" }>;

export const UNREACHABLE =
  "The task service is unreachable. Try again when the connection is back.";

const RETRY_MS = 5_000;
// Re-reading credentials can prompt a secret provider unlock, so repeated failures back off.
const MAX_CREDENTIAL_RETRY_MS = 5 * 60_000;
const PROBE_MS = 10_000;
const MAX_ERROR_LENGTH = 1_000;

const encodeScheduleId = Schema.encodeSync(Occurrence.ScheduleId);

const taskError = (message: string, input?: { taskId?: ScheduledTaskId; cause?: unknown }) =>
  new ScheduledTaskError({
    message,
    ...(input?.taskId === undefined ? {} : { taskId: input.taskId }),
    ...(input?.cause === undefined ? {} : { cause: input.cause }),
  });
const unreachable = () => taskError(UNREACHABLE);
const notFound = (taskId: ScheduledTaskId) => taskError("Schedule task not found.", { taskId });

const taskRef = (id: string): TaskRef => ({
  case: id.startsWith("tsk_") ? "taskId" : "taskKey",
  value: id,
});
const idOf = (view: TaskView | TaskSummary) => ScheduledTaskId.make(view.identity!.id);
const messageIdOf = (runId: string) => MessageId.make(`scheduled-task-message:${runId}`);
const commandIdOf = (runId: string) => CommandId.make(`scheduled-task:${runId}`);

const taskIdFromSubject = (subject: string) => {
  const token = subject.slice(subject.lastIndexOf(".") + 1);
  return /^[0-9a-f]{32}$/.test(token)
    ? `tsk_${token.replace(/^(.{8})(.{4})(.{4})(.{4})/, "$1-$2-$3-$4-")}`
    : undefined;
};

type Outcome = { readonly error?: string };

type Link = {
  readonly wire: TaskWire;
  /** Ends the session, so that a new one reconnects. */
  readonly broken: Deferred.Deferred<void>;
};

type Pending = {
  readonly subject: string;
  readonly sequence: bigint;
  readonly runId: string;
  start?: Uint8Array;
  skip?: Uint8Array;
  /** Why an accepted run must be finished as failed without launching. */
  failure?: string;
};

const make = Effect.gen(function* () {
  const local = yield* Local.ScheduledTaskService;
  const config = yield* Transport.readConfig;
  if (!config) return local;
  const launch = yield* Local.ScheduledTaskLaunch;
  const sql = yield* SqlClient.SqlClient;
  const random = yield* SecureRandom.SecureRandom;
  const secrets = yield* SecretResolver;
  const broker = yield* TaskBroker;
  const threads = yield* ThreadManagementService.ThreadManagementService;
  const managedPolicy = yield* ManagedPolicy.ManagedPolicy;
  const scope = yield* Effect.scope;
  const changes = yield* PubSub.sliding<void>(1);
  const status = yield* SubscriptionRef.make<TrogonStatus>({
    kind: "trogon",
    owner: config.owner,
    configuration: yield* Transport.readStatusConfiguration,
    connection: "connecting",
    unconfirmedTimers: 0,
    unboundTasks: 0,
  });
  /** Set once connected. Only finishing and binding may use it before `ready`. */
  let connected: Link | undefined;
  /** Set once local tasks are imported and interrupted runs are finished. */
  let ready: Link | undefined;
  let imported = false;
  let recovered = false;
  /** Runs this process started, which recovery must leave alone. */
  const ownRuns = new Set<string>();
  const pending = new Map<string, Pending>();

  const changed = PubSub.publish(changes, undefined).pipe(Effect.asVoid);
  const patch = (change: (current: TrogonStatus) => TrogonStatus) =>
    SubscriptionRef.update(status, change);
  const uuid = random
    .uuidV4()
    .pipe(Effect.mapError((cause) => taskError("Could not generate an id.", { cause })));
  const newRunId = random.uuidV7().pipe(
    Effect.map((value) => `run_${value}`),
    Effect.mapError((cause) => taskError("Could not generate a run id.", { cause })),
  );
  const nowIso = Effect.map(Clock.currentTimeMillis, (ms) =>
    DateTime.formatIso(DateTime.makeUnsafe(ms)),
  );

  const broken = (link: Link) =>
    Effect.suspend(() => {
      if (connected === link) {
        connected = undefined;
        ready = undefined;
      }
      return Deferred.succeed(link.broken, undefined);
    });

  const linked = Effect.suspend(() => (ready ? Effect.succeed(ready) : Effect.fail(unreachable())));

  const ask = <A>(link: Link, request: (wire: TaskWire) => Promise<A>) =>
    Effect.tryPromise({ try: () => request(link.wire), catch: unreachable }).pipe(
      Effect.tapError(() => broken(link)),
    );

  const command = (any: Any, commandId: string, expectedRevision?: bigint) =>
    encodeCommand({
      command: any,
      commandId,
      ...(expectedRevision === undefined ? {} : { expectedRevision }),
    });
  const freshCommand = (any: Any, expectedRevision?: bigint) =>
    Effect.map(uuid, (commandId) => command(any, commandId, expectedRevision));

  /** A command a user is waiting for: a lost reply is retried with the same bytes, briefly. */
  const decide = Effect.fnUntraced(function* (link: Link, bytes: Uint8Array) {
    let answer: Answer = { _tag: "Unknown", unreachable: true };
    for (let attempt = 0; attempt < 2 && answer._tag === "Unknown"; attempt++) {
      answer = yield* Effect.promise(() => link.wire.decide(bytes));
    }
    if (answer._tag === "Unknown" && answer.unreachable) yield* broken(link);
    else yield* changed;
    return answer;
  });

  /** Resends a command until the service answers it, for as long as this process lives. */
  const settle: (bytes: Uint8Array) => Effect.Effect<Answer> = Effect.fnUntraced(function* (bytes) {
    while (true) {
      const link = connected;
      if (link) {
        const answer = yield* Effect.promise(() => link.wire.decide(bytes));
        if (answer._tag !== "Unknown") {
          yield* changed;
          return answer;
        }
        if (answer.unreachable) yield* broken(link);
      }
      yield* Effect.sleep(RETRY_MS);
    }
  });

  const accept = (answer: Answer, taskId?: ScheduledTaskId, ...done: ReadonlyArray<string>) =>
    answer._tag === "Accepted" || (answer._tag === "Refused" && done.includes(answer.reason))
      ? Effect.void
      : answer._tag === "Unknown"
        ? Effect.fail(unreachable())
        : Effect.fail(
            taskError(
              answer.reason === "TASK_NOT_FOUND" || answer.reason === "TASK_REMOVED"
                ? "Schedule task not found."
                : `The task service refused: ${answer.reason}`,
              taskId === undefined ? {} : { taskId },
            ),
          );

  /** The thread and message a run launched, found from the run id alone. */
  const launched = Effect.fnUntraced(function* (view: TaskView, runId: string) {
    const [receipt] = yield* sql<{ aggregate_id: string }>`
      SELECT aggregate_id FROM orchestration_command_receipts
      WHERE command_id = ${commandIdOf(runId)} AND status = 'accepted'
        AND command_type = 'thread.create'`;
    const id = receipt?.aggregate_id ?? view.definition!.threadId;
    if (!id) return null;
    const threadId = ThreadId.make(id);
    const shell = yield* threads.getThreadShell(threadId);
    if (shell === null || shell.deletedAt != null) return null;
    const thread = { projectId: shell.projectId, threadId };
    const messageId = messageIdOf(runId);
    const { messages } = yield* threads.getProjectThreadRecords(thread, ["messages"], {
      messageIds: [messageId],
    });
    const message = messages.find((candidate) => candidate.id === messageId);
    if (!message) return null;
    if (message.runId == null) return { threadId, queued: false, held: false };
    const { runs } = yield* threads.getProjectThreadRecords(thread, ["runs"], {
      runIds: [message.runId],
    });
    const run = runs.find((candidate) => candidate.id === message.runId);
    return { threadId, queued: run?.status === "queued", held: run?.queueHeld === true };
  });

  const taskOf = Effect.fnUntraced(function* (view: TaskView) {
    const id = idOf(view);
    const definition = view.definition!;
    const unreadable = (cause: unknown) =>
      taskError("Could not read a task from the task service.", { taskId: id, cause });
    const settings = yield* Codec.decodeLaunch(definition.launch).pipe(Effect.mapError(unreadable));
    const schedule = yield* Effect.try({
      try: () => Codec.scheduleOf(definition.trigger!),
      catch: unreadable,
    });
    const { gateScript, createdFrom, ...rest } = settings;
    const last = view.activeRun ?? view.lastRun;
    const task: ScheduledTask = {
      ...rest,
      ...(gateScript === undefined ? {} : { gateScript }),
      ...(createdFrom === undefined ? {} : { createdFrom }),
      id,
      key: ScheduledTaskId.make(view.identity!.key),
      title: definition.title,
      prompt: definition.prompt,
      projectId: ProjectId.make(definition.projectId),
      threadId: definition.threadId ? ThreadId.make(definition.threadId) : null,
      schedule,
      enabled: view.enabled,
      nextRunAt: null,
      lastRunAt: last?.startedAt ? Codec.instant(last.startedAt) : null,
      lastRunStatus:
        view.lastRun === undefined
          ? "never"
          : view.lastRun.outcome === RunOutcome.SUCCEEDED
            ? "succeeded"
            : "failed",
      lastRunError: view.lastRun?.error || null,
      runCount: Number(view.runCount),
    };
    return task;
  });

  /** The task as clients see it, with what only the scheduler and this server know. */
  const present = Effect.fnUntraced(function* (link: Link, view: TaskView) {
    let task = yield* taskOf(view);
    if (view.enabled && view.timerStatus?.kind.case !== "rejected") {
      task = { ...task, nextRunAt: yield* ask(link, (wire) => wire.nextRunAt(view.scheduleId)) };
    }
    if (view.activeRun) {
      const run = yield* launched(view, view.activeRun.runId).pipe(
        Effect.mapError((cause) =>
          taskError("Could not read the task's run.", { taskId: task.id, cause }),
        ),
      );
      task = {
        ...task,
        lastRunStatus: run === null ? "running" : run.held ? "failed" : "succeeded",
        lastRunError: run?.held ? Local.HELD_OCCURRENCE_ERROR : null,
        ...(run === null || run.held ? {} : { lastRunInProgress: true }),
        ...(run?.queued ? { lastRunQueued: true } : {}),
      };
    }
    return task;
  });

  const read = (link: Link, id: string) => ask(link, (wire) => wire.get(taskRef(id)));

  /** A webhook task's type is all that is read locally about an id before asking the service. */
  const isWebhook = (id: ScheduledTaskId) =>
    sql`SELECT 1 FROM scheduled_tasks
      WHERE task_id = ${id} AND json_extract(schedule_json, '$.type') = 'webhook'`.pipe(
      Effect.map((rows) => rows.length > 0),
      Effect.mapError((cause) => taskError("Could not load schedule task.", { taskId: id, cause })),
    );

  const list = Effect.fn("ScheduledTaskService.list")(function* () {
    const link = yield* linked;
    const summaries = yield* ask(link, (wire) => wire.list());
    const timed = yield* Effect.forEach(
      summaries,
      (summary) =>
        read(link, summary.identity!.id).pipe(
          Effect.flatMap((view) => (view ? present(link, view) : Effect.succeed(null))),
        ),
      { concurrency: 8 },
    );
    const enabled = summaries.filter((summary) => summary.enabled);
    const at = yield* nowIso;
    yield* patch((current) => ({
      ...current,
      unconfirmedTimers: enabled.filter((s) => s.timerStatus?.kind.case === "pending").length,
      unboundTasks: enabled.filter((s) => s.timerStatus?.kind.case === "rejected").length,
      lastSyncedAt: at,
    }));
    const { tasks, timeZone } = yield* local.list();
    return {
      tasks: [
        ...timed.filter((task) => task !== null),
        ...tasks.filter((task) => task.schedule.type === "webhook"),
      ].toSorted((a, b) => b.createdAt.localeCompare(a.createdAt) || a.id.localeCompare(b.id)),
      timeZone,
    } satisfies ScheduledTaskListResult;
  });

  const find = Effect.fn("ScheduledTaskService.find")(function* (id: ScheduledTaskId) {
    if (yield* isWebhook(id)) return yield* local.find(id);
    const link = yield* linked;
    const view = yield* read(link, id);
    return view ? yield* present(link, view) : null;
  });

  const findSettled = Effect.fn("ScheduledTaskService.findSettled")(function* (
    id: ScheduledTaskId,
  ) {
    if (yield* isWebhook(id)) return yield* local.findSettled(id);
    // Subscribe before reading so a write between the read and the wait still wakes it.
    const subscription = yield* PubSub.subscribe(changes);
    while (true) {
      const task = yield* find(id);
      if (task?.lastRunStatus !== "running") return task;
      yield* PubSub.take(subscription);
    }
  }, Effect.scoped);

  const remove = Effect.fnUntraced(function* (link: Link, taskId: ScheduledTaskId) {
    const bytes = yield* freshCommand(
      anyPack(RemoveTaskSchema, create(RemoveTaskSchema, { taskId })),
    );
    yield* accept(yield* decide(link, bytes), taskId, "TASK_REMOVED", "TASK_NOT_FOUND");
  });

  const setTimer = Effect.fnUntraced(function* (
    link: Link,
    taskId: ScheduledTaskId,
    enabled: boolean,
  ) {
    const any = enabled
      ? anyPack(EnableTaskSchema, create(EnableTaskSchema, { taskId }))
      : anyPack(DisableTaskSchema, create(DisableTaskSchema, { taskId }));
    const bytes = yield* freshCommand(any);
    yield* accept(
      yield* decide(link, bytes),
      taskId,
      enabled ? "TASK_ALREADY_ENABLED" : "TASK_ALREADY_DISABLED",
    );
  });

  /** Reads back a write, giving the scheduler a moment to say when it runs next. */
  const saved = Effect.fnUntraced(function* (link: Link, id: string) {
    for (let attempt = 0; ; attempt++) {
      const view = yield* read(link, id);
      if (!view) return yield* taskError("Schedule task not found.");
      const task = yield* present(link, view);
      if (!task.enabled || task.nextRunAt !== null || attempt === 10) return task;
      yield* Effect.sleep("200 millis");
    }
  });

  const refusePast = Effect.fnUntraced(function* (
    enabled: boolean,
    schedule: Codec.TimedSchedule,
    taskId: ScheduledTaskId | undefined,
  ) {
    if (
      enabled &&
      schedule.type === "once" &&
      Date.parse(schedule.runAt) <= (yield* Clock.currentTimeMillis)
    ) {
      return yield* taskError(
        "The run time has passed. Pick a time in the future.",
        taskId === undefined ? {} : { taskId },
      );
    }
  });

  const refuseMode = (
    enabled: boolean,
    threadId: string | null,
    runtimeMode: ScheduledTask["runtimeMode"],
  ) => {
    const denial =
      enabled && threadId === null
        ? managedRuntimeModeDenial(managedPolicy.summary, runtimeMode)
        : undefined;
    return denial === undefined ? Effect.void : Effect.fail(taskError(denial));
  };

  const saveTimed = Effect.fnUntraced(function* (
    input: ScheduledTaskUpsertInput,
    schedule: Codec.TimedSchedule,
  ) {
    const link = yield* linked;
    const key =
      input.id ??
      (input.commandId
        ? Local.scheduledTaskIdForCommand(input.commandId)
        : ScheduledTaskId.make(`scheduled-task:${yield* uuid}`));
    // What this save saw first, so a retry does not mistake another writer's pause for its own.
    let enabledBefore: boolean | undefined;
    // Another writer, or the service recording its timer, moves the revision between read and write.
    for (let attempt = 0; attempt < 3; attempt++) {
      const view = yield* read(link, key);
      if (!view && (input.requireExisting === true || input.id?.startsWith("tsk_"))) {
        return yield* notFound(key);
      }
      const existing = view ? yield* taskOf(view) : null;
      enabledBefore ??= existing?.enabled;
      const enabled =
        existing && enabledBefore === input.enabled ? existing.enabled : input.enabled;
      const threadMode = Local.resolveThreadMode(input, existing);
      const keptThreadId =
        input.threadId ?? (input.unbindThread === true ? null : (existing?.threadId ?? null));
      // A bound thread belongs to its project, so moving the task leaves it for a new one.
      const movedOffThread =
        existing !== null &&
        existing.projectId !== input.projectId &&
        keptThreadId === existing.threadId;
      const threadId = threadMode === "new_thread" || movedOffThread ? null : keptThreadId;
      if (threadId !== null && threadId !== existing?.threadId) {
        yield* launch.requireDestinationThread(threadId, input.projectId, key);
      }
      yield* refuseMode(enabled, threadId, input.runtimeMode);
      if (!existing || !existing.enabled) {
        yield* refusePast(enabled, schedule, existing?.id);
      }
      const now = yield* nowIso;
      const gateScript = input.gateScript === undefined ? existing?.gateScript : input.gateScript;
      const createdFrom = existing ? existing.createdFrom : input.createdFrom;
      const definition = Codec.definitionOf(
        {
          title: input.title,
          prompt: input.prompt,
          projectId: input.projectId,
          threadId,
          threadMode,
          sendMode: input.sendMode ?? existing?.sendMode ?? "queue",
          schedule,
          workspaceStrategy: yield* launch.resolveWorkspaceStrategy(
            input.projectId,
            input.workspaceStrategy,
          ),
          modelSelection: input.modelSelection,
          runtimeMode: input.runtimeMode,
          interactionMode: input.interactionMode,
          ...(gateScript == null ? {} : { gateScript }),
          createdBy: existing?.createdBy ?? input.createdBy ?? "user",
          creationSource: input.creationSource ?? "web",
          ...(createdFrom === undefined ? {} : { createdFrom }),
          createdAt: existing?.createdAt ?? now,
          updatedAt: now,
        },
        view?.definition,
      );
      const bytes = view
        ? yield* freshCommand(
            anyPack(
              UpdateTaskSchema,
              create(UpdateTaskSchema, { taskId: view.identity!.id, definition }),
            ),
            view.revision,
          )
        : yield* freshCommand(Codec.createTask(key, definition, input.enabled));
      const answer = yield* decide(link, bytes);
      const conflicted =
        (answer._tag === "Refused" &&
          (answer.reason === "CONFLICT" || answer.reason === "TASK_ALREADY_EXISTS")) ||
        (answer._tag === "Unknown" && !answer.unreachable);
      if (conflicted) continue;
      yield* accept(answer, key);
      if (view && view.enabled !== enabled) {
        yield* setTimer(link, idOf(view), enabled);
      }
      return { task: yield* saved(link, view ? view.identity!.id : key) };
    }
    return yield* taskError("The task changed while it was being saved. Try again.", {
      taskId: key,
    });
  });

  const upsert = Effect.fn("ScheduledTaskService.upsert")(function* (
    input: ScheduledTaskUpsertInput,
  ) {
    const { schedule } = input;
    if (schedule.type === "webhook") {
      if (input.id === undefined || (yield* isWebhook(input.id))) return yield* local.upsert(input);
      const link = yield* linked;
      const view = yield* read(link, input.id);
      if (!view) return yield* local.upsert(input);
      // A trigger changed to webhook: the task moves to this server under a new id.
      const { id: _, requireExisting: __, ...fresh } = input;
      const result = yield* local.upsert(fresh);
      yield* remove(link, idOf(view)).pipe(
        Effect.catch((error) =>
          // A lost reply can hide a removal that happened; then the webhook is the only copy.
          // It goes only once the task is seen to be still there: two copies beat none.
          read(link, view.identity!.id).pipe(
            Effect.matchEffect({
              onFailure: () => Effect.fail(error),
              onSuccess: (current) =>
                current === null
                  ? Effect.void
                  : local.delete({ id: result.task.id }).pipe(Effect.andThen(Effect.fail(error))),
            }),
          ),
        ),
      );
      return result;
    }
    const result = { ...input, schedule };
    if (input.id !== undefined && (yield* isWebhook(input.id))) {
      const { requireExisting: _, ...moved } = result;
      const task = yield* saveTimed(moved, schedule);
      yield* local.delete({ id: input.id });
      return task;
    }
    return yield* saveTimed(result, schedule);
  });

  const setEnabled: Local.ScheduledTaskService["Service"]["setEnabled"] = Effect.fn(
    "ScheduledTaskService.setEnabled",
  )(function* (input) {
    if (yield* isWebhook(input.id)) return yield* local.setEnabled(input);
    const link = yield* linked;
    const view = yield* read(link, input.id);
    if (!view) return yield* notFound(input.id);
    if (view.enabled !== input.enabled) {
      const task = yield* taskOf(view);
      if (input.enabled) {
        yield* refuseMode(true, task.threadId, task.runtimeMode);
        yield* refusePast(true, task.schedule as Codec.TimedSchedule, task.id);
      }
      yield* setTimer(link, idOf(view), input.enabled);
    }
    return { task: yield* saved(link, view.identity!.id) };
  });

  const deleteTask: Local.ScheduledTaskService["Service"]["delete"] = Effect.fn(
    "ScheduledTaskService.delete",
  )(function* (input) {
    if (yield* isWebhook(input.id)) return yield* local.delete(input);
    const link = yield* linked;
    const view = yield* read(link, input.id);
    if (view) yield* remove(link, idOf(view));
    return { id: input.id };
  });

  const deleteForThread = Effect.fn("ScheduledTaskService.deleteForThread")(function* (
    threadId: ThreadId,
  ) {
    const link = yield* linked;
    const summaries = yield* ask(link, (wire) => wire.list());
    for (const summary of summaries) {
      if (summary.threadId !== threadId) continue;
      // The list can be behind a task that was rebound since, and so can the read.
      for (let attempt = 1; ; attempt++) {
        const view = yield* read(link, summary.identity!.id);
        if (view?.definition?.threadId !== threadId) break;
        const bytes = yield* freshCommand(
          anyPack(RemoveTaskSchema, create(RemoveTaskSchema, { taskId: view.identity!.id })),
          view.revision,
        );
        const answer = yield* decide(link, bytes);
        if (answer._tag === "Refused" && answer.reason === "CONFLICT" && attempt < 3) continue;
        yield* accept(answer, idOf(view), "TASK_REMOVED", "TASK_NOT_FOUND");
        break;
      }
    }
    yield* local.deleteForThread(threadId);
  });

  const moveThreadTasks: Local.ScheduledTaskService["Service"]["moveThreadTasks"] = Effect.fn(
    "ScheduledTaskService.moveThreadTasks",
  )(function* (input) {
    if (input.threadIds.length === 0) return;
    const link = yield* linked;
    const summaries = yield* ask(link, (wire) => wire.list());
    for (const summary of summaries) {
      if (
        summary.projectId === input.projectId ||
        !input.threadIds.some((threadId) => threadId === summary.threadId)
      ) {
        continue;
      }
      const view = yield* read(link, summary.identity!.id);
      if (!view || !input.threadIds.some((id) => id === view.definition!.threadId)) continue;
      const definition = { ...view.definition!, projectId: input.projectId };
      const bytes = yield* freshCommand(
        anyPack(
          UpdateTaskSchema,
          create(UpdateTaskSchema, { taskId: view.identity!.id, definition }),
        ),
        view.revision,
      );
      yield* accept(yield* decide(link, bytes), idOf(view), "TASK_REMOVED");
    }
    yield* local.moveThreadTasks(input);
  });

  // Runs.

  const startBytes = Effect.fnUntraced(function* (
    taskId: string,
    runId: string,
    source: MessageInitShape<typeof StartTaskRunSchema>["source"],
  ) {
    return yield* freshCommand(
      anyPack(
        StartTaskRunSchema,
        create(StartTaskRunSchema, {
          taskId,
          runId,
          startedAt: Codec.timestamp(yield* nowIso),
          ...(source === undefined ? {} : { source }),
        }),
      ),
    );
  });

  /** Records how a run ended, and removes a one-time task whose run succeeded. */
  const finishBytes = Effect.fnUntraced(function* (
    view: TaskView,
    runId: string,
    outcome: Outcome,
  ) {
    return yield* freshCommand(
      anyPack(
        FinishTaskRunSchema,
        create(FinishTaskRunSchema, {
          taskId: view.identity!.id,
          runId,
          finishedAt: Codec.timestamp(yield* nowIso),
          ...(outcome.error === undefined
            ? { outcome: RunOutcome.SUCCEEDED }
            : { outcome: RunOutcome.FAILED, error: outcome.error.slice(0, MAX_ERROR_LENGTH) }),
        }),
      ),
    );
  });

  /**
   * Removes a one-time task whose successful run used its occurrence: the run started at or after
   * the time the task is still set to, on the same timer. The revision keeps a reschedule that
   * lands between the read and the removal.
   */
  const removeSpent = Effect.fnUntraced(function* (view: TaskView, runId: string) {
    while (true) {
      const link = connected;
      const current = link ? yield* Effect.option(read(link, view.identity!.id)) : Option.none();
      if (link && Option.isSome(current)) {
        const task = current.value;
        const run = task?.lastRun;
        const trigger = task?.definition?.trigger?.kind;
        if (
          !task ||
          run?.runId !== runId ||
          trigger?.case !== "once" ||
          task.scheduleId !== (run.occurrence?.scheduleId ?? view.scheduleId) ||
          Date.parse(Codec.instant(run.startedAt!)) <
            Date.parse(Codec.instant(trigger.value.runAt!))
        ) {
          return;
        }
        const bytes = yield* freshCommand(
          anyPack(RemoveTaskSchema, create(RemoveTaskSchema, { taskId: task.identity!.id })),
          task.revision,
        );
        const answer = yield* Effect.promise(() => link.wire.decide(bytes));
        if (
          answer._tag === "Accepted" ||
          (answer._tag === "Refused" && answer.reason !== "CONFLICT")
        ) {
          yield* changed;
          return;
        }
      }
      yield* Effect.sleep(RETRY_MS);
    }
  });

  const finish = Effect.fnUntraced(function* (view: TaskView, runId: string, outcome: Outcome) {
    const answer = yield* settle(yield* finishBytes(view, runId, outcome));
    if (answer._tag === "Accepted" && outcome.error === undefined) {
      yield* removeSpent(view, runId);
    }
  });

  /**
   * How the turn that took this run's message ended, judged as the local watcher judges it: a
   * steer counts only once delivered, and a run that will be resumed is not over.
   */
  const runOutcome = Effect.fnUntraced(function* (runId: string, threadId: ThreadId) {
    const messageId = messageIdOf(runId);
    while (true) {
      const shell = yield* threads.getThreadShell(threadId);
      if (shell === null || shell.deletedAt != null) return { error: "The run was cancelled." };
      const thread = { projectId: shell.projectId, threadId };
      const afterSequence = yield* threads.getThreadEventSequence(threadId);
      const messageRunId = yield* launch.readRunIdOf(thread, messageId);
      if (messageRunId == null) return {};
      const runs = yield* launch.readRunsFrom(thread, messageRunId);
      const baseRun = runs.find((run) => run.id === messageRunId);
      if (!baseRun) return {};
      const current = Local.followContinuation(baseRun, runs);
      const movedToNewRun = launch.messageMovedToNewRun(
        threadId,
        afterSequence,
        messageId,
        messageRunId,
      );
      const queued = current.status === "queued";
      const run = yield* launch.awaitMessageRun({
        thread,
        runId: current.id,
        queued,
        movedToNewRun,
      });
      if (queued) yield* changed;
      if (run === null || queued || !ThreadManagementService.isTerminalRunStatus(run.status)) {
        continue;
      }
      if ((yield* launch.readRunIdOf(thread, messageId)) !== messageRunId) continue;
      if (run.id !== messageRunId && Local.isUnsentCancelledRetry(run)) continue;
      const delivery = yield* launch.steerDelivery({
        thread,
        messageId,
        baseRun,
        messageRunId,
        runIds: [messageRunId, current.id, run.id],
        movedToNewRun,
      });
      if (delivery === "moved") continue;
      if (run.status === "completed" && delivery === "read") return {};
      const { turnItems } = yield* threads.getProjectThreadRecords(thread, ["turnItems"], {
        turnItemRunId: run.id,
        turnItemTypes: ["error"],
        turnItemStatuses: ["failed"],
      });
      const failure = latestRootProviderFailure(run, turnItems);
      if (run.status === "failed" && delivery === "read" && failure?.class === "usage_limit") {
        const resume = yield* launch.awaitUsageLimitResume({
          thread,
          messageRunId,
          run,
          turnItems,
        });
        if (resume === "continue") continue;
      }
      return {
        error:
          failure?.message ??
          (run.status === "completed"
            ? "The turn ended without reading this prompt."
            : Local.UNSUCCESSFUL_RUN_ERRORS[run.status]),
      };
    }
  });

  const follow = (view: TaskView, runId: string, threadId: ThreadId) =>
    runOutcome(runId, threadId).pipe(
      Effect.tapError((cause) =>
        Effect.logWarning("Could not follow a scheduled run", { taskId: idOf(view), cause }),
      ),
      // oxlint-disable-next-line t3code/no-unbounded-retry -- the task stays busy until its run is recorded
      Effect.retry(Schedule.spaced(RETRY_MS)),
      Effect.flatMap((outcome) => finish(view, runId, outcome)),
      Effect.catchCause((cause) =>
        Effect.logWarning("Could not record a scheduled run outcome", {
          taskId: idOf(view),
          cause,
        }),
      ),
      Effect.forkIn(scope),
      Effect.asVoid,
    );

  /** Does the work of a run the service accepted. */
  const execute = Effect.fnUntraced(function* (view: TaskView, runId: string) {
    // Nothing launches from settings this server cannot read, and the run must not stay active.
    const task = yield* taskOf(view).pipe(
      Effect.tapError((error) =>
        finish(view, runId, { error: error.message }).pipe(Effect.forkIn(scope)),
      ),
    );
    const exit = yield* launch.dispatchPrompt(
      task,
      commandIdOf(runId),
      messageIdOf(runId),
      task.prompt,
      (threadId) =>
        freshCommand(
          anyPack(
            BindTaskThreadSchema,
            create(BindTaskThreadSchema, { taskId: task.id, threadId }),
          ),
        ).pipe(Effect.flatMap(settle), Effect.forkIn(scope), Effect.asVoid),
    );
    if (exit._tag === "Failure") {
      const error = launch.dispatchErrorMessage(exit.cause);
      yield* finish(view, runId, { error }).pipe(Effect.forkIn(scope));
      // A thread that moved to another environment refuses every later run here too.
      if (Local.threadMovedAway(exit.cause)) {
        yield* freshCommand(
          anyPack(DisableTaskSchema, create(DisableTaskSchema, { taskId: task.id })),
        ).pipe(Effect.flatMap(settle), Effect.forkIn(scope));
      }
      yield* changed;
      return { threadId: null, dispatchFailed: true };
    }
    yield* changed;
    yield* follow(view, runId, exit.value.threadId);
    return { threadId: exit.value.threadId, dispatchFailed: false };
  });

  /** Why an occurrence must not run now, judged from this server's threads and gate script. */
  const precheck = Effect.fnUntraced(function* (view: TaskView) {
    const task = yield* taskOf(view);
    if (task.schedule.type !== "once" && task.threadId !== null) {
      const threadId = ThreadId.make(task.threadId);
      const lastRun = view.activeRun ?? view.lastRun;
      if (
        lastRun &&
        scheduledTaskEffectiveSendMode(task) === "auto" &&
        (yield* threads.hasUnreadSteer(threadId, messageIdOf(lastRun.runId)))
      ) {
        return { skip: true } as const;
      }
      const occurrence = yield* launch
        .unfinishedOccurrence(
          task.id,
          threadId,
          scheduledTaskThreadMode(task) === "fresh_session",
          // A message queued before the task moved here names it by its old id.
          task.key,
        )
        .pipe(Effect.orElseSucceed(() => null));
      if (occurrence !== null) {
        if (
          occurrence.state === "queued" &&
          scheduledTaskThreadMode(task) === "continue" &&
          task.sendMode === "auto" &&
          !isSlashCommand(occurrence.message)
        ) {
          yield* threads
            .steerQueuedRun({
              threadId,
              commandId: CommandId.make(
                `scheduled-task-steer-queued:${occurrence.runId}:${yield* uuid}`,
              ),
              queuedRunId: occurrence.runId,
            })
            .pipe(Effect.ignore);
        }
        return { skip: true } as const;
      }
    }
    // The service refuses an occurrence while a run is active, so the gate need not run.
    if (task.gateScript !== undefined && !view.activeRun) {
      const gate = yield* launch.checkGate(task, task.gateScript);
      if (gate === "skipped") return { skip: true } as const;
      if (gate !== "passed") return { failure: gate } as const;
    }
    return {} as const;
  });

  /** True once the delivery may be acknowledged. */
  const deliver = Effect.fnUntraced(function* (link: Link, delivery: Transport.Delivery) {
    const taskId = taskIdFromSubject(delivery.subject);
    if (taskId === undefined) return true;
    const sequence = BigInt(delivery.sequence);
    // Consuming an occurrence consumes every earlier one, so an unsettled one goes first.
    for (const other of pending.values()) {
      if (other.subject === delivery.subject && other.sequence < sequence) return false;
    }
    const view = yield* read(link, taskId);
    if (!view) {
      for (const [heldKey, other] of pending) {
        if (other.subject === delivery.subject) pending.delete(heldKey);
      }
      return true;
    }
    const key = `${delivery.subject}:${sequence}`;
    const held = pending.get(key) ?? {
      subject: delivery.subject,
      sequence,
      runId: yield* newRunId,
    };
    pending.set(key, held);
    const done = Effect.sync(() => pending.delete(key)).pipe(Effect.as(true));
    const scheduleId = encodeScheduleId(delivery.scheduleId);
    const occurrence = {
      scheduleId,
      sequence,
      at: Codec.timestamp(delivery.at),
    };

    const skip = Effect.gen(function* () {
      held.skip ??= yield* freshCommand(
        anyPack(SkipTaskOccurrenceSchema, create(SkipTaskOccurrenceSchema, { taskId, occurrence })),
      );
      const answer = yield* decide(link, held.skip);
      return answer._tag === "Accepted" ||
        (answer._tag === "Refused" &&
          [
            "OCCURRENCE_ALREADY_CONSUMED",
            "OCCURRENCE_STALE_SCHEDULE",
            "TASK_REMOVED",
            "TASK_NOT_FOUND",
          ].includes(answer.reason))
        ? yield* done
        : false;
    });
    if (held.skip) return yield* skip;

    if (held.start === undefined) {
      const late = (yield* Clock.currentTimeMillis) - Date.parse(delivery.at);
      if (late < 0) return false;
      if (delivery.expired || late > CATCHUP_WINDOW_MS) return yield* skip;
      if (view.enabled && view.scheduleId === scheduleId) {
        const check = yield* precheck(view);
        if ("skip" in check) return yield* skip;
        if ("failure" in check) held.failure = check.failure;
      }
      held.start = yield* startBytes(taskId, held.runId, {
        case: "occurrence",
        value: occurrence,
      });
    }
    ownRuns.add(held.runId);

    const proceed = (accepted: TaskView) =>
      (held.failure === undefined
        ? execute(accepted, held.runId)
        : finish(accepted, held.runId, { error: held.failure })
      ).pipe(
        Effect.catchCause((cause) =>
          Effect.logWarning("Scheduled task run failed", { taskId, cause }),
        ),
        Effect.forkIn(scope),
        Effect.andThen(done),
      );

    // An accepted run must not be left unlaunched by this session ending.
    return yield* Effect.uninterruptible(
      Effect.gen(function* () {
        const answer = yield* decide(link, held.start!);
        if (answer._tag === "Accepted") return yield* proceed(view);
        if (answer._tag === "Unknown") return false;
        switch (answer.reason) {
          case "OCCURRENCE_ALREADY_CONSUMED": {
            const current = yield* read(link, taskId);
            return current?.activeRun?.runId === held.runId ? yield* proceed(current) : yield* done;
          }
          case "RUN_ALREADY_ACTIVE":
          case "TASK_DISABLED":
            return yield* skip;
          default:
            return yield* done;
        }
      }),
    );
  });

  const runNow: Local.ScheduledTaskService["Service"]["runNow"] = Effect.fn(
    "ScheduledTaskService.runNow",
  )(function* (input) {
    if (yield* isWebhook(input.id)) return yield* local.runNow(input);
    const link = yield* linked;
    const view = yield* read(link, input.id);
    if (!view) return yield* notFound(input.id);
    const runId = yield* newRunId;
    const bytes = yield* startBytes(view.identity!.id, runId, { case: "manual", value: {} });
    ownRuns.add(runId);
    return yield* Effect.uninterruptible(
      Effect.gen(function* () {
        const answer = yield* decide(link, bytes);
        if (answer._tag === "Unknown") {
          // It may have been recorded; nothing is launched, so close it once the service answers.
          yield* settle(bytes).pipe(
            Effect.flatMap((late) =>
              late._tag === "Accepted"
                ? finish(view, runId, { error: "The run could not be started." })
                : Effect.void,
            ),
            Effect.forkIn(scope),
          );
          return yield* unreachable();
        }
        if (answer._tag === "Refused" && answer.reason === "RUN_ALREADY_ACTIVE") {
          return yield* taskError("Schedule task is already running.", { taskId: input.id });
        }
        yield* accept(answer, input.id);
        const result = yield* execute(view, runId);
        const current = yield* read(link, view.identity!.id).pipe(
          Effect.flatMap((after) => (after ? present(link, after) : taskOf(view))),
          Effect.catch(() => taskOf(view)),
        );
        return { task: current, ...result };
      }),
    );
  });

  /** Finishes the runs an earlier process left active, before any delivery is handled. */
  const recover = Effect.fnUntraced(function* (link: Link) {
    const summaries = yield* ask(link, (wire) => wire.list());
    for (const summary of summaries) {
      const runId = summary.activeRun?.runId;
      if (runId === undefined || ownRuns.has(runId)) continue;
      const view = yield* read(link, summary.identity!.id);
      if (!view) continue;
      const run = yield* launched(view, runId).pipe(
        Effect.mapError((cause) => taskError("Could not read an interrupted run.", { cause })),
      );
      ownRuns.add(runId);
      if (run === null) {
        const bytes = yield* finishBytes(view, runId, {
          error: "Run was interrupted by a server restart.",
        });
        const answer = yield* decide(link, bytes);
        if (answer._tag === "Unknown") {
          ownRuns.delete(runId);
          return yield* unreachable();
        }
      } else yield* follow(view, runId, run.threadId);
    }
  });

  // The scheduler can learn the next run a moment after the event, so read twice.
  const changedTwice = changed.pipe(
    Effect.andThen(Effect.sleep("1 second").pipe(Effect.andThen(changed), Effect.forkIn(scope))),
    Effect.asVoid,
  );

  const session = Effect.gen(function* () {
    const connection = yield* broker.connect(config);
    const link: Link = {
      wire: connection.wire,
      broken: yield* Deferred.make<void>(),
    };
    yield* Effect.addFinalizer(() => broken(link).pipe(Effect.andThen(changed)));
    yield* connection.disconnected.pipe(Effect.andThen(broken(link)), Effect.forkScoped);
    yield* ask(link, (wire) => wire.list());
    connected = link;
    if (!imported) {
      yield* importLocalTasks({ local, wire: link.wire, owner: config.owner }).pipe(
        Effect.provideService(SqlClient.SqlClient, sql),
      );
      imported = true;
    }
    if (!recovered) {
      yield* recover(link);
      recovered = true;
    }
    ready = link;
    yield* patch(({ lastError: _, ...current }) => ({ ...current, connection: "connected" }));
    yield* changed;
    const probe = ask(link, (wire) => wire.list()).pipe(Effect.delay(PROBE_MS), Effect.forever);
    return yield* Effect.raceAllFirst([
      connection.deliveries((delivery) => deliver(link, delivery)),
      connection.events(changedTwice),
      probe,
      Deferred.await(link.broken).pipe(Effect.andThen(Effect.fail(unreachable()))),
    ]);
  }).pipe(Effect.provideService(SecretResolver, secrets), Effect.scoped);

  let credentialFailures = 0;
  yield* forkParked(
    session.pipe(
      Effect.tapError((error) => {
        credentialFailures =
          error.message === Transport.UNREADABLE_CREDENTIALS ? credentialFailures + 1 : 0;
        return Effect.logWarning("Reconnecting to the task service", {
          message: error.message,
        }).pipe(
          Effect.andThen(
            patch((current) => ({
              ...current,
              connection: "retrying",
              lastError: error.message,
            })),
          ),
        );
      }),
      // oxlint-disable-next-line t3code/no-unbounded-retry -- the server reconnects by itself for as long as it runs
      Effect.retry(
        Schedule.spaced(RETRY_MS).pipe(
          Schedule.modifyDelay(() =>
            Effect.succeed(
              credentialFailures === 0
                ? RETRY_MS
                : Math.min(RETRY_MS * 2 ** (credentialFailures - 1), MAX_CREDENTIAL_RETRY_MS),
            ),
          ),
        ),
      ),
    ),
  );

  const connectionChanges = SubscriptionRef.changes(status).pipe(
    Stream.map((current) => current.connection),
    Stream.changes,
  );

  return Local.ScheduledTaskService.of({
    ...local,
    list,
    find,
    findSettled,
    subscribeList: () =>
      Stream.merge(
        local.subscribeList(),
        Stream.merge(Stream.fromPubSub(changes), connectionChanges),
      ).pipe(
        // A read in progress covers the signals that arrive during it.
        Stream.buffer({ capacity: 1, strategy: "sliding" }),
        Stream.mapEffect(() => list()),
      ),
    subscribeClock: () => SubscriptionRef.changes(status),
    upsert,
    setEnabled,
    delete: deleteTask,
    deleteForThread,
    moveThreadTasks,
    runNow,
  });
});

export const layer = Layer.effect(Local.ScheduledTaskService, make);
