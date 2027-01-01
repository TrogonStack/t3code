import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { TaskIdentityVersion } from "./task_identity_version_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_task_identity_version } from "./task_identity_version_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_task_identity: GenFile = fileDesc(
  "CjJ0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvdGFza19pZGVudGl0eS5wcm90bxIedHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExIoIBCgxUYXNrSWRlbnRpdHkSEQoCaWQYASABKAlCBaoBAggDEhIKA2tleRgCIAEoCUIFqgECCAMSSwoHdmVyc2lvbhgDIAEoDjIzLnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMS5UYXNrSWRlbnRpdHlWZXJzaW9uQgWqAQIIA2IIZWRpdGlvbnNw6Qc",
  [file_trogonai_t3code_tasks_v1alpha1_task_identity_version],
);
export type TaskIdentity = Message<"trogonai.t3code.tasks.v1alpha1.TaskIdentity"> & {
  id: string;
  key: string;
  version: TaskIdentityVersion;
};
export const TaskIdentitySchema: GenMessage<TaskIdentity> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_task_identity,
  0,
);
