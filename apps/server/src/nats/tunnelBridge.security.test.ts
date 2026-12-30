// oxlint-disable effecttsgo/node-builtin-import -- Runs a real HTTP listener behind an in-memory broker.
import * as NodeHttp from "node:http";
import type * as NodeNet from "node:net";

import { WebSocketServer } from "@effect/platform-node/NodeWS";
import type { NatsConnection } from "@nats-io/transport-node";
import { openFrame } from "@t3tools/shared/natsFrames";
import { greetNatsHost } from "@t3tools/shared/natsHandshake";
import { noiseKeyPair } from "@t3tools/shared/natsNoise";
import { TestBroker, TestFrame, testFrame } from "@t3tools/shared/natsTunnel.testkit";
import { expect, it } from "@effect/vitest";
import * as Deferred from "effect/Deferred";
import * as Effect from "effect/Effect";
import * as Base64Url from "effect/encoding/Base64Url";
import * as Exit from "effect/Exit";
import * as Scope from "effect/Scope";
import { vi } from "vite-plus/test";

import { serveTunnels } from "./tunnelBridge.ts";

const HOST = "0123abcd.nats.invalid";
const ENVIRONMENT = "t3code.env.v1.env-1";
const keyPair = noiseKeyPair();
const HOST_KEY = Base64Url.encode(keyPair.publicKey);

let broker: TestBroker;
let device: NatsConnection;
let origin: NodeHttp.Server;
let closeBridge: () => void;
let nextId = 0;
const connections = new Set<NodeNet.Socket>();
interface Seen {
  readonly url: string | undefined;
  readonly headers: NodeHttp.IncomingHttpHeaders;
  body: string;
}
const seen: Array<Seen> = [];

const listen = async () => {
  seen.length = 0;
  origin = NodeHttp.createServer((request, response) => {
    const entry: Seen = { url: request.url, headers: request.headers, body: "" };
    seen.push(entry);
    if (request.url === "/hang") return;
    if (request.url === "/early") {
      response.writeHead(401);
      return response.end("no");
    }
    request.on("data", (chunk) => (entry.body += String(chunk)));
    request.on("end", () => response.end("ok"));
  });
  connections.clear();
  origin.on("connection", (connection) => {
    connections.add(connection);
    connection.on("close", () => connections.delete(connection));
  });
  const sockets = new WebSocketServer({ noServer: true });
  origin.on("upgrade", (request, socket, head) => {
    if (request.url === "/refused") return void socket.end("HTTP/1.1 401 Unauthorized\r\n\r\n");
    if (request.url === "/slow") return;
    sockets.handleUpgrade(request, socket, head, () => {});
  });
  await new Promise<void>((resolve) => origin.listen(0, "127.0.0.1", resolve));
};

const stopListening = async () => {
  for (const connection of connections) connection.destroy();
  await new Promise((resolve) => origin.close(resolve));
};

/** Runs `body` as a device, with `hosts` of the environment on the broker. */
const withBridge = (body: () => Promise<void>, hosts = 1, requiresEncryption = true) =>
  Effect.gen(function* () {
    yield* Effect.acquireRelease(Effect.promise(listen), () => Effect.promise(stopListening));
    broker = new TestBroker();
    device = broker.connect();
    const scope = yield* Scope.Scope;
    const closed = yield* Deferred.make<void>();
    closeBridge = () => void Deferred.doneUnsafe(closed, Exit.void);
    const serving = yield* Scope.fork(scope);
    for (let host = 0; host < hosts; host += 1) {
      yield* serveTunnels({
        connection: broker.connect(),
        environmentId: "env-1",
        keyPair,
        requiresEncryption,
        server: { host: "127.0.0.1", port: (origin.address() as NodeNet.AddressInfo).port },
        onError: () => {},
      }).pipe(Scope.provide(serving));
    }
    yield* Effect.forkScoped(
      Effect.andThen(Deferred.await(closed), Scope.close(serving, Exit.void)),
    );
    yield* Effect.promise(body);
  });

const open = async (request: Readonly<Record<string, unknown>>) => {
  const id = `tunnel-${String((nextId += 1)).padStart(12, "0")}`;
  const greeting = greetNatsHost({
    hostKey: HOST_KEY,
    environmentId: "env-1",
    id,
    encrypted: true,
  });
  const reply = await device.request(`${ENVIRONMENT}.open`, greeting.open);
  const { accepted, handshake } = JSON.parse(reply.string()) as {
    readonly accepted: boolean;
    readonly handshake?: string;
  };
  const offer = greeting.readOffer(handshake ?? "");
  const frames: Array<{ readonly type: number; readonly text: string }> = [];
  let sequence = 0;
  const send = (type: number, payload?: string | Uint8Array) => {
    if (offer === null) return;
    const subject = `${ENVIRONMENT}.up.${offer.to}`;
    device.publish(subject, testFrame(offer.keys!.send, type, sequence++, payload));
  };
  if (offer !== null) {
    device.subscribe(`${ENVIRONMENT}.down.${id}`, {
      callback: (_error, { data }) => {
        const { type, payload } = openFrame(offer.keys!.receive, data)!;
        frames.push({ type, text: new TextDecoder().decode(payload) });
      },
    });
  }
  send(
    TestFrame.Request,
    JSON.stringify({
      kind: "http",
      method: "GET",
      host: HOST,
      path: "/",
      headers: [],
      ...request,
    }),
  );
  return {
    accepted,
    frames,
    send,
    ended: () =>
      vi.waitFor(() =>
        expect(frames.some(({ type }) => type === TestFrame.End || type === TestFrame.Close)).toBe(
          true,
        ),
      ),
  };
};

