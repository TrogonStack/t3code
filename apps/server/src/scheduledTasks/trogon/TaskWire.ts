import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { BinaryReader } from "@bufbuild/protobuf/wire";
import type { Any } from "@bufbuild/protobuf/wkt";
import { anyPack, timestampDate } from "@bufbuild/protobuf/wkt";
import { headers, Match, type NatsConnection } from "@nats-io/transport-node";

import { StatusSchema } from "../../_generated/proto/google/rpc/status_pb.ts";
import { DecideRequestSchema } from "../../_generated/proto/trogonai/decider/v1/decide_request_pb.ts";
import { DecideResponseSchema } from "../../_generated/proto/trogonai/decider/v1/decide_response_pb.ts";
import { GetScheduleRequestSchema } from "../../_generated/proto/trogonai/scheduler/schedules/queries/v1/get_schedule_request_pb.ts";
import { GetScheduleResponseSchema } from "../../_generated/proto/trogonai/scheduler/schedules/queries/v1/get_schedule_response_pb.ts";
import { RemoveScheduleSchema } from "../../_generated/proto/trogonai/scheduler/schedules/v1/remove_schedule_pb.ts";
import { GetTaskRequestSchema } from "../../_generated/proto/trogonai/t3code/tasks/queries/v1alpha1/get_task_request_pb.ts";
import { GetTaskResponseSchema } from "../../_generated/proto/trogonai/t3code/tasks/queries/v1alpha1/get_task_response_pb.ts";
import { ListTasksRequestSchema } from "../../_generated/proto/trogonai/t3code/tasks/queries/v1alpha1/list_tasks_request_pb.ts";
import { ListTasksResponseSchema } from "../../_generated/proto/trogonai/t3code/tasks/queries/v1alpha1/list_tasks_response_pb.ts";
import type { TaskSummary } from "../../_generated/proto/trogonai/t3code/tasks/queries/v1alpha1/task_summary_pb.ts";
import type { TaskView } from "../../_generated/proto/trogonai/t3code/tasks/queries/v1alpha1/task_view_pb.ts";

export type Answer =
  | { readonly _tag: "Accepted" }
  /** The service decided against it. The same command will be refused again. */
  | { readonly _tag: "Refused"; readonly reason: string }
  /** The command may have been recorded. Only the same bytes may be sent again. */
  | { readonly _tag: "Unknown"; readonly unreachable: boolean };

export type TaskRef = { readonly case: "taskId" | "taskKey"; readonly value: string };

const contentType = "application/protobuf";
const TIMEOUT_MS = 3_000;
const INVALID_ARGUMENT = 3;
const NOT_FOUND = 5;
const FAILED_PRECONDITION = 9;
const ABORTED = 10;

// google.rpc.ErrorInfo is not part of the generated schemas; only its reason (field 1) is read.
function errorReason(details: ReadonlyArray<Any>): string | undefined {
  const info = details.find((detail) => detail.typeUrl.endsWith("/google.rpc.ErrorInfo"));
  if (!info) return undefined;
  const reader = new BinaryReader(info.value);
  while (reader.pos < reader.len) {
    const [field, wireType] = reader.tag();
    if (field === 1) return reader.string();
    reader.skip(wireType);
  }
  return undefined;
}

/** One command's bytes, built once so that a retry repeats them exactly. */
export function encodeCommand(input: {
  readonly command: Any;
  readonly commandId: string;
  readonly expectedRevision?: bigint;
}): Uint8Array {
  return toBinary(
    DecideRequestSchema,
    create(DecideRequestSchema, {
      command: input.command,
      commandId: input.commandId,
      ...(input.expectedRevision === undefined ? {} : { expectedRevision: input.expectedRevision }),
    }),
  );
}

export interface TaskWire {
  decide(command: Uint8Array): Promise<Answer>;
  /** Null for a task that is missing or removed. Rejects when the service cannot be asked. */
  get(ref: TaskRef): Promise<TaskView | null>;
  list(): Promise<ReadonlyArray<TaskSummary>>;
  nextRunAt(scheduleId: string): Promise<string | null>;
  /** Removes a timer this server set before the task service held them. */
  removeSchedule(scheduleId: string, commandId: string): Promise<void>;
}

