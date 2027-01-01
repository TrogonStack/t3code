import { create, type JsonObject } from "@bufbuild/protobuf";
import {
  anyPack,
  durationFromMs,
  durationMs,
  timestampDate,
  timestampFromDate,
  type Timestamp,
} from "@bufbuild/protobuf/wkt";
import {
  ScheduledTask,
  ScheduledTaskSendMode,
  ScheduledTaskThreadMode,
  type ScheduledTaskSchedule,
} from "@t3tools/contracts/scheduledTask";
import * as DateTime from "effect/DateTime";
import * as Schema from "effect/Schema";

import { CreateTaskSchema } from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/create_task_pb.ts";
import {
  TaskDefinitionSchema,
  type TaskDefinition,
} from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/task_definition_pb.ts";
import {
  TriggerSchema,
  type Trigger,
} from "../../_generated/proto/trogonai/t3code/tasks/v1alpha1/trigger_pb.ts";
import { parseTimeOfDay } from "../Schedule.ts";

const fields = ScheduledTask.fields;

/** What the service stores and returns without reading it. */
const Launch = Schema.Struct({
  workspaceStrategy: fields.workspaceStrategy,
  modelSelection: fields.modelSelection,
  runtimeMode: fields.runtimeMode,
  interactionMode: fields.interactionMode,
  threadMode: ScheduledTaskThreadMode,
  sendMode: ScheduledTaskSendMode,
  gateScript: fields.gateScript,
  createdBy: fields.createdBy,
  creationSource: fields.creationSource,
  createdFrom: fields.createdFrom,
  createdAt: fields.createdAt,
  updatedAt: fields.updatedAt,
});
const encodeLaunch = Schema.encodeSync(Launch);
export const decodeLaunch = Schema.decodeUnknownEffect(Launch);

export type TimedSchedule = Exclude<ScheduledTaskSchedule, { readonly type: "webhook" }>;

export type Definition = Pick<
  ScheduledTask,
  | "title"
  | "prompt"
  | "projectId"
  | "threadId"
  | "workspaceStrategy"
  | "modelSelection"
  | "runtimeMode"
  | "interactionMode"
  | "sendMode"
  | "gateScript"
  | "createdBy"
  | "creationSource"
  | "createdFrom"
  | "createdAt"
  | "updatedAt"
> & { readonly threadMode: ScheduledTaskThreadMode; readonly schedule: TimedSchedule };

export const timestamp = (iso: string) =>
  timestampFromDate(DateTime.toDateUtc(DateTime.makeUnsafe(iso)));
export const instant = (value: Timestamp) => timestampDate(value).toISOString();

const twoDigits = (value: number) => String(value).padStart(2, "0");

export function scheduleOf(trigger: Trigger): TimedSchedule {
  switch (trigger.kind.case) {
    case "interval":
      return { type: "interval", everyMs: durationMs(trigger.kind.value.every!) };
    case "fixedTime": {
      const { hour, minute, weekdays } = trigger.kind.value;
      return {
        type: "fixed_time",
        timeOfDay: `${twoDigits(hour)}:${twoDigits(minute)}`,
        ...(weekdays.length === 0 ? {} : { weekdays }),
      };
    }
    case "once":
      return { type: "once", runAt: instant(trigger.kind.value.runAt!) };
    default:
      throw new Error("The task has no trigger.");
  }
}

/** An interval keeps the phase it had until its length changes. */
function triggerOf(
  schedule: TimedSchedule,
  previous: Trigger | undefined,
  anchor: string | undefined,
): Trigger {
  switch (schedule.type) {
    case "interval": {
      const kept =
        previous?.kind.case === "interval" &&
        durationMs(previous.kind.value.every!) === schedule.everyMs
          ? previous.kind.value.startsAt
          : undefined;
      return create(TriggerSchema, {
        kind: {
          case: "interval",
          value: {
            every: durationFromMs(schedule.everyMs),
            startsAt:
              kept ??
              (anchor === undefined
                ? timestampFromDate(DateTime.toDateUtc(DateTime.nowUnsafe()))
                : timestamp(anchor)),
          },
        },
      });
    }
    case "fixed_time": {
      const time = parseTimeOfDay(schedule.timeOfDay)!;
      return create(TriggerSchema, {
        kind: {
          case: "fixedTime",
          value: {
            hour: time.hour,
            minute: time.minute,
            weekdays: [...(schedule.weekdays ?? [])],
            timeZone: DateTime.zoneToString(DateTime.zoneMakeLocal()),
          },
        },
      });
    }
    case "once":
      return create(TriggerSchema, {
        kind: { case: "once", value: { runAt: timestamp(schedule.runAt) } },
      });
  }
}

export function definitionOf(
  task: Definition,
  previous?: TaskDefinition,
  /** A new interval counts from here instead of from now. */
  anchor?: string,
): TaskDefinition {
  // Through JSON text so absent optional fields are left out of the Struct.
  const launch = JSON.parse(
    JSON.stringify(
      encodeLaunch({
        workspaceStrategy: task.workspaceStrategy,
        modelSelection: task.modelSelection,
        runtimeMode: task.runtimeMode,
        interactionMode: task.interactionMode,
        threadMode: task.threadMode,
        sendMode: task.sendMode,
        gateScript: task.gateScript,
        createdBy: task.createdBy,
        creationSource: task.creationSource,
        createdFrom: task.createdFrom,
        createdAt: task.createdAt,
        updatedAt: task.updatedAt,
      }),
    ),
  ) as JsonObject;
  return create(TaskDefinitionSchema, {
    title: task.title,
    prompt: task.prompt,
    projectId: task.projectId,
    ...(task.threadId === null ? {} : { threadId: task.threadId }),
    trigger: triggerOf(task.schedule, previous?.trigger, anchor),
    launch,
  });
}

export const createTask = (taskKey: string, definition: TaskDefinition, enabled: boolean) =>
  anyPack(CreateTaskSchema, create(CreateTaskSchema, { taskKey, definition, enabled }));
