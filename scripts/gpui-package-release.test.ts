// oxlint-disable effecttsgo/node-builtin-import -- runs the packaging script on real files.
import * as HostProcess from "@t3tools/shared/HostProcess";
import * as NodeChildProcess from "node:child_process";
import * as NodeCrypto from "node:crypto";
import * as NodeFS from "node:fs";
import * as NodeOS from "node:os";
import * as NodePath from "node:path";
import { assert, it } from "@effect/vitest";
import { onTestFinished } from "vitest";

const repoRoot = NodePath.resolve(import.meta.dirname, "..");
const gpui = NodePath.resolve(repoRoot, "apps/desktop-gpui");
const feedScript = NodePath.resolve(repoRoot, "scripts/gpui-update-feed.ts");

function run(command: string, args: ReadonlyArray<string>, env: NodeJS.ProcessEnv) {
  return NodeChildProcess.spawnSync(command, args, {
    encoding: "utf8",
    env: { ...process.env, ...env },
  });
}

it.each([
  { version: "2026.1215.0", channel: "latest", feedName: "gpui-stable.json" },
  { version: "2026.1215.0-nightly.20261215.1", channel: "nightly", feedName: "gpui-nightly.json" },
])(
  "assembles the signed $channel GPUI update with the matching standalone CLI",
  ({ version, channel, feedName }) => {
    if (HostProcess.Platform.defaultValue() !== "darwin") return;
    const root = NodeFS.mkdtempSync(NodePath.join(NodeOS.tmpdir(), "gpui-package-"));
    onTestFinished(() => NodeFS.rmSync(root, { recursive: true, force: true }));
    const cliRoot = NodePath.join(root, "archive", `t3-${version}-darwin-arm64`);
    NodeFS.mkdirSync(NodePath.join(cliRoot, "client"), { recursive: true });
    NodeFS.mkdirSync(NodePath.join(cliRoot, "resource-monitor"), { recursive: true });
    NodeFS.mkdirSync(NodePath.join(cliRoot, "node_modules"), { recursive: true });
    NodeFS.writeFileSync(NodePath.join(cliRoot, "client", "index.html"), "");
    const cli = NodePath.join(cliRoot, "t3");
    const cliSource = NodePath.join(root, "t3.c");
    NodeFS.writeFileSync(
      cliSource,
      `#include <stdio.h>\nint main(void) { puts("${version}"); return 0; }\n`,
    );
    assert.equal(run("cc", [cliSource, "-o", cli], {}).status, 0);
    assert.equal(run("codesign", ["--force", "--sign", "-", cli], {}).status, 0);
    const cliArchive = NodePath.join(root, "cli.tar.gz");
    assert.equal(
      run(
        "tar",
        ["-czf", cliArchive, "-C", NodePath.dirname(cliRoot), NodePath.basename(cliRoot)],
        {},
      ).status,
      0,
    );
    const cliSha = NodeCrypto.createHash("sha256")
      .update(NodeFS.readFileSync(cliArchive))
      .digest("hex");

    const { privateKey } = NodeCrypto.generateKeyPairSync("ec", { namedCurve: "P-256" });
    const key = NodePath.join(root, "update-key.pem");
    NodeFS.writeFileSync(key, privateKey.export({ format: "pem", type: "pkcs8" }));

    // Exercise the same bundle script CI runs from the repository root. Only replace the
    // compiler output and the unrelated speech helper so the fixture never starts a GUI.
    const crate = NodePath.join(root, "apps/desktop-gpui");
    const scripts = NodePath.join(crate, "scripts");
    const speech = NodePath.join(root, "apps/desktop/scripts");
    NodeFS.mkdirSync(scripts, { recursive: true });
    NodeFS.mkdirSync(speech, { recursive: true });
    NodeFS.mkdirSync(NodePath.join(root, "scripts"));
    NodeFS.copyFileSync(feedScript, NodePath.join(root, "scripts/gpui-update-feed.ts"));
    NodeFS.copyFileSync(NodePath.join(gpui, "Cargo.toml"), NodePath.join(crate, "Cargo.toml"));
    NodeFS.cpSync(NodePath.join(gpui, "resources"), NodePath.join(crate, "resources"), {
      recursive: true,
    });
    for (const file of ["bundle.sh", "package-release.sh", "device-webrtc.m"]) {
      NodeFS.copyFileSync(NodePath.join(gpui, "scripts", file), NodePath.join(scripts, file));
    }
    NodeFS.writeFileSync(NodePath.join(speech, "build-apple-speech.mjs"), "");
    const compiler = NodePath.join(root, "cargo");
    NodeFS.writeFileSync(
      compiler,
      `#!/bin/sh
set -eu
[ "$*" = 'build --locked --release' ]
[ -f Cargo.toml ] || { echo 'Missing GPUI manifest' >&2; exit 1; }
mkdir -p target/release
cp "$T3CODE_GPUI_CLI_RUNTIME_DIR/t3" target/release/t3-desktop-gpui
`,
    );
    NodeFS.chmodSync(compiler, 0o755);
    NodeFS.symlinkSync(process.execPath, NodePath.join(root, "node"));
    const output = NodePath.join(root, "out");
    const env = {
      VERSION: version,
      CLI_ARCHIVE: cliArchive,
      CLI_SHA256: cliSha,
      OUTPUT_DIR: output,
      REPOSITORY: "TrogonStack/t3code",
      RELEASE_TAG: `trogonai-code-desktop@v${version}`,
      T3CODE_GPUI_UPDATE_SIGNING_KEY_FILE: key,
      PATH: `${root}:/usr/bin:/bin:/usr/sbin:/sbin`,
      T3CODE_GPUI_MAC_SIGN_IDENTITY: "-",
      T3CODE_GPUI_NIGHTLY_FEED_URL:
        channel === "nightly" ? "" : "https://updates.example.test/gpui-nightly.json",
    };
    const result = run("/bin/bash", [NodePath.join(scripts, "package-release.sh")], env);
    assert.equal(result.status, 0, result.stderr);

    const archive = NodePath.join(output, `TrogonAi-Code-GPUI-${version}-arm64.zip`);
    const feed = NodePath.join(output, feedName);
    assert.isTrue(NodeFS.statSync(archive).size > 0);
    assert.deepEqual(
      NodeFS.readdirSync(output).filter((name) => name.endsWith(".json")),
      [feedName],
    );
    const publicKey = run("node", [feedScript, "public-key", "--private-key", key], env);
    assert.equal(publicKey.status, 0, publicKey.stderr);
    assert.equal(
      run(
        "node",
        [feedScript, "verify", "--public-key", publicKey.stdout.trim(), "--feed", feed],
        env,
      ).status,
      0,
    );
    const payload = JSON.parse(
      Buffer.from(JSON.parse(NodeFS.readFileSync(feed, "utf8")).payload, "base64url").toString(),
    );
    assert.equal(payload.channel, channel);
    assert.equal(payload.version, version);
    assert.equal(payload.assets[0].size, NodeFS.statSync(archive).size);
    assert.equal(
      payload.assets[0].sha256,
      NodeCrypto.createHash("sha256").update(NodeFS.readFileSync(archive)).digest("hex"),
    );
    assert.equal(payload.assets[0].t3Version, version);
    assert.equal(
      payload.assets[0].url,
      `https://github.com/TrogonStack/t3code/releases/download/${env.RELEASE_TAG}/TrogonAi-Code-GPUI-${version}-arm64.zip`,
    );
    assert.isTrue(
      NodeFS.readFileSync(NodePath.join(output, "gpui-SHA256SUMS.txt"), "utf8").includes(feedName),
    );
    const expanded = NodePath.join(root, "expanded");
    assert.equal(run("ditto", ["-x", "-k", archive, expanded], env).status, 0);
    const executable = NodePath.join(expanded, "T3 Code (GPUI).app/Contents/MacOS/t3-desktop-gpui");
    assert.equal(run(executable, [], env).stdout.trim(), version);
    const receiver = NodePath.join(NodePath.dirname(executable), "t3-device-webrtc");
    assert.equal(run("codesign", ["--verify", "--strict", receiver], env).status, 0);
    assert.equal(
      run("lipo", ["-archs", receiver], env).stdout,
      run("lipo", ["-archs", executable], env).stdout,
    );
    const config = JSON.parse(
      NodeFS.readFileSync(
        NodePath.join(expanded, "T3 Code (GPUI).app/Contents/Resources/gpui-update.json"),
        "utf8",
      ),
    );
    assert.equal(config.publicKey, publicKey.stdout.trim());
    assert.equal(
      config.feeds.stable,
      "https://github.com/TrogonStack/t3code/releases/latest/download/gpui-stable.json",
    );
    assert.equal(
      config.feeds.nightly,
      env.T3CODE_GPUI_NIGHTLY_FEED_URL ||
        "https://github.com/TrogonStack/t3code/releases/download/update-feed/gpui-nightly.json",
    );
  },
);
