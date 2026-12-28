import type { SandboxProfileStatus } from "@t3tools/contracts/sandboxService";
import * as Option from "effect/Option";
import * as Schema from "effect/Schema";

import type { SandboxSpec } from "./SandboxSpec.ts";

export const SandboxImage = Schema.String.check(Schema.isPattern(/^[^\s\0]+$/));
export const ProviderName = Schema.String.check(Schema.isPattern(/^[a-z][a-z0-9_-]{0,63}$/));

export interface DescribedProvider {
  readonly provider: string;
  readonly displayName: string;
  readonly image: string | null;
  readonly denyAll: boolean;
  readonly shell: boolean;
  readonly maxLifetimeSeconds?: number;
  readonly createSpec?: SandboxSpec;
}

export interface SandboxDescription {
  readonly connection: SandboxProfileStatus["connection"];
  readonly providers: ReadonlyArray<DescribedProvider>;
}

// Unknown fields and values are ignored so the platform can add to version 1.
const Receipt = Schema.Struct({
  version: Schema.Literal(1),
  connection: Schema.String,
  offerings: Schema.Array(Schema.Unknown),
});
const decodeReceipt = Schema.decodeUnknownOption(Schema.fromJsonString(Receipt));
const decodeProvider = Schema.decodeUnknownOption(Schema.Struct({ provider: ProviderName }));
const decodeDisplayName = Schema.decodeUnknownOption(
  Schema.Struct({
    display_name: Schema.String.check(
      Schema.isTrimmed(),
      Schema.isNonEmpty(),
      Schema.isMaxLength(64),
    ),
  }),
);
const decodeImage = Schema.decodeUnknownOption(
  Schema.Struct({ image: Schema.Struct({ default: SandboxImage }) }),
);
const decodeDenyAll = Schema.decodeUnknownOption(
  Schema.Struct({ network: Schema.Struct({ deny_all: Schema.Literal(true) }) }),
);
const decodeShell = Schema.decodeUnknownOption(
  Schema.Struct({ actions: Schema.Struct({ shell: Schema.Literal(true) }) }),
);

const decodeMaxLifetime = Schema.decodeUnknownOption(
  Schema.Struct({
    limits: Schema.Struct({
      max_lifetime_seconds: Schema.Int.check(Schema.isGreaterThan(0)),
    }),
  }),
);

const decodeCreateSpec = Schema.decodeUnknownOption(
  Schema.Struct({ create_spec: Schema.Record(Schema.String, Schema.Unknown) }),
);
const encodeSpec = Schema.encodeSync(Schema.fromJsonString(Schema.Unknown));
const MAX_SPEC_LENGTH = 8 * 1024;

const unsupported: SandboxDescription = { connection: "unsupported", providers: [] };

export function parseSandboxDescription(
  stdout: string,
  exitCode: number | null,
): SandboxDescription {
  const receipt = Option.getOrUndefined(decodeReceipt(stdout));
  if (receipt === undefined) return unsupported;
  const { connection } = receipt;
  if (connection === "configuration-error" || connection === "unreachable") {
    return exitCode === 0 || receipt.offerings.length > 0
      ? unsupported
      : { connection, providers: [] };
  }
  if (connection !== "connected" || exitCode !== 0) return unsupported;
  return { connection, providers: parseProviders(receipt.offerings) };
}

/** `offerings[]` entries, as `describe` and the broker's capability list both send them. */
export function parseProviders(
  offerings: ReadonlyArray<unknown>,
): ReadonlyArray<DescribedProvider> {
  const providers = new Map<string, DescribedProvider>();
  for (const offering of offerings.slice(0, 64)) {
    const identity = Option.getOrUndefined(decodeProvider(offering));
    if (identity === undefined || providers.has(identity.provider)) continue;
    const { provider } = identity;
    providers.set(provider, {
      provider,
      displayName: Option.match(decodeDisplayName(offering), {
        onNone: () => provider,
        onSome: (value) => value.display_name,
      }),
      image: Option.match(decodeImage(offering), {
        onNone: () => null,
        onSome: (value) => value.image.default,
      }),
      denyAll: Option.isSome(decodeDenyAll(offering)),
      shell: Option.isSome(decodeShell(offering)),
      ...Option.match(decodeMaxLifetime(offering), {
        onNone: () => ({}),
        onSome: (value) => ({ maxLifetimeSeconds: value.limits.max_lifetime_seconds }),
      }),
      ...Option.match(decodeCreateSpec(offering), {
        onNone: () => ({}),
        onSome: ({ create_spec }) =>
          encodeSpec(create_spec).length > MAX_SPEC_LENGTH ? {} : { createSpec: create_spec },
      }),
    });
  }
  return [...providers.values()];
}
