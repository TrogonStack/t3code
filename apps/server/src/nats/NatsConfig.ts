import type { NatsConnectionSettings, NatsSettings } from "@t3tools/contracts/nats";
import { isSecretReference } from "@t3tools/contracts/settingsSecretValue";
import type * as SecretResolver from "@t3tools/secret-provider-core/server/SecretResolver";
import {
  isNatsServerUrl,
  NATS_CLIENT_PROTOCOLS,
  NATS_SERVER_PROTOCOLS,
  type NatsAuth,
  type NatsRoute,
} from "@t3tools/shared/natsRoute";
import { noiseKeyPair, type NoiseKeyPair } from "@t3tools/shared/natsNoise";
import { isNatsSubjectPrefix } from "@t3tools/shared/natsSubjects";
import * as Config from "effect/Config";
import * as Base64Url from "effect/encoding/Base64Url";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Option from "effect/Option";
import * as Redacted from "effect/Redacted";
import * as Schema from "effect/Schema";
import * as CliError from "effect/cli/CliError";

import * as ServerSecretStore from "../auth/ServerSecretStore.ts";
import { requireSettingsSecret } from "../secrets/settingsSecretValue.ts";

export class NatsConfigError extends Schema.TaggedError<NatsConfigError>()("NatsConfigError", {
  detail: Schema.String,
  cause: Schema.optionalKey(Schema.Defect()),
}) {
  override get message(): string {
    return this.detail;
  }

  override get [CliError.userMessage]() {
    return this.message;
  }
}

/** This server's own key, which every device paired over NATS knows the public half of. */
export const hostKeyPair = Effect.gen(function* () {
  const secrets = yield* ServerSecretStore.ServerSecretStore;
  return noiseKeyPair(yield* secrets.getOrCreateRandom("nats-host-key", 32));
}).pipe(
  Effect.mapError(
    (cause) => new NatsConfigError({ detail: "Could not read this server's NATS key.", cause }),
  ),
);

export const hostIdentity = (environmentId: string, { publicKey }: NoiseKeyPair): HostIdentity => ({
  environmentId,
  hostKey: Base64Url.encode(publicKey),
});

const optional = (name: string) =>
  Config.String(name).pipe(
    Config.option,
    Config.map(Option.map((value) => value.trim())),
    Config.map(Option.filter((value) => value !== "")),
  );
const optionalSecret = (name: string) =>
  Config.Redacted(name).pipe(
    Config.option,
    Config.map(Option.map((value) => Redacted.value(value).trim())),
    Config.map(Option.filter((value) => value !== "")),
  );

const readCredsFile = Effect.fn("NatsConfig.readCredsFile")(function* (path: string) {
  const fs = yield* FileSystem.FileSystem;
  const creds = yield* fs
    .readFileString(path)
    .pipe(
      Effect.mapError(
        (cause) =>
          new NatsConfigError({ detail: `Could not read the NATS credentials at ${path}.`, cause }),
      ),
    );
  return { type: "creds", creds } satisfies NatsAuth;
});

/** Reads one NATS sign-in from `<prefix>_CREDS_FILE`, `_NKEY_SEED`, `_TOKEN` or `_USER`. */
const readAuth = Effect.fn("NatsConfig.readAuth")(function* (prefix: string) {
  const credsFile = yield* optional(`${prefix}_CREDS_FILE`);
  const seed = yield* optionalSecret(`${prefix}_NKEY_SEED`);
  const token = yield* optionalSecret(`${prefix}_TOKEN`);
  const user = yield* optional(`${prefix}_USER`);
  const password = yield* optionalSecret(`${prefix}_PASSWORD`);
  if ([credsFile, seed, token, user].filter(Option.isSome).length > 1) {
    return yield* new NatsConfigError({
      detail: `Set only one of ${prefix}_CREDS_FILE, ${prefix}_NKEY_SEED, ${prefix}_TOKEN and ${prefix}_USER.`,
    });
  }
  if (Option.isSome(credsFile)) return yield* readCredsFile(credsFile.value);
  if (Option.isSome(seed)) return { type: "nkey", seed: seed.value } satisfies NatsAuth;
  if (Option.isSome(token)) return { type: "token", token: token.value } satisfies NatsAuth;
  if (Option.isSome(user)) {
    return {
      type: "password",
      user: user.value,
      password: Option.getOrElse(password, () => ""),
    } satisfies NatsAuth;
  }
  return { type: "none" } satisfies NatsAuth;
});

