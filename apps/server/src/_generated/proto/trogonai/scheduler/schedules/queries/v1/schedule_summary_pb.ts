import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Timestamp } from "@bufbuild/protobuf/wkt";
import { file_google_protobuf_timestamp } from "@bufbuild/protobuf/wkt";
import type { Delivery } from "../../v1/delivery_pb.ts";
import { file_trogonai_scheduler_schedules_v1_delivery } from "../../v1/delivery_pb.ts";
import type { Schedule } from "../../v1/schedule_pb.ts";
import { file_trogonai_scheduler_schedules_v1_schedule } from "../../v1/schedule_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_scheduler_schedules_queries_v1_schedule_summary: GenFile = fileDesc(
  "Cj50cm9nb25haS9zY2hlZHVsZXIvc2NoZWR1bGVzL3F1ZXJpZXMvdjEvc2NoZWR1bGVfc3VtbWFyeS5wcm90bxIndHJvZ29uYWkuc2NoZWR1bGVyLnNjaGVkdWxlcy5xdWVyaWVzLnYxIv4CCg9TY2hlZHVsZVN1bW1hcnkSGgoLc2NoZWR1bGVfaWQYASABKAlCBaoBAggDEhYKB2VuYWJsZWQYAiABKAhCBaoBAggDEhgKCWNvbXBsZXRlZBgDIAEoCEIFqgECCAMSNgoSbmV4dF9vY2N1cnJlbmNlX2F0GAQgASgLMhouZ29vZ2xlLnByb3RvYnVmLlRpbWVzdGFtcBI2ChJsYXN0X29jY3VycmVuY2VfYXQYBSABKAsyGi5nb29nbGUucHJvdG9idWYuVGltZXN0YW1wEjMKD2V2ZXJ5X3N0YXJ0c19hdBgGIAEoCzIaLmdvb2dsZS5wcm90b2J1Zi5UaW1lc3RhbXASOwoIc2NoZWR1bGUYByABKAsyKS50cm9nb25haS5zY2hlZHVsZXIuc2NoZWR1bGVzLnYxLlNjaGVkdWxlEjsKCGRlbGl2ZXJ5GAggASgLMikudHJvZ29uYWkuc2NoZWR1bGVyLnNjaGVkdWxlcy52MS5EZWxpdmVyeWIIZWRpdGlvbnNw6Qc",
  [
    file_google_protobuf_timestamp,
    file_trogonai_scheduler_schedules_v1_delivery,
    file_trogonai_scheduler_schedules_v1_schedule,
  ],
);
export type ScheduleSummary = Message<"trogonai.scheduler.schedules.queries.v1.ScheduleSummary"> & {
  scheduleId: string;
  enabled: boolean;
  completed: boolean;
  nextOccurrenceAt?: Timestamp | undefined;
  lastOccurrenceAt?: Timestamp | undefined;
  everyStartsAt?: Timestamp | undefined;
  schedule?: Schedule | undefined;
  delivery?: Delivery | undefined;
};
export const ScheduleSummarySchema: GenMessage<ScheduleSummary> = messageDesc(
  file_trogonai_scheduler_schedules_queries_v1_schedule_summary,
  0,
);
