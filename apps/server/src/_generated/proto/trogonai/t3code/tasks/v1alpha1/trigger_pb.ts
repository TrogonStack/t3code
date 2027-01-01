import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Duration, Timestamp } from "@bufbuild/protobuf/wkt";
import {
  file_google_protobuf_duration,
  file_google_protobuf_timestamp,
} from "@bufbuild/protobuf/wkt";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_trigger: GenFile = fileDesc(
  "Cix0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvdHJpZ2dlci5wcm90bxIedHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExIvEDCgdUcmlnZ2VyEkQKCGludGVydmFsGAEgASgLMjAudHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExLlRyaWdnZXIuSW50ZXJ2YWxIABJHCgpmaXhlZF90aW1lGAIgASgLMjEudHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExLlRyaWdnZXIuRml4ZWRUaW1lSAASPAoEb25jZRgDIAEoCzIsLnRyb2dvbmFpLnQzY29kZS50YXNrcy52MWFscGhhMS5UcmlnZ2VyLk9uY2VIABpxCghJbnRlcnZhbBIvCgVldmVyeRgBIAEoCzIZLmdvb2dsZS5wcm90b2J1Zi5EdXJhdGlvbkIFqgECCAMSNAoJc3RhcnRzX2F0GAIgASgLMhouZ29vZ2xlLnByb3RvYnVmLlRpbWVzdGFtcEIFqgECCAMaYwoJRml4ZWRUaW1lEhMKBGhvdXIYASABKA1CBaoBAggDEhUKBm1pbnV0ZRgCIAEoDUIFqgECCAMSEAoId2Vla2RheXMYAyADKA0SGAoJdGltZV96b25lGAQgASgJQgWqAQIIAxo5CgRPbmNlEjEKBnJ1bl9hdBgBIAEoCzIaLmdvb2dsZS5wcm90b2J1Zi5UaW1lc3RhbXBCBaoBAggDQgYKBGtpbmRiCGVkaXRpb25zcOkH",
  [file_google_protobuf_duration, file_google_protobuf_timestamp],
);
export type Trigger = Message<"trogonai.t3code.tasks.v1alpha1.Trigger"> & {
  kind:
    | {
        value: Trigger_Interval;
        case: "interval";
      }
    | {
        value: Trigger_FixedTime;
        case: "fixedTime";
      }
    | {
        value: Trigger_Once;
        case: "once";
      }
    | { case: undefined; value?: undefined };
};
export const TriggerSchema: GenMessage<Trigger> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_trigger,
  0,
);
export type Trigger_Interval = Message<"trogonai.t3code.tasks.v1alpha1.Trigger.Interval"> & {
  every?: Duration | undefined;
  startsAt?: Timestamp | undefined;
};
export const Trigger_IntervalSchema: GenMessage<Trigger_Interval> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_trigger,
  0,
  0,
);
export type Trigger_FixedTime = Message<"trogonai.t3code.tasks.v1alpha1.Trigger.FixedTime"> & {
  hour: number;
  minute: number;
  weekdays: number[];
  timeZone: string;
};
export const Trigger_FixedTimeSchema: GenMessage<Trigger_FixedTime> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_trigger,
  0,
  1,
);
export type Trigger_Once = Message<"trogonai.t3code.tasks.v1alpha1.Trigger.Once"> & {
  runAt?: Timestamp | undefined;
};
export const Trigger_OnceSchema: GenMessage<Trigger_Once> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_trigger,
  0,
  2,
);
