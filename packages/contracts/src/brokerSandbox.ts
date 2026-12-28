import * as Schema from "effect/Schema";
import { ThreadId, ProjectId } from "./baseSchemas.ts";
import { CommandId, NonNegativeInt, TrimmedNonEmptyString } from "./baseSchemas.ts";

export const BrokerSandboxResourceId = TrimmedNonEmptyString.pipe(
  Schema.brand("BrokerSandboxResourceId"),
);
export type BrokerSandboxResourceId = typeof BrokerSandboxResourceId.Type;

export const SandboxProviderId = TrimmedNonEmptyString.check(
  Schema.isPattern(/^[a-z][a-z0-9_-]{0,63}$/),
);
export type SandboxProviderId = typeof SandboxProviderId.Type;

export const BrokerSandboxOffering = Schema.Struct({
  provider: SandboxProviderId,
  displayName: TrimmedNonEmptyString,
  shell: Schema.Boolean,
  maxLifetimeSeconds: Schema.optionalKey(Schema.Int.check(Schema.isGreaterThan(0))),
  unavailableReason: Schema.optionalKey(
    Schema.Literals(["network-policy", "no-image", "lifetime-too-short"]),
  ),
});
export type BrokerSandboxOffering = typeof BrokerSandboxOffering.Type;

export const BrokerSandboxResource = Schema.Struct({
  id: BrokerSandboxResourceId,
  name: TrimmedNonEmptyString,
  provider: SandboxProviderId,
  providerName: Schema.optionalKey(TrimmedNonEmptyString),
  shell: Schema.optionalKey(Schema.Boolean),
  leaseId: Schema.NullOr(TrimmedNonEmptyString),
  state: Schema.Literals(["creating", "running", "paused", "stopping", "stopped", "unknown"]),
  deadlineMs: Schema.NullOr(NonNegativeInt),
  createdAtMs: NonNegativeInt,
  observedAtMs: Schema.NullOr(NonNegativeInt),
  conversationCount: NonNegativeInt,
});
export type BrokerSandboxResource = typeof BrokerSandboxResource.Type;

export const BrokerSandboxList = Schema.Struct({
  configured: Schema.Boolean,
  conversationConfigured: Schema.optionalKey(Schema.Boolean),
  configurationStatus: Schema.optionalKey(Schema.Literals(["not-configured", "ready", "error"])),
  configuration: Schema.optionalKey(
    Schema.Struct({
      provider: Schema.optionalKey(SandboxProviderId),
      providerName: Schema.optionalKey(TrimmedNonEmptyString),
      profile: TrimmedNonEmptyString.check(Schema.isPattern(/^[A-Za-z0-9_][A-Za-z0-9._-]{0,127}$/)),
      // Absent for the CLI. With NATS, `profile` is not a CLI profile.
      transport: Schema.optionalKey(Schema.Literal("nats")),
    }),
  ),
  connection: Schema.optionalKey(
    Schema.Literals(["connected", "configuration-error", "unreachable", "unsupported"]),
  ),
  offerings: Schema.optionalKey(Schema.Array(BrokerSandboxOffering)),
  resources: Schema.Array(BrokerSandboxResource),
});
export type BrokerSandboxList = typeof BrokerSandboxList.Type;

// Released clients only decode "e2b", so other providers are sent only on request.
export const BrokerSandboxListInput = Schema.Struct({
  allProviders: Schema.optionalKey(Schema.Boolean),
});
export type BrokerSandboxListInput = typeof BrokerSandboxListInput.Type;

export const BrokerSandboxListConversationsInput = Schema.Struct({
  id: BrokerSandboxResourceId,
  cursor: Schema.optional(ThreadId),
  limit: Schema.optional(Schema.Int.check(Schema.isBetween({ minimum: 1, maximum: 50 }))),
});
export type BrokerSandboxListConversationsInput = typeof BrokerSandboxListConversationsInput.Type;
export const BrokerSandboxConversation = Schema.Struct({
  threadId: ThreadId,
  title: TrimmedNonEmptyString,
  active: Schema.Boolean,
  createdAtMs: NonNegativeInt,
});
export type BrokerSandboxConversation = typeof BrokerSandboxConversation.Type;
export const BrokerSandboxListConversationsResult = Schema.Struct({
  conversations: Schema.Array(BrokerSandboxConversation),
  nextCursor: Schema.NullOr(ThreadId),
});
export type BrokerSandboxListConversationsResult = typeof BrokerSandboxListConversationsResult.Type;

