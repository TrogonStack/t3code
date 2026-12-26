// oxlint-disable effecttsgo/node-builtin-import -- Runs a real broker and a real HTTP listener.
import * as NodeChildProcess from "node:child_process";
import * as NodeFSP from "node:fs/promises";
import * as NodeHttp from "node:http";
import type * as NodeNet from "node:net";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";

import { WebSocketServer } from "@effect/platform-node/NodeWS";
import { connect, type NatsConnection } from "@nats-io/transport-node";
import { registerNatsRoute, withNatsFetch, withNatsWebSocket } from "@t3tools/shared/natsClient";
import { natsRouteBaseUrl, type NatsRoute } from "@t3tools/shared/natsRoute";
import { afterAll, beforeAll, describe, expect, it } from "vite-plus/test";

import { startTunnelBridge, type TunnelBridge } from "./tunnelBridge.ts";

const hasBroker =
  NodeChildProcess.spawnSync("nats-server", ["--version"], { stdio: "ignore" }).status === 0;

const listen = (server: NodeHttp.Server) =>
  new Promise<number>((resolve) => {
    server.listen(0, "127.0.0.1", () => resolve((server.address() as NodeNet.AddressInfo).port));
  });

// Needs `nats-server` on PATH, which CI does not have.
describe.skipIf(!hasBroker)("a NATS route", () => {
  let broker: NodeChildProcess.ChildProcess;
  let directory: string;
  let origin: NodeHttp.Server;
  let connection: NatsConnection;
  let bridge: TunnelBridge;
  let route: NatsRoute;
  const seen: Array<NodeHttp.IncomingHttpHeaders> = [];
  const refuse = () => Promise.reject(new Error("left the tunnel"));
  const fetch = withNatsFetch(refuse as unknown as typeof globalThis.fetch);
  const openSocket = withNatsWebSocket((): WebSocket => {
    throw new Error("left the tunnel");
  });

  beforeAll(async () => {
    directory = await NodeFSP.mkdtemp(NodePath.join(NodeOS.tmpdir(), "t3-nats-"));
    const config = NodePath.join(directory, "nats.conf");
    // The client may use only this environment's subjects, as docs/user describes.
    await NodeFSP.writeFile(
      config,
      `listen: "127.0.0.1:-1"
websocket { listen: "127.0.0.1:-1", no_tls: true }
authorization { users: [
  { user: server, password: s, permissions: {
    subscribe: ["t3code.env.v1.env-1.open", "t3code.env.v1.env-1.up.*"]
    publish: ["t3code.env.v1.env-1.down.*", "_INBOX.>"] } }
  { user: client, password: c, permissions: {
    subscribe: ["t3code.env.v1.env-1.down.*", "_INBOX.>"]
    publish: ["t3code.env.v1.env-1.open", "t3code.env.v1.env-1.up.*"] } }
] }
`,
    );
    broker = NodeChildProcess.spawn("nats-server", ["-c", config, "--ports_file_dir", directory], {
      stdio: "ignore",
    });
    const portsFile = NodePath.join(directory, `nats-server_${String(broker.pid)}.ports`);
    let ports: { nats: Array<string>; websocket: Array<string> } | undefined;
    for await (const _ of NodeFSP.watch(directory)) {
      ports = await NodeFSP.readFile(portsFile, "utf8").then(JSON.parse, () => undefined);
      if (ports !== undefined) break;
    }

    origin = NodeHttp.createServer((request, response) => {
      seen.push(request.headers);
      if (request.url === "/large") {
        response.writeHead(200, { "content-type": "application/octet-stream" });
        return response.end(Buffer.alloc(5_000_000, 7));
      }
      if (request.url === "/hang") return;
      const chunks: Array<Buffer> = [];
      request.on("data", (chunk: Buffer) => chunks.push(chunk));
      request.on("end", () => {
        response.writeHead(201, { "x-answer": "yes" });
        response.end(Buffer.concat(chunks));
      });
    });
    new WebSocketServer({ server: origin }).on("connection", (socket) => {
      socket.on("message", (data: Buffer, binary: boolean) => {
        if (data.toString() === "bye") socket.close(4001, "done");
        else socket.send(data, { binary });
      });
    });
    connection = await connect({ servers: ports!.nats[0]!, user: "server", pass: "s" });
    bridge = startTunnelBridge({
      connection,
      environmentId: "env-1",
      localHost: "127.0.0.1",
      localPort: await listen(origin),
      onError: (reason) => {
        throw new Error(reason);
      },
    });
    await connection.flush();
    route = {
      server: ports!.websocket[0]!,
      environmentId: "env-1",
      auth: { type: "password", user: "client", password: "c" },
    };
    registerNatsRoute(route);
  });

  afterAll(async () => {
    bridge?.close();
    await connection?.close();
    origin?.close();
    broker?.kill();
    await NodeFSP.rm(directory, { recursive: true, force: true });
  });

  it("carries a request both ways and never passes for a local client", async () => {
    const body = "x".repeat(3_000_000);
    const response = await fetch(`${natsRouteBaseUrl(route)}echo?a=1`, {
      method: "POST",
      body,
      headers: { authorization: "Bearer t", "x-forwarded-for": "127.0.0.1", "cf-ray": "1" },
    });
    expect(response.status).toBe(201);
    expect(response.headers.get("x-answer")).toBe("yes");
    expect(await response.text()).toBe(body);
    expect(seen.at(-1)).toMatchObject({
      authorization: "Bearer t",
      host: new URL(natsRouteBaseUrl(route)).host,
      "x-forwarded-for": "nats",
      "x-forwarded-proto": "https",
    });
    expect(seen.at(-1)).not.toHaveProperty("cf-ray");
  });

  it("streams a response larger than the flow-control window", async () => {
    const response = await fetch(`${natsRouteBaseUrl(route)}large`);
    const bytes = new Uint8Array(await response.arrayBuffer());
    expect(bytes.byteLength).toBe(5_000_000);
    expect(bytes.every((byte) => byte === 7)).toBe(true);
  });

  it("cancels a request that has no answer yet", async () => {
    const controller = new AbortController();
    const pending = fetch(`${natsRouteBaseUrl(route)}hang`, { signal: controller.signal });
    controller.abort(new Error("stop"));
    await expect(pending).rejects.toThrow("stop");
  });

  it("carries socket messages in order and reports how the socket closed", async () => {
    const socket = openSocket(`${natsRouteBaseUrl(route).replace("https", "wss")}ws`);
    const received: Array<unknown> = [];
    const large = "y".repeat(2_500_000);
    const closed = await new Promise<{ code: number; reason: string }>((resolve) => {
      socket.addEventListener("open", () => {
        for (const text of ["one", large, "three", "bye"]) socket.send(text);
      });
      socket.addEventListener("message", (event) => received.push(event.data));
      socket.addEventListener("close", (event) => resolve(event));
    });
    expect(received).toEqual(["one", large, "three"]);
    expect(closed).toMatchObject({ code: 4001, reason: "done" });
  });

  it("closes open sockets when the environment loses the broker", async () => {
    const socket = openSocket(`${natsRouteBaseUrl(route).replace("https", "wss")}ws`);
    await new Promise((resolve) => socket.addEventListener("open", resolve));
    const closed = new Promise((resolve) => socket.addEventListener("close", resolve));
    broker.kill();
    await expect(closed).resolves.toMatchObject({ code: 1006, wasClean: false });
  });
});
