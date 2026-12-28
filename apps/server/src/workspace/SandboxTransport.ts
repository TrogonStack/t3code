import type { BrokerSandboxError, BrokerSandboxExecResult } from "@t3tools/contracts/brokerSandbox";
import type { SandboxProfileStatus } from "@t3tools/contracts/sandboxService";
import type * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";

import type { SandboxDescription } from "./SandboxDescribe.ts";
import type { SandboxSpec } from "./SandboxSpec.ts";

export const LeaseId = Schema.String.check(Schema.isPattern(/^[0-7][0-9A-HJKMNP-TV-Z]{25}$/));
export const Deadline = Schema.Struct({
  secs_since_epoch: Schema.Number.check(
    Schema.isInt(),
    Schema.isBetween({ minimum: 1, maximum: Math.floor(Number.MAX_SAFE_INTEGER / 1000) }),
  ),
});

/** What a stored row must match to be acted on with the current configuration. */
export type SandboxIdentity =
  | { readonly binary: string; readonly profile: string }
  | { readonly tenant: string; readonly endpoint: string };

export interface SandboxLease {
  readonly leaseId: string;
  readonly provider: string;
  readonly deadlineMs: number;
}

export interface SandboxTransportStatus {
  readonly connection: SandboxProfileStatus["connection"];
  readonly providers: ReadonlyArray<{ readonly kind: string; readonly live_workers: number }>;
}

/**
 * How the sandbox platform is reached. It holds no rows and applies no policy.
 * Operations take the identity the caller recorded or checked, and send nothing to any other.
 */
export interface SandboxTransport {
  readonly identity: Effect.Effect<SandboxIdentity, BrokerSandboxError>;
  readonly describe: Effect.Effect<SandboxDescription>;
  readonly status: Effect.Effect<SandboxTransportStatus>;
  /** Blocks all network access. `name` makes a retry return the same sandbox. */
  readonly create: (input: {
    readonly identity: SandboxIdentity;
    readonly name: string;
    readonly provider: string;
    readonly image: string;
    /** For a transport that sends the spec itself. */
    readonly spec: SandboxSpec | undefined;
    readonly timeoutMs: number;
  }) => Effect.Effect<SandboxLease, BrokerSandboxError>;
  readonly find: (
    identity: SandboxIdentity,
    name: string,
  ) => Effect.Effect<
    (SandboxLease & { readonly name?: string; readonly status: string }) | undefined,
    BrokerSandboxError
  >;
  readonly exec: (
    identity: SandboxIdentity,
    leaseId: string,
    command: string,
  ) => Effect.Effect<BrokerSandboxExecResult, BrokerSandboxError>;
  readonly remove: (
    identity: SandboxIdentity,
    leaseId: string,
  ) => Effect.Effect<string, BrokerSandboxError>;
}
