import type { GenEnum, GenFile } from "@bufbuild/protobuf/codegenv2";
import { enumDesc, fileDesc } from "@bufbuild/protobuf/codegenv2";
export const file_trogonai_t3code_tasks_v1alpha1_run_outcome: GenFile = fileDesc(
  "CjB0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvcnVuX291dGNvbWUucHJvdG8SHnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMSpcCgpSdW5PdXRjb21lEhsKF1JVTl9PVVRDT01FX1VOU1BFQ0lGSUVEEAASGQoVUlVOX09VVENPTUVfU1VDQ0VFREVEEAESFgoSUlVOX09VVENPTUVfRkFJTEVEEAJiCGVkaXRpb25zcOkH",
);
export const RunOutcome = {
  UNSPECIFIED: 0,
  SUCCEEDED: 1,
  FAILED: 2,
} as const;
export type RunOutcome = (typeof RunOutcome)[keyof typeof RunOutcome];
export const RunOutcomeSchema: GenEnum<RunOutcome> = enumDesc(
  file_trogonai_t3code_tasks_v1alpha1_run_outcome,
  0,
);
