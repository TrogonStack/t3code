import {
  AuthorizationError,
  type NatsConnection,
  NoRespondersError,
  nuid,
  RequestError,
  UserAuthenticationExpiredError,
  wsconnect,
} from "@nats-io/nats-core";
import * as Context from "effect/Context";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Latch from "effect/Latch";
import * as Layer from "effect/Layer";
import * as ManagedRuntime from "effect/ManagedRuntime";
import * as Option from "effect/Option";
import * as RcMap from "effect/RcMap";
import * as Result from "effect/Result";
import type * as Scope from "effect/Scope";
import * as Stream from "effect/Stream";

import { NATS_RECONNECT_OPTIONS, natsBrokerProblem } from "./natsBroker.ts";
import { NatsTunnelClosed, NatsTunnelError } from "./natsErrors.ts";
import type { NatsTunnelRequest } from "./natsFrames.ts";
import {
  decodeNatsTunnelOpenReply,
  greetNatsHost,
  type NatsTunnelOpenReply,
} from "./natsHandshake.ts";
import {
  isNatsRouteHost,
  NATS_ROUTE_HOST_SUFFIX,
  natsAuthenticator,
  natsRouteHost,
  type NatsRoute,
} from "./natsRoute.ts";
import { natsTunnelSubjects } from "./natsSubjects.ts";
import { type NatsTunnel, withNatsTunnel } from "./natsTunnel.ts";

const CONNECT_TIMEOUT_MS = 10_000;
const OPEN_TIMEOUT_MS = 10_000;
/** How long after one host answered another may still do so. */
const OTHER_HOSTS_MS = 1_000;
const IDLE_DISCONNECT = "1 minute";

const unsavedRoutes = new Map<string, NatsRoute>();
let savedRoutes: () => ReadonlyArray<NatsRoute> = () => [];

/** Where the app keeps its routes. Read on each use, so a removed one's sign-in is gone at once. */
export const setSavedNatsRoutes = (read: () => ReadonlyArray<NatsRoute>): void => {
  savedRoutes = read;
};

/**
 * Lets requests use a route that is not saved, as while pairing, and returns their address. That is
 * a name of its own, so a pairing link can never answer for a saved route.
 */
export const registerNatsRoute = (route: NatsRoute): string => {
  const host = `pairing-${nuid.next().toLowerCase()}${NATS_ROUTE_HOST_SUFFIX}`;
  unsavedRoutes.set(host, route);
  return `https://${host}/`;
};

export const forgetNatsRoute = (address: string): void => {
  unsavedRoutes.delete(new URL(address).hostname);
};

const findRoute = (host: string): NatsRoute | undefined =>
  unsavedRoutes.get(host) ?? savedRoutes().find((route) => natsRouteHost(route) === host);

type NatsRequest = Pick<NatsTunnelRequest, "kind" | "method" | "headers">;
type Broker = Pick<NatsRoute, "server" | "auth">;

interface BrokerLink {
  readonly connection: NatsConnection;
  /** Shut while NATS reopens a dropped connection, when anything sent would be lost. */
  readonly online: Latch.Latch;
  /** Fails once the connection is closed for good. */
  readonly lost: Effect.Effect<never, NatsTunnelClosed>;
}

const connectProblem = (cause: unknown): string =>
  cause instanceof AuthorizationError || cause instanceof UserAuthenticationExpiredError
    ? "The NATS broker refused this device's sign-in."
    : "The NATS broker could not be reached.";

const hasNoHost = (cause: unknown): boolean =>
  cause instanceof NoRespondersError || (cause instanceof RequestError && cause.isNoResponders());

const openProblem = (cause: unknown): string =>
  hasNoHost(cause)
    ? "The environment is not connected to this NATS broker."
    : "The environment could not be asked over NATS.";

