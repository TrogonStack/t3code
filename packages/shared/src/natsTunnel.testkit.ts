import type { Msg, NatsConnection } from "@nats-io/nats-core";

type Callback = (error: Error | null, message: Msg) => void;

const toBytes = (data: unknown): Uint8Array =>
  typeof data === "string"
    ? new TextEncoder().encode(data)
    : ((data as Uint8Array | undefined) ?? new Uint8Array(0));

/**
 * Core NATS in memory: ordered, at most once, exact subjects. Delivers in a microtask, and lends
 * its read buffer like the Node client: the bytes sit inside a larger one and are gone afterwards.
 */
export class TestBroker {
  readonly subscriptions = new Map<string, Set<Callback>>();
  readonly published: Array<{ readonly subject: string; readonly data: Uint8Array }> = [];
  /** Return true to lose a message, which Core NATS may do without telling anyone. */
  drop: (subject: string, index: number) => boolean = () => false;
  #inbox = 0;

  readonly maxPayload: number;

  constructor(maxPayload = 1024 * 1024) {
    this.maxPayload = maxPayload;
  }

  connect(): NatsConnection {
    const publish = (subject: string, data?: unknown, options?: { reply?: string }) => {
      const bytes = toBytes(data).slice();
      if (bytes.byteLength > this.maxPayload) throw new Error("max_payload exceeded");
      const index = this.published.push({ subject, data: bytes }) - 1;
      if (this.drop(subject, index)) return;
      queueMicrotask(() => {
        for (const callback of this.subscriptions.get(subject) ?? []) {
          const readBuffer = Buffer.alloc(bytes.byteLength + 16, "MSG ");
          readBuffer.set(bytes, 16);
          callback(null, {
            subject,
            reply: options?.reply,
            data: readBuffer.subarray(16),
            string: () => new TextDecoder().decode(bytes),
            respond: (reply?: unknown) => {
              if (options?.reply === undefined) return false;
              publish(options.reply, reply);
              return true;
            },
          } as unknown as Msg);
          readBuffer.fill(0);
        }
      });
    };
    const subscribe = (subject: string, { callback }: { callback: Callback }) => {
      const callbacks = this.subscriptions.get(subject) ?? new Set();
      this.subscriptions.set(subject, callbacks.add(callback));
      return {
        unsubscribe: () => {
          callbacks.delete(callback);
          if (callbacks.size === 0) this.subscriptions.delete(subject);
        },
      };
    };
    return {
      info: { max_payload: this.maxPayload },
      publish,
      subscribe,
      request: (subject: string, data: unknown) =>
        new Promise<Msg>((resolve, reject) => {
          if (!this.subscriptions.has(subject)) return reject(new Error("no responders"));
          const reply = `_INBOX.${String((this.#inbox += 1))}`;
          const inbox = subscribe(reply, {
            callback: (_error, message) => {
              inbox.unsubscribe();
              resolve(message);
            },
          });
          publish(subject, data, { reply });
        }),
    } as unknown as NatsConnection;
  }
}

/** A raw tunnel frame, for a peer that does not follow the protocol. */
export const testFrame = (type: number, sequence: number, payload: Uint8Array | string = "") => {
  const body = toBytes(payload);
  const frame = new Uint8Array(5 + body.byteLength);
  frame[0] = type;
  new DataView(frame.buffer).setUint32(1, sequence);
  frame.set(body, 5);
  return frame;
};

export const TestFrame = {
  Head: 0,
  Binary: 1,
  Text: 2,
  BinaryPart: 3,
  End: 5,
  Close: 6,
  Credit: 7,
  Ping: 8,
} as const;
