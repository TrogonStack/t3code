import { NatsTunnelError } from "./natsErrors.ts";

const SUBJECT_ROOT = "t3code.env.v1";
// Leaves room under the 256 characters NATS advises for a whole subject.
const SUBJECT_PREFIX = /^(?=.{1,100}$)(?!_INBOX(?:\.|$))[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*$/;
export const NATS_SUBJECT_TOKEN = /^[A-Za-z0-9_-]{1,128}$/;

/** Subjects of one environment. A broker can grant a client exactly these and its inbox. */
export interface NatsTunnelSubjects {
  readonly open: string;
  readonly up: (tunnelId: string) => string;
  readonly down: (tunnelId: string) => string;
}

/** Tokens of letters, digits, `-` and `_` joined by dots, so a wildcard or `$SYS` never fits. */
export const isNatsSubjectPrefix = (value: string): boolean => SUBJECT_PREFIX.test(value);

/** `subjectPrefix` goes in front of every subject, for a broker that organizes them that way. */
export const natsTunnelSubjects = (
  environmentId: string,
  subjectPrefix?: string,
): NatsTunnelSubjects => {
  if (!NATS_SUBJECT_TOKEN.test(environmentId)) {
    throw new NatsTunnelError({
      reason: "This environment's ID cannot be used in a NATS subject.",
    });
  }
  if (subjectPrefix !== undefined && !isNatsSubjectPrefix(subjectPrefix)) {
    throw new NatsTunnelError({
      reason: "The NATS subject prefix is not valid.",
    });
  }
  const root = subjectPrefix === undefined ? SUBJECT_ROOT : `${subjectPrefix}.${SUBJECT_ROOT}`;
  const prefix = `${root}.${environmentId}`;
  return {
    open: `${prefix}.open`,
    up: (tunnelId) => `${prefix}.up.${tunnelId}`,
    down: (tunnelId) => `${prefix}.down.${tunnelId}`,
  };
};