const connectBroker = Effect.fn("NatsClient.connectBroker")(function* ({ server, auth }: Broker) {
  const authenticator = natsAuthenticator(auth);
  const connection = yield* Effect.acquireRelease(
    Effect.tryPromise({
      try: () =>
        wsconnect({
          servers: server,
          ...NATS_RECONNECT_OPTIONS,
          timeout: CONNECT_TIMEOUT_MS,
          ...(authenticator === undefined ? {} : { authenticator }),
        }),
      catch: (cause) => new NatsTunnelError({ reason: connectProblem(cause), cause }),
    }),
    (open) => Effect.ignoreCause(Effect.promise(() => open.close())),
  );
  const problem = natsBrokerProblem(connection);
  if (problem !== null) return yield* new NatsTunnelError({ reason: problem });
  const online = Latch.makeUnsafe(true);
  yield* Stream.fromAsyncIterable(connection.status(), (cause) => cause).pipe(
    Stream.runForEach(({ type }) =>
      Effect.sync(() => {
        if (type === "disconnect") online.closeUnsafe();
        else if (type === "reconnect") online.openUnsafe();
      }),
    ),
    Effect.ignore,
    Effect.forkScoped,
  );
  const lost = yield* Deferred.make<never, NatsTunnelClosed>();
  yield* Effect.promise(() => connection.closed()).pipe(
    Effect.andThen(
      Deferred.fail(
        lost,
        new NatsTunnelClosed({ code: 1006, reason: "The NATS connection was lost.", clean: false }),
      ),
    ),
    Effect.forkScoped,
  );
  return { connection, online, lost: Deferred.await(lost) } satisfies BrokerLink;
});

/** This device's connections to brokers, one for all the environments and requests that share it. */
export class NatsClient extends Context.Service<
  NatsClient,
  {
    /** Asks the environment for one exchange or socket, and runs `use` once a host has answered. */
    readonly withTunnel: <A, E, R>(
      url: URL,
      request: NatsRequest,
      use: (tunnel: NatsTunnel) => Effect.Effect<A, E, R>,
    ) => Effect.Effect<A, E | NatsTunnelError | NatsTunnelClosed, Exclude<R, Scope.Scope>>;
    /** Closes them all, without waiting for the time an unused one is kept. */
    readonly disconnect: Effect.Effect<void>;
  }
>()("@t3tools/shared/natsClient") {}

