import type { NatsConnection } from "@nats-io/nats-core";

// Headers travel whole, and ordinary ones with a token take a few kilobytes.
const MIN_BROKER_PAYLOAD_BYTES = 4 * 1024;

/**
 * The largest message the broker takes, which it states when a client connects. Read it when it is
 * needed: after a reconnect it can be another server's.
 */
export const natsMaxPayload = (connection: NatsConnection): number =>
  connection.info?.max_payload ?? MIN_BROKER_PAYLOAD_BYTES;

/** Why this broker cannot carry a tunnel, or null. */
export const natsBrokerProblem = (connection: NatsConnection): string | null => {
  const limit = natsMaxPayload(connection);
  return limit < MIN_BROKER_PAYLOAD_BYTES
    ? `This NATS broker takes messages of up to ${String(limit)} bytes. T3 Code needs max_payload to be at least ${String(MIN_BROKER_PAYLOAD_BYTES)}.`
    : null;
};
