import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { TaskView } from "./task_view_pb.ts";
import { file_trogonai_t3code_tasks_queries_v1alpha1_task_view } from "./task_view_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_queries_v1alpha1_get_task_response: GenFile = fileDesc(
  "Cj50cm9nb25haS90M2NvZGUvdGFza3MvcXVlcmllcy92MWFscGhhMS9nZXRfdGFza19yZXNwb25zZS5wcm90bxImdHJvZ29uYWkudDNjb2RlLnRhc2tzLnF1ZXJpZXMudjFhbHBoYTEiWAoPR2V0VGFza1Jlc3BvbnNlEkUKBHRhc2sYASABKAsyMC50cm9nb25haS50M2NvZGUudGFza3MucXVlcmllcy52MWFscGhhMS5UYXNrVmlld0IFqgECCANiCGVkaXRpb25zcOkH",
  [file_trogonai_t3code_tasks_queries_v1alpha1_task_view],
);
export type GetTaskResponse = Message<"trogonai.t3code.tasks.queries.v1alpha1.GetTaskResponse"> & {
  task?: TaskView | undefined;
};
export const GetTaskResponseSchema: GenMessage<GetTaskResponse> = messageDesc(
  file_trogonai_t3code_tasks_queries_v1alpha1_get_task_response,
  0,
);
