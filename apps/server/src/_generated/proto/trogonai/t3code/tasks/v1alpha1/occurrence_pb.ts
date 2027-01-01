import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Timestamp } from "@bufbuild/protobuf/wkt";
import { file_google_protobuf_timestamp } from "@bufbuild/protobuf/wkt";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_occurrence: GenFile = fileDesc(
  "Ci90cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvb2NjdXJyZW5jZS5wcm90bxIedHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExInAKCk9jY3VycmVuY2USGgoLc2NoZWR1bGVfaWQYASABKAlCBaoBAggDEhcKCHNlcXVlbmNlGAIgASgEQgWqAQIIAxItCgJhdBgDIAEoCzIaLmdvb2dsZS5wcm90b2J1Zi5UaW1lc3RhbXBCBaoBAggDYghlZGl0aW9uc3DpBw",
  [file_google_protobuf_timestamp],
);
export type Occurrence = Message<"trogonai.t3code.tasks.v1alpha1.Occurrence"> & {
  scheduleId: string;
  sequence: bigint;
  at?: Timestamp | undefined;
};
export const OccurrenceSchema: GenMessage<Occurrence> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_occurrence,
  0,
);
