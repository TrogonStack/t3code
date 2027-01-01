import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_remove_task: GenFile = fileDesc(
  "CjB0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvcmVtb3ZlX3Rhc2sucHJvdG8SHnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMSIkCgpSZW1vdmVUYXNrEhYKB3Rhc2tfaWQYASABKAlCBaoBAggDYghlZGl0aW9uc3DpBw",
);
export type RemoveTask = Message<"trogonai.t3code.tasks.v1alpha1.RemoveTask"> & {
  taskId: string;
};
export const RemoveTaskSchema: GenMessage<RemoveTask> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_remove_task,
  0,
);
