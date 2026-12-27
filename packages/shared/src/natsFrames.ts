import * as Schema from "effect/Schema";

import { NOISE_TAG_BYTES, noiseOpen, noiseSeal } from "./natsNoise.ts";

/**
 * One message on the wire: `[sequence: 4 bytes]`, then `[type: 1 byte][payload]`, which is sealed
 * unless the tunnel has no keys.
 */
export interface Frame {
  readonly type: number;
  readonly sequence: number;
  readonly payload: Uint8Array;
}

const SEQUENCE_BYTES = 4;
const TYPE_BYTES = 1;
export const FRAME_OVERHEAD_BYTES = SEQUENCE_BYTES + TYPE_BYTES + NOISE_TAG_BYTES;
/** Another frame would seal two with one nonce. */
export const MAX_FRAMES = 2 ** 32;

export const FrameType = {
  /** Status and headers of an answer. */
  Head: 0,
  /** A whole message, or the last part of one. */
  Binary: 1,
  Text: 2,
  /** A part of a message that did not fit one frame. */
  BinaryPart: 3,
  TextPart: 4,
  /** The sender has nothing more to send, and still reads. */
  End: 5,
  Close: 6,
  /** The reader has read this many bytes, so the sender may send as many again. */
  Credit: 7,
  Ping: 8,
  /** What the device wants. Always its first, unless it closes instead. */
  Request: 9,
} as const;

export const NatsHeaderList = Schema.Array(Schema.Tuple([Schema.String, Schema.String]));

export const NatsTunnelHead = Schema.Struct({
  status: Schema.Int,
  headers: NatsHeaderList,
});
export type NatsTunnelHead = typeof NatsTunnelHead.Type;

export const NatsTunnelRequest = Schema.Struct({
  kind: Schema.Literals(["http", "websocket"]),
  method: Schema.String.check(Schema.isPattern(/^[A-Z]{1,16}$/)),
  host: Schema.String.check(Schema.isPattern(/^[a-z0-9.-]{1,253}$/)),
  // One leading slash: `//host` would name another authority.
  path: Schema.String.check(Schema.isPattern(/^\/(?!\/)[\x21-\x7e]*$/)),
  headers: NatsHeaderList,
});
export type NatsTunnelRequest = typeof NatsTunnelRequest.Type;

const encoder = new TextEncoder();
const decoder = new TextDecoder();
const parseHead = Schema.decodeUnknownSync(Schema.fromJsonString(NatsTunnelHead));
const parseRequest = Schema.decodeUnknownSync(Schema.fromJsonString(NatsTunnelRequest));

export const sealFrame = (
  key: Uint8Array | null,
  { type, sequence, payload }: Frame,
): Uint8Array => {
  const tagBytes = key === null ? 0 : NOISE_TAG_BYTES;
  const data = new Uint8Array(SEQUENCE_BYTES + TYPE_BYTES + payload.byteLength + tagBytes);
  new DataView(data.buffer).setUint32(0, sequence);
  data[SEQUENCE_BYTES] = type;
  data.set(payload, SEQUENCE_BYTES + TYPE_BYTES);
  if (key === null) return data;
  // Sealed in place, which saves a copy of every payload.
  const sealed = data.subarray(SEQUENCE_BYTES);
  noiseSeal(key, sequence, sealed.subarray(0, -NOISE_TAG_BYTES), undefined, sealed);
  return data;
};

/** Its place among the frames. Not to be believed before the frame is opened. */
export const readSequence = (data: Uint8Array): number =>
  data.byteLength < SEQUENCE_BYTES
    ? -1
    : new DataView(data.buffer, data.byteOffset, data.byteLength).getUint32(0);

/** Null when the other side did not seal it, whoever sent it. */
export const openFrame = (key: Uint8Array | null, data: Uint8Array): Frame | null => {
  const sequence = readSequence(data);
  const sealed = data.subarray(SEQUENCE_BYTES);
  const opened = key === null ? sealed : noiseOpen(key, sequence, sealed);
  if (opened === null || opened.byteLength < TYPE_BYTES) return null;
  return { type: opened[0]!, sequence, payload: opened.subarray(TYPE_BYTES) };
};

export const writeRequest = (request: NatsTunnelRequest): Uint8Array =>
  encoder.encode(JSON.stringify(request));
export const readRequest = (payload: Uint8Array): NatsTunnelRequest =>
  parseRequest(decoder.decode(payload));

export const writeHead = (head: NatsTunnelHead): Uint8Array => encoder.encode(JSON.stringify(head));
export const readHead = (payload: Uint8Array): NatsTunnelHead => parseHead(decoder.decode(payload));

export const writeClose = (code: number, reason: string): Uint8Array =>
  encoder.encode(JSON.stringify({ code, reason }));

export const readClose = (
  payload: Uint8Array,
): { readonly code: number; readonly reason: string } => {
  const { code, reason } = JSON.parse(decoder.decode(payload)) as {
    readonly code?: unknown;
    readonly reason?: unknown;
  };
  return {
    code: typeof code === "number" ? code : 1011,
    reason: typeof reason === "string" ? reason : "",
  };
};

export const writeCredit = (bytes: number): Uint8Array => {
  const payload = new Uint8Array(4);
  new DataView(payload.buffer).setUint32(0, bytes);
  return payload;
};

/** Zero, which no reader ever sends, when the payload is not a credit. */
export const readCredit = (payload: Uint8Array): number =>
  payload.byteLength === 4 ? new DataView(payload.buffer, payload.byteOffset).getUint32(0) : 0;
