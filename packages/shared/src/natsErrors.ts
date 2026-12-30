import * as Schema from "effect/Schema";

/** Why a tunnel cannot be opened or used, in words for the person using it. */
export class NatsTunnelError extends Schema.TaggedError<NatsTunnelError>()("NatsTunnelError", {
  reason: Schema.String,
  cause: Schema.optionalKey(Schema.Defect()),
}) {
  override get message(): string {
    return this.reason;
  }
}

export const isNatsTunnelError = Schema.is(NatsTunnelError);

/** The tunnel is over, and not because this side ended it. */
export class NatsTunnelClosed extends Schema.TaggedError<NatsTunnelClosed>()("NatsTunnelClosed", {
  code: Schema.Number,
  reason: Schema.String,
  /** False when the tunnel broke instead of being closed by the other side. */
  clean: Schema.Boolean,
}) {
  override get message(): string {
    return this.reason || "The other side closed the connection.";
  }
}

export const isNatsTunnelClosed = Schema.is(NatsTunnelClosed);
