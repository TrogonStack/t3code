import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { TaskDefinition } from "./task_definition_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_task_definition } from "./task_definition_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_update_task: GenFile = fileDesc(
  "CjB0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvdXBkYXRlX3Rhc2sucHJvdG8SHnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMSJvCgpVcGRhdGVUYXNrEhYKB3Rhc2tfaWQYASABKAlCBaoBAggDEkkKCmRlZmluaXRpb24YAiABKAsyLi50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEuVGFza0RlZmluaXRpb25CBaoBAggDYghlZGl0aW9uc3DpBw",
  [file_trogonai_t3code_tasks_v1alpha1_task_definition],
);
export type UpdateTask = Message<"trogonai.t3code.tasks.v1alpha1.UpdateTask"> & {
  taskId: string;
  definition?: TaskDefinition | undefined;
};
export const UpdateTaskSchema: GenMessage<UpdateTask> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_update_task,
  0,
);
