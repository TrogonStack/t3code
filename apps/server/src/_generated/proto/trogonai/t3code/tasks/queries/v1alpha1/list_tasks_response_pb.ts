import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { TaskSummary } from "./task_summary_pb.ts";
import { file_trogonai_t3code_tasks_queries_v1alpha1_task_summary } from "./task_summary_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_queries_v1alpha1_list_tasks_response: GenFile = fileDesc(
  "CkB0cm9nb25haS90M2NvZGUvdGFza3MvcXVlcmllcy92MWFscGhhMS9saXN0X3Rhc2tzX3Jlc3BvbnNlLnByb3RvEiZ0cm9nb25haS50M2NvZGUudGFza3MucXVlcmllcy52MWFscGhhMSJXChFMaXN0VGFza3NSZXNwb25zZRJCCgV0YXNrcxgBIAMoCzIzLnRyb2dvbmFpLnQzY29kZS50YXNrcy5xdWVyaWVzLnYxYWxwaGExLlRhc2tTdW1tYXJ5YghlZGl0aW9uc3DpBw",
  [file_trogonai_t3code_tasks_queries_v1alpha1_task_summary],
);
export type ListTasksResponse =
  Message<"trogonai.t3code.tasks.queries.v1alpha1.ListTasksResponse"> & {
    tasks: TaskSummary[];
  };
export const ListTasksResponseSchema: GenMessage<ListTasksResponse> = messageDesc(
  file_trogonai_t3code_tasks_queries_v1alpha1_list_tasks_response,
  0,
);
