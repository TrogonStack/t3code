import { CommandId, ProjectId, ThreadId } from "@t3tools/contracts/baseSchemas";
import {
  BrokerSandboxError,
  BrokerSandboxResourceId,
  SandboxProviderId,
  type BrokerSandboxCreateInput,
  type BrokerSandboxExecInput,
  type BrokerSandboxExecResult,
  type BrokerSandboxList,
  type BrokerSandboxListConversationsInput,
  type BrokerSandboxListConversationsResult,
  type BrokerSandboxOffering,
  type BrokerSandboxResource,
} from "@t3tools/contracts/brokerSandbox";
import { ModelSelection } from "@t3tools/contracts/modelSelection";
import { ProviderInstanceId } from "@t3tools/contracts/providerInstance";
import { type RuntimeMode, type ProviderInteractionMode } from "@t3tools/contracts/providerPolicy";
import { type SandboxBrokerSummary } from "@t3tools/contracts/sandboxService";
import * as Clock from "effect/Clock";
import * as Config from "effect/Config";
import * as Context from "effect/Context";
import * as SecureRandom from "effect/crypto/SecureRandom";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Path from "effect/Path";
import * as Schema from "effect/Schema";
import * as Semaphore from "effect/Semaphore";
import * as SqlClient from "effect/sql/SqlClient";

import * as ManagedWorkspaceSlots from "./ManagedWorkspaceSlots.ts";
import { makeSandboxCliTransport } from "./SandboxCliTransport.ts";
import {
  ProviderName,
  SandboxImage,
  type DescribedProvider,
  type SandboxDescription,
} from "./SandboxDescribe.ts";
import { makeSandboxNatsTransport, SandboxNatsConfiguration } from "./SandboxNatsTransport.ts";
import { resolveSandboxSpec } from "./SandboxSpec.ts";
import type { SandboxStatusTarget } from "./SandboxStatusTarget.ts";
import type { SandboxIdentity, SandboxTransport } from "./SandboxTransport.ts";

const configurationPath = Config.option(Config.String("T3CODE_SANDBOX_CONFIG"));
const Profile = Schema.String.check(Schema.isPattern(/^[A-Za-z0-9_][A-Za-z0-9._-]{0,127}$/));
/** Stored with each row; the row stays usable while the same transport identity is configured. */
const BrokerConfiguration = Schema.Struct({
  binary: Schema.optionalKey(Schema.String),
  profile: Schema.optionalKey(Profile),
  tenant: Schema.optionalKey(Schema.String),
  endpoint: Schema.optionalKey(Schema.String),
  provider: ProviderName,
  image: SandboxImage,
});
const Configuration = Schema.fromJsonString(
  Schema.Struct({
    binary: Schema.optionalKey(Schema.String),
    profile: Schema.optionalKey(Profile),
    nats: Schema.optionalKey(SandboxNatsConfiguration),
    provider: Schema.optionalKey(ProviderName),
    image: Schema.optionalKey(SandboxImage),
    images: Schema.optionalKey(Schema.Record(ProviderName, SandboxImage)),
    conversation: Schema.optionalKey(
      Schema.Struct({ projectId: ProjectId, modelSelection: ModelSelection }),
    ),
  }),
);
type Configuration = typeof Configuration.Type;
const encodeConfiguration = Schema.encodeEffect(Schema.fromJsonString(BrokerConfiguration));
const decodeConfiguration = Schema.decodeEffect(Configuration);
const isProfile = Schema.is(Profile);

export interface ConversationBinding {
  readonly threadId: ThreadId;
  readonly resourceId: BrokerSandboxResourceId;
  readonly requestId: CommandId;
  readonly projectId: ProjectId;
  readonly providerInstanceId: ProviderInstanceId;
  readonly controlRoot: string;
}

const sameIdentity = (row: RecordRow, identity: SandboxIdentity) =>
  "tenant" in identity
    ? row.tenant === identity.tenant && row.endpoint === identity.endpoint
    : row.binary === identity.binary && row.profile === identity.profile;

// An explicit image belongs to the provider it was written for.
const pinnedImage = (config: Configuration, provider: string) =>
  config.images !== undefined && Object.hasOwn(config.images, provider)
    ? config.images[provider]
    : config.provider === provider
      ? config.image
      : undefined;

type Offering = DescribedProvider & Pick<BrokerSandboxOffering, "unavailableReason">;

