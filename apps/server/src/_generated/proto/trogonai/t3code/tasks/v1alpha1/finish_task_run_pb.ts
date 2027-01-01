import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Timestamp } from "@bufbuild/protobuf/wkt";
import { file_google_protobuf_timestamp } from "@bufbuild/protobuf/wkt";
import type { RunOutcome } from "./run_outcome_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_run_outcome } from "./run_outcome_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_finish_task_run: GenFile = fileDesc(
  "CjR0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvZmluaXNoX3Rhc2tfcnVuLnByb3RvEh50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEiyQEKDUZpbmlzaFRhc2tSdW4SFgoHdGFza19pZBgBIAEoCUIFqgECCAMSFQoGcnVuX2lkGAIgASgJQgWqAQIIAxJCCgdvdXRjb21lGAMgASgOMioudHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExLlJ1bk91dGNvbWVCBaoBAggDEjYKC2ZpbmlzaGVkX2F0GAQgASgLMhouZ29vZ2xlLnByb3RvYnVmLlRpbWVzdGFtcEIFqgECCAMSDQoFZXJyb3IYBSABKAliCGVkaXRpb25zcOkH",
  [file_google_protobuf_timestamp, file_trogonai_t3code_tasks_v1alpha1_run_outcome],
);
export type FinishTaskRun = Message<"trogonai.t3code.tasks.v1alpha1.FinishTaskRun"> & {
  taskId: string;
  runId: string;
  outcome: RunOutcome;
  finishedAt?: Timestamp | undefined;
  error: string;
};
export const FinishTaskRunSchema: GenMessage<FinishTaskRun> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_finish_task_run,
  0,
);
