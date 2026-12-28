import {
  connect,
  errors,
  wsconnect,
  type NatsConnection,
  type NodeConnectionOptions,
} from "@nats-io/transport-node";
import type { NatsStatus } from "@t3tools/contracts/nats";
import { isSecretReference } from "@t3tools/contracts/settingsSecretValue";
import * as SecretResolver from "@t3tools/secret-provider-core/server/SecretResolver";
import {
  natsAuthenticator,
  natsPairingCode,
  natsRouteBaseUrl,
  type NatsAuth,
} from "@t3tools/shared/natsRoute";
import { NATS_RECONNECT_OPTIONS, natsBrokerProblem } from "@t3tools/shared/natsBroker";
import * as Cause from "effect/Cause";
import * as Context from "effect/Context";
import * as Deferred from "effect/Deferred";
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Equal from "effect/Equal";
import * as Layer from "effect/Layer";
import * as Option from "effect/Option";
import * as Schedule from "effect/Schedule";
import * as Stream from "effect/Stream";
import * as SubscriptionRef from "effect/SubscriptionRef";
import * as HttpServer from "effect/http/HttpServer";

import * as ServerSecretStore from "../auth/ServerSecretStore.ts";
import * as ServerEnvironment from "../environment/ServerEnvironment.ts";
import * as ManagedLimits from "../policy/managedLimits.ts";
import * as ManagedPolicy from "../policy/ManagedPolicy.ts";
import * as ServerSettings from "../serverSettings.ts";
import { loopbackUrlHostForAddress } from "../startupAccess.ts";
import * as NatsConfig from "./NatsConfig.ts";
import { serveTunnels } from "./tunnelBridge.ts";

const OFF: NatsStatus = { state: "off", source: "settings" };
const CONNECT_TIMEOUT_MS = 10_000;

const retrySchedule = Schedule.exponential("1 second").pipe(
  Schedule.modifyDelay(({ duration }) =>
    Effect.succeed(Duration.min(duration, Duration.seconds(30))),
  ),
);

export interface NatsPairing {
  readonly httpBaseUrl: string;
  readonly credential: string;
}

/** This server's connection to a NATS broker, and what a device needs to reach it there. */
export class NatsBridge extends Context.Reference<{
  /** Starts with the current status. */
  readonly status: Stream.Stream<NatsStatus>;
  /** `code` for a device that connects over NATS; none unless the broker is connected. */
  readonly pairing: (code: string) => Effect.Effect<Option.Option<NatsPairing>>;
  /** Serves tunnels, following the saved settings, until interrupted. */
  readonly run: Effect.Effect<void, never, HttpServer.HttpServer>;
}>("t3/nats/NatsBridge", {
  defaultValue: () => ({
    status: Stream.succeed(OFF),
    pairing: () => Effect.succeedNone,
    run: Effect.void,
  }),
}) {}

interface HostConnection {
  readonly url: URL;
  readonly subjectPrefix?: string;
  readonly auth: NatsAuth;
  readonly encryption: boolean;
}

export const openConnection = ({ url, auth }: HostConnection) => {
  const authenticator = natsAuthenticator(auth);
  const options: NodeConnectionOptions = {
    name: "t3code",
    timeout: CONNECT_TIMEOUT_MS,
    ...NATS_RECONNECT_OPTIONS,
    ignoreAuthErrorAbort: true,
    ...(authenticator === undefined ? {} : { authenticator }),
  };
  return Effect.tryPromise({
    try: (): Promise<NatsConnection> =>
      url.protocol === "wss:" || url.protocol === "ws:"
        ? wsconnect({ ...options, servers: url.href })
        : connect({
            ...options,
            servers: url.host,
            ...(url.protocol === "tls:" ? { tls: {} } : {}),
          }),
    catch: (cause) =>
      new NatsConfig.NatsConfigError({
        detail: cause instanceof Error ? cause.message : "Could not connect to the broker.",
        cause,
      }),
  });
};

