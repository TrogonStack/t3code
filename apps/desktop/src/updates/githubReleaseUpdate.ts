import { forkBranding } from "@t3tools/shared/desktopDistribution";
import { compareSemverVersions } from "@t3tools/shared/semver";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import { HttpClient, HttpClientResponse } from "effect/http";

const Release = Schema.Struct({
  tag_name: Schema.String,
  prerelease: Schema.Boolean,
  draft: Schema.Boolean,
  assets: Schema.Array(
    Schema.Struct({ name: Schema.String, state: Schema.String, size: Schema.Number }),
  ),
});

const decodeReleaseTag = Schema.decodeUnknownEffect(
  Schema.TemplateLiteralParser([
    forkBranding.releaseTagPrefix,
    Schema.String.check(
      Schema.isPattern(/^[1-9]\d{3}\.(?:1[0-2]|[1-9])(?:0[1-9]|[12]\d|3[01])\.(?:0|[1-9]\d*)$/),
    ),
  ]),
);

export const checkGitHubReleaseUpdate = Effect.fn("desktop.updates.checkGitHubReleaseUpdate")(
  function* (currentVersion: string, client: HttpClient.HttpClient) {
    const { pathname } = new URL(forkBranding.repositoryUrl);
    const response = yield* client.get(`https://api.github.com/repos${pathname}/releases/latest`, {
      headers: { accept: "application/vnd.github+json", "user-agent": forkBranding.name },
    });
    if (response.status === 404) return { _tag: "NoRelease" } as const;
    yield* HttpClientResponse.filterStatusOk(response);
    const release = yield* HttpClientResponse.schemaBodyJson(Release)(response);
    if (release.prerelease || release.draft) return { _tag: "NoRelease" } as const;

    const [, version] = yield* decodeReleaseTag(release.tag_name);
    if (compareSemverVersions(version, currentVersion) <= 0) return { _tag: "Current" } as const;
    const file = `${forkBranding.name.replaceAll(/\s+/g, "-")}-${version}-arm64.dmg`;
    if (
      !release.assets.some(
        (asset) => asset.name === file && asset.state === "uploaded" && asset.size > 0,
      )
    ) {
      return { _tag: "Publishing", version } as const;
    }
    return {
      _tag: "Available",
      version,
      downloadUrl: `${forkBranding.repositoryUrl}/releases/download/${release.tag_name}/${file}`,
    } as const;
  },
  Effect.timeout("15 seconds"),
);
