// oxlint-disable effecttsgo/node-builtin-import -- Relays raw HTTP exchanges, headers included.
import * as NodeHttp from "node:http";

import * as NodeStream from "@effect/platform-node/NodeStream";
import { WebSocket } from "@effect/platform-node/NodeWS";
import { nuid, type Msg, type NatsConnection } from "@nats-io/transport-node";
import { isNatsRouteHost, NATS_FORWARDED_FOR } from "@t3tools/shared/natsRoute";
import { isNatsTunnelClosed, NatsTunnelError } from "@t3tools/shared/natsErrors";
import {
  decodeNatsTunnelOpen,
  type NatsTunnelOpen,
  type NatsTunnelOpenReply,
} from "@t3tools/shared/natsHandshake";
import { natsTunnelSubjects } from "@t3tools/shared/natsSubjects";
import { type NatsTunnel, withNatsTunnel } from "@t3tools/shared/natsTunnel";
import * as Cause from "effect/Cause";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as FiberMap from "effect/FiberMap";
import * as Queue from "effect/Queue";
import * as Stream from "effect/Stream";

import { browserApiCorsAllowedHeaders } from "../httpCors.ts";

// Whoever may use the broker can open one before signing in here, and each may hold a window of data.
const MAX_TUNNELS = 256;

// What a device may tell the server. The rest is dropped, so no header that a proxy uses to vouch
// for a client gets through, whichever one the server learns to trust next.
const REQUEST_HEADERS: ReadonlySet<string> = new Set([
  ...browserApiCorsAllowedHeaders,
  // A browser sends these without asking, so the list above leaves them out.
  "accept",
  "if-range",
  "origin",
  "user-agent",
]);

// These belong to the connection between this host and its own server. Devices sign in without cookies.
const DROPPED_RESPONSE_HEADERS: ReadonlySet<string> = new Set([
  "connection",
  "keep-alive",
  "set-cookie",
  "transfer-encoding",
  "upgrade",
]);

const requestHeaders = (open: NatsTunnelOpen): Record<string, string> => ({
  ...Object.fromEntries(
    open.headers
      .map(([name, value]) => [name.toLowerCase(), value] as const)
      .filter(([name]) => REQUEST_HEADERS.has(name)),
  ),
  host: open.host,
  "x-forwarded-proto": "https",
  "x-forwarded-for": NATS_FORWARDED_FOR,
});

const responseHeaders = (response: NodeHttp.IncomingMessage): Array<[string, string]> => {
  const pairs: Array<[string, string]> = [];
  for (let index = 0; index < response.rawHeaders.length; index += 2) {
    const name = response.rawHeaders[index]!;
    if (!DROPPED_RESPONSE_HEADERS.has(name.toLowerCase())) {
      pairs.push([name, response.rawHeaders[index + 1]!]);
    }
  }
  return pairs;
};

/** What a socket may close with; the codes in between are the protocol's own. */
const closeCode = (code: number): number =>
  code === 1000 || (code >= 3000 && code <= 4999) ? code : 1000;

interface LocalServer {
  readonly host: string;
  readonly port: number;
}

// Nothing here is traced: a span would be per message, or last as long as a socket is open.

