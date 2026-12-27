import type { NatsConnectionSettings, NatsSignInMethod, NatsStatus } from "@t3tools/contracts/nats";
import { isSecretReference } from "@t3tools/contracts/settingsSecretValue";
import {
  isNatsServerUrl,
  NATS_CLIENT_PROTOCOLS,
  NATS_SERVER_PROTOCOLS,
} from "@t3tools/shared/natsRoute";
import { isNatsSubjectPrefix } from "@t3tools/shared/natsSubjects";
import { mSource, msg, type M } from "gt-i18n";

/** The two sign-ins of the NATS settings: this server's own, and the one pairing links give out. */
export type NatsParty = "host" | "device";

export const NATS_SIGN_IN_METHODS: ReadonlyArray<NatsSignInMethod> = [
  "creds",
  "nkey",
  "token",
  "password",
  "none",
];

export function natsSignInMethodLabel(method: NatsSignInMethod, resolve: M = mSource): string {
  switch (method) {
    case "creds":
      return resolve(msg("Credentials file"));
    case "nkey":
      return resolve(msg("NKey seed"));
    case "token":
      return resolve(msg("Token"));
    case "password":
      return resolve(msg("User and password"));
    case "none":
      return resolve(msg("No sign-in"));
  }
}

/** What the secret field holds for `method`; null when it needs none. */
export function natsSecretLabel(method: NatsSignInMethod, resolve: M = mSource): string | null {
  switch (method) {
    case "creds":
      return resolve(msg("Contents of the .creds file"));
    case "nkey":
      return resolve(msg("NKey seed"));
    case "token":
      return resolve(msg("Token"));
    case "password":
      return resolve(msg("Password"));
    case "none":
      return null;
  }
}

/**
 * The broker a sign-in goes to: a blank device URL uses the host's. The server drops a saved secret
 * when this changes, so forms start its field empty then.
 */
export const natsBrokerUrl = (url: string, hostUrl: string): string => url.trim() || hostUrl.trim();

/** What stops this sign-in from working, or null. A blank device URL uses the host's. */
export function natsConnectionProblem(
  party: NatsParty,
  connection: NatsConnectionSettings,
  hostUrl: string,
  resolve: M = mSource,
): string | null {
  const url = party === "device" ? natsBrokerUrl(connection.url, hostUrl) : connection.url.trim();
  if (url === "") return resolve(msg("Enter the broker's URL."));
  if (party === "host" && !isNatsServerUrl(url, NATS_SERVER_PROTOCOLS)) {
    return resolve(
      msg(
        "Use a tls:// or wss:// URL without credentials. nats:// and ws:// work only for a broker on this machine.",
      ),
    );
  }
  if (party === "device" && !isNatsServerUrl(url, NATS_CLIENT_PROTOCOLS)) {
    return resolve(
      msg("Devices connect over WebSocket. Enter the broker's wss:// URL without credentials."),
    );
  }
  if (connection.method === "password" && connection.user.trim() === "") {
    return resolve(msg("Enter the NATS user."));
  }
  if (
    connection.method !== "none" &&
    !isSecretReference(connection.secret) &&
    connection.secret === ""
  ) {
    return resolve(msg("Enter the sign-in secret."));
  }
  return null;
}

/** What is wrong with the subject prefix, or null. Empty means none. */
export function natsSubjectPrefixProblem(prefix: string, resolve: M = mSource): string | null {
  const value = prefix.trim();
  return value === "" || isNatsSubjectPrefix(value)
    ? null
    : resolve(msg("Use letters, digits, - and _, with dots between parts, up to 100 characters."));
}

export const natsEncryptionDescription = (resolve: M = mSource): string =>
  resolve(
    msg(
      "Keeps the broker and the other devices on it from reading traffic or acting as your devices. Turn it off only if you trust all of them. Devices paired while it is off must pair again once it is on.",
    ),
  );

export interface NatsStatusPresentation {
  readonly tone: "ok" | "warning" | "neutral";
  readonly label: string;
  readonly detail: string | null;
}

export function presentNatsStatus(
  status: NatsStatus,
  resolve: M = mSource,
): NatsStatusPresentation {
  const detail = status.detail ?? null;
  switch (status.state) {
    case "off":
      return { tone: "neutral", label: resolve(msg("Off")), detail };
    case "connecting":
      return { tone: "neutral", label: resolve(msg("Connecting")), detail };
    case "connected":
      return { tone: "ok", label: resolve(msg("Connected")), detail };
    case "failed":
      return { tone: "warning", label: resolve(msg("Could not connect")), detail };
  }
}
