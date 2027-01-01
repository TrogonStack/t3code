import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_manual_run: GenFile = fileDesc(
  "Ci90cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvbWFudWFsX3J1bi5wcm90bxIedHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExIgsKCU1hbnVhbFJ1bmIIZWRpdGlvbnNw6Qc",
);
export type ManualRun = Message<"trogonai.t3code.tasks.v1alpha1.ManualRun"> & {};
export const ManualRunSchema: GenMessage<ManualRun> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_manual_run,
  0,
);
