#!/usr/bin/env bash
# Build the app for the iOS simulator, bundle it, install and launch it.
# Usage: run-simulator.sh [debug|release]   env: SIM_UDID (default: booted simulator, else first iPhone)
set -euo pipefail

profile="${1:-debug}"
udid="${SIM_UDID:-$(xcrun simctl list devices booted | grep -oE '[0-9A-F-]{36}' | head -n1)}"
if [ -z "$udid" ]; then
  udid="$(xcrun simctl list devices available | grep -E 'iPhone' | grep -oE '[0-9A-F-]{36}' | head -n1)"
fi
if [ -z "$udid" ]; then
  echo "No iOS simulator found. Set SIM_UDID." >&2
  exit 1
fi
bundle_id="dev.t3code.mobile-gpui.poc"
crate_dir="$(cd "$(dirname "$0")/.." && pwd)"
cd "$crate_dir"

flags=()
[[ "$profile" == release ]] && flags+=(--release)

export IPHONEOS_DEPLOYMENT_TARGET=15.0
build_output="$(mktemp)"
trap 'rm -f "$build_output"' EXIT
cargo build ${flags[@]+"${flags[@]}"} --target aarch64-apple-ios-sim \
  --message-format=json-render-diagnostics > "$build_output"

executable="$(python3 -I - "$build_output" <<'PY'
import json, sys
exes = [e["executable"] for e in map(json.loads, open(sys.argv[1]))
        if e.get("reason") == "compiler-artifact"
        and e.get("target", {}).get("name") == "t3-mobile-gpui"
        and "bin" in e["target"].get("kind", []) and e.get("executable")]
if len(exes) != 1:
    sys.exit("expected one executable, got %r" % exes)
print(exes[0])
PY
)"

app="$(dirname "$executable")/T3GpuiPoc.app"
rm -rf "$app"
mkdir -p "$app"
cp "$executable" "$app/t3-mobile-gpui"
cp resources/Info.plist "$app/Info.plist"
codesign --force --sign - "$app"

xcrun simctl boot "$udid" 2>/dev/null || true
xcrun simctl bootstatus "$udid" -b >/dev/null
if open -Ra Simulator >/dev/null 2>&1; then
  open -g -a Simulator --args -CurrentDeviceUDID "$udid" || true
else
  open -g /Applications/Xcode.app/Contents/Applications/DeviceHub.app || true
fi
xcrun simctl terminate "$udid" "$bundle_id" 2>/dev/null || true
xcrun simctl install "$udid" "$app"
for name in T3CODE_GPUI_SERVER_URL T3CODE_GPUI_PAIRING_TOKEN T3CODE_GPUI_AUTOCONNECT; do
  if [[ -n "${!name:-}" ]]; then
    export "SIMCTL_CHILD_$name=${!name}"
  fi
done
xcrun simctl launch "$udid" "$bundle_id"
