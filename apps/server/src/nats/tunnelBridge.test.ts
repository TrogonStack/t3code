// oxlint-disable effecttsgo/node-builtin-import -- Runs a real broker and a real HTTP listener.
import * as NodeChildProcess from "node:child_process";
import * as NodeFSP from "node:fs/promises";
import * as NodeHttp from "node:http";
import type * as NodeNet from "node:net";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";

import { WebSocketServer } from "@effect/platform-node/NodeWS";
import { connect, type NatsConnection } from "@nats-io/transport-node";
import { registerNatsRoute } from "@t3tools/shared/natsClient";
import { withNatsFetch } from "@t3tools/shared/natsFetch";
import { noiseKeyPair } from "@t3tools/shared/natsNoise";
import type { NatsRoute } from "@t3tools/shared/natsRoute";
import { withNatsWebSocket } from "@t3tools/shared/natsWebSocket";
import { describe, expect, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Base64Url from "effect/encoding/Base64Url";
import { vi } from "vite-plus/test";

import { serveTunnels } from "./tunnelBridge.ts";

const hasBroker =
  NodeChildProcess.spawnSync("nats-server", ["--version"], { stdio: "ignore" }).status === 0;

const keyPair = noiseKeyPair();

const listen = (server: NodeHttp.Server) =>
  new Promise<number>((resolve) => {
    server.listen(0, "127.0.0.1", () => resolve((server.address() as NodeNet.AddressInfo).port));
  });

// Needs `nats-server` on PATH, which CI does not have.
describe.skipIf(!hasBroker)("a NATS route", () => {
  let broker: NodeChildProcess.ChildProcess;
  let configPath: string;
  let directory: string;
  let origin: NodeHttp.Server;
  let connection: NatsConnection;
  let route: NatsRoute;
  let address: string;
  const seen: Array<NodeHttp.IncomingHttpHeaders> = [];
  const refuse = () => Promise.reject(new Error("left the tunnel"));
  const fetch = withNatsFetch(refuse as unknown as typeof globalThis.fetch);
  const openSocket = withNatsWebSocket((): WebSocket => {
    throw new Error("left the tunnel");
  });

  const start = async () => {
    directory = await NodeFSP.mkdtemp(NodePath.join(NodeOS.tmpdir(), "t3-nats-"));
    configPath = NodePath.join(directory, "nats.conf");
    // The client may use only this environment's subjects, as docs/user describes.
    await NodeFSP.writeFile(
      configPath,
      `listen: "127.0.0.1:-1"
max_payload: 4096
websocket { listen: "127.0.0.1:-1", no_tls: true }
authorization { users: [
  { user: server, password: s, permissions: {
    subscribe: ["acme.prod.t3code.env.v1.env-1.open", "acme.prod.t3code.env.v1.env-1.up.*"]
    publish: ["acme.prod.t3code.env.v1.env-1.down.*", "_INBOX.>"] } }
  { user: client, password: c, permissions: {
    subscribe: ["acme.prod.t3code.env.v1.env-1.down.*", "_INBOX.>"]
    publish: ["acme.prod.t3code.env.v1.env-1.open", "acme.prod.t3code.env.v1.env-1.up.*"] } }
] }
`,
    );
    broker = NodeChildProcess.spawn(
      "nats-server",
      ["-c", configPath, "--ports_file_dir", directory],
      {
        stdio: "ignore",
      },
    );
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
      if (request.url === "/headers") {
        response.writeHead(200, { "x-large": "h".repeat(5000) });
        return response.end();
      }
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
    connection = await connect({
      servers: ports!.nats[0]!,
      user: "server",
      pass: "s",
      reconnectTimeWait: 50,
    });
    await listen(origin);
    route = {
      server: ports!.websocket[0]!,
      environmentId: "env-1",
      subjectPrefix: "acme.prod",
      auth: { type: "password", user: "client", password: "c" },
      hostKey: Base64Url.encode(keyPair.publicKey),
    };
    address = registerNatsRoute(route);
  };

  const stop = async () => {
    await connection?.close();
    origin?.close();
    broker?.kill();
    await NodeFSP.rm(directory, { recursive: true, force: true });
  };

  const host = Effect.gen(function* () {
    yield* serveTunnels({
      connection,
      environmentId: "env-1",
      keyPair,
      requiresEncryption: false,
      subjectPrefix: "acme.prod",
      server: { host: "127.0.0.1", port: (origin.address() as NodeNet.AddressInfo).port },
      onError: (reason) => {
        throw new Error(reason);
      },
    });
    yield* Effect.promise(() => connection.flush());
  });
  const listening = Layer.effectDiscard(
    Effect.acquireRelease(Effect.promise(start), () => Effect.promise(stop)).pipe(
      Effect.andThen(host),
    ),
  );

  it.layer(listening, { excludeTestServices: true })((it) => {
    it.effect("carries a request both ways and never passes for a local client", () =>
      Effect.promise(async () => {
        const body = "x".repeat(3_000_000);
        const response = await fetch(`${address}echo?a=1`, {
          method: "POST",
          body,
          headers: { authorization: "Bearer t", "x-forwarded-for": "127.0.0.1", "cf-ray": "1" },
        });
        expect(response.status).toBe(201);
        expect(response.headers.get("x-answer")).toBe("yes");
        expect(await response.text()).toBe(body);
        expect(seen.at(-1)).toMatchObject({
          authorization: "Bearer t",
          host: new URL(address).host,
          "x-forwarded-for": "nats",
          "x-forwarded-proto": "https",
        });
        expect(seen.at(-1)).not.toHaveProperty("cf-ray");
      }),
    );

    it.effect("carries a request unencrypted for a device whose link says so", () =>
      Effect.promise(async () => {
        const plain = registerNatsRoute({ ...route, unencrypted: true });
        const read: Array<string> = [];
        const listener = connection.subscribe("acme.prod.t3code.env.v1.env-1.up.*", {
          callback: (_error, message) => void read.push(message.string()),
        });
        const send = (to: string) => fetch(`${to}echo`, { method: "POST", body: "readable" });
        expect(await (await send(address)).text()).toBe("readable");
        await connection.flush();
        expect(read.join()).not.toContain("readable");
        expect(await (await send(plain)).text()).toBe("readable");
        await connection.flush();
        expect(read.join()).toContain("readable");
        listener.unsubscribe();
      }),
    );

    it.effect("streams a response larger than the flow-control window", () =>
      Effect.promise(async () => {
        const response = await fetch(`${address}large`);
        const bytes = new Uint8Array(await response.arrayBuffer());
        expect(bytes.byteLength).toBe(5_000_000);
        expect(bytes.every((byte) => byte === 7)).toBe(true);
      }),
    );

    it.effect("says when headers do not fit the broker's message limit", () =>
      Effect.promise(async () => {
        const limit = "headers do not fit the NATS broker's limit of 4096 bytes";
        await expect(fetch(`${address}headers`)).rejects.toThrow(`response ${limit}`);
        await expect(
          fetch(`${address}echo`, { headers: { "x-large": "h".repeat(5000) } }),
        ).rejects.toThrow(`request ${limit}`);
      }),
    );

    it.effect("cancels a request that has no answer yet", () =>
      Effect.promise(async () => {
        const controller = new AbortController();
        const pending = fetch(`${address}hang`, { signal: controller.signal });
        controller.abort(new Error("stop"));
        await expect(pending).rejects.toThrow("stop");
      }),
    );

    it.effect("carries socket messages in order and reports how the socket closed", () =>
      Effect.promise(async () => {
        const socket = openSocket(`${address.replace("https", "wss")}ws`);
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
      }),
    );

    it.effect("runs a request once when two hosts answer for one environment", () =>
      Effect.andThen(
        host,
        Effect.promise(async () => {
          const before = seen.length;
          for (let index = 0; index < 10; index += 1) {
            expect((await fetch(`${address}echo`, { method: "POST", body: "x" })).ok).toBe(true);
          }
          expect(seen.length - before).toBe(10);
        }),
      ),
    );

    it.effect("reaches the host it was paired with when another answers first", () =>
      Effect.promise(async () => {
        const impostor = noiseKeyPair();
        const forged = Base64Url.encode(
          new Uint8Array([...impostor.publicKey, ...new Uint8Array(40)]),
        );
        const answers = [
          { accepted: false, reason: "full" },
          { accepted: true, to: "impostor" },
          { accepted: true, handshake: forged },
        ];
        const other = connection.subscribe("acme.prod.t3code.env.v1.env-1.open", {
          callback: (_error, message) => {
            for (const answer of answers) message.respond(JSON.stringify(answer));
          },
        });
        await connection.flush();
        for (let index = 0; index < 10; index += 1) {
          expect((await fetch(`${address}echo`, { method: "POST", body: "x" })).ok).toBe(true);
        }
        other.unsubscribe();
        const stranger = registerNatsRoute({
          ...route,
          hostKey: Base64Url.encode(impostor.publicKey),
        });
        await expect(fetch(`${stranger}echo`)).rejects.toThrow("another key");
        const { hostKey: _hostKey, ...unencrypted } = route;
        await expect(fetch(`${registerNatsRoute(unencrypted)}echo`)).rejects.toThrow(
          "without encryption",
        );
      }),
    );

    it.effect("keeps a socket open through a broker restart", () =>
      Effect.promise(async () => {
        const socket = openSocket(`${address.replace("https", "wss")}ws`);
        const received: Array<unknown> = [];
        const closes: Array<unknown> = [];
        socket.addEventListener("message", (event) => received.push(event.data));
        socket.addEventListener("close", (event) => closes.push(event));
        await new Promise((resolve) => socket.addEventListener("open", resolve));
        const stopped = new Promise((resolve) => broker.once("exit", resolve));
        broker.kill();
        await stopped;
        const ports = [
          new URL(route.server).port,
          String(connection.getServer().split(":").at(-1)),
        ];
        const config = (await NodeFSP.readFile(configPath, "utf8"))
          .replace(
            'websocket { listen: "127.0.0.1:-1"',
            `websocket { listen: "127.0.0.1:${ports[0]!}"`,
          )
          .replace('listen: "127.0.0.1:-1"', `listen: "127.0.0.1:${ports[1]!}"`);
        await NodeFSP.writeFile(configPath, config);
        broker = NodeChildProcess.spawn("nats-server", ["-c", configPath], { stdio: "ignore" });
        // Answers once both sides are back on the broker.
        await vi.waitFor(async () => expect((await fetch(`${address}echo`)).ok).toBe(true), {
          timeout: 4_000,
        });
        socket.send("still here");
        await vi.waitFor(() => expect(received).toEqual(["still here"]));
        expect(closes).toEqual([]);
        socket.close();
      }),
    );
  });
});
