import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_disable_task: GenFile = fileDesc(
  "CjF0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvZGlzYWJsZV90YXNrLnByb3RvEh50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEiJQoLRGlzYWJsZVRhc2sSFgoHdGFza19pZBgBIAEoCUIFqgECCANiCGVkaXRpb25zcOkH",
);
export type DisableTask = Message<"trogonai.t3code.tasks.v1alpha1.DisableTask"> & {
  taskId: string;
};
export const DisableTaskSchema: GenMessage<DisableTask> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_disable_task,
  0,
);
