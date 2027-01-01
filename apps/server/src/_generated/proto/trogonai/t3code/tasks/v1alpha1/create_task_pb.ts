import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { TaskDefinition } from "./task_definition_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_task_definition } from "./task_definition_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_create_task: GenFile = fileDesc(
  "CjB0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvY3JlYXRlX3Rhc2sucHJvdG8SHnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMSKIAQoKQ3JlYXRlVGFzaxIXCgh0YXNrX2tleRgBIAEoCUIFqgECCAMSSQoKZGVmaW5pdGlvbhgCIAEoCzIuLnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMS5UYXNrRGVmaW5pdGlvbkIFqgECCAMSFgoHZW5hYmxlZBgDIAEoCEIFqgECCANiCGVkaXRpb25zcOkH",
  [file_trogonai_t3code_tasks_v1alpha1_task_definition],
);
export type CreateTask = Message<"trogonai.t3code.tasks.v1alpha1.CreateTask"> & {
  taskKey: string;
  definition?: TaskDefinition | undefined;
  enabled: boolean;
};
export const CreateTaskSchema: GenMessage<CreateTask> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_create_task,
  0,
);
