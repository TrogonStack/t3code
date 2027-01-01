import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { ScheduleSummary } from "./schedule_summary_pb.ts";
import { file_trogonai_scheduler_schedules_queries_v1_schedule_summary } from "./schedule_summary_pb.ts";
import type { Message as Message$1 } from "../../v1/message_pb.ts";
import { file_trogonai_scheduler_schedules_v1_message } from "../../v1/message_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_scheduler_schedules_queries_v1_get_schedule_response: GenFile = fileDesc(
  "CkN0cm9nb25haS9zY2hlZHVsZXIvc2NoZWR1bGVzL3F1ZXJpZXMvdjEvZ2V0X3NjaGVkdWxlX3Jlc3BvbnNlLnByb3RvEid0cm9nb25haS5zY2hlZHVsZXIuc2NoZWR1bGVzLnF1ZXJpZXMudjEiowEKE0dldFNjaGVkdWxlUmVzcG9uc2USUQoIc2NoZWR1bGUYASABKAsyOC50cm9nb25haS5zY2hlZHVsZXIuc2NoZWR1bGVzLnF1ZXJpZXMudjEuU2NoZWR1bGVTdW1tYXJ5QgWqAQIIAxI5CgdtZXNzYWdlGAIgASgLMigudHJvZ29uYWkuc2NoZWR1bGVyLnNjaGVkdWxlcy52MS5NZXNzYWdlYghlZGl0aW9uc3DpBw",
  [
    file_trogonai_scheduler_schedules_queries_v1_schedule_summary,
    file_trogonai_scheduler_schedules_v1_message,
  ],
);
export type GetScheduleResponse =
  Message<"trogonai.scheduler.schedules.queries.v1.GetScheduleResponse"> & {
    schedule?: ScheduleSummary | undefined;
    message?: Message$1 | undefined;
  };
export const GetScheduleResponseSchema: GenMessage<GetScheduleResponse> = messageDesc(
  file_trogonai_scheduler_schedules_queries_v1_get_schedule_response,
  0,
);