export function makeTaskWire(nc: Pick<NatsConnection, "request">, owner: string): TaskWire {
  const tasks = `t3code.tasks.v1.service.${owner}`;
  const scheduler = `t3code.scheduler.v1.service.${owner}`;
  const request = async (subject: string, data: Uint8Array) => {
    const h = headers();
    h.set("Content-Type", contentType);
    const reply = await nc.request(subject, data, { headers: h, timeout: TIMEOUT_MS });
    if (reply.headers?.get("Content-Type", Match.IgnoreCase) !== contentType) {
      throw new Error("Invalid task service response type.");
    }
    return reply.headers.values("Nats-Service-Error-Code", Match.IgnoreCase).length === 0
      ? { data: reply.data }
      : { status: fromBinary(StatusSchema, reply.data) };
  };

  const decideAt = async (subject: string, command: Uint8Array): Promise<Answer> => {
    let reply;
    try {
      reply = await request(subject, command);
    } catch {
      return { _tag: "Unknown", unreachable: true };
    }
    if (reply.status === undefined) {
      fromBinary(DecideResponseSchema, reply.data);
      return { _tag: "Accepted" };
    }
    const { code, message, details } = reply.status;
    if (code === INVALID_ARGUMENT) return { _tag: "Refused", reason: message };
    if (code === FAILED_PRECONDITION) {
      return { _tag: "Refused", reason: errorReason(details) ?? "CONFLICT" };
    }
    return { _tag: "Unknown", unreachable: code !== ABORTED };
  };

  const query = async (subject: string, data: Uint8Array) => {
    const reply = await request(subject, data);
    if (reply.status === undefined) return reply.data;
    if (reply.status.code === NOT_FOUND) return null;
    throw new Error(`Task service query failed with status ${reply.status.code}.`);
  };

  return {
    decide: (command) => decideAt(`${tasks}.DeciderService.Decide`, command),
    async get(ref) {
      const data = await query(
        `${tasks}.TaskQueryService.GetTask`,
        toBinary(GetTaskRequestSchema, create(GetTaskRequestSchema, { task: ref })),
      );
      if (data === null) return null;
      const { task } = fromBinary(GetTaskResponseSchema, data);
      if (!task) throw new Error("Invalid task service reply.");
      return task;
    },
    async list() {
      const data = await query(
        `${tasks}.TaskQueryService.ListTasks`,
        toBinary(ListTasksRequestSchema, create(ListTasksRequestSchema, {})),
      );
      if (data === null) throw new Error("Invalid task service reply.");
      return fromBinary(ListTasksResponseSchema, data).tasks;
    },
    async nextRunAt(scheduleId) {
      const data = await query(
        `${scheduler}.ScheduleQueryService.GetSchedule`,
        toBinary(GetScheduleRequestSchema, create(GetScheduleRequestSchema, { scheduleId })),
      );
      if (data === null) return null;
      const next = fromBinary(GetScheduleResponseSchema, data).schedule?.nextOccurrenceAt;
      return next ? timestampDate(next).toISOString() : null;
    },
    async removeSchedule(scheduleId, commandId) {
      const command = anyPack(RemoveScheduleSchema, create(RemoveScheduleSchema, { scheduleId }));
      const answer = await decideAt(
        `${scheduler}.DeciderService.Decide`,
        encodeCommand({ command, commandId }),
      );
      if (answer._tag === "Accepted") return;
      // A timer that is already gone refuses its removal.
      if (
        answer._tag === "Refused" &&
        (await query(
          `${scheduler}.ScheduleQueryService.GetSchedule`,
          toBinary(GetScheduleRequestSchema, create(GetScheduleRequestSchema, { scheduleId })),
        )) === null
      ) {
        return;
      }
      throw new Error("Could not remove an old scheduler timer.");
    },
  };
}