const isRejectedSignIn = (cause: unknown): boolean =>
  cause instanceof errors.AuthorizationError ||
  cause instanceof errors.UserAuthenticationExpiredError;

const checkBroker = (connection: NatsConnection) => {
  const problem = natsBrokerProblem(connection);
  return problem === null
    ? Effect.void
    : Effect.fail(new NatsConfig.NatsConfigError({ detail: problem }));
};

/** @public */
export const make = Effect.gen(function* () {
  const settings = yield* ServerSettings.ServerSettingsService;
  const resolver = yield* SecretResolver.SecretResolver;
  const policy = yield* ManagedPolicy.ManagedPolicy;
  const environmentId = yield* (yield* ServerEnvironment.ServerEnvironment).getEnvironmentId;
  const environment = yield* NatsConfig.readEnvironment;
  const secrets = yield* ServerSecretStore.ServerSecretStore;
  const hostKeyPair = NatsConfig.hostKeyPair.pipe(
    Effect.provideService(ServerSecretStore.ServerSecretStore, secrets),
  );
  const source = environment.configured ? ("environment" as const) : ("settings" as const);
  const status = yield* SubscriptionRef.make<NatsStatus>({ ...OFF, source });

  const serve = Effect.fn("NatsBridge.serve")(function* (host: HostConnection) {
    const { address } = yield* HttpServer.HttpServer;
    if (typeof address === "string" || !("port" in address)) return;
    const keyPair = yield* hostKeyPair;
    const broker = host.url.host;
    const report = (next: Pick<NatsStatus, "state" | "detail">) =>
      SubscriptionRef.set(status, { ...next, source, broker });
    yield* report({ state: "connecting" });
    const connection = yield* Effect.acquireRelease(
      openConnection(host).pipe(
        Effect.tapError(({ detail }) => report({ state: "failed", detail })),
      ),
      (open) => Effect.promise(() => open.close().catch(() => {})),
    );
    yield* checkBroker(connection);
    // NATS does not repeat a subscription that the broker refused, so only a new connection does.
    const refused = yield* Deferred.make<never, NatsConfig.NatsConfigError>();
    yield* serveTunnels({
      connection,
      environmentId,
      keyPair,
      requiresEncryption: host.encryption,
      ...(host.subjectPrefix === undefined ? {} : { subjectPrefix: host.subjectPrefix }),
      server: { host: loopbackUrlHostForAddress(address), port: address.port },
      onError: (detail) =>
        Deferred.doneUnsafe(refused, Effect.fail(new NatsConfig.NatsConfigError({ detail }))),
    });
    // The broker refuses a subscription before it answers this.
    yield* Effect.promise(() => connection.flush()).pipe(Effect.raceFirst(Deferred.await(refused)));
    yield* report({ state: "connected" });
    yield* Effect.logInfo("Reachable over NATS", { broker });
    yield* Stream.fromAsyncIterable(
      connection.status(),
      (cause) => new NatsConfig.NatsConfigError({ detail: "The NATS connection ended.", cause }),
    ).pipe(
      Stream.runForEach((event) => {
        switch (event.type) {
          case "disconnect":
            return report({ state: "connecting" });
          case "reconnect":
            // It may be another broker by now, or the same one with new limits.
            return Effect.andThen(checkBroker(connection), report({ state: "connected" }));
          case "error":
            return isRejectedSignIn(event.error)
              ? Effect.fail(
                  new NatsConfig.NatsConfigError({
                    detail: event.error.message,
                    cause: event.error,
                  }),
                )
              : report({ state: "failed", detail: event.error.message });
          default:
            return Effect.void;
        }
      }),
      Effect.raceFirst(Deferred.await(refused)),
    );
    return yield* new NatsConfig.NatsConfigError({ detail: "The NATS connection ended." });
  });

  const follow = Effect.fn("NatsBridge.follow")(
    function* (
      load: Effect.Effect<Option.Option<HostConnection>, NatsConfig.NatsConfigError>,
      forgetSignIn: Effect.Effect<void> = Effect.void,
    ) {
      const host = yield* load;
      if (Option.isNone(host)) return yield* SubscriptionRef.set(status, { ...OFF, source });
      return yield* Effect.scoped(serve(host.value)).pipe(
        Effect.tapError(({ cause }) => (isRejectedSignIn(cause) ? forgetSignIn : Effect.void)),
      );
    },
    Effect.tapError((error) =>
      SubscriptionRef.update(status, (current) => ({
        ...current,
        state: "failed" as const,
        detail: error.detail,
      })).pipe(
        Effect.andThen(Effect.logWarning("NATS is not available.", { reason: error.detail })),
      ),
    ),
    // oxlint-disable-next-line t3code/no-unbounded-retry -- A broker can be down for any time, and only this loop brings the route back; saving the settings or stopping the server ends it.
    Effect.retry(retrySchedule),
    // A defect here must not go unreported: this fiber is all that keeps the route up.
    Effect.catchCause((cause) =>
      Cause.hasInterruptsOnly(cause)
        ? Effect.interrupt
        : Effect.logWarning("NATS stopped.", { cause }),
    ),
  );

  const natsSettings = settings.getSettings.pipe(
    Effect.map((current) => current.nats),
    Effect.mapError(
      (cause) => new NatsConfig.NatsConfigError({ detail: "Could not read the settings.", cause }),
    ),
  );

  const run = Effect.gen(function* () {
    if (!ManagedLimits.allowsRemoteClients(policy)) {
      return yield* SubscriptionRef.set(status, {
        ...OFF,
        source,
        detail: "This machine's policy does not allow remote devices.",
      });
    }
    if (environment.configured) return yield* follow(environment.host.pipe(Effect.asSome));
    const changes = yield* settings.subscribeChanges;
    const initial = yield* natsSettings.pipe(Effect.option);
    yield* Stream.concat(
      Stream.fromIterable(Option.toArray(initial)),
      changes.pipe(Stream.map((current) => current.nats)),
    ).pipe(
      // A new device sign-in must not drop the devices already connected.
      Stream.map(({ enabled, encryption, subjectPrefix, host }) => ({
        enabled,
        encryption,
        subjectPrefix,
        host,
      })),
      Stream.changesWith(Equal.equals),
      Stream.switchMap(() =>
        Stream.fromEffect(
          follow(
            natsSettings.pipe(Effect.flatMap((nats) => NatsConfig.savedHost(resolver, nats))),
            // It may have changed at the secret provider since it was read.
            natsSettings.pipe(
              Effect.flatMap(({ host: { secret } }) =>
                isSecretReference(secret) ? resolver.invalidate([secret]) : Effect.void,
              ),
              Effect.ignore,
            ),
          ),
        ),
      ),
      Stream.runDrain,
    );
  }).pipe(Effect.scoped);

  const deviceRoute = Effect.gen(function* () {
    const host = NatsConfig.hostIdentity(environmentId, yield* hostKeyPair);
    if (environment.configured) return yield* environment.device(host);
    return yield* NatsConfig.savedDevice(resolver, yield* natsSettings, host);
  });

  return NatsBridge.of({
    status: SubscriptionRef.changes(status),
    pairing: Effect.fn("NatsBridge.pairing")(
      function* (code) {
        if ((yield* SubscriptionRef.get(status)).state !== "connected") return Option.none();
        const route = yield* deviceRoute;
        return Option.some({
          httpBaseUrl: natsRouteBaseUrl(route),
          credential: natsPairingCode(code, route),
        });
      },
      // The link still works over every other route.
      Effect.catch((error) =>
        Effect.logWarning("A pairing link was made without NATS.", { reason: error.detail }).pipe(
          Effect.as(Option.none()),
        ),
      ),
    ),
    run,
  });
});

export const layer = Layer.effect(NatsBridge, make);
