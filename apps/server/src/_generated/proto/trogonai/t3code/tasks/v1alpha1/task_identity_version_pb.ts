import type { GenEnum, GenFile } from "@bufbuild/protobuf/codegenv2";
import { enumDesc, fileDesc } from "@bufbuild/protobuf/codegenv2";
export const file_trogonai_t3code_tasks_v1alpha1_task_identity_version: GenFile = fileDesc(
  "Cjp0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvdGFza19pZGVudGl0eV92ZXJzaW9uLnByb3RvEh50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEqWgoTVGFza0lkZW50aXR5VmVyc2lvbhIlCiFUQVNLX0lERU5USVRZX1ZFUlNJT05fVU5TUEVDSUZJRUQQABIcChhUQVNLX0lERU5USVRZX1ZFUlNJT05fVjEQAWIIZWRpdGlvbnNw6Qc",
);
export const TaskIdentityVersion = {
  UNSPECIFIED: 0,
  V1: 1,
} as const;
export type TaskIdentityVersion = (typeof TaskIdentityVersion)[keyof typeof TaskIdentityVersion];
export const TaskIdentityVersionSchema: GenEnum<TaskIdentityVersion> = enumDesc(
  file_trogonai_t3code_tasks_v1alpha1_task_identity_version,
  0,
);