function offeringsFor(
  config: Configuration,
  description: SandboxDescription,
): ReadonlyArray<Offering> {
  // A CLI or gateway too old for `describe` still serves a fully configured E2B setup.
  const providers: ReadonlyArray<DescribedProvider> =
    description.connection === "unsupported" &&
    config.provider === "e2b" &&
    config.image !== undefined
      ? [
          {
            provider: "e2b",
            displayName: "E2B",
            image: config.image,
            denyAll: true,
            shell: true,
          },
        ]
      : description.providers;
  return providers
    .filter((entry) => config.provider === undefined || entry.provider === config.provider)
    .map((entry) => {
      const image = pinnedImage(config, entry.provider) ?? entry.image;
      return {
        ...entry,
        image,
        ...(!entry.denyAll
          ? { unavailableReason: "network-policy" as const }
          : image === null
            ? { unavailableReason: "no-image" as const }
            : entry.maxLifetimeSeconds !== undefined && entry.maxLifetimeSeconds < 60
              ? { unavailableReason: "lifetime-too-short" as const }
              : {}),
      };
    });
}

const providerName = (provider: string, offering: Offering | undefined) =>
  offering?.displayName ?? (provider === "e2b" ? "E2B" : provider);

/** The list as released clients can decode it: E2B only. */
export function legacyList(list: BrokerSandboxList): BrokerSandboxList {
  const { configuration, offerings, connection: _, resources, ...rest } = list;
  const e2b =
    configuration?.provider === "e2b" ||
    offerings?.some((entry) => entry.provider === "e2b" && !entry.unavailableReason) === true;
  return {
    ...rest,
    configured: rest.configured && e2b,
    ...(configuration !== undefined && e2b
      ? {
          configuration: {
            provider: SandboxProviderId.make("e2b"),
            profile: configuration.profile,
          },
        }
      : {}),
    resources: resources.filter((entry) => entry.provider === "e2b"),
  };
}

interface RecordRow extends Omit<
  BrokerSandboxResource,
  "conversationCount" | "providerName" | "shell"
> {
  readonly binary: string | null;
  readonly profile: string | null;
  readonly tenant: string | null;
  readonly endpoint: string | null;
  readonly image: string;
  readonly requestId: string;
  readonly brokerName: string;
  readonly configuration: string;
  readonly timeoutMs: number;
}
const resource = (
  row: RecordRow,
  conversationCount: number,
  offering: Offering | undefined,
): BrokerSandboxResource => ({
  conversationCount,
  id: row.id,
  name: row.name,
  provider: row.provider,
  providerName: providerName(row.provider, offering),
  shell: offering?.shell ?? true,
  leaseId: row.leaseId,
  state: row.state,
  deadlineMs: row.deadlineMs,
  createdAtMs: row.createdAtMs,
  observedAtMs: row.observedAtMs,
});

export class BrokerSandboxes extends Context.Service<
  BrokerSandboxes,
  {
    readonly list: Effect.Effect<BrokerSandboxList, BrokerSandboxError>;
    readonly statusSnapshot: Effect.Effect<
      {
        readonly broker: SandboxBrokerSummary;
        readonly targets: ReadonlyArray<SandboxStatusTarget>;
      },
      BrokerSandboxError
    >;
    readonly providerNames: Effect.Effect<ReadonlyMap<string, string>>;
    readonly listConversations: (
      input: BrokerSandboxListConversationsInput,
    ) => Effect.Effect<BrokerSandboxListConversationsResult, BrokerSandboxError>;
    readonly conversationConfiguration: Configuration["conversation"];
    readonly prepareConversation: (input: {
      readonly id: BrokerSandboxResourceId;
      readonly requestId: CommandId;
      readonly controlRoot: string;
    }) => Effect.Effect<ConversationBinding, BrokerSandboxError>;
    readonly assertConversationRuntime: (input: {
      readonly threadId: ThreadId;
      readonly providerInstanceId: ProviderInstanceId;
      readonly runtimeMode: RuntimeMode;
      readonly interactionMode: ProviderInteractionMode;
      readonly projectId: ProjectId;
      readonly cwd: string;
    }) => Effect.Effect<boolean, BrokerSandboxError>;
    readonly execForThread: (input: {
      readonly threadId: ThreadId;
      readonly providerInstanceId: ProviderInstanceId;
      readonly command: string;
    }) => Effect.Effect<BrokerSandboxExecResult, BrokerSandboxError>;
    readonly create: (
      input: BrokerSandboxCreateInput,
    ) => Effect.Effect<BrokerSandboxResource, BrokerSandboxError>;
    readonly remove: (
      id: BrokerSandboxResourceId,
    ) => Effect.Effect<BrokerSandboxResource, BrokerSandboxError>;
    readonly exec: (
      input: BrokerSandboxExecInput,
    ) => Effect.Effect<BrokerSandboxExecResult, BrokerSandboxError>;
  }