const serveHttp = Effect.fnUntraced(function* (
  open: NatsTunnelOpen,
  server: LocalServer,
  tunnel: NatsTunnel,
) {
  const takesBody = open.method !== "GET" && open.method !== "HEAD";
  const answered = yield* Deferred.make<NodeHttp.IncomingMessage, NatsTunnelError>();
  const request = yield* Effect.acquireRelease(
    Effect.sync(() => {
      const started = NodeHttp.request({
        host: server.host.replace(/^\[|\]$/gu, ""),
        port: server.port,
        method: open.method,
        path: open.path,
        // Node writes a body it was not told about unframed, where it could pass for another request.
        headers: {
          ...requestHeaders(open),
          // Else the server hangs up on an upload it refused, which can destroy the answer on its way.
          connection: "keep-alive",
          ...(takesBody ? { "transfer-encoding": "chunked" } : {}),
        },
        agent: false,
      });
      started.on("response", (response) => Deferred.doneUnsafe(answered, Effect.succeed(response)));
      // The server may answer and hang up before the upload is done; its answer still counts.
      started.on("error", (cause) =>
        Deferred.doneUnsafe(
          answered,
          Effect.fail(
            new NatsTunnelError({ reason: "The environment dropped the request.", cause }),
          ),
        ),
      );
      // Starts the server's own time limits, which a client that sends nothing would never meet.
      started.flushHeaders();
      return started;
    }),
    (started) => Effect.sync(() => started.destroy()),
  );

  const upload = Effect.gen(function* () {
    while (true) {
      const event = yield* tunnel.next;
      if (event.type === "end") request.end();
      if (event.type !== "data") continue;
      if (!takesBody) {
        return yield* new NatsTunnelError({ reason: "This request cannot have a body." });
      }
      // Resumes on failure too: the request's own error event ends the tunnel.
      yield* Effect.callback<void>((resume) => {
        request.write(event.data, () => resume(Effect.void));
      });
    }
  });

  const answer = Effect.gen(function* () {
    const response = yield* Deferred.await(answered);
    yield* tunnel.sendHead({
      status: response.statusCode ?? 502,
      headers: responseHeaders(response),
    });
    yield* NodeStream.fromReadable<Uint8Array, NatsTunnelError>({
      evaluate: () => response,
      onError: (cause) =>
        new NatsTunnelError({ reason: "The environment dropped the response.", cause }),
    }).pipe(Stream.runForEach(tunnel.send));
    yield* tunnel.end;
  });

  // Nothing can follow the answer, and a device that never closes would keep the place.
  yield* Effect.raceFirst(answer, upload);
});

type FromServer =
  | { readonly type: "open" }
  | { readonly type: "message"; readonly data: string | Uint8Array }
  | { readonly type: "close"; readonly code: number; readonly reason: string };

const serveWebSocket = Effect.fnUntraced(function* (
  open: NatsTunnelOpen,
  server: LocalServer,
  tunnel: NatsTunnel,
  onSocket: (socket: WebSocket) => void,
) {
  const fromServer = yield* Queue.unbounded<FromServer, NatsTunnelError>();
  const socket = yield* Effect.acquireRelease(
    Effect.sync(() => {
      const opening = new WebSocket(`ws://${server.host}:${String(server.port)}${open.path}`, {
        headers: requestHeaders(open),
        perMessageDeflate: false,
      });
      opening.on("open", () => Queue.offerUnsafe(fromServer, { type: "open" }));
      opening.on("message", (data: Buffer, binary: boolean) => {
        // Reading stops while the client is behind, which slows the server's own writer.
        opening.pause();
        Queue.offerUnsafe(fromServer, {
          type: "message",
          data: binary ? data : data.toString("utf8"),
        });
      });
      opening.on("error", (cause) =>
        Queue.failCauseUnsafe(
          fromServer,
          Cause.fail(new NatsTunnelError({ reason: "The environment refused the socket.", cause })),
        ),
      );
      opening.on("close", (code: number, reason: Buffer) =>
        Queue.offerUnsafe(fromServer, {
          type: "close",
          code: code === 1005 ? 1000 : code,
          reason: reason.toString("utf8"),
        }),
      );
      onSocket(opening);
      return opening;
    }),
    (opened, exit) =>
      Effect.sync(() => {
        if (opened.readyState !== WebSocket.OPEN) return opened.terminate();
        const cause = Exit.isFailure(exit) ? Cause.squash(exit.cause) : undefined;
        opened.close(isNatsTunnelClosed(cause) ? closeCode(cause.code) : 1000);
      }),
  );

  const toServer = Effect.gen(function* () {
    while (true) {
      const event = yield* tunnel.next;
      if (event.type !== "data") continue;
      yield* Effect.callback<void>((resume) => {
        socket.send(event.data, () => resume(Effect.void));
      });
    }
  });

  const toDevice = Effect.gen(function* () {
    while (true) {
      const event = yield* Queue.take(fromServer);
      if (event.type === "close") return yield* tunnel.close(event.code, event.reason);
      if (event.type === "open") yield* tunnel.sendHead({ status: 101, headers: [] });
      else {
        yield* tunnel.send(event.data);
        socket.resume();
      }
    }
  });

  yield* Effect.raceFirst(toDevice, toServer);
});

