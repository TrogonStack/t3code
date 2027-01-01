import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Timestamp } from "@bufbuild/protobuf/wkt";
import { file_google_protobuf_timestamp } from "@bufbuild/protobuf/wkt";
import type { ManualRun } from "./manual_run_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_manual_run } from "./manual_run_pb.ts";
import type { Occurrence } from "./occurrence_pb.ts";
import { file_trogonai_t3code_tasks_v1alpha1_occurrence } from "./occurrence_pb.ts";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_start_task_run: GenFile = fileDesc(
  "CjN0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvc3RhcnRfdGFza19ydW4ucHJvdG8SHnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMSL9AQoMU3RhcnRUYXNrUnVuEhYKB3Rhc2tfaWQYASABKAlCBaoBAggDEhUKBnJ1bl9pZBgCIAEoCUIFqgECCAMSNQoKc3RhcnRlZF9hdBgDIAEoCzIaLmdvb2dsZS5wcm90b2J1Zi5UaW1lc3RhbXBCBaoBAggDEjsKBm1hbnVhbBgEIAEoCzIpLnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMS5NYW51YWxSdW5IABJACgpvY2N1cnJlbmNlGAUgASgLMioudHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExLk9jY3VycmVuY2VIAEIICgZzb3VyY2ViCGVkaXRpb25zcOkH",
  [
    file_google_protobuf_timestamp,
    file_trogonai_t3code_tasks_v1alpha1_manual_run,
    file_trogonai_t3code_tasks_v1alpha1_occurrence,
  ],
);
export type StartTaskRun = Message<"trogonai.t3code.tasks.v1alpha1.StartTaskRun"> & {
  taskId: string;
  runId: string;
  startedAt?: Timestamp | undefined;
  source:
    | {
        value: ManualRun;
        case: "manual";
      }
    | {
        value: Occurrence;
        case: "occurrence";
      }
    | { case: undefined; value?: undefined };
};
export const StartTaskRunSchema: GenMessage<StartTaskRun> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_start_task_run,
  0,
);
