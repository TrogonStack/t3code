import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";

import { TrimmedString } from "./baseSchemas.ts";
import { SettingsSecretValue } from "./settingsSecretValue.ts";

/** `creds` is the text of a `.creds` file; `nkey` is a user seed. */
export const NatsSignInMethod = Schema.Literals(["none", "creds", "nkey", "token", "password"]);
export type NatsSignInMethod = typeof NatsSignInMethod.Type;

/** One party's connection to the broker. `secret` is whatever `method` signs in with. */
export const NatsConnectionSettings = Schema.Struct({
  url: TrimmedString.pipe(Schema.withDecodingDefault(Effect.succeed(""))),
  method: NatsSignInMethod.pipe(Schema.withDecodingDefault(Effect.succeed("none" as const))),
  user: TrimmedString.pipe(Schema.withDecodingDefault(Effect.succeed(""))),
  secret: SettingsSecretValue.pipe(Schema.withDecodingDefault(Effect.succeed(""))),
});
export type NatsConnectionSettings = typeof NatsConnectionSettings.Type;

const DEFAULT_NATS_CONNECTION: NatsConnectionSettings = {
  url: "",
  method: "none",
  user: "",
  secret: "",
};

export const NatsSettings = Schema.Struct({
  enabled: Schema.Boolean.pipe(Schema.withDecodingDefault(Effect.succeed(false))),
  /** Goes in front of every subject, such as `acme.prod`. Both parties use it; empty for none. */
  subjectPrefix: TrimmedString.pipe(Schema.withDecodingDefault(Effect.succeed(""))),
  /** How this server signs in. */
  host: NatsConnectionSettings.pipe(
    Schema.withDecodingDefault(Effect.succeed(DEFAULT_NATS_CONNECTION)),
  ),
  /** What a pairing link gives a device. Never the host's own sign-in, which can answer for it. */
  device: NatsConnectionSettings.pipe(
    Schema.withDecodingDefault(Effect.succeed(DEFAULT_NATS_CONNECTION)),
  ),
});
export type NatsSettings = typeof NatsSettings.Type;

export const DEFAULT_NATS_SETTINGS: NatsSettings = {
  enabled: false,
  subjectPrefix: "",
  host: DEFAULT_NATS_CONNECTION,
  device: DEFAULT_NATS_CONNECTION,
};

// Whoever may read the settings sees the URL, while `secret` is kept apart and redacted.
const BrokerUrlPatch = TrimmedString.check(
  Schema.makeFilter(
    (url) =>
      !/^[^/?#]*\/\/[^/?#]*@/.test(url) ||
      "Enter the NATS sign-in in its own fields, not in the URL",
  ),
);

const NatsConnectionPatch = Schema.Struct({
  url: Schema.optionalKey(BrokerUrlPatch),
  method: Schema.optionalKey(NatsSignInMethod),
  user: Schema.optionalKey(TrimmedString),
  secret: Schema.optionalKey(SettingsSecretValue),
});

export const NatsSettingsPatch = Schema.Struct({
  enabled: Schema.optionalKey(Schema.Boolean),
  subjectPrefix: Schema.optionalKey(TrimmedString),
  host: Schema.optionalKey(NatsConnectionPatch),
  device: Schema.optionalKey(NatsConnectionPatch),
});
export type NatsSettingsPatch = typeof NatsSettingsPatch.Type;
