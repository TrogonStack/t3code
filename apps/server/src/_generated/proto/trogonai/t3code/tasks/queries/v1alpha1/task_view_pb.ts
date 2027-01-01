import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { TaskDefinition } from "../../v1alpha1/task_definition_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_task_definition } from "../../v1alpha1/task_definition_pb.ts";
import type { TaskIdentity } from "../../v1alpha1/task_identity_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_task_identity } from "../../v1alpha1/task_identity_pb.ts";
import type { TaskRun } from "../../v1alpha1/task_run_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_task_run } from "../../v1alpha1/task_run_pb.ts";
import type { TimerStatus } from "../../v1alpha1/timer_status_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_timer_status } from "../../v1alpha1/timer_status_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_queries_v1alpha1_task_view: GenFile = fileDesc(
  "CjZ0cm9nb25haS90M2NvZGUvdGFza3MvcXVlcmllcy92MWFscGhhMS90YXNrX3ZpZXcucHJvdG8SJnRyb2dvbmFpLnQzY29kZS50YXNrcy5xdWVyaWVzLnYxYWxwaGExIsUDCghUYXNrVmlldxJFCghpZGVudGl0eRgBIAEoCzIsLnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMS5UYXNrSWRlbnRpdHlCBaoBAggDEkkKCmRlZmluaXRpb24YAiABKAsyLi50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEuVGFza0RlZmluaXRpb25CBaoBAggDEhYKB2VuYWJsZWQYAyABKAhCBaoBAggDEhoKC3NjaGVkdWxlX2lkGAQgASgJQgWqAQIIAxJICgx0aW1lcl9zdGF0dXMYBSABKAsyKy50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEuVGltZXJTdGF0dXNCBaoBAggDEjsKCmFjdGl2ZV9ydW4YBiABKAsyJy50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEuVGFza1J1bhI5CghsYXN0X3J1bhgHIAEoCzInLnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMS5UYXNrUnVuEhgKCXJ1bl9jb3VudBgIIAEoBEIFqgECCAMSFwoIcmV2aXNpb24YCSABKARCBaoBAggDYghlZGl0aW9uc3DpBw",
  [
    file_trogonai_t3code_tasks_v1alpha1_task_definition,
    file_trogonai_t3code_tasks_v1alpha1_task_identity,
    file_trogonai_t3code_tasks_v1alpha1_task_run,
    file_trogonai_t3code_tasks_v1alpha1_timer_status,
  ],
);
export type TaskView = Message<"trogonai.t3code.tasks.queries.v1alpha1.TaskView"> & {
  identity?: TaskIdentity | undefined;
  definition?: TaskDefinition | undefined;
  enabled: boolean;
  scheduleId: string;
  timerStatus?: TimerStatus | undefined;
  activeRun?: TaskRun | undefined;
  lastRun?: TaskRun | undefined;
  runCount: bigint;
  revision: bigint;
};
export const TaskViewSchema: GenMessage<TaskView> = messageDesc(
  file_trogonai_t3code_tasks_queries_v1alpha1_task_view,
  0,
);
