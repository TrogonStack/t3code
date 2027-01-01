import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Occurrence } from "./occurrence_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_occurrence } from "./occurrence_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_skip_task_occurrence: GenFile = fileDesc(
  "Cjl0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvc2tpcF90YXNrX29jY3VycmVuY2UucHJvdG8SHnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMSJzChJTa2lwVGFza09jY3VycmVuY2USFgoHdGFza19pZBgBIAEoCUIFqgECCAMSRQoKb2NjdXJyZW5jZRgCIAEoCzIqLnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMS5PY2N1cnJlbmNlQgWqAQIIA2IIZWRpdGlvbnNw6Qc",
  [file_trogonai_t3code_tasks_v1alpha1_occurrence],
);
export type SkipTaskOccurrence = Message<"trogonai.t3code.tasks.v1alpha1.SkipTaskOccurrence"> & {
  taskId: string;
  occurrence?: Occurrence | undefined;
};
export const SkipTaskOccurrenceSchema: GenMessage<SkipTaskOccurrence> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_skip_task_occurrence,
  0,
);
