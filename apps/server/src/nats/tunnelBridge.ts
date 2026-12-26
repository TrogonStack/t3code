// oxlint-disable effecttsgo/node-builtin-import -- Relays raw HTTP exchanges, headers included.
import * as NodeHttp from "node:http";

import { WebSocket } from "@effect/platform-node/NodeWS";
import type { Msg, NatsConnection } from "@nats-io/transport-node";
import {
  decodeNatsTunnelOpen,
  NatsTunnel,
  natsTunnelSubjects,
  type NatsTunnelClose,
  type NatsTunnelOpen,
} from "@t3tools/shared/natsTunnel";

const MAX_TUNNELS = 1024;

// Connection-scoped headers, and every header a proxy uses to vouch for a client: the server must
// see each request as forwarded, never as a local one.
const DROPPED_REQUEST_HEADERS =
  /^(?:host|connection|keep-alive|upgrade|te|trailer|transfer-encoding|accept-encoding|content-length|expect|forwarded|cookie|cf-.*|x-forwarded-.*|x-real-ip|proxy-.*|sec-websocket-.*|sec-fetch-.*|tailscale-.*)$/i;
const DROPPED_RESPONSE_HEADERS =
  /^(?:connection|keep-alive|transfer-encoding|upgrade|set-cookie)$/i;

const requestHeaders = (open: NatsTunnelOpen): Record<string, string> => ({
  ...Object.fromEntries(open.headers.filter(([name]) => !DROPPED_REQUEST_HEADERS.test(name))),
  host: open.host,
  "x-forwarded-proto": "https",
  // Not an address: NATS hides the client's, and the peer's own is this machine's loopback.
  "x-forwarded-for": "nats",
});

const responseHeaders = (response: NodeHttp.IncomingMessage): Array<[string, string]> => {
  const pairs: Array<[string, string]> = [];
  for (let index = 0; index < response.rawHeaders.length; index += 2) {
    const name = response.rawHeaders[index]!;
    if (!DROPPED_RESPONSE_HEADERS.test(name)) pairs.push([name, response.rawHeaders[index + 1]!]);
  }
  return pairs;
};

const closeCode = (close: NatsTunnelClose): number =>
  close.code === 1000 || (close.code >= 3000 && close.code <= 4999) ? close.code : 1000;

export interface TunnelBridge {
  /** The broker connection dropped: frames may be lost, so every open tunnel ends. */
  readonly disconnected: () => void;
  readonly close: () => void;
}

/** Answers tunnels opened over `connection` with this server's own HTTP and WebSocket listener. */
export const startTunnelBridge = (input: {
  readonly connection: NatsConnection;
  readonly environmentId: string;
  readonly localHost: string;
  readonly localPort: number;
  readonly onError: (reason: string) => void;
}): TunnelBridge => {
  const { connection } = input;
  const subjects = natsTunnelSubjects(input.environmentId);
  const tunnels = new Map<string, NatsTunnel>();

  const serveHttp = (open: NatsTunnelOpen) => {
    const request = NodeHttp.request({
      host: input.localHost.replace(/^\[|\]$/gu, ""),
      port: input.localPort,
      method: open.method,
      path: open.path,
      headers: requestHeaders(open),
      agent: false,
    });
    const tunnel = new NatsTunnel({
      connection,
      sendSubject: subjects.down(open.id),
      receiveSubject: subjects.up(open.id),
      handlers: {
        onData: (data) =>
          new Promise((resolve) => {
            // Settles on failure too: the request's own error event ends the tunnel.
            request.write(data, () => resolve());
          }),
        onEnd: () => void request.end(),
        onClose: () => {
          tunnels.delete(open.id);
          request.destroy();
        },
      },
    });
    request.on("error", () => tunnel.abort("The environment dropped the request."));
    request.on("response", (response) => {
      tunnel.sendHead({ status: response.statusCode ?? 502, headers: responseHeaders(response) });
      void (async () => {
        for await (const chunk of response) await tunnel.send(chunk as Uint8Array);
        await tunnel.end();
      })().catch(() => tunnel.abort("The environment dropped the response."));
    });
    return tunnel;
  };

  const serveWebSocket = (open: NatsTunnelOpen) => {
    const socket = new WebSocket(`ws://${input.localHost}:${String(input.localPort)}${open.path}`, {
      headers: requestHeaders(open),
      perMessageDeflate: false,
    });
    const tunnel = new NatsTunnel({
      connection,
      sendSubject: subjects.down(open.id),
      receiveSubject: subjects.up(open.id),
      handlers: {
        onData: (data) =>
          new Promise((resolve) => {
            socket.send(data, () => resolve());
          }),
        onClose: (close) => {
          tunnels.delete(open.id);
          if (socket.readyState === WebSocket.OPEN) socket.close(closeCode(close));
          else socket.terminate();
        },
      },
    });
    socket.on("open", () => tunnel.sendHead({ status: 101, headers: [] }));
    socket.on("message", (data: Buffer, binary: boolean) => {
      // Reading stops while the client is behind, which slows the server's own writer.
      socket.pause();
      void tunnel.send(binary ? data : data.toString("utf8")).finally(() => socket.resume());
    });
    socket.on("error", () => tunnel.abort("The environment refused the socket."));
    socket.on("close", (code: number, reason: Buffer) => {
      void tunnel.close(code === 1005 ? 1000 : code, reason.toString("utf8"));
    });
    return tunnel;
  };

  const accept = (message: Msg) => {
    const refuse = (reason: string) => message.respond(JSON.stringify({ accepted: false, reason }));
    let open: NatsTunnelOpen;
    try {
      open = decodeNatsTunnelOpen(message.string());
    } catch {
      return refuse("The environment does not understand this client. Update both and try again.");
    }
    if (tunnels.size >= MAX_TUNNELS) return refuse("The environment has too many connections.");
    if (tunnels.has(open.id)) return refuse("This connection is already open.");
    try {
      tunnels.set(open.id, open.kind === "http" ? serveHttp(open) : serveWebSocket(open));
    } catch {
      return refuse("The environment could not open the connection.");
    }
    // The reply follows the tunnel's subscription on this connection, so the broker has both.
    message.respond(JSON.stringify({ accepted: true }));
  };

  const subscription = connection.subscribe(subjects.open, {
    callback: (error, message) => {
      if (error) input.onError(error.message);
      else accept(message);
    },
  });

  const disconnected = () => {
    for (const tunnel of tunnels.values()) tunnel.disconnect();
  };
  return {
    disconnected,
    close: () => {
      subscription.unsubscribe();
      for (const tunnel of tunnels.values()) tunnel.abort("The environment is shutting down.");
    },
  };
};
