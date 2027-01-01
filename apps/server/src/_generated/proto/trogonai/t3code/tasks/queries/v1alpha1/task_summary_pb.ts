import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { TaskIdentity } from "../../v1alpha1/task_identity_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_task_identity } from "../../v1alpha1/task_identity_pb.ts";
import type { TaskRun } from "../../v1alpha1/task_run_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_task_run } from "../../v1alpha1/task_run_pb.ts";
import type { TimerStatus } from "../../v1alpha1/timer_status_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_timer_status } from "../../v1alpha1/timer_status_pb.ts";
import type { Trigger } from "../../v1alpha1/trigger_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_trigger } from "../../v1alpha1/trigger_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_queries_v1alpha1_task_summary: GenFile = fileDesc(
  "Cjl0cm9nb25haS90M2NvZGUvdGFza3MvcXVlcmllcy92MWFscGhhMS90YXNrX3N1bW1hcnkucHJvdG8SJnRyb2dvbmFpLnQzY29kZS50YXNrcy5xdWVyaWVzLnYxYWxwaGExIoIECgtUYXNrU3VtbWFyeRJFCghpZGVudGl0eRgBIAEoCzIsLnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMS5UYXNrSWRlbnRpdHlCBaoBAggDEhQKBXRpdGxlGAIgASgJQgWqAQIIAxIZCgpwcm9qZWN0X2lkGAMgASgJQgWqAQIIAxIRCgl0aHJlYWRfaWQYBCABKAkSPwoHdHJpZ2dlchgFIAEoCzInLnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMS5UcmlnZ2VyQgWqAQIIAxIWCgdlbmFibGVkGAYgASgIQgWqAQIIAxIaCgtzY2hlZHVsZV9pZBgHIAEoCUIFqgECCAMSSAoMdGltZXJfc3RhdHVzGAggASgLMisudHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExLlRpbWVyU3RhdHVzQgWqAQIIAxI7CgphY3RpdmVfcnVuGAkgASgLMicudHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExLlRhc2tSdW4SOQoIbGFzdF9ydW4YCiABKAsyJy50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEuVGFza1J1bhIYCglydW5fY291bnQYCyABKARCBaoBAggDEhcKCHJldmlzaW9uGAwgASgEQgWqAQIIA2IIZWRpdGlvbnNw6Qc",
  [
    file_trogonai_t3code_tasks_v1alpha1_task_identity,
    file_trogonai_t3code_tasks_v1alpha1_task_run,
    file_trogonai_t3code_tasks_v1alpha1_timer_status,
    file_trogonai_t3code_tasks_v1alpha1_trigger,
  ],
);
export type TaskSummary = Message<"trogonai.t3code.tasks.queries.v1alpha1.TaskSummary"> & {
  identity?: TaskIdentity | undefined;
  title: string;
  projectId: string;
  threadId: string;
  trigger?: Trigger | undefined;
  enabled: boolean;
  scheduleId: string;
  timerStatus?: TimerStatus | undefined;
  activeRun?: TaskRun | undefined;
  lastRun?: TaskRun | undefined;
  runCount: bigint;
  revision: bigint;
};
export const TaskSummarySchema: GenMessage<TaskSummary> = messageDesc(
  file_trogonai_t3code_tasks_queries_v1alpha1_task_summary,
  0,
);
