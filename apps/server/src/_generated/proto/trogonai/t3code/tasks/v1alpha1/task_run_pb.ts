import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Timestamp } from "@bufbuild/protobuf/wkt";
import { file_google_protobuf_timestamp } from "@bufbuild/protobuf/wkt";
import type { Occurrence } from "./occurrence_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_occurrence } from "./occurrence_pb.ts";
import type { RunOutcome } from "./run_outcome_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_run_outcome } from "./run_outcome_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_task_run: GenFile = fileDesc(
  "Ci10cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvdGFza19ydW4ucHJvdG8SHnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMSKUAgoHVGFza1J1bhIVCgZydW5faWQYASABKAlCBaoBAggDEj4KCm9jY3VycmVuY2UYAiABKAsyKi50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEuT2NjdXJyZW5jZRI1CgpzdGFydGVkX2F0GAMgASgLMhouZ29vZ2xlLnByb3RvYnVmLlRpbWVzdGFtcEIFqgECCAMSOwoHb3V0Y29tZRgEIAEoDjIqLnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMS5SdW5PdXRjb21lEi8KC2ZpbmlzaGVkX2F0GAUgASgLMhouZ29vZ2xlLnByb3RvYnVmLlRpbWVzdGFtcBINCgVlcnJvchgGIAEoCWIIZWRpdGlvbnNw6Qc",
  [
    file_google_protobuf_timestamp,
    file_trogonai_t3code_tasks_v1alpha1_occurrence,
    file_trogonai_t3code_tasks_v1alpha1_run_outcome,
  ],
);
export type TaskRun = Message<"trogonai.t3code.tasks.v1alpha1.TaskRun"> & {
  runId: string;
  occurrence?: Occurrence | undefined;
  startedAt?: Timestamp | undefined;
  outcome: RunOutcome;
  finishedAt?: Timestamp | undefined;
  error: string;
};
export const TaskRunSchema: GenMessage<TaskRun> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_task_run,
  0,
);
