import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_enable_task: GenFile = fileDesc(
  "CjB0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvZW5hYmxlX3Rhc2sucHJvdG8SHnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMSIkCgpFbmFibGVUYXNrEhYKB3Rhc2tfaWQYASABKAlCBaoBAggDYghlZGl0aW9uc3DpBw",
);
export type EnableTask = Message<"trogonai.t3code.tasks.v1alpha1.EnableTask"> & {
  taskId: string;
};
export const EnableTaskSchema: GenMessage<EnableTask> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_enable_task,
  0,
);
