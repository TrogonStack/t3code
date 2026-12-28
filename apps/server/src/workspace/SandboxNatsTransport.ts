import { errors, headers, type NatsConnection } from "@nats-io/transport-node";
import { BrokerSandboxError } from "@t3tools/contracts/brokerSandbox";
import { SecretReference } from "@t3tools/contracts/secretReference";
import * as SecretResolver from "@t3tools/secret-provider-core/server/SecretResolver";
import { isNatsServerUrl, NATS_SERVER_PROTOCOLS, type NatsAuth } from "@t3tools/shared/natsRoute";
import * as Clock from "effect/Clock";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Option from "effect/Option";
import * as Schema from "effect/Schema";
import * as Semaphore from "effect/Semaphore";

import { openConnection } from "../nats/NatsBridge.ts";
import * as NatsConfig from "../nats/NatsConfig.ts";
import { requireSettingsSecret } from "../secrets/settingsSecretValue.ts";
import * as ServerSettings from "../serverSettings.ts";
import { parseProviders, ProviderName } from "./SandboxDescribe.ts";
import {
  Deadline,
  LeaseId,
  type SandboxIdentity,
  type SandboxTransport,
  type SandboxTransportStatus,
} from "./SandboxTransport.ts";

/** A secret is named or kept in a file. It is never written into the configuration itself. */
const SecretSource = Schema.Union([
  SecretReference,
  Schema.String.check(Schema.isPattern(/^(\/|[A-Za-z]:\\)/)),
]);
type SecretSource = typeof SecretSource.Type;

export const SandboxNatsConfiguration = Schema.Struct({
  tenant: Schema.String.check(Schema.isPattern(/^[^\p{Cc}]{1,128}$/u)),
  url: Schema.optionalKey(Schema.String),
  credentials: Schema.optionalKey(SecretSource),
  apiKey: Schema.optionalKey(SecretSource),
});
export type SandboxNatsConfiguration = typeof SandboxNatsConfiguration.Type;

// Wire types of `trogon-sandbox-contract`. Unknown fields are ignored.
const Denial = Schema.Struct({
  outcome: Schema.Literal("denied"),
  kind: Schema.String,
  retry_after_ms: Schema.optionalKey(Schema.Int),
});
const Granted = Schema.Struct({
  outcome: Schema.Literal("granted"),
  lease_id: LeaseId,
  provider: Schema.String,
  deadline: Deadline,
});
const Found = Schema.Struct({
  outcome: Schema.Literal("found"),
  row: Schema.Struct({
    lease_id: LeaseId,
    tenant: Schema.String,
    provider: Schema.String,
    status: Schema.String,
    name: Schema.optionalKey(Schema.String),
    deadline: Deadline,
  }),
});
const NotFound = Schema.Struct({ outcome: Schema.Literal("not_found") });
const Bytes = Schema.Array(Schema.Int.check(Schema.isBetween({ minimum: 0, maximum: 255 })));
const Completed = Schema.Struct({
  outcome: Schema.Literal("completed"),
  exit_code: Schema.Int,
  stdout: Bytes,
  stderr: Bytes,
  timed_out: Schema.optionalKey(Schema.Boolean),
  truncated: Schema.optionalKey(Schema.Boolean),
});
const Deleted = Schema.Struct({
  outcome: Schema.Literal("deleted"),
  confirmed_lease_id: Schema.optionalKey(Schema.String),
});
const Capabilities = Schema.Struct({ offerings: Schema.optionalKey(Schema.Array(Schema.Unknown)) });
const LiveProvider = Schema.decodeUnknownOption(
  Schema.Struct({ provider: ProviderName, live_workers: Schema.Int }),
);

const decodeReply = <A>(schema: Schema.Codec<A, unknown>) => {
  const decode = Schema.decodeEffect(Schema.fromJsonString(schema));
  return (reply: string) =>
    decode(reply).pipe(
      Effect.mapError((cause) => new BrokerSandboxError({ category: "invalid-receipt", cause })),
    );
};
const decodeGrant = decodeReply(Schema.Union([Granted, Denial]));
const decodeLookup = decodeReply(Schema.Union([Found, NotFound, Denial]));
const decodeRun = decodeReply(Schema.Union([Completed, Denial]));
const decodeDelete = decodeReply(Schema.Union([Deleted, Denial]));
const decodeCapabilities = decodeReply(Capabilities);
const decodeDenialReply = Schema.decodeUnknownOption(Schema.fromJsonString(Denial));
const encodeJson = Schema.encodeSync(Schema.fromJsonString(Schema.Unknown));