const decodeOpen = (text: string): NatsTunnelOpen | null => {
  try {
    return decodeNatsTunnelOpen(text);
  } catch {
    return null;
  }
};

const hasSendableHeaders = (open: NatsTunnelOpen): boolean => {
  try {
    for (const [name, value] of open.headers) {
      NodeHttp.validateHeaderName(name);
      NodeHttp.validateHeaderValue(name, value);
    }
    return true;
  } catch {
    return false;
  }
};

/**
 * Answers tunnels opened over `connection` with this server's own HTTP and WebSocket listener, until
 * its scope closes.
 */
export const serveTunnels = Effect.fn("NatsBridge.serveTunnels")(function* (input: {
  readonly connection: NatsConnection;
  readonly environmentId: string;
  readonly subjectPrefix?: string;
  readonly server: LocalServer;
  readonly onError: (reason: string) => void;
}) {
  const { connection, server } = input;
  const subjects = natsTunnelSubjects(input.environmentId, input.subjectPrefix);
  // Tells this host's offers from those of another one on the same environment.
  const instance = nuid.next();
  const tunnels = yield* FiberMap.make<string>();
  const run = yield* FiberMap.runtime(tunnels)();

  const serve = (open: NatsTunnelOpen, onOffered: (to: string) => void) => {
    const to = `${open.id}-${instance}`;
    let socket: WebSocket | undefined;
    const ends = {
      connection,
      receiveSubject: subjects.up(to),
      answerSubject: subjects.down(open.id),
    };
    const offered = (tunnel: NatsTunnel) =>
      Effect.andThen(
        // The answer follows the tunnel's subscription on this connection, so the broker has both.
        Effect.sync(() => onOffered(to)),
        tunnel.picked,
      );
    return open.kind === "http"
      ? withNatsTunnel({ ...ends, streamed: true }, (tunnel) =>
          Effect.andThen(offered(tunnel), serveHttp(open, server, tunnel)),
        )
      : withNatsTunnel(
          // The server opens the socket only once it has checked who asks, and nothing is held for it
          // before.
          { ...ends, acceptsData: () => socket?.readyState === WebSocket.OPEN },
          (tunnel) =>
            Effect.andThen(
              offered(tunnel),
              serveWebSocket(open, server, tunnel, (opening) => {
                socket = opening;
              }),
            ),
        );
  };

  const accept = (message: Msg) => {
    const { reply } = message;
    // The sender picks the reply subject, which could be one that only this host may publish to.
    // `_R_.` is what a broker puts there when the request comes from another of its accounts.
    if (reply === undefined || !/^(?:_INBOX|_R_)\./.test(reply)) return;
    const answer = (offer: NatsTunnelOpenReply) => connection.publish(reply, JSON.stringify(offer));
    const refuse = (reason: string) => answer({ accepted: false, reason });
    const open = decodeOpen(message.string());
    if (open === null) {
      return refuse("The environment does not understand this client. Update both and try again.");
    }
    if (!isNatsRouteHost(open.host) || open.method === "CONNECT") {
      return refuse("The environment does not answer this kind of request.");
    }
    if (!hasSendableHeaders(open)) return refuse("The request has a header that cannot be sent.");
    if (FiberMap.hasUnsafe(tunnels, open.id)) return refuse("This connection is already open.");
    if ([...tunnels].length >= MAX_TUNNELS) {
      return refuse("The environment has too many connections.");
    }
    // The device is told why its tunnel ended, and nobody here can do anything about it.
    run(open.id, Effect.ignoreCause(serve(open, (to) => answer({ accepted: true, to }))));
  };

  yield* Effect.acquireRelease(
    Effect.sync(() =>
      connection.subscribe(subjects.open, {
        callback: (error, message) => {
          if (error) input.onError(error.message);
          else accept(message);
        },
      }),
    ),
    (subscription) => Effect.sync(() => subscription.unsubscribe()),
  );
});
