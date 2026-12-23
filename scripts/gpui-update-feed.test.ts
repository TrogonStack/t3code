// oxlint-disable effecttsgo/node-builtin-import -- checks real signatures over files on disk.
import * as NodeCrypto from "node:crypto";
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import { describe, expect, it } from "@effect/vitest";

const script = NodePath.resolve(import.meta.dirname, "gpui-update-feed.ts");

function run(args: ReadonlyArray<string>) {
  return NodeChildProcess.spawnSync(process.execPath, [script, ...args], {
    encoding: "utf8",
  });
}

describe("GPUI update feed signatures", () => {
  it("signs the exact payload and rejects a modified envelope", () => {
    const directory = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "gpui-feed-"));
    const privateKey = NodePath.join(directory, "private.pem");
    const payload = NodePath.join(directory, "payload.json");
    const feed = NodePath.join(directory, "feed.json");
    const { privateKey: key } = NodeCrypto.generateKeyPairSync("ec", {
      namedCurve: "P-256",
    });
    NodeFS.writeFileSync(privateKey, key.export({ format: "pem", type: "pkcs8" }));
    NodeFS.writeFileSync(
      payload,
      JSON.stringify({
        schema: 1,
        product: "t3-code-gpui",
        channel: "latest",
        version: "2026.1215.0",
        releaseDate: "2026-12-15T00:00:00Z",
        assets: [],
      }),
    );

    const publicKey = run(["public-key", "--private-key", privateKey]);
    expect(publicKey.status).toBe(0);
    const signed = run([
      "sign",
      "--private-key",
      privateKey,
      "--payload",
      payload,
      "--output",
      feed,
    ]);
    expect(signed.status).toBe(0);
    expect(run(["verify", "--public-key", publicKey.stdout.trim(), "--feed", feed]).status).toBe(0);

    const envelope = JSON.parse(NodeFS.readFileSync(feed, "utf8"));
    envelope.payload = Buffer.from('{"version":"9.9.9"}').toString("base64url");
    NodeFS.writeFileSync(feed, JSON.stringify(envelope));
    expect(run(["verify", "--public-key", publicKey.stdout.trim(), "--feed", feed]).status).toBe(1);
  });
});
