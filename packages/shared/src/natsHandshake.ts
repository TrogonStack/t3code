import * as Schema from "effect/Schema";

import { NatsHeaderList } from "./natsFrames.ts";
import { NATS_SUBJECT_TOKEN } from "./natsSubjects.ts";

export const NATS_TUNNEL_VERSION = 1;
const TUNNEL_ID = /^[A-Za-z0-9_-]{16,64}$/;

/** What a device asks every host of an environment for. */
export const NatsTunnelOpen = Schema.Struct({
  version: Schema.Literal(NATS_TUNNEL_VERSION),
  id: Schema.String.check(Schema.isPattern(TUNNEL_ID)),
  kind: Schema.Literals(["http", "websocket"]),
  method: Schema.String.check(Schema.isPattern(/^[A-Z]{1,16}$/)),
  host: Schema.String.check(Schema.isPattern(/^[a-z0-9.-]{1,253}$/)),
  // One leading slash: `//host` would name another authority.
  path: Schema.String.check(Schema.isPattern(/^\/(?!\/)[\x21-\x7e]*$/)),
  headers: NatsHeaderList,
});
export type NatsTunnelOpen = typeof NatsTunnelOpen.Type;

/** What each host answers. The device picks one by sending to its `to`. */
export const NatsTunnelOpenReply = Schema.Struct({
  accepted: Schema.Boolean,
  /** The host that answered, as the `up` token that reaches it and no other. */
  to: Schema.optionalKey(Schema.String.check(Schema.isPattern(NATS_SUBJECT_TOKEN))),
  reason: Schema.optionalKey(Schema.String),
});

export type NatsTunnelOpenReply = typeof NatsTunnelOpenReply.Type;

export const decodeNatsTunnelOpen = Schema.decodeUnknownSync(Schema.fromJsonString(NatsTunnelOpen));
export const encodeNatsTunnelOpen = Schema.encodeEffect(Schema.fromJsonString(NatsTunnelOpen));
export const decodeNatsTunnelOpenReply = Schema.decodeUnknownEffect(
  Schema.fromJsonString(NatsTunnelOpenReply),
);
