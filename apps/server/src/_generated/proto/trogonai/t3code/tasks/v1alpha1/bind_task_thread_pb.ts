import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_bind_task_thread: GenFile = fileDesc(
  "CjV0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvYmluZF90YXNrX3RocmVhZC5wcm90bxIedHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExIkIKDkJpbmRUYXNrVGhyZWFkEhYKB3Rhc2tfaWQYASABKAlCBaoBAggDEhgKCXRocmVhZF9pZBgCIAEoCUIFqgECCANiCGVkaXRpb25zcOkH",
);
export type BindTaskThread = Message<"trogonai.t3code.tasks.v1alpha1.BindTaskThread"> & {
  taskId: string;
  threadId: string;
};
export const BindTaskThreadSchema: GenMessage<BindTaskThread> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_bind_task_thread,
  0,
);
