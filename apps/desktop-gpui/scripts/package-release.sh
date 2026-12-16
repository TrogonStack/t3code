#!/usr/bin/env bash
# Assembles the macOS Apple Silicon GPUI app from the same standalone t3 archive the release
# publishes. With the CI update key it also writes the signed feed and embeds only its public key.
set -euo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
repo="$(cd "$here/../.." && pwd)"

: "${VERSION:?Set VERSION to the release version.}"
: "${CLI_ARCHIVE:?Set CLI_ARCHIVE to the standalone macOS arm64 t3 archive.}"
: "${CLI_SHA256:?Set CLI_SHA256 to the standalone archive SHA-256.}"
: "${OUTPUT_DIR:?Set OUTPUT_DIR for the GPUI release assets.}"
: "${REPOSITORY:?Set REPOSITORY to owner/name.}"
: "${RELEASE_TAG:?Set RELEASE_TAG to the published release tag.}"

if [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+-nightly\.[0-9]{8}\.[0-9]+$ ]]; then
  channel=nightly
  feed_name="gpui-nightly.json"
elif [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  channel=latest
  feed_name="gpui-stable.json"
else
  echo "VERSION must be a Stable or Nightly release version." >&2
  exit 1
fi
if [ "$VERSION" != "${T3CODE_GPUI_CLI_VERSION:-$VERSION}" ]; then
  echo "The GPUI app and its bundled t3 must use the same release version." >&2
  exit 1
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

actual_sha="$(shasum -a 256 "$CLI_ARCHIVE" | awk '{print $1}')"
expected_sha="$(printf '%s' "$CLI_SHA256" | tr 'A-F' 'a-f')"
if [ "$actual_sha" != "$expected_sha" ]; then
  echo "The standalone t3 archive checksum did not match." >&2
  exit 1
fi
mkdir "$work/cli"
tar -xzf "$CLI_ARCHIVE" -C "$work/cli"
cli_root="$(find "$work/cli" -mindepth 1 -maxdepth 1 -type d -print -quit)"
if [ -z "$cli_root" ] || [ ! -x "$cli_root/t3" ] || [ -L "$cli_root/t3" ]; then
  echo "The standalone t3 archive has no executable t3." >&2
  exit 1
fi
codesign --verify --strict "$cli_root/t3"
cli_version="$("$cli_root/t3" --version 2>/dev/null | tail -n 1 | tr -d '\r')"
if [ "$cli_version" != "$VERSION" ]; then
  echo "The standalone t3 is $cli_version, expected $VERSION." >&2
  exit 1
fi

asset_name="TrogonAi-Code-GPUI-$VERSION-arm64.zip"
release_base="${T3CODE_GPUI_RELEASE_ASSET_BASE_URL:-https://github.com/$REPOSITORY/releases/download/$RELEASE_TAG}"
feed_url="${T3CODE_GPUI_STABLE_FEED_URL:-https://github.com/$REPOSITORY/releases/latest/download/gpui-stable.json}"
asset_url="$release_base/$asset_name"
mkdir -p "$OUTPUT_DIR"

if [ -n "${T3CODE_GPUI_UPDATE_SIGNING_KEY_FILE:-}" ]; then
  public_key="$(node "$repo/scripts/gpui-update-feed.ts" public-key \
    --private-key "$T3CODE_GPUI_UPDATE_SIGNING_KEY_FILE")"
  config="$work/gpui-update.json"
  PUBLIC_KEY="$public_key" FEED_URL="$feed_url" \
    NIGHTLY_FEED_URL="${T3CODE_GPUI_NIGHTLY_FEED_URL:-}" \
    node -e '
      const fs = require("fs");
      const feeds = { stable: process.env.FEED_URL };
      if (process.env.NIGHTLY_FEED_URL) feeds.nightly = process.env.NIGHTLY_FEED_URL;
      fs.writeFileSync(process.argv[1], JSON.stringify({
        schema: 1,
        product: "t3-code-gpui",
        publicKey: process.env.PUBLIC_KEY,
        feeds,
      }, null, 2) + "\n", { mode: 0o600 });
    ' "$config"
  export T3CODE_GPUI_UPDATE_CONFIG="$config"
elif [ -z "${T3CODE_GPUI_UPDATE_CONFIG:-}" ]; then
  unset T3CODE_GPUI_UPDATE_CONFIG
fi

export T3CODE_GPUI_VERSION="$VERSION"
export T3CODE_GPUI_CLI_VERSION="$VERSION"
export T3CODE_GPUI_CLI_RUNTIME_DIR="$cli_root"
export T3CODE_GPUI_MAC_SIGN_IDENTITY="${T3CODE_GPUI_MAC_SIGN_IDENTITY:--}"
bundle_script="${T3CODE_GPUI_BUNDLE_SCRIPT:-$here/bundle.sh}"
app="$(sh "$bundle_script" release build)"

plist="$app/Contents/Info.plist"
if [ "$(plutil -extract CFBundleShortVersionString raw "$plist")" != "$VERSION" ] ||
   [ "$(plutil -extract CFBundleIdentifier raw "$plist")" != "com.t3tools.t3code.gpui" ]; then
  echo "The GPUI app's bundle version or identifier is wrong." >&2
  exit 1
fi
codesign --verify --deep --strict "$app"
bundled_cli_version="$("$app/Contents/Resources/cli/t3" --version 2>/dev/null | tail -n 1 | tr -d '\r')"
if [ "$bundled_cli_version" != "$VERSION" ]; then
  echo "The packaged t3 is $bundled_cli_version, expected $VERSION." >&2
  exit 1
fi

archive="$OUTPUT_DIR/$asset_name"
rm -f "$archive"
ditto -c -k --keepParent "$app" "$archive"

assets=("$asset_name")
if [ -n "${T3CODE_GPUI_UPDATE_SIGNING_KEY_FILE:-}" ]; then
  archive_sha="$(shasum -a 256 "$archive" | awk '{print $1}')"
  archive_size="$(stat -f%z "$archive")"
  VERSION="$VERSION" CHANNEL="$channel" ASSET_URL="$asset_url" ASSET_SHA256="$archive_sha" \
    ASSET_SIZE="$archive_size" RELEASE_DATE="$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    node -e '
      const fs = require("fs");
      const env = process.env;
      fs.writeFileSync(process.argv[1], JSON.stringify({
        schema: 1,
        product: "t3-code-gpui",
        channel: env.CHANNEL,
        version: env.VERSION,
        releaseDate: env.RELEASE_DATE,
        assets: [{
          platform: "macos",
          arch: "arm64",
          url: env.ASSET_URL,
          sha256: env.ASSET_SHA256,
          size: Number(env.ASSET_SIZE),
          t3Version: env.VERSION,
        }],
      }, null, 2) + "\n", { mode: 0o600 });
    ' "$work/payload.json"
  node "$repo/scripts/gpui-update-feed.ts" sign \
    --private-key "$T3CODE_GPUI_UPDATE_SIGNING_KEY_FILE" \
    --payload "$work/payload.json" \
    --output "$OUTPUT_DIR/$feed_name"
  node "$repo/scripts/gpui-update-feed.ts" verify \
    --public-key "$public_key" \
    --feed "$OUTPUT_DIR/$feed_name" >/dev/null
  assets+=("$feed_name")
fi

(
  cd "$OUTPUT_DIR"
  shasum -a 256 "${assets[@]}" > gpui-SHA256SUMS.txt
)
printf '%s\n' "$OUTPUT_DIR/$asset_name"