const unavailable = (reason: "unreachable" | "denied", cause?: unknown) =>
  new BrokerSandboxError({
    category: "unavailable",
    reason,
    ...(cause === undefined ? {} : { cause }),
  });

const denied = (denial: typeof Denial.Type) =>
  denial.kind === "unauthorized"
    ? unavailable("denied")
    : new BrokerSandboxError({ category: "unavailable", cause: denial.kind });

const requestError = (cause: unknown) => {
  for (let error = cause; error instanceof Error; error = error.cause) {
    if (
      error instanceof errors.PermissionViolationError ||
      error instanceof errors.AuthorizationError
    )
      return unavailable("denied", cause);
  }
  return unavailable("unreachable", cause);
};

const failedConnection = (error: BrokerSandboxError): SandboxTransportStatus["connection"] => {
  if (error.category === "configuration" || error.reason === "denied") return "configuration-error";
  return error.category === "invalid-receipt" ? "unsupported" : "unreachable";
};

/** Talks to the sandbox broker over NATS. Its subjects ignore T3 Code's subject prefix. */
export const makeSandboxNatsTransport = Effect.fn("SandboxNatsTransport.make")(function* (
  config: SandboxNatsConfiguration,
) {
  const fs = yield* FileSystem.FileSystem;
  const resolver = yield* SecretResolver.SecretResolver;
  const settings = yield* ServerSettings.ServerSettingsService;
  const environment = yield* NatsConfig.readEnvironment;
  const misconfigured = (cause?: unknown) =>
    new BrokerSandboxError({
      category: "configuration",
      ...(cause === undefined ? {} : { cause }),
    });

  const secret = Effect.fnUntraced(function* (source: SecretSource) {
    const value = yield* typeof source === "string"
      ? fs.readFileString(source)
      : requireSettingsSecret(resolver, source).pipe(
          // The resolver caches an unreadable value, so a retry would never ask the provider again.
          Effect.tapError(() => resolver.invalidate([source])),
        );
    return value.trim();
  }, Effect.mapError(misconfigured));

  const configured = Effect.gen(function* () {
    const { url } = config;
    if (url === undefined) return undefined;
    if (!isNatsServerUrl(url, NATS_SERVER_PROTOCOLS)) return yield* misconfigured();
    return new URL(url);
  });
  // Whoever can edit the saved address must not be able to send the API key somewhere else.
  const keyWouldFollowSettings =
    config.apiKey !== undefined && config.url === undefined && !environment.configured;
  const inheritedUrl = Effect.gen(function* () {
    if (keyWouldFollowSettings) return yield* misconfigured();
    if (environment.configured) return yield* environment.url;
    const { nats } = yield* settings.getSettings;
    const url = Option.getOrUndefined(yield* NatsConfig.savedUrl(nats));
    return url === undefined ? yield* misconfigured() : url;
  }).pipe(Effect.mapError(misconfigured));
  const endpoint = Effect.gen(function* () {
    return (yield* configured) ?? (yield* inheritedUrl);
  });
  const inheritedHost = Effect.gen(function* () {
    if (keyWouldFollowSettings) return yield* misconfigured();
    if (environment.configured) return yield* environment.host;
    const { nats } = yield* settings.getSettings;
    const host = Option.getOrUndefined(yield* NatsConfig.savedHost(resolver, nats));
    return host === undefined ? yield* misconfigured() : host;
  }).pipe(Effect.mapError(misconfigured));

  /** Where and how one request connects, read once. */
  const target = Effect.gen(function* () {
    if (config.credentials !== undefined) {
      const creds = yield* secret(config.credentials);
      return { url: yield* endpoint, auth: { type: "creds", creds } satisfies NatsAuth };
    }
    // A configured URL never receives the server's own sign-in.
    const url = yield* configured;
    if (url !== undefined) return { url, auth: { type: "none" } satisfies NatsAuth };
    const host = yield* inheritedHost;
    return { url: host.url, auth: host.auth as NatsAuth };
  });

  const lock = yield* Semaphore.make(1);
  let open: { readonly key: string; readonly connection: NatsConnection } | undefined;
  const close = Effect.suspend(() => {
    const current = open;
    open = undefined;
    return current === undefined
      ? Effect.void
      : Effect.promise(() => current.connection.close().catch(() => {}));
  });
  yield* Effect.addFinalizer(() => close);
  const connect = Effect.fnUntraced(function* (next: Effect.Success<typeof target>) {
    const key = encodeJson([next.url.href, next.auth]);
    if (open !== undefined && open.key === key && !open.connection.isClosed())
      return open.connection;
    yield* close;
    const opened = yield* openConnection({ ...next, encryption: false }).pipe(
      Effect.mapError(({ cause }) => requestError(cause)),
    );
    open = { key, connection: opened };
    return opened;
  }, lock.withPermits(1));

  const request = Effect.fn("SandboxNatsTransport.request")(function* (
    subject: string,
    payload: unknown,
    timeoutMs: number,
    options: { readonly identity?: SandboxIdentity; readonly anonymous?: boolean } = {},
  ) {
    const next = yield* target;
    const { identity } = options;
    if (
      identity !== undefined &&
      !(
        "tenant" in identity &&
        identity.tenant === config.tenant &&
        identity.endpoint === next.url.href
      )
    )
      return yield* misconfigured();
    const nc = yield* connect(next);
    const apiKey =
      options.anonymous === true || config.apiKey === undefined
        ? undefined
        : yield* secret(config.apiKey);
    const bearer = headers();
    if (apiKey !== undefined) {
      if (!/^[\x21-\x7e]+$/.test(apiKey)) return yield* misconfigured();
      bearer.set("Authorization", `Bearer ${apiKey}`);
    }
    return yield* Effect.tryPromise({
      try: () =>
        nc
          .request(subject, encodeJson(payload), { timeout: timeoutMs, headers: bearer })
          .then((message) => message.string()),
      catch: requestError,
    });
  });

  const offered = request("sandbox.capability.list", {}, 5_000, {
    anonymous: true,
  }).pipe(
    Effect.flatMap(decodeCapabilities),
    Effect.map(({ offerings }) => ({
      // A broker without offerings predates them.
      connection: offerings === undefined ? ("unsupported" as const) : ("connected" as const),
      offerings: offerings ?? [],
    })),
    Effect.catch((error) =>
      Effect.succeed({
        connection: failedConnection(error),
        offerings: [] as ReadonlyArray<unknown>,
      }),
    ),
  );
  const tenant = config.tenant;
  // The capability list is never authorized, so ask something that is. A broker without the
  // subject, or one that does not answer it, leaves the list's result standing.
  const refused = request("sandbox.operation.capabilities", { tenant }, 5_000).pipe(
    Effect.map((reply) =>
      Option.exists(decodeDenialReply(reply), ({ kind }) => kind === "unauthorized"),
    ),
    // An unreadable API key only shows here, because the list is asked for without it.
    Effect.catch((error) =>
      Effect.succeed(error.reason === "denied" || error.category === "configuration"),
    ),
  );
  const capabilities = Effect.all([offered, refused], { concurrency: 2 }).pipe(
    Effect.map(([result, rejected]) =>
      rejected
        ? { connection: "configuration-error" as const, offerings: [] as ReadonlyArray<unknown> }
        : result,
    ),
  );

  return {
    identity: endpoint.pipe(Effect.map((url) => ({ tenant, endpoint: url.href }))),
    describe: capabilities.pipe(
      Effect.map(({ connection, offerings }) => ({
        connection,
        // Without a spec there is nothing to create unless the operator names an image.
        providers: parseProviders(offerings).map((entry) =>
          entry.createSpec === undefined ? { ...entry, image: null } : entry,
        ),
      })),
    ),
    status: capabilities.pipe(
      Effect.map(({ connection, offerings }) => ({
        connection,
        providers: offerings.slice(0, 64).flatMap((offering) =>
          Option.match(LiveProvider(offering), {
            onNone: () => [],
            onSome: ({ provider, live_workers }) => [{ kind: provider, live_workers }],
          }),
        ),
      })),
    ),
    create: Effect.fn("SandboxNatsTransport.create")(function* ({
      identity,
      name,
      provider,
      spec,
      timeoutMs,
    }) {
      if (spec === undefined)
        return yield* new BrokerSandboxError({ category: "configuration", reason: "no-image" });
      const lease = {
        tenant,
        provider_pref: [provider],
        // Ours come last, so the platform's spec can never loosen them.
        spec: { ...spec, workspace: { empty: {} }, env: {}, network_policy: "deny_all" },
        ttl_seconds: Math.ceil(timeoutMs / 1000),
        // The stored row's name, so a retry never allocates a second sandbox.
        idempotency_key: name,
        name,
        // `persistent` defaults to true on the wire, which would outlive the lease.
        persistent: false,
        prewarm: false,
      };
      const giveUpAt = (yield* Clock.currentTimeMillis) + 120_000;
      while (true) {
        const reply = yield* request(
          "sandbox.lease.request",
          lease,
          Math.max(1, giveUpAt - (yield* Clock.currentTimeMillis)),
          { identity },
        ).pipe(Effect.flatMap(decodeGrant));
        if (reply.outcome === "granted") {
          return {
            leaseId: reply.lease_id,
            provider: reply.provider,
            deadlineMs: reply.deadline.secs_since_epoch * 1000,
          };
        }
        const wait = Math.max(100, reply.retry_after_ms ?? 1_000);
        if (reply.kind !== "lease_launching" || (yield* Clock.currentTimeMillis) + wait >= giveUpAt)
          return yield* denied(reply);
        yield* Effect.sleep(wait);
      }
    }),
    find: Effect.fn("SandboxNatsTransport.find")(function* (identity, name) {
      const reply = yield* request("sandbox.lease.get_by_name", { tenant, name }, 10_000, {
        identity,
      }).pipe(Effect.flatMap(decodeLookup));
      if (reply.outcome === "not_found") return undefined;
      if (reply.outcome === "denied") return yield* denied(reply);
      const { row } = reply;
      if (row.tenant !== tenant)
        return yield* new BrokerSandboxError({ category: "invalid-receipt" });
      return {
        leaseId: row.lease_id,
        provider: row.provider,
        ...(row.name === undefined ? {} : { name: row.name }),
        status: row.status,
        deadlineMs: row.deadline.secs_since_epoch * 1000,
      };
    }),
    exec: Effect.fn("SandboxNatsTransport.exec")(function* (identity, leaseId, command) {
      const limit = 16 * 1024;
      const reply = yield* request(
        `sandbox.lease.run_command.${leaseId}`,
        {
          lease_id: leaseId,
          command: ["/bin/sh", "-c", command],
          timeout_seconds: 20,
          max_output_bytes: limit,
          // One key per run, so a redelivered request cannot run the command twice.
          launch_key: `t3-${leaseId}-${yield* Clock.currentTimeNanos}`,
        },
        45_000,
        { identity },
      ).pipe(Effect.flatMap(decodeRun));
      if (reply.outcome === "denied") return yield* denied(reply);
      const text = (bytes: ReadonlyArray<number>) =>
        new TextDecoder().decode(Uint8Array.from(bytes.slice(0, limit)));
      return {
        stdout: text(reply.stdout),
        stderr: text(reply.stderr),
        exitCode: reply.timed_out === true ? null : reply.exit_code,
        truncated:
          reply.truncated === true || reply.stdout.length > limit || reply.stderr.length > limit,
      };
    }),
    remove: Effect.fn("SandboxNatsTransport.remove")(function* (identity, leaseId) {
      const reply = yield* request(
        `sandbox.lease.delete.${leaseId}`,
        { tenant, lease_id: leaseId },
        60_000,
        { identity },
      ).pipe(Effect.flatMap(decodeDelete));
      if (reply.outcome === "denied") return yield* denied(reply);
      return reply.confirmed_lease_id ?? leaseId;
    }),
  } satisfies SandboxTransport;
});