export const BrokerSandboxCreateInput = Schema.Struct({
  requestId: CommandId,
  name: TrimmedNonEmptyString.check(Schema.isMaxLength(128)),
  provider: Schema.optional(SandboxProviderId),
  timeoutMs: Schema.optional(
    Schema.Int.check(Schema.isBetween({ minimum: 60_000, maximum: 3_600_000 })),
  ),
});
export type BrokerSandboxCreateInput = typeof BrokerSandboxCreateInput.Type;

export const BrokerSandboxStartConversationInput = Schema.Struct({
  id: BrokerSandboxResourceId,
  requestId: CommandId,
});
export type BrokerSandboxStartConversationInput = typeof BrokerSandboxStartConversationInput.Type;
export const BrokerSandboxStartConversationResult = Schema.Struct({
  threadId: ThreadId,
  projectId: ProjectId,
});
export type BrokerSandboxStartConversationResult = typeof BrokerSandboxStartConversationResult.Type;

export const BrokerSandboxResourceInput = Schema.Struct({ id: BrokerSandboxResourceId });
export const BrokerSandboxExecInput = Schema.Struct({
  id: BrokerSandboxResourceId,
  command: TrimmedNonEmptyString.check(Schema.isMaxLength(4096), Schema.isPattern(/^[^\0]*$/)),
});
export type BrokerSandboxExecInput = typeof BrokerSandboxExecInput.Type;
export const BrokerSandboxExecResult = Schema.Struct({
  stdout: Schema.String,
  stderr: Schema.String,
  exitCode: Schema.NullOr(Schema.Int),
  truncated: Schema.Boolean,
});
export type BrokerSandboxExecResult = typeof BrokerSandboxExecResult.Type;

export class BrokerSandboxError extends Schema.TaggedError<BrokerSandboxError>()(
  "BrokerSandboxError",
  {
    category: Schema.Literals([
      "in-use",
      "unsupported-mode",
      "configuration",
      "not-found",
      "not-running",
      "conflict",
      "unavailable",
      "invalid-receipt",
    ]),
    reason: Schema.optionalKey(
      Schema.Literals([
        "not-offered",
        "network-policy",
        "no-image",
        "lifetime-too-short",
        "lifetime-exceeded",
        "no-shell",
        "unreachable",
        "denied",
      ]),
    ),
    cause: Schema.optional(Schema.Defect()),
  },
) {
  override get message(): string {
    switch (this.reason) {
      case "not-offered":
        return "The sandbox platform does not currently offer that provider.";
      case "network-policy":
        return "That provider cannot block all network access, which T3 Code requires for every sandbox.";
      case "no-image":
        return "That provider has no sandbox image. Configure one on the managing environment.";
      case "lifetime-too-short":
        return "That provider's maximum lifetime is under one minute, the shortest sandbox T3 Code creates.";
      case "lifetime-exceeded":
        return "The requested lifetime is longer than that provider allows. Choose a shorter one.";
      case "unreachable":
        return "The sandbox broker did not answer. Refresh to check the sandbox state.";
      case "denied":
        return "The sandbox broker refused this request. Check the server's NATS permissions and API key.";
      case "no-shell":
        return "That sandbox provider does not support running commands.";
    }
    switch (this.category) {
      case "in-use":
        return "Stop active conversation work before deleting this sandbox. Conversation history will be kept.";
      case "unsupported-mode":
        return "Sandbox execution requires a full-access conversation permitted by this environment.";
      case "configuration":
        return "The sandbox broker configuration is unavailable or changed.";
      case "not-found":
        return "This environment does not own that sandbox resource.";
      case "not-running":
        return "The sandbox is not confirmed running.";
      case "conflict":
        return "This sandbox request was already used with different settings.";
      case "invalid-receipt":
        return "The sandbox broker returned an invalid or mismatched receipt.";
      case "unavailable":
        return "The sandbox broker could not confirm the operation. Refresh to check its state.";
    }
  }
}