const unreadableSettings = (cause: Config.ConfigError) =>
  Effect.fail(new NatsConfigError({ detail: "Could not read the NATS settings.", cause }));

const HOST_URL_DETAIL =
  "The host's NATS URL must start with tls:// or wss:// and hold no credentials. nats:// and ws:// work only for a broker on this machine.";
const PREFIX_DETAIL =
  "The NATS subject prefix may use letters, digits, - and _, with dots between its parts, up to 100 characters.";
const DEVICE_URL_DETAIL =
  "Devices reach NATS over WebSocket, so their URL must start with wss:// and hold no credentials.";

/** Empty means no prefix. */
const prefixField = (value: string) =>
  value === ""
    ? Effect.succeed({})
    : isNatsSubjectPrefix(value)
      ? Effect.succeed({ subjectPrefix: value })
      : Effect.fail(new NatsConfigError({ detail: PREFIX_DETAIL }));

const hostConnection = Effect.fnUntraced(function* (
  url: string,
  subjectPrefix: string,
  auth: NatsAuth,
  encryption: boolean,
) {
  if (!isNatsServerUrl(url, NATS_SERVER_PROTOCOLS)) {
    return yield* new NatsConfigError({ detail: HOST_URL_DETAIL });
  }
  return { url: new URL(url), auth, encryption, ...(yield* prefixField(subjectPrefix)) };
});

const hostUrl = (url: string) =>
  hostConnection(url, "", { type: "none" }, false).pipe(Effect.map((host) => host.url));

/** The saved host address alone; none while NATS is off. */
export const savedUrl = (nats: NatsSettings) =>
  nats.enabled ? Effect.asSome(hostUrl(nats.host.url)) : Effect.succeedNone;

/** The host a device is paired with: nobody without the matching secret key can answer for it. */
export type HostIdentity = Required<Pick<NatsRoute, "environmentId" | "hostKey">>;

const deviceRoute = Effect.fnUntraced(function* (
  server: string,
  host: HostIdentity,
  subjectPrefix: string,
  auth: NatsAuth,
  encryption: boolean,
) {
  if (!isNatsServerUrl(server, NATS_CLIENT_PROTOCOLS)) {
    return yield* new NatsConfigError({ detail: DEVICE_URL_DETAIL });
  }
  return {
    server,
    ...host,
    auth,
    ...(yield* prefixField(subjectPrefix)),
    ...(encryption ? {} : { unencrypted: true as const }),
  } satisfies NatsRoute;
});

/** One variable for both parties: they meet only on the same subjects. */
const subjectPrefixVariable = optional("T3CODE_NATS_SUBJECT_PREFIX").pipe(
  Config.map(Option.getOrElse(() => "")),
);

const encryptionVariable = optional("T3CODE_NATS_ENCRYPTION").pipe(
  Effect.flatMap(
    Option.match({
      onNone: () => Effect.succeed(false),
      onSome: (value) =>
        value === "on" || value === "off"
          ? Effect.succeed(value === "on")
          : Effect.fail(
              new NatsConfigError({ detail: "Set T3CODE_NATS_ENCRYPTION to on or off." }),
            ),
    }),
  ),
);

/**
 * How a paired device reaches the broker. It never falls back to the server's own credentials,
 * which may answer for the environment and so would let the device impersonate it.
 */
export const resolveClientRoute = Effect.fn("NatsConfig.resolveClientRoute")(
  function* (input: {
    readonly host: HostIdentity;
    readonly url: Option.Option<string>;
    readonly credsFile: Option.Option<string>;
    readonly subjectPrefix: Option.Option<string>;
  }) {
    const configured = yield* optional("T3CODE_NATS_CLIENT_URL");
    const own = yield* optional("T3CODE_NATS_URL");
    const server = Option.firstSomeOf([input.url, configured, own]);
    const auth = Option.isSome(input.credsFile)
      ? yield* readCredsFile(input.credsFile.value)
      : yield* readAuth("T3CODE_NATS_CLIENT");
    return yield* deviceRoute(
      Option.getOrElse(server, () => ""),
      input.host,
      Option.getOrElse(input.subjectPrefix, () => "") || (yield* subjectPrefixVariable),
      auth,
      yield* encryptionVariable,
    );
  },
  Effect.catchTags({ ConfigError: unreadableSettings }),
);

