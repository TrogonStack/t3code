import { utf8ToBytes } from "@noble/hashes/utils.js";
import * as Base64Url from "effect/encoding/Base64Url";
import * as Result from "effect/Result";
import * as Schema from "effect/Schema";

import { noiseAnswer, noiseGreet, type NoiseKeyPair, type NoiseKeys } from "./natsNoise.ts";
import { NATS_SUBJECT_TOKEN } from "./natsSubjects.ts";

const NATS_TUNNEL_VERSION = 2;
const TUNNEL_ID = /^[A-Za-z0-9_-]{16,64}$/;

/** What a device asks every host of an environment for. What it wants there is sent sealed, later. */
const NatsTunnelOpen = Schema.Struct({
  version: Schema.Literal(NATS_TUNNEL_VERSION),
  id: Schema.String.check(Schema.isPattern(TUNNEL_ID)),
  handshake: Schema.String,
  /** The device was told by its pairing link to send its frames as they are. */
  unencrypted: Schema.optionalKey(Schema.Literal(true)),
});
export type NatsTunnelOpen = typeof NatsTunnelOpen.Type;

/** What each host answers. The device picks one by sending its request there. */
const NatsTunnelOpenReply = Schema.Struct({
  accepted: Schema.Boolean,
  handshake: Schema.optionalKey(Schema.String),
  /** Anyone who may publish to the inbox can write this. */
  reason: Schema.optionalKey(Schema.String),
});
export type NatsTunnelOpenReply = typeof NatsTunnelOpenReply.Type;

export const decodeNatsTunnelOpen = Schema.decodeUnknownSync(Schema.fromJsonString(NatsTunnelOpen));
export const decodeNatsTunnelOpenReply = Schema.decodeUnknownEffect(
  Schema.fromJsonString(NatsTunnelOpenReply),
);

/** A handshake made for one tunnel fits no other tunnel, environment, version or kind. */
const prologue = (environmentId: string, id: string, encrypted: boolean): Uint8Array =>
  utf8ToBytes(
    JSON.stringify([
      "t3code nats tunnel",
      NATS_TUNNEL_VERSION,
      environmentId,
      id,
      // Nobody on the way can ask for less than the device did.
      ...(encrypted ? [] : ["unencrypted"]),
    ]),
  );

const decodeBytes = (text: string): Uint8Array =>
  Result.getOrElse(Base64Url.decode(text), () => new Uint8Array(0));

export interface NatsOffer {
  /** The host that answered, as the `up` token that reaches it and no other. */
  readonly to: string;
  readonly keys: NoiseKeys | null;
}

/** The device's side. `hostKey` is the one its pairing link carried. */
export const greetNatsHost = (input: {
  readonly hostKey: string;
  readonly environmentId: string;
  readonly id: string;
  readonly encrypted: boolean;
}) => {
  const greeting = noiseGreet({
    hostKey: decodeBytes(input.hostKey),
    prologue: prologue(input.environmentId, input.id, input.encrypted),
  });
  const open: NatsTunnelOpen = {
    version: NATS_TUNNEL_VERSION,
    id: input.id,
    handshake: Base64Url.encode(greeting.message),
    ...(input.encrypted ? {} : { unencrypted: true }),
  };
  return {
    open: JSON.stringify(open),
    /** Null when the offer is not from the host this device was paired with. */
    readOffer: (handshake: string): NatsOffer | null => {
      const finished = greeting.finish(decodeBytes(handshake));
      if (finished === null) return null;
      const to = new TextDecoder().decode(finished.payload);
      return NATS_SUBJECT_TOKEN.test(to)
        ? { to, keys: input.encrypted ? finished.keys : null }
        : null;
    },
  };
};

/** The host's side. Null when the device was paired with another key. */
export const offerNatsTunnel = (input: {
  readonly host: NoiseKeyPair;
  readonly environmentId: string;
  readonly open: NatsTunnelOpen;
  readonly to: string;
}): { readonly handshake: string; readonly keys: NoiseKeys | null } | null => {
  const encrypted = input.open.unencrypted !== true;
  const answer = noiseAnswer({
    host: input.host,
    prologue: prologue(input.environmentId, input.open.id, encrypted),
    greeting: decodeBytes(input.open.handshake),
    payload: utf8ToBytes(input.to),
  });
  return (
    answer && {
      handshake: Base64Url.encode(answer.message),
      keys: encrypted ? answer.keys : null,
    }
  );
};
