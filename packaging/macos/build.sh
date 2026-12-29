#!/usr/bin/env bash
# Build an ad-hoc signed test bundle from an already compiled Mach-O binary.
set -euo pipefail
cd "$(dirname "$0")/../.."
binary=${1:?pass the path to the cajonera binary}
# The host and the packaged application may use different architectures.
arch=$(xcrun lipo -archs "$binary")
case "$arch" in
    arm64|x86_64) ;;
    *) echo "Unexpected Mach-O architecture: $arch" >&2; exit 1 ;;
esac
out=packaging/out
mkdir -p "$out"
tmp=$(mktemp -d "$out/mac.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
app="$tmp/Cajonera.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources" "$tmp/AppIcon.iconset"
install -m 755 "$binary" "$contents/MacOS/cajonera"
version=$(cargo metadata --locked --format-version 1 --no-deps | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="cajonera"))')
for n in 16 32 128 256 512; do
    cp "assets/icons/png/cajonera-$n.png" "$tmp/AppIcon.iconset/icon_${n}x${n}.png"
    if (( n < 512 )); then
        cp "assets/icons/png/cajonera-$((n*2)).png" "$tmp/AppIcon.iconset/icon_${n}x${n}@2x.png"
    fi
done
iconutil -c icns "$tmp/AppIcon.iconset" -o "$contents/Resources/AppIcon.icns"
cat > "$contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>cajonera</string>
<key>CFBundleIdentifier</key><string>com.github.javicordero.cajonera</string>
<key>CFBundleName</key><string>Cajonera</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleIconFile</key><string>AppIcon</string>
<key>CFBundleVersion</key><string>$version</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>CFBundleDocumentTypes</key>
<array>
  <dict>
    <key>CFBundleTypeName</key><string>Folder</string>
    <key>CFBundleTypeRole</key><string>Viewer</string>
    <key>LSHandlerRank</key><string>Alternate</string>
    <key>LSItemContentTypes</key>
    <array>
      <string>public.folder</string>
    </array>
  </dict>
</array>
<key>NSAppleEventsUsageDescription</key><string>Cajonera asks Finder to show items or Trash when requested.</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
plutil -lint "$contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict --deep "$app"
archive="$out/Cajonera-$version-macos-$arch.zip"
ditto -c -k --keepParent "$app" "$tmp/test.zip"
mv "$tmp/test.zip" "$archive"
echo "$archive"
