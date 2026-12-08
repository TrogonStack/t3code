import { assert, describe, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import { HttpClient, HttpClientResponse } from "effect/http";

import { checkGitHubReleaseUpdate } from "./githubReleaseUpdate.ts";

const version = "2026.1207.10";
const file = `TrogonAi-Code-Desktop-${version}-arm64.dmg`;
const asset = { name: file, state: "uploaded", size: 100 };
const release = {
  tag_name: `trogonai-code-desktop@v${version}`,
  draft: false,
  prerelease: false,
  assets: [asset],
};

function check(currentVersion: string, body: unknown = release, status = 200) {
  const client = HttpClient.make((request) => {
    assert.equal(request.url, "https://api.github.com/repos/TrogonStack/t3code/releases/latest");
    return Effect.succeed(HttpClientResponse.fromWeb(request, Response.json(body, { status })));
  });
  return checkGitHubReleaseUpdate(currentVersion, client);
}

describe("GitHub desktop release updates", () => {
  it.effect("opens the expected DMG for a newer CalVer, even if the API supplies another URL", () =>
    Effect.gen(function* () {
      const found = yield* check("2026.1207.9", {
        ...release,
        assets: [{ ...asset, browser_download_url: "https://example.com/other.dmg" }],
      });
      assert.deepEqual(found, {
        _tag: "Available",
        version,
        downloadUrl: `https://github.com/TrogonStack/t3code/releases/download/trogonai-code-desktop@v${version}/${file}`,
      });
      assert.deepEqual(yield* check(version), { _tag: "Current" });
      assert.deepEqual(yield* check("2027.101.0"), { _tag: "Current" });
    }),
  );

  it.effect("waits for a nonempty, uploaded Apple Silicon DMG", () =>
    Effect.gen(function* () {
      const found = yield* check("2026.1207.0", {
        ...release,
        assets: [
          { ...asset, name: "other.dmg" },
          { ...asset, state: "starter" },
          { ...asset, size: 0 },
        ],
      });
      assert.deepEqual(found, { _tag: "Publishing", version });
    }),
  );

  it.effect("distinguishes missing stable releases from failures checking GitHub", () =>
    Effect.gen(function* () {
      assert.deepEqual(yield* check(version, {}, 404), { _tag: "NoRelease" });
      assert.deepEqual(yield* check(version, { ...release, prerelease: true }), {
        _tag: "NoRelease",
      });
      assert.deepEqual(yield* check(version, { ...release, draft: true }), { _tag: "NoRelease" });
      assert.isTrue(yield* Effect.isFailure(check(version, {}, 403)));
      for (const tag_name of [
        `v${version}`,
        `t3code@v${version}`,
        "trogonai-code-desktop@v../other",
        "trogonai-code-desktop@v2026.1307.0",
      ]) {
        assert.isTrue(yield* Effect.isFailure(check(version, { ...release, tag_name })));
      }
    }),
  );
});
