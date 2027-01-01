import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import { file_google_protobuf_struct } from "@bufbuild/protobuf/wkt";
import type { Trigger } from "./trigger_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_trigger } from "./trigger_pb.ts";
import type { JsonObject, Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_task_definition: GenFile = fileDesc(
  "CjR0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvdGFza19kZWZpbml0aW9uLnByb3RvEh50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEi3AEKDlRhc2tEZWZpbml0aW9uEhQKBXRpdGxlGAEgASgJQgWqAQIIAxIVCgZwcm9tcHQYAiABKAlCBaoBAggDEhkKCnByb2plY3RfaWQYAyABKAlCBaoBAggDEhEKCXRocmVhZF9pZBgEIAEoCRI/Cgd0cmlnZ2VyGAUgASgLMicudHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExLlRyaWdnZXJCBaoBAggDEi4KBmxhdW5jaBgGIAEoCzIXLmdvb2dsZS5wcm90b2J1Zi5TdHJ1Y3RCBaoBAggDYghlZGl0aW9uc3DpBw",
  [file_google_protobuf_struct, file_trogonai_t3code_tasks_v1alpha1_trigger],
);
export type TaskDefinition = Message<"trogonai.t3code.tasks.v1alpha1.TaskDefinition"> & {
  title: string;
  prompt: string;
  projectId: string;
  threadId: string;
  trigger?: Trigger | undefined;
  launch?: JsonObject | undefined;
};
export const TaskDefinitionSchema: GenMessage<TaskDefinition> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_task_definition,
  0,
);
