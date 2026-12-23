#!/usr/bin/env node
// oxlint-disable effecttsgo/node-builtin-import, effecttsgo/global-console -- standalone CI script that signs one file and prints the result.
// Signs the GPUI release payload with the CI update key. The private key never enters the app or
// the release; the packaged app carries only the derived P-256 public key.

import * as NodeCrypto from "node:crypto";
import * as NodeFS from "node:fs";

const CONTEXT = Buffer.from("T3 Code GPUI update feed\n", "utf8");

function fail(message: string): never {
  console.error(message);
  process.exit(1);
}

function argument(name: string): string {
  const index = process.argv.indexOf(`--${name}`);
  const value = index === -1 ? undefined : process.argv[index + 1];
  if (value === undefined || value.startsWith("--")) {
    fail(`Missing --${name}.`);
  }
  return value;
}

function privateKey(path: string): NodeCrypto.KeyObject {
  try {
    return NodeCrypto.createPrivateKey(NodeFS.readFileSync(path));
  } catch {
    return fail("The update signing key could not be read.");
  }
}

function rawPublicKey(key: NodeCrypto.KeyObject): Buffer {
  const jwk = key.export({ format: "jwk" }) as {
    kty?: string;
    crv?: string;
    x?: string;
    y?: string;
  };
  if (jwk.kty !== "EC" || jwk.crv !== "P-256" || jwk.x === undefined || jwk.y === undefined) {
    fail("The update signing key must be a P-256 EC key.");
  }
  return Buffer.concat([
    Buffer.from([4]),
    Buffer.from(jwk.x, "base64url"),
    Buffer.from(jwk.y, "base64url"),
  ]);
}

function publicKey(raw: Buffer): NodeCrypto.KeyObject {
  if (raw.length !== 65 || raw[0] !== 4) {
    fail("The update public key must be an uncompressed P-256 point.");
  }
  return NodeCrypto.createPublicKey({
    key: {
      kty: "EC",
      crv: "P-256",
      x: raw.subarray(1, 33).toString("base64url"),
      y: raw.subarray(33).toString("base64url"),
    },
    format: "jwk",
  });
}

function signedBytes(payload: Buffer): Buffer {
  return Buffer.concat([CONTEXT, payload]);
}

function command(): void {
  const operation = process.argv[2];
  if (operation === "public-key") {
    const key = privateKey(argument("private-key"));
    process.stdout.write(`${rawPublicKey(key).toString("base64url")}\n`);
    return;
  }
  if (operation === "sign") {
    const key = privateKey(argument("private-key"));
    const payloadPath = argument("payload");
    const output = argument("output");
    const payload = NodeFS.readFileSync(payloadPath);
    const signature = NodeCrypto.sign("sha256", signedBytes(payload), {
      key,
      dsaEncoding: "ieee-p1363",
    });
    const envelope = {
      algorithm: "ES256",
      payload: payload.toString("base64url"),
      signature: signature.toString("base64url"),
    };
    NodeFS.writeFileSync(output, `${JSON.stringify(envelope, null, 2)}\n`, { mode: 0o600 });
    return;
  }
  if (operation === "verify") {
    const raw = Buffer.from(argument("public-key"), "base64url");
    const key = publicKey(raw);
    const envelope = JSON.parse(NodeFS.readFileSync(argument("feed"), "utf8")) as {
      algorithm?: string;
      payload?: string;
      signature?: string;
    };
    if (envelope.algorithm !== "ES256" || !envelope.payload || !envelope.signature) {
      fail("The update feed envelope is invalid.");
    }
    const payload = Buffer.from(envelope.payload, "base64url");
    const signature = Buffer.from(envelope.signature, "base64url");
    if (
      !NodeCrypto.verify(
        "sha256",
        signedBytes(payload),
        { key, dsaEncoding: "ieee-p1363" },
        signature,
      )
    ) {
      fail("The update feed signature did not verify.");
    }
    JSON.parse(payload.toString("utf8"));
    process.stdout.write("verified\n");
    return;
  }
  fail("Usage: gpui-update-feed.ts public-key|sign|verify [options]");
}

try {
  command();
} catch (error) {
  fail(error instanceof Error ? error.message : "The update feed operation failed.");
}