const make = Effect.gen(function* () {
  const links: RcMap.RcMap<Broker, BrokerLink, NatsTunnelError> = yield* RcMap.make({
    // Else a failure is kept like a connection, and given to the next request. Forgetting it waits for
    // this very fiber, so it needs one of its own.
    lookup: (broker: Broker) =>
      connectBroker(broker).pipe(
        Effect.tapError(() =>
          Effect.forkDetach(RcMap.invalidate(links, broker), { startImmediately: true }),
        ),
      ),
    idleTimeToLive: IDLE_DISCONNECT,
  });

  const brokerLink = (broker: Broker): Effect.Effect<BrokerLink, NatsTunnelError, Scope.Scope> =>
    RcMap.get(links, broker).pipe(
      Effect.filterOrElse(
        (link) => !link.connection.isClosed(),
        () => Effect.andThen(RcMap.invalidate(links, broker), brokerLink(broker)),
      ),
    );

  /** Every host of the environment answers, and the first that proves its key is the one picked. */
  const findHost = Effect.fn("NatsClient.findHost")(function* (
    connection: NatsConnection,
    subject: string,
    tunnel: Parameters<typeof greetNatsHost>[0],
  ) {
    const greeting = yield* Effect.try({
      try: () => greetNatsHost(tunnel),
      catch: (cause) =>
        new NatsTunnelError({ reason: "This device could not start an encrypted tunnel.", cause }),
    });
    let refusal = "The environment did not answer over NATS in time.";
    const failed = (cause: unknown) => new NatsTunnelError({ reason: openProblem(cause), cause });
    // One host may refuse, as when it is full, while another is about to accept.
    const host = yield* Stream.unwrap(
      Effect.tryPromise({
        try: () =>
          connection.requestMany(subject, greeting.open, {
            strategy: "stall",
            stall: OTHER_HOSTS_MS,
            maxWait: OPEN_TIMEOUT_MS,
          }),
        catch: failed,
      }).pipe(Effect.map((answers) => Stream.fromAsyncIterable(answers, failed))),
    ).pipe(
      Stream.mapEffect((answer) =>
        decodeNatsTunnelOpenReply(answer.string()).pipe(
          Effect.orElseSucceed((): NatsTunnelOpenReply => ({
            accepted: false,
            reason: "The answer was broken.",
          })),
        ),
      ),
      Stream.filterMap((reply) => {
        if (!reply.accepted) {
          refusal = reply.reason ?? "The environment refused the connection.";
          return Result.failVoid;
        }
        const offer = greeting.readOffer(reply.handshake ?? "");
        if (offer !== null) return Result.succeed(offer);
        refusal = "The answer did not come from the environment this device was paired with.";
        return Result.failVoid;
      }),
      Stream.runHead,
    );
    if (Option.isSome(host)) return host.value;
    return yield* new NatsTunnelError({ reason: refusal });
  });

  // Untraced: it lasts as long as what it opens, and a socket can be open for days.
  const withTunnel = Effect.fnUntraced(function* <A, E, R>(
    url: URL,
    request: NatsRequest,
    use: (tunnel: NatsTunnel) => Effect.Effect<A, E, R>,
  ) {
    const route = findRoute(url.hostname);
    if (route === undefined) {
      return yield* new NatsTunnelError({
        reason: "This NATS connection is not set up on this device.",
      });
    }
    const { hostKey, environmentId, unencrypted } = route;
    if (hostKey === undefined) {
      return yield* new NatsTunnelError({
        reason:
          "This NATS connection was set up by an older version. Update the environment, then pair this device again.",
      });
    }
    const { connection, online, lost } = yield* brokerLink({
      server: route.server,
      auth: route.auth,
    });
    const subjects = natsTunnelSubjects(environmentId, route.subjectPrefix);
    const id = nuid.next();
    const wanted: NatsTunnelRequest = {
      host: url.hostname,
      path: `${url.pathname}${url.search}`,
      ...request,
    };
    return yield* online.await.pipe(
      Effect.timeoutOrElse({
        duration: OPEN_TIMEOUT_MS,
        orElse: () =>
          Effect.fail(new NatsTunnelError({ reason: "The NATS broker could not be reached." })),
      }),
      Effect.andThen(
        withNatsTunnel({ connection, receiveSubject: subjects.down(id) }, (tunnel) =>
          findHost(connection, subjects.open, {
            hostKey,
            environmentId,
            id,
            encrypted: unencrypted !== true,
          }).pipe(
            Effect.flatMap(({ to, keys }) =>
              tunnel.start({ subject: subjects.up(to), keys }, wanted),
            ),
            Effect.andThen(use(tunnel)),
          ),
        ),
      ),
      Effect.raceFirst(lost),
    );
  }, Effect.scoped);

  return NatsClient.of({
    withTunnel,
    disconnect: RcMap.keys(links).pipe(
      Effect.flatMap((brokers) =>
        Effect.forEach(brokers, (broker) => RcMap.invalidate(links, broker), { discard: true }),
      ),
    ),
  });
});

const layer = Layer.effect(NatsClient, make);

/** `fetch` and `WebSocket` are called from code that has no Effect runtime, so they bring this one. */
export const natsRuntime = ManagedRuntime.make(layer);

/** Lets a short-lived process exit without waiting out the time an unused connection is kept. */
export const closeNatsConnections = (): Promise<void> =>
  natsRuntime.runPromise(NatsClient.use(({ disconnect }) => disconnect));

const ROUTE_HOST = /\.nats\.invalid/i;

const requestHostname = (input: RequestInfo | URL): string => {
  const value = typeof input === "string" ? input : "href" in input ? input.href : input.url;
  // Every other request skips parsing, and a `data:` URL can be large.
  if (!ROUTE_HOST.test(value)) return "";
  try {
    return new URL(value).hostname;
  } catch {
    // Relative, so it names the page's own origin.
    return "";
  }
};

/** Whether a request or socket goes over NATS, by the address it is written with. */
export const isNatsRequest = (input: RequestInfo | URL): boolean =>
  isNatsRouteHost(requestHostname(input));
