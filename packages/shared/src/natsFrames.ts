import * as Schema from "effect/Schema";

/** One message on the wire: `[type: 1 byte][sequence: 4 bytes][payload]`. */
export interface Frame {
  readonly type: number;
  readonly sequence: number;
  readonly payload: Uint8Array;
}

export const FRAME_HEADER_BYTES = 5;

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
} as const;

export const NatsHeaderList = Schema.Array(Schema.Tuple([Schema.String, Schema.String]));

export const NatsTunnelHead = Schema.Struct({
  status: Schema.Int,
  headers: NatsHeaderList,
});
export type NatsTunnelHead = typeof NatsTunnelHead.Type;

const encoder = new TextEncoder();
const decoder = new TextDecoder();
const parseHead = Schema.decodeUnknownSync(Schema.fromJsonString(NatsTunnelHead));

export const nextSequence = (sequence: number): number => (sequence + 1) >>> 0;

export const writeFrame = ({ type, sequence, payload }: Frame): Uint8Array => {
  const data = new Uint8Array(FRAME_HEADER_BYTES + payload.byteLength);
  data[0] = type;
  new DataView(data.buffer).setUint32(1, sequence);
  data.set(payload, FRAME_HEADER_BYTES);
  return data;
};

/** Null when the data is too short to be a frame. */
export const readFrame = (data: Uint8Array): Frame | null => {
  if (data.byteLength < FRAME_HEADER_BYTES) return null;
  // A true copy: the client reuses its read buffer, and `slice` on a Node Buffer only points into it.
  const payload = new Uint8Array(data.byteLength - FRAME_HEADER_BYTES);
  payload.set(data.subarray(FRAME_HEADER_BYTES));
  return {
    type: data[0]!,
    sequence: new DataView(data.buffer, data.byteOffset, data.byteLength).getUint32(1),
    payload,
  };
};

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
  payload.byteLength === 4 ? new DataView(payload.buffer).getUint32(0) : 0;
