import type * as Effect from "effect/Effect";

import type { SandboxTransportStatus } from "./SandboxTransport.ts";

export interface SandboxStatusTarget {
  /** The CLI to probe, or for a NATS target only its identity. */
  readonly binary: string;
  readonly profile: string;
  /** Absent when every provider the platform offers is allowed. */
  readonly provider?: string;
  /** Set when the target is not probed through the CLI. */
  readonly nats?: Effect.Effect<SandboxTransportStatus>;
}