const openTunnels = () =>
  [...broker.subscriptions.keys()].filter((subject) => subject.includes(".up.")).length;

const HIDDEN = "GET /smuggled HTTP/1.1\r\nHost: localhost\r\n\r\n";

it.live.each(["DELETE", "OPTIONS", "POST"])("a %s body arrives as a body", (method) =>
  withBridge(async () => {
    const tunnel = await open({ method, path: "/outer" });
    tunnel.send(TestFrame.Binary, HIDDEN);
    tunnel.send(TestFrame.End);
    await tunnel.ended();
    expect(seen).toMatchObject([{ url: "/outer", body: HIDDEN }]);
  }),
);

it.live.each(["GET", "HEAD"])("a %s cannot carry bytes that pass for another request", (method) =>
  withBridge(async () => {
    const tunnel = await open({ method, path: "/hang" });
    tunnel.send(TestFrame.Binary, HIDDEN);
    await tunnel.ended();
    expect(tunnel.frames.at(-1)?.text).toContain("cannot have a body");
    expect(seen.map(({ url }) => url)).not.toContain("/smuggled");
  }),
);

it.live("a request cannot claim to be local, already vouched for, or signed in by cookie", () =>
  withBridge(async () => {
    const tunnel = await open({
      headers: [
        ["X-Forwarded-For", "127.0.0.1"],
        ["Forwarded", "for=127.0.0.1"],
        ["X-Real-IP", "127.0.0.1"],
        ["CF-Ray", "1"],
        ["Tailscale-User-Login", "owner"],
        ["Cookie", "session=1"],
        ["Host", "localhost"],
        ["Sec-Fetch-Site", "same-origin"],
        ["X-Proxy-Nobody-Has-Heard-Of", "owner"],
        ["Origin", "https://example.com"],
        ["Authorization", "Bearer t"],
      ],
    });
    tunnel.send(TestFrame.End);
    await tunnel.ended();
    const { connection: _connection, ...headers } = seen[0]!.headers;
    expect(headers).toEqual({
      host: HOST,
      authorization: "Bearer t",
      // The server refuses some requests for having one, so it must arrive.
      origin: "https://example.com",
      "x-forwarded-for": "nats",
      "x-forwarded-proto": "https",
    });
  }),
);

it.live.each([
  ["the host's own name", { host: "localhost" }],
  ["another site's name", { host: "example.com" }],
  ["another authority in the path", { path: "//example.com/" }],
  ["a full address as the path", { path: "http://example.com/" }],
  ["a line break in the path", { path: "/a\r\nX: 1" }],
  ["a line break in a header", { headers: [["x", "1\r\nX-Forwarded-For: 127.0.0.1"]] }],
  ["CONNECT", { method: "CONNECT" }],
] as const)("refuses %s", ([_name, request]) =>
  withBridge(async () => {
    const tunnel = await open(request);
    await tunnel.ended();
    expect(tunnel.frames.map(({ type }) => type)).toEqual([TestFrame.Close]);
    expect(openTunnels()).toBe(0);
    expect(seen).toEqual([]);
  }),
);

const askForTunnel = async (
  paired: Partial<Parameters<typeof greetNatsHost>[0]> = {},
  sent: Readonly<Record<string, unknown>> = {},
) => {
  const greeting = greetNatsHost({
    hostKey: HOST_KEY,
    environmentId: "env-1",
    id: "tunnel-of-its-own",
    encrypted: true,
    ...paired,
  });
  const reply = await device.request(
    `${ENVIRONMENT}.open`,
    JSON.stringify({ ...JSON.parse(greeting.open), ...sent }),
  );
  return JSON.parse(reply.string()) as { readonly accepted: boolean; readonly reason?: string };
};