>()("t3/workspace/BrokerSandboxes") {}

const make = Effect.gen(function* () {
  const fs = yield* FileSystem.FileSystem;
  const path = yield* Path.Path;
  const sql = yield* SqlClient.SqlClient;
  const random = yield* SecureRandom.SecureRandom;
  const managedWorkspaceSlots = Option.getOrUndefined(
    yield* Effect.serviceOption(ManagedWorkspaceSlots.ManagedWorkspaceSlots),
  );
  const invalidateGuestWorkspaceRoots =
    managedWorkspaceSlots?.invalidateGuestWorkspaceRoots ?? Effect.void;
  const lock = yield* Semaphore.make(1);
  const operatorFile = yield* configurationPath;
  const parsed = yield* Effect.gen(function* () {
    if (Option.isNone(operatorFile) || !path.isAbsolute(operatorFile.value)) return undefined;
    const decoded = yield* fs
      .readFileString(operatorFile.value)
      .pipe(Effect.flatMap(decodeConfiguration));
    // An image with no provider would pin nothing.
    const ignoredImage = decoded.image !== undefined && decoded.provider === undefined;
    if (ignoredImage) return undefined;
    const { binary, profile, nats } = decoded;
    if (nats !== undefined && binary === undefined && profile === undefined)
      return { decoded, nats };
    return nats === undefined &&
      binary !== undefined &&
      profile !== undefined &&
      path.isAbsolute(binary)
      ? { decoded, cli: { binary, profile } }
      : undefined;
  }).pipe(Effect.orElseSucceed(() => undefined));
  const configuration = parsed?.decoded;
  const transport: SandboxTransport | undefined =
    parsed === undefined
      ? undefined
      : "nats" in parsed
        ? yield* makeSandboxNatsTransport(parsed.nats)
        : yield* makeSandboxCliTransport(parsed.cli);
  // Released clients require a profile, so NATS shows its tenant where that is a valid one.
  const connectionLabel =
    parsed === undefined
      ? undefined
      : "cli" in parsed
        ? { profile: parsed.cli.profile }
        : {
            profile: isProfile(parsed.nats.tenant) ? parsed.nats.tenant : "nats",
            transport: "nats" as const,
          };
  const configurationStatus = Option.isNone(operatorFile)
    ? "not-configured"
    : configuration === undefined
      ? "error"
      : "ready";
  const columns = sql`
    id, request_id AS "requestId", name, broker_name AS "brokerName", configuration,
    timeout_ms AS "timeoutMs", lease_id AS "leaseId", state, deadline_ms AS "deadlineMs",
    created_at_ms AS "createdAtMs", observed_at_ms AS "observedAtMs",
    json_extract(configuration, '$.binary') AS "binary",
    json_extract(configuration, '$.profile') AS "profile",
    json_extract(configuration, '$.tenant') AS "tenant",
    json_extract(configuration, '$.endpoint') AS "endpoint",
    json_extract(configuration, '$.provider') AS "provider",
    json_extract(configuration, '$.image') AS "image"
  `;
  const requireConfiguration = Effect.fnUntraced(function* (row?: RecordRow) {
    if (configuration === undefined || transport === undefined)
      return yield* new BrokerSandboxError({ category: "configuration" });
    const identity = yield* transport.identity;
    if (row !== undefined && !sameIdentity(row, identity))
      return yield* new BrokerSandboxError({ category: "configuration" });
    return { config: configuration, transport, identity };
  });
  const read = Effect.fnUntraced(function* (id: BrokerSandboxResourceId) {
    const rows =
      yield* sql<RecordRow>`SELECT ${columns} FROM broker_sandboxes WHERE id = ${id}`.pipe(
        Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
      );
    if (rows[0] === undefined) return yield* new BrokerSandboxError({ category: "not-found" });
    return rows[0];
  });
  const describe = Effect.fn("BrokerSandboxes.describe")(function* () {
    if (configuration === undefined || transport === undefined) return undefined;
    const description = yield* transport.describe;
    return {
      connection: description.connection,
      offerings: offeringsFor(configuration, description),
      createSpecs: new Map(
        description.providers.map((entry) => [entry.provider, entry.createSpec]),
      ),
    };
  });
  const offeringFor = Effect.fnUntraced(function* (provider: string) {
    return (yield* describe())?.offerings.find((entry) => entry.provider === provider);
  });
  const requireShell = Effect.fnUntraced(function* (row: RecordRow) {
    if ((yield* offeringFor(row.provider))?.shell === false)
      return yield* new BrokerSandboxError({ category: "unsupported-mode", reason: "no-shell" });
  });
  const find = Effect.fn("BrokerSandboxes.find")(function* (row: RecordRow) {
    const current = yield* requireConfiguration(row);
    const receipt = yield* current.transport.find(current.identity, row.brokerName);
    if (receipt === undefined) return undefined;
    if (
      receipt.provider !== row.provider ||
      (row.leaseId !== null && row.leaseId !== receipt.leaseId) ||
      (receipt.name !== undefined && receipt.name !== row.brokerName)
    ) {
      return yield* new BrokerSandboxError({ category: "invalid-receipt" });
    }
    return receipt;
  });
  const observe = Effect.fn("BrokerSandboxes.observe")(function* (row: RecordRow) {
    if (row.state === "stopped") return row;
    const receipt = yield* find(row);
    if (receipt === undefined)
      return { ...row, state: row.leaseId === null ? "creating" : "unknown" } satisfies RecordRow;
    const state =
      receipt.status === "running" || receipt.status === "paused" ? receipt.status : "unknown";
    const observedAtMs = yield* Clock.currentTimeMillis;
    const deadlineMs = receipt.deadlineMs;
    yield* sql`
      UPDATE broker_sandboxes SET lease_id = ${receipt.leaseId}, state = ${state},
        deadline_ms = ${deadlineMs}, observed_at_ms = ${observedAtMs} WHERE id = ${row.id}
    `.pipe(Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })));
    return {
      ...row,
      leaseId: receipt.leaseId,
      state,
      deadlineMs,
      observedAtMs,
    } satisfies RecordRow;
  });
  const conversationColumns = sql`thread_id AS "threadId", resource_id AS "resourceId", request_id AS "requestId", project_id AS "projectId", provider_instance_id AS "providerInstanceId", control_root AS "controlRoot"`;
  const bindingForThread = Effect.fnUntraced(function* (threadId: ThreadId) {
    const rows =
      yield* sql<ConversationBinding>`SELECT ${conversationColumns} FROM broker_sandbox_conversations WHERE thread_id = ${threadId}`.pipe(
        Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
      );
    return rows[0];
  });
  const conversationCount = Effect.fnUntraced(function* (id: BrokerSandboxResourceId) {
    const rows = yield* sql<{ count: number }>`SELECT count(*) AS count
      FROM broker_sandbox_conversations c JOIN orchestration_v2_projection_threads t ON t.thread_id = c.thread_id
      WHERE c.resource_id = ${id} AND t.deleted_at IS NULL`.pipe(
      Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
    );
    return rows[0]?.count ?? 0;
  });
  const toResource = Effect.fnUntraced(function* (row: RecordRow, offering?: Offering) {
    return resource(row, yield* conversationCount(row.id), offering);
  });
  const listConversations = Effect.fn("BrokerSandboxes.listConversations")(function* (
    input: BrokerSandboxListConversationsInput,
  ) {
    yield* read(input.id);
    const limit = input.limit ?? 20;
    let anchor: { threadId: ThreadId; createdAtMs: number } | undefined;
    if (input.cursor !== undefined) {
      const rows = yield* sql<{
        threadId: ThreadId;
        createdAtMs: number;
      }>`SELECT thread_id AS "threadId",created_at_ms AS "createdAtMs"
        FROM broker_sandbox_conversations WHERE resource_id = ${input.id} AND thread_id = ${input.cursor}`.pipe(
        Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
      );
      anchor = rows[0];
      if (anchor === undefined) return yield* new BrokerSandboxError({ category: "not-found" });
    }
    const page =
      anchor === undefined
        ? sql`1 = 1`
        : sql`(c.created_at_ms < ${anchor.createdAtMs} OR (c.created_at_ms = ${anchor.createdAtMs} AND c.thread_id < ${anchor.threadId}))`;
    const rows = yield* sql<{
      threadId: ThreadId;
      title: string;
      createdAtMs: number;
      active: number;
    }>`SELECT c.thread_id AS "threadId",json_extract(t.payload_json,'$.title') AS title,c.created_at_ms AS "createdAtMs",
      EXISTS (SELECT 1 FROM orchestration_v2_projection_runs r WHERE r.thread_id = c.thread_id AND r.status IN ('preparing','queued','starting','running','waiting')) AS active
      FROM broker_sandbox_conversations c JOIN orchestration_v2_projection_threads t ON t.thread_id = c.thread_id
      WHERE c.resource_id = ${input.id} AND t.deleted_at IS NULL AND ${page}
      ORDER BY c.created_at_ms DESC,c.thread_id DESC LIMIT ${limit + 1}`.pipe(
      Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
    );
    const conversations = rows.slice(0, limit).map((row) => ({ ...row, active: row.active !== 0 }));
    return {
      conversations,
      nextCursor: rows.length > limit ? (conversations.at(-1)?.threadId ?? null) : null,
    };
  });
  const list = Effect.gen(function* () {
    const rows =
      yield* sql<RecordRow>`SELECT ${columns} FROM broker_sandboxes ORDER BY created_at_ms DESC`.pipe(
        Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
      );
    const described = yield* describe();
    const offered = (provider: string) =>
      described?.offerings.find((entry) => entry.provider === provider);
    const resources = yield* Effect.forEach(rows, (row) =>
      observe(row).pipe(
        Effect.orElseSucceed(() => ({ ...row, state: "unknown" }) satisfies RecordRow),
        Effect.flatMap((observed) => toResource(observed, offered(observed.provider))),
      ),
    );
    return {
      configured: configuration !== undefined,
      conversationConfigured: configuration?.conversation !== undefined,
      configurationStatus,
      ...(configuration === undefined
        ? {}
        : {
            configuration: {
              ...(configuration.provider === undefined
                ? {}
                : {
                    provider: configuration.provider,
                    providerName: providerName(
                      configuration.provider,
                      offered(configuration.provider),
                    ),
                  }),
              ...connectionLabel!,
            },
          }),
      ...(described === undefined
        ? {}
        : {
            connection: described.connection,
            offerings: described.offerings.map((entry) => ({
              provider: entry.provider,
              displayName: entry.displayName,
              shell: entry.shell,
              ...(entry.maxLifetimeSeconds === undefined
                ? {}
                : { maxLifetimeSeconds: entry.maxLifetimeSeconds }),
              ...(entry.unavailableReason === undefined
                ? {}
                : { unavailableReason: entry.unavailableReason }),
            })),
          }),
      resources,
    } satisfies BrokerSandboxList;
  });
  const readStatusSnapshot = Effect.fn("BrokerSandboxes.readStatusSnapshot")(function* () {
    const [row] = yield* sql<{
      count: number;
    }>`SELECT count(*) AS count FROM broker_sandboxes`.pipe(
      Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
    );
    return {
      broker: {
        configured: configuration !== undefined,
        conversationConfigured: configuration?.conversation !== undefined,
        configurationStatus,
        ...(configuration === undefined
          ? {}
          : {
              configuration: {
                ...(configuration.provider === undefined
                  ? {}
                  : {
                      provider: configuration.provider,
                      providerName: providerName(configuration.provider, undefined),
                    }),
                ...connectionLabel!,
              },
            }),
        recordedResourceCount: row?.count ?? 0,
      } satisfies SandboxBrokerSummary,
      targets:
        configuration === undefined || parsed === undefined || transport === undefined
          ? []
          : ([
              {
                ...("cli" in parsed
                  ? parsed.cli
                  : {
                      binary: `nats:${parsed.nats.tenant}`,
                      profile: connectionLabel!.profile,
                      nats: transport.status,
                    }),
                ...(configuration.provider === undefined
                  ? {}
                  : { provider: configuration.provider }),
              },
            ] satisfies ReadonlyArray<SandboxStatusTarget>),
    };
  });
  /** Sends the lease request for a row that is already stored. */
  const allocate = Effect.fnUntraced(function* (
    transport: SandboxTransport,
    id: BrokerSandboxResourceId,
    request: Parameters<SandboxTransport["create"]>[0],
  ) {
    const receipt = yield* transport.create(request);
    if (receipt.provider !== request.provider)
      return yield* new BrokerSandboxError({ category: "invalid-receipt" });
    yield* sql`
      UPDATE broker_sandboxes SET lease_id = ${receipt.leaseId}, deadline_ms = ${receipt.deadlineMs}
      WHERE id = ${id}
    `.pipe(Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })));
  });
  const availableOffering = Effect.fnUntraced(function* (provider: string) {
    const described = yield* describe();
    const offering = described?.offerings.find((entry) => entry.provider === provider);
    if (offering === undefined || offering.unavailableReason !== undefined)
      return yield* new BrokerSandboxError({
        category: "configuration",
        reason: offering?.unavailableReason ?? "not-offered",
      });
    return { offering, createSpec: described?.createSpecs.get(provider) };
  });
  const create = Effect.fn("BrokerSandboxes.create")(function* (input: BrokerSandboxCreateInput) {
    const current = yield* requireConfiguration();
    const { config, identity } = current;
    const defaultTimeoutMs = 900_000;
    const name = input.name.trim();
    // Clients that predate providers only know E2B.
    const provider: string = input.provider ?? "e2b";
    const existing =
      yield* sql<RecordRow>`SELECT ${columns} FROM broker_sandboxes WHERE request_id = ${input.requestId}`.pipe(
        Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
      );
    if (existing[0] !== undefined) {
      if (
        existing[0].name !== name ||
        // An omitted lifetime may have been shortened to the provider's limit.
        existing[0].timeoutMs !==
          (input.timeoutMs ?? Math.min(existing[0].timeoutMs, defaultTimeoutMs)) ||
        !sameIdentity(existing[0], identity) ||
        existing[0].provider !== provider ||
        (pinnedImage(config, provider) ?? existing[0].image) !== existing[0].image
      ) {
        return yield* new BrokerSandboxError({ category: "conflict" });
      }
      const replayed = yield* observe(existing[0]);
      if (replayed.leaseId !== null)
        return yield* toResource(replayed, yield* offeringFor(provider));
      // The broker has no such sandbox. One that was asked to be deleted stays gone, and past
      // its lifetime a new one would outlive what was asked for.
      if (
        existing[0].state === "stopping" ||
        replayed.createdAtMs + replayed.timeoutMs <= (yield* Clock.currentTimeMillis)
      )
        return yield* new BrokerSandboxError({ category: "not-running" });
      const again = yield* availableOffering(provider);
      yield* allocate(current.transport, replayed.id, {
        identity,
        name: replayed.brokerName,
        provider,
        image: replayed.image,
        // The provider's default image may have changed since the first request.
        spec: resolveSandboxSpec(
          again.createSpec,
          pinnedImage(config, provider) ??
            (again.offering.image === replayed.image ? undefined : replayed.image),
        ),
        timeoutMs: replayed.timeoutMs,
      });
      return yield* toResource(yield* observe(yield* read(replayed.id)), again.offering);
    }
    const { offering, createSpec } = yield* availableOffering(provider);
    const image = offering.image!;
    const maxTimeoutMs = (offering.maxLifetimeSeconds ?? Number.POSITIVE_INFINITY) * 1000;
    const timeoutMs = input.timeoutMs ?? Math.min(defaultTimeoutMs, maxTimeoutMs);
    if (timeoutMs > maxTimeoutMs)
      return yield* new BrokerSandboxError({
        category: "configuration",
        reason: "lifetime-exceeded",
      });
    const id = BrokerSandboxResourceId.make(yield* random.uuidV4());
    const brokerName = `t3-${id}`;
    const createdAtMs = yield* Clock.currentTimeMillis;
    const storedConfiguration = yield* encodeConfiguration({
      ...identity,
      provider,
      image,
    }).pipe(
      Effect.mapError((cause) => new BrokerSandboxError({ category: "configuration", cause })),
    );
    yield* sql`
      INSERT INTO broker_sandboxes (id, request_id, name, broker_name, configuration, timeout_ms, state, created_at_ms)
      VALUES (${id}, ${input.requestId}, ${name}, ${brokerName}, ${storedConfiguration}, ${timeoutMs}, 'creating', ${createdAtMs})
    `.pipe(Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })));
    yield* allocate(current.transport, id, {
      identity,
      name: brokerName,
      provider,
      image,
      spec: resolveSandboxSpec(createSpec, pinnedImage(config, provider)),
      timeoutMs,
    });
    return yield* toResource(yield* observe(yield* read(id)), offering);
  }, lock.withPermits(1));
  const remove = Effect.fn("BrokerSandboxes.remove")(function* (id: BrokerSandboxResourceId) {
    const row = yield* read(id);
    if (row.state === "stopped") return yield* toResource(row);
    const active = yield* sql<{
      count: number;
    }>`SELECT count(*) AS count FROM orchestration_v2_projection_runs r
      JOIN broker_sandbox_conversations c ON c.thread_id = r.thread_id
      WHERE c.resource_id = ${id} AND r.status IN ('preparing','queued','starting','running','waiting')`.pipe(
      Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
    );
    if ((active[0]?.count ?? 0) > 0) return yield* new BrokerSandboxError({ category: "in-use" });
    const current = yield* requireConfiguration(row);
    const receipt = yield* find(row);
    const leaseId = receipt?.leaseId ?? row.leaseId;
    if (leaseId === null) return yield* new BrokerSandboxError({ category: "not-running" });
    yield* sql`UPDATE broker_sandboxes SET state = 'stopping' WHERE id = ${id}`.pipe(
      Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
    );
    if ((yield* current.transport.remove(current.identity, leaseId)) !== leaseId)
      return yield* new BrokerSandboxError({ category: "invalid-receipt" });
    const observedAtMs = yield* Clock.currentTimeMillis;
    yield* sql`UPDATE broker_sandboxes SET state = 'stopped', lease_id = ${leaseId}, observed_at_ms = ${observedAtMs} WHERE id = ${id}`.pipe(
      Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
    );
    return yield* toResource({ ...row, leaseId, state: "stopped", observedAtMs });
  }, lock.withPermits(1));
  const exec = Effect.fn("BrokerSandboxes.exec")(function* (input: BrokerSandboxExecInput) {
    const row = yield* read(input.id);
    const current = yield* requireConfiguration(row);
    if (row.state === "stopped" || row.state === "stopping")
      return yield* new BrokerSandboxError({ category: "not-running" });
    const live = yield* find(row);
    if (live?.status !== "running" || live.deadlineMs <= (yield* Clock.currentTimeMillis))
      return yield* new BrokerSandboxError({ category: "not-running" });
    yield* requireShell(row);
    return yield* current.transport.exec(current.identity, live.leaseId, input.command);
  });
  const prepareConversation = Effect.fn("BrokerSandboxes.prepareConversation")(function* (input: {
    readonly id: BrokerSandboxResourceId;
    readonly requestId: CommandId;
    readonly controlRoot: string;
  }) {
    const row = yield* read(input.id);
    yield* requireConfiguration(row);
    const configured = configuration?.conversation;
    if (configured === undefined)
      return yield* new BrokerSandboxError({ category: "configuration" });
    if (!path.isAbsolute(input.controlRoot))
      return yield* new BrokerSandboxError({ category: "configuration" });
    const controlRoot = yield* fs
      .realPath(input.controlRoot)
      .pipe(
        Effect.mapError((cause) => new BrokerSandboxError({ category: "configuration", cause })),
      );
    const existing =
      yield* sql<ConversationBinding>`SELECT ${conversationColumns} FROM broker_sandbox_conversations WHERE request_id = ${input.requestId}`.pipe(
        Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
      );
    if (existing[0] !== undefined) {
      if (
        existing[0].resourceId !== input.id ||
        existing[0].projectId !== configured.projectId ||
        existing[0].providerInstanceId !== configured.modelSelection.instanceId ||
        existing[0].controlRoot !== controlRoot
      )
        return yield* new BrokerSandboxError({ category: "conflict" });
      return existing[0];
    }
    if (row.state === "stopped" || row.state === "stopping")
      return yield* new BrokerSandboxError({ category: "not-running" });
    const live = yield* find(row);
    if (live?.status !== "running" || live.deadlineMs <= (yield* Clock.currentTimeMillis))
      return yield* new BrokerSandboxError({ category: "not-running" });
    yield* requireShell(row);
    const entries = yield* fs
      .readDirectory(controlRoot)
      .pipe(
        Effect.mapError((cause) => new BrokerSandboxError({ category: "configuration", cause })),
      );
    if (entries.length !== 0) return yield* new BrokerSandboxError({ category: "configuration" });
    const threadId = ThreadId.make(`sandbox:${yield* random.uuidV4()}`);
    const createdAtMs = yield* Clock.currentTimeMillis;
    yield* invalidateGuestWorkspaceRoots;
    yield* sql`INSERT INTO broker_sandbox_conversations (thread_id, resource_id, request_id, project_id, provider_instance_id, control_root, created_at_ms) VALUES (${threadId},${input.id},${input.requestId},${configured.projectId},${configured.modelSelection.instanceId},${controlRoot},${createdAtMs})`.pipe(
      Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
      Effect.ensuring(invalidateGuestWorkspaceRoots),
    );
    return {
      threadId,
      resourceId: input.id,
      requestId: input.requestId,
      projectId: configured.projectId,
      providerInstanceId: configured.modelSelection.instanceId,
      controlRoot,
    };
  }, lock.withPermits(1));
  const assertConversationRuntime = Effect.fn("BrokerSandboxes.assertConversationRuntime")(
    function* (input: {
      readonly threadId: ThreadId;
      readonly providerInstanceId: ProviderInstanceId;
      readonly runtimeMode: RuntimeMode;
      readonly interactionMode: ProviderInteractionMode;
      readonly projectId: ProjectId;
      readonly cwd: string;
    }) {
      const binding = yield* bindingForThread(input.threadId);
      if (binding === undefined) return false;
      if (
        binding.providerInstanceId !== input.providerInstanceId ||
        binding.projectId !== input.projectId ||
        binding.controlRoot !==
          (yield* fs
            .realPath(input.cwd)
            .pipe(
              Effect.mapError(
                (cause) => new BrokerSandboxError({ category: "configuration", cause }),
              ),
            ))
      )
        return yield* new BrokerSandboxError({ category: "configuration" });
      if (input.runtimeMode !== "full-access" || input.interactionMode !== "default")
        return yield* new BrokerSandboxError({ category: "unsupported-mode" });
      const row = yield* read(binding.resourceId);
      if (row.state === "stopped" || row.state === "stopping")
        return yield* new BrokerSandboxError({ category: "not-running" });
      const live = yield* find(row);
      if (live?.status !== "running" || live.deadlineMs <= (yield* Clock.currentTimeMillis))
        return yield* new BrokerSandboxError({ category: "not-running" });
      return true;
    },
    lock.withPermits(1),
  );
  const execForThread = Effect.fn("BrokerSandboxes.execForThread")(function* (input: {
    readonly threadId: ThreadId;
    readonly providerInstanceId: ProviderInstanceId;
    readonly command: string;
  }) {
    const binding = yield* bindingForThread(input.threadId);
    if (binding === undefined || binding.providerInstanceId !== input.providerInstanceId)
      return yield* new BrokerSandboxError({ category: "not-found" });
    const owners = yield* sql<{
      runtimeMode: RuntimeMode;
      interactionMode: ProviderInteractionMode;
      providerInstanceId: ProviderInstanceId;
      projectId: ProjectId;
    }>`SELECT json_extract(payload_json,'$.runtimeMode') AS "runtimeMode",json_extract(payload_json,'$.interactionMode') AS "interactionMode",json_extract(payload_json,'$.modelSelection.instanceId') AS "providerInstanceId",project_id AS "projectId" FROM orchestration_v2_projection_threads WHERE thread_id = ${input.threadId} AND deleted_at IS NULL`.pipe(
      Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
    );
    const owner = owners[0];
    if (
      owner === undefined ||
      owner.providerInstanceId !== binding.providerInstanceId ||
      owner.projectId !== binding.projectId
    )
      return yield* new BrokerSandboxError({ category: "not-found" });
    if (owner.runtimeMode !== "full-access" || owner.interactionMode !== "default")
      return yield* new BrokerSandboxError({ category: "unsupported-mode" });
    return yield* exec({ id: binding.resourceId, command: input.command });
  }, lock.withPermits(1));
  return BrokerSandboxes.of({
    list: lock.withPermits(1)(list),
    statusSnapshot: readStatusSnapshot(),
    providerNames: describe().pipe(
      Effect.map(
        (described) =>
          new Map(described?.offerings.map((entry) => [entry.provider, entry.displayName])),
      ),
    ),
    listConversations,
    create,
    remove,
    exec: Effect.fn("BrokerSandboxes.execOwned")((input) => lock.withPermits(1)(exec(input))),
    conversationConfiguration: configuration?.conversation,
    prepareConversation,
    assertConversationRuntime,
    execForThread,
  });
});

export const layer = Layer.effect(BrokerSandboxes, make);
