import {
  credsAuthenticator,
  nkeyAuthenticator,
  tokenAuthenticator,
  usernamePasswordAuthenticator,
  type Authenticator,
} from "@nats-io/nats-core";
import { sha256 } from "@noble/hashes/sha2.js";
import { bytesToHex, utf8ToBytes } from "@noble/hashes/utils.js";
import * as Option from "effect/Option";
import * as Schema from "effect/Schema";

import { isNatsSubjectPrefix } from "./natsSubjects.ts";
import { parseUrl } from "./url.ts";

/** Never resolves (RFC 6761), so a request that misses the tunnel fails instead of leaving it. */
export const NATS_ROUTE_HOST_SUFFIX = ".nats.invalid";

export const NatsAuth = Schema.Union([
  Schema.Struct({ type: Schema.Literal("none") }),
  Schema.Struct({ type: Schema.Literal("token"), token: Schema.String }),
  Schema.Struct({
    type: Schema.Literal("password"),
    user: Schema.String,
    password: Schema.String,
  }),
  Schema.Struct({ type: Schema.Literal("nkey"), seed: Schema.String }),
  Schema.Struct({ type: Schema.Literal("creds"), creds: Schema.String }),
]);
export type NatsAuth = typeof NatsAuth.Type;

/** How a client reaches one environment through a NATS broker. Holds broker credentials. */
export const NatsRoute = Schema.Struct({
  server: Schema.String,
  environmentId: Schema.String,
  subjectPrefix: Schema.optionalKey(Schema.String.check(Schema.makeFilter(isNatsSubjectPrefix))),
  auth: NatsAuth,
  /**
   * The host's public key, which nobody else can answer for. Without it a route is refused, but can
   * be read: one that cannot would take every other saved environment down with it.
   */
  hostKey: Schema.optionalKey(Schema.String.check(Schema.isPattern(/^[A-Za-z0-9_-]{43}$/))),
  /** Only the pairing link can say so. It is never agreed on while connecting. */
  unencrypted: Schema.optionalKey(Schema.Literal(true)),
});
export type NatsRoute = typeof NatsRoute.Type;

const decodeRoute = Schema.decodeUnknownOption(Schema.fromJsonString(NatsRoute));

const isLoopbackName = (hostname: string) =>
  hostname === "localhost" || hostname === "127.0.0.1" || hostname === "[::1]";

/** Credentials are kept out of the URL, and plaintext is refused for any host but this one. */
export const isNatsServerUrl = (value: string, protocols: ReadonlyArray<string>): boolean => {
  const url = parseUrl(value);
  return (
    url !== null &&
    protocols.includes(url.protocol) &&
    url.hostname !== "" &&
    url.username === "" &&
    url.password === "" &&
    url.search === "" &&
    url.hash === "" &&
    (url.protocol === "wss:" || url.protocol === "tls:" || isLoopbackName(url.hostname))
  );
};

/** What the host writes where a proxy names the client, whose address NATS does not tell. */
export const NATS_FORWARDED_FOR = "nats";

export const NATS_CLIENT_PROTOCOLS = ["wss:", "ws:"];
export const NATS_SERVER_PROTOCOLS = ["wss:", "ws:", "tls:", "nats:"];

export const natsAuthenticator = (auth: NatsAuth): Authenticator | undefined => {
  const bytes = (value: string) => new TextEncoder().encode(value);
  switch (auth.type) {
    case "none":
      return undefined;
    case "token":
      return tokenAuthenticator(auth.token);
    case "password":
      return usernamePasswordAuthenticator(auth.user, auth.password);
    case "nkey":
      return nkeyAuthenticator(bytes(auth.seed.trim()));
    case "creds":
      // The parser needs a newline after the last delimiter, which secret stores may trim.
      return credsAuthenticator(bytes(`${auth.creds.replaceAll("\r\n", "\n").trimEnd()}\n`));
  }
};

/**
 * The address requests over this route are written with. It names the route, not a network host.
 * A pairing link chooses every field, so the name has to be one that no other route can be given.
 */
export const natsRouteHost = (route: NatsRoute): string => {
  const { server, environmentId, subjectPrefix, hostKey, unencrypted } = route;
  const key = hostKey === undefined ? [] : [hostKey];
  const kind = unencrypted === true ? ["unencrypted"] : [];
  const name = JSON.stringify([server, environmentId, subjectPrefix ?? null, ...key, ...kind]);
  return `${bytesToHex(sha256(utf8ToBytes(name))).slice(0, 40)}${NATS_ROUTE_HOST_SUFFIX}`;
};

export const natsRouteBaseUrl = (route: NatsRoute): string => `https://${natsRouteHost(route)}/`;

export const isNatsRouteHost = (hostname: string): boolean =>
  hostname.endsWith(NATS_ROUTE_HOST_SUFFIX);

export const isNatsRouteUrl = (value: string): boolean => {
  const url = parseUrl(value);
  return url !== null && isNatsRouteHost(url.hostname);
};

const toBase64Url = (value: string): string => {
  let binary = "";
  for (const byte of new TextEncoder().encode(value)) binary += String.fromCharCode(byte);
  return btoa(binary).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
};

const fromBase64Url = (value: string): string | null => {
  try {
    const binary = atob(value.replaceAll("-", "+").replaceAll("_", "/"));
    return new TextDecoder().decode(Uint8Array.from(binary, (char) => char.charCodeAt(0)));
  } catch {
    return null;
  }
};

const PAIRING_CODE_SEPARATOR = "~";

/**
 * Carries the route inside the pairing code. Links keep the code in the URL fragment, so the
 * broker credentials never reach the page's origin, and every client passes it through whole.
 */
export const natsPairingCode = (code: string, route: NatsRoute): string =>
  `${code}${PAIRING_CODE_SEPARATOR}${toBase64Url(JSON.stringify(route))}`;

/** Null when the code carries no route this client can use. */
export const readNatsPairingCode = (
  value: string,
): { readonly code: string; readonly route: NatsRoute } | null => {
  const separator = value.indexOf(PAIRING_CODE_SEPARATOR);
  if (separator < 1) return null;
  const json = fromBase64Url(value.slice(separator + 1));
  const route = json === null ? undefined : Option.getOrUndefined(decodeRoute(json));
  return route !== undefined && isNatsServerUrl(route.server, NATS_CLIENT_PROTOCOLS)
    ? { code: value.slice(0, separator), route }
    : null;
};
