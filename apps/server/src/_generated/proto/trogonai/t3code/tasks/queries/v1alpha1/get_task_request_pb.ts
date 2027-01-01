import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_queries_v1alpha1_get_task_request: GenFile = fileDesc(
  "Cj10cm9nb25haS90M2NvZGUvdGFza3MvcXVlcmllcy92MWFscGhhMS9nZXRfdGFza19yZXF1ZXN0LnByb3RvEiZ0cm9nb25haS50M2NvZGUudGFza3MucXVlcmllcy52MWFscGhhMSI/Cg5HZXRUYXNrUmVxdWVzdBIRCgd0YXNrX2lkGAEgASgJSAASEgoIdGFza19rZXkYAiABKAlIAEIGCgR0YXNrYghlZGl0aW9uc3DpBw",
);
export type GetTaskRequest = Message<"trogonai.t3code.tasks.queries.v1alpha1.GetTaskRequest"> & {
  task:
    | {
        value: string;
        case: "taskId";
      }
    | {
        value: string;
        case: "taskKey";
      }
    | { case: undefined; value?: undefined };
};
export const GetTaskRequestSchema: GenMessage<GetTaskRequest> = messageDesc(
  file_trogonai_t3code_tasks_queries_v1alpha1_get_task_request,
  0,
);
