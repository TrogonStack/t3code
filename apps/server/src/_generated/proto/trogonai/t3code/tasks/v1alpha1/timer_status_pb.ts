import type { GenFile, GenMessage } from "@bufbuild/protobuf/codegenv2";
import { fileDesc, messageDesc } from "@bufbuild/protobuf/codegenv2";
import type { Message } from "@bufbuild/protobuf";
export const file_trogonai_t3code_tasks_v1alpha1_timer_status: GenFile = fileDesc(
  "CjF0cm9nb25haS90M2NvZGUvdGFza3MvdjFhbHBoYTEvdGltZXJfc3RhdHVzLnByb3RvEh50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEiogIKC1RpbWVyU3RhdHVzEkYKB3BlbmRpbmcYASABKAsyMy50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEuVGltZXJTdGF0dXMuUGVuZGluZ0gAEkIKBWFybWVkGAIgASgLMjEudHJvZ29uYWkudDNjb2RlLnRhc2tzLnYxYWxwaGExLlRpbWVyU3RhdHVzLkFybWVkSAASSAoIcmVqZWN0ZWQYAyABKAsyNC50cm9nb25haS50M2NvZGUudGFza3MudjFhbHBoYTEuVGltZXJTdGF0dXMuUmVqZWN0ZWRIABoJCgdQZW5kaW5nGgcKBUFybWVkGiEKCFJlamVjdGVkEhUKBnJlYXNvbhgBIAEoCUIFqgECCANCBgoEa2luZGIIZWRpdGlvbnNw6Qc",
);
export type TimerStatus = Message<"trogonai.t3code.tasks.v1alpha1.TimerStatus"> & {
  kind:
    | {
        value: TimerStatus_Pending;
        case: "pending";
      }
    | {
        value: TimerStatus_Armed;
        case: "armed";
      }
    | {
        value: TimerStatus_Rejected;
        case: "rejected";
      }
    | { case: undefined; value?: undefined };
};
export const TimerStatusSchema: GenMessage<TimerStatus> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_timer_status,
  0,
);
export type TimerStatus_Pending =
  Message<"trogonai.t3code.tasks.v1alpha1.TimerStatus.Pending"> & {};
export const TimerStatus_PendingSchema: GenMessage<TimerStatus_Pending> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_timer_status,
  0,
  0,
);
export type TimerStatus_Armed = Message<"trogonai.t3code.tasks.v1alpha1.TimerStatus.Armed"> & {};
export const TimerStatus_ArmedSchema: GenMessage<TimerStatus_Armed> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_timer_status,
  0,
  1,
);
export type TimerStatus_Rejected =
  Message<"trogonai.t3code.tasks.v1alpha1.TimerStatus.Rejected"> & {
    reason: string;
  };
export const TimerStatus_RejectedSchema: GenMessage<TimerStatus_Rejected> = messageDesc(
  file_trogonai_t3code_tasks_v1alpha1_timer_status,
  0,
  2,
);
