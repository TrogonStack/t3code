import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_queries_v1alpha1_list_tasks_request: GenFile = fileDesc(
  "Cj90cm9nb25haS90M2NvZGUvdGFza3MvcXVlcmllcy92MWFscGhhMS9saXN0X3Rhc2tzX3JlcXVlc3QucHJvdG8SJnRyb2dvbmFpLnQzY29kZS50YXNrcy5xdWVyaWVzLnYxYWxwaGExIhIKEExpc3RUYXNrc1JlcXVlc3RiCGVkaXRpb25zcOkH",
);
export type ListTasksRequest =
  Message<"trogonai.t3code.tasks.queries.v1alpha1.ListTasksRequest"> & {};
export const ListTasksRequestSchema: GenMessage<ListTasksRequest> = messageDesc(
  file_trogonai_t3code_tasks_queries_v1alpha1_list_tasks_request,
  0,
);
