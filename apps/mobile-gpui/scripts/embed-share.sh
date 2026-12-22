#!/usr/bin/env bash
# Run before signing the containing app. Both profiles must grant the same App Group.
set -euo pipefail
app="${1:?expected unsigned app bundle}"
profile="${2:?expected extension provisioning profile}"
identity="${3:?expected signing identity}"
root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
share="$tmp/Share.appex"
mkdir "$share"
cp "$profile" "$share/embedded.mobileprovision"
security cms -D -i "$profile" > "$tmp/extension.plist"
security cms -D -i "$app/embedded.mobileprovision" > "$tmp/app.plist"
python3 -I - "$app" "$root" "$tmp" <<'PY'
import plistlib, sys
from pathlib import Path
app, root, temp = map(Path, sys.argv[1:])
def load(file):
    return plistlib.loads(file.read_bytes())
info = load(app/'Info.plist')
bundle = info['CFBundleIdentifier']
group = 'group.' + bundle
team = load(temp/'app.plist')['TeamIdentifier'][0]
key = 'com.apple.security.application-groups'
for kind, suffix in [('app',''), ('extension','.sharing')]:
    grants = load(temp/(kind+'.plist'))['Entitlements']
    if group not in grants.get(key, []) or grants['application-identifier'] != team+'.'+bundle+suffix:
        sys.exit('Both profiles must authorize the matching bundle and App Group')
ent = {key:[group], 'application-identifier':grants['application-identifier'],
       'com.apple.developer.team-identifier': team, 'get-task-allow':grants.get('get-task-allow',False)}
(temp/'sign.plist').write_bytes(plistlib.dumps(ent))
ext = load(root/'share/Info.plist')
ext.update(CFBundleIdentifier=bundle+'.sharing', T3ShareGroup=group,
           CFBundleVersion=info['CFBundleVersion'], CFBundleShortVersionString=info['CFBundleShortVersionString'])
(temp/'Share.appex/Info.plist').write_bytes(plistlib.dumps(ext))
info['T3ShareGroup'] = group
(temp/'host.plist').write_bytes(plistlib.dumps(info))
PY
xcrun --sdk iphoneos clang -isysroot "$(xcrun --sdk iphoneos --show-sdk-path)" \
  -target arm64-apple-ios15.0 -fobjc-arc -fblocks -fapplication-extension -Os \
  -framework UIKit -framework Foundation -framework UniformTypeIdentifiers -framework CoreGraphics \
  -e _NSExtensionMain "$root/share/Share.m" -o "$share/Share"
codesign --force --sign "$identity" --entitlements "$tmp/sign.plist" --generate-entitlement-der "$share"
codesign --verify --strict "$share"
mkdir -p "$app/PlugIns"
ditto "$share" "$app/PlugIns/Share.appex"
cp "$tmp/host.plist" "$app/Info.plist"
echo 'Sign the containing app with its matching App Group entitlement.'