it.live("offers a tunnel only to a device that knows its key, version, environment and ID", () =>
  withBridge(async () => {
    const otherKey = Base64Url.encode(noiseKeyPair().publicKey);
    expect((await askForTunnel({ hostKey: otherKey })).reason).toContain("another key");
    expect((await askForTunnel({ environmentId: "env-2" })).accepted).toBe(false);
    expect((await askForTunnel({}, { id: "tunnel-of-another" })).accepted).toBe(false);
    expect((await askForTunnel({}, { id: "*" })).accepted).toBe(false);
    expect((await askForTunnel({}, { handshake: "" })).accepted).toBe(false);
    // What the version before encryption sent.
    const plaintext = { version: 1, kind: "http", method: "GET", host: HOST, path: "/" };
    expect(
      (await askForTunnel({}, { ...plaintext, headers: [], handshake: undefined })).reason,
    ).toContain("Update both");
    expect((await askForTunnel({}, { version: 1 })).accepted).toBe(false);
    expect((await askForTunnel({ encrypted: false })).reason).toContain("encrypted connections");
    expect(openTunnels()).toBe(0);
    expect((await askForTunnel()).accepted).toBe(true);
    expect(seen).toEqual([]);
  }),
);

it.live("goes without encryption only when both the host and the device's link say so", () =>
  withBridge(
    async () => {
      // Someone on the way took it out, or put it in.
      expect((await askForTunnel({}, { unencrypted: true })).accepted).toBe(false);
      expect((await askForTunnel({ encrypted: false }, { unencrypted: undefined })).accepted).toBe(
        false,
      );
      expect((await askForTunnel({ encrypted: false })).accepted).toBe(true);
    },
    1,
    false,
  ),
);

it.live("takes no socket data before the server has let the socket in", () =>
  withBridge(async () => {
    const tunnel = await open({ kind: "websocket", path: "/slow" });
    tunnel.send(TestFrame.BinaryPart, new Uint8Array(1024));
    await tunnel.ended();
    expect(openTunnels()).toBe(0);
  }),
);

it.live("lets go of tunnels that finish, are refused or outlive the bridge", () =>
  withBridge(async () => {
    const done = await open({});
    done.send(TestFrame.End);
    await done.ended();
    done.send(TestFrame.Close, '{"code":1000,"reason":""}');
    const refused = await open({ kind: "websocket", path: "/refused" });
    await refused.ended();
    await vi.waitFor(() => expect(openTunnels()).toBe(0));
    await open({ path: "/hang" });
    await open({ kind: "websocket", path: "/ws" });
    expect(openTunnels()).toBe(2);
    closeBridge();
    await vi.waitFor(() => expect(openTunnels()).toBe(0));
    await vi.waitFor(() => expect(connections.size).toBe(0));
  }),
);

it.live("holds a limited number of tunnels and frees their places", () =>
  withBridge(async () => {
    const opened: Array<Awaited<ReturnType<typeof open>>> = [];
    // One at a time: a burst would overflow the listener's own queue.
    for (let index = 1; index <= 260; index += 1) {
      opened.push(await open({ path: "/hang" }));
      await vi.waitFor(() => expect(seen).toHaveLength(Math.min(index, 256)), { interval: 1 });
    }
    expect(opened.filter(({ accepted }) => accepted)).toHaveLength(256);
    opened[0]!.send(TestFrame.Close, '{"code":1000,"reason":""}');
    await vi.waitFor(() => expect(openTunnels()).toBe(255));
    expect((await open({ path: "/hang" })).accepted).toBe(true);
  }),
);

it.live("frees a finished request's place without waiting for the device", () =>
  withBridge(async () => {
    const tunnel = await open({});
    tunnel.send(TestFrame.End);
    await tunnel.ended();
    await vi.waitFor(() => expect(openTunnels()).toBe(0));
  }),
);

it.live("answers only an inbox, so nobody borrows the host's right to publish", () =>
  withBridge(async () => {
    const reached: Array<string> = [];
    device.subscribe("orders.delete", {
      callback: (_error, { subject }) => void reached.push(subject),
    });
    device.publish(`${ENVIRONMENT}.open`, "junk", { reply: "orders.delete" });
    device.publish(`${ENVIRONMENT}.open`, "junk");
    expect((await open({})).accepted).toBe(true);
    expect(reached).toEqual([]);
  }),
);

it.live("delivers an answer that comes before the upload is done", () =>
  withBridge(async () => {
    for (let attempt = 0; attempt < 10; attempt += 1) {
      const tunnel = await open({ method: "POST", path: "/early" });
      for (let index = 0; index < 8; index += 1) {
        tunnel.send(TestFrame.BinaryPart, new Uint8Array(100_000));
      }
      await tunnel.ended();
      expect(tunnel.frames.find(({ type }) => type === TestFrame.Head)?.text).toContain(
        '"status":401',
      );
      expect(tunnel.frames.at(-1)?.text).not.toContain("dropped");
    }
  }),
);

it.live("does nothing for a device that picks another host, or none", () =>
  withBridge(async () => {
    // A connection the broker still lists although its host is gone.
    broker.connect().subscribe(`${ENVIRONMENT}.open`, { callback: () => {} });
    for (let index = 0; index < 10; index += 1) {
      const tunnel = await open({});
      tunnel.send(TestFrame.End);
      await tunnel.ended();
    }
    expect(seen).toHaveLength(10);
  }, 2),
);