/** Whether flags or variables say how a device connects, so the saved settings are not needed. */
export const hasClientSetup = Effect.fn("NatsConfig.hasClientSetup")(
  function* (input: {
    readonly url: Option.Option<string>;
    readonly credsFile: Option.Option<string>;
    readonly subjectPrefix: Option.Option<string>;
  }) {
    const names = ["_CLIENT_URL", "_CLIENT_CREDS_FILE", "_CLIENT_NKEY_SEED", "_CLIENT_TOKEN"];
    const variables = yield* Effect.forEach([...names, "_CLIENT_USER", "_URL"], (name) =>
      optional(`T3CODE_NATS${name}`),
    );
    return [input.url, input.credsFile, input.subjectPrefix, ...variables].some(Option.isSome);
  },
  Effect.catchTags({ ConfigError: unreadableSettings }),
);

/** The NATS setup in the environment, which replaces the saved one when T3CODE_NATS_URL is set. */
export const readEnvironment = Effect.gen(function* () {
  const context = yield* Effect.context<FileSystem.FileSystem>();
  const url = yield* optional("T3CODE_NATS_URL").pipe(
    Effect.catchTags({ ConfigError: () => Effect.succeedNone }),
  );
  return {
    configured: Option.isSome(url),
    /** The host's address alone, so an unreadable sign-in does not matter. */
    url: hostUrl(Option.getOrElse(url, () => "")),
    host: Effect.gen(function* () {
      return yield* hostConnection(
        Option.getOrElse(url, () => ""),
        yield* subjectPrefixVariable,
        yield* readAuth("T3CODE_NATS"),
        yield* encryptionVariable,
      );
    }).pipe(Effect.catchTags({ ConfigError: unreadableSettings }), Effect.provideContext(context)),
    device: (host: HostIdentity) =>
      resolveClientRoute({
        host,
        url: Option.none(),
        credsFile: Option.none(),
        subjectPrefix: Option.none(),
      }).pipe(Effect.provideContext(context)),
  };
});

const savedAuth = Effect.fn("NatsConfig.savedAuth")(function* (
  resolver: SecretResolver.SecretResolver["Service"],
  { method, user, secret }: NatsConnectionSettings,
) {
  if (method === "none") return { type: "none" } satisfies NatsAuth;
  const value = yield* requireSettingsSecret(resolver, secret).pipe(
    // The resolver caches an unreadable value, so a retry would never ask the provider again.
    Effect.tapError(() =>
      isSecretReference(secret) ? resolver.invalidate([secret]) : Effect.void,
    ),
    Effect.mapError((cause) => new NatsConfigError({ detail: cause.message, cause })),
  );
  if (value === "") {
    return yield* new NatsConfigError({ detail: "The NATS sign-in is missing its secret." });
  }
  switch (method) {
    case "creds":
      return { type: "creds", creds: value } satisfies NatsAuth;
    case "nkey":
      return { type: "nkey", seed: value } satisfies NatsAuth;
    case "token":
      return { type: "token", token: value } satisfies NatsAuth;
    case "password":
      return { type: "password", user, password: value } satisfies NatsAuth;
  }
});

/** How this server signs in with the saved settings; none while NATS is off. */
export const savedHost = Effect.fn("NatsConfig.savedHost")(function* (
  resolver: SecretResolver.SecretResolver["Service"],
  nats: NatsSettings,
) {
  if (!nats.enabled) return Option.none();
  return Option.some(
    yield* hostConnection(
      nats.host.url,
      nats.subjectPrefix,
      yield* savedAuth(resolver, nats.host),
      nats.encryption,
    ),
  );
});

/** How a paired device signs in with the saved settings. */
export const savedDevice = Effect.fn("NatsConfig.savedDevice")(function* (
  resolver: SecretResolver.SecretResolver["Service"],
  nats: NatsSettings,
  host: HostIdentity,
) {
  return yield* deviceRoute(
    nats.device.url || nats.host.url,
    host,
    nats.subjectPrefix,
    yield* savedAuth(resolver, nats.device),
    nats.encryption,
  );
});
