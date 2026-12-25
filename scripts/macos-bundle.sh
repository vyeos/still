#!/bin/sh
# Builds Still.app from a compiled Still binary. Used by the release workflow,
# and for a build of your own:
#
#   scripts/macos-bundle.sh STILL_BINARY OUTPUT_APP
#
# Run it from the repository root, on macOS (it needs sips, iconutil and
# codesign).

set -eu

if [ $# -ne 2 ]; then
  echo "usage: $0 STILL_BINARY OUTPUT_APP" >&2
  exit 1
fi
binary=$1
app=$2
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/still"
cp assets/fonts/LICENSE-JETBRAINS-MONO.txt "$app/Contents/Resources/JetBrainsMono-LICENSE"
cp assets/fonts/LICENSE-BARLOW.txt "$app/Contents/Resources/Barlow-LICENSE"

iconset=$(mktemp -d)/Still.iconset
mkdir -p "$iconset"
for s in 16 32 128 256 512; do
  sips -z $s $s assets/brand/icon-512.png --out "$iconset/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) assets/brand/icon-512.png --out "$iconset/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/Still.icns"
rm -rf "$(dirname "$iconset")"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Still</string>
  <key>CFBundleDisplayName</key><string>Still</string>
  <key>CFBundleIdentifier</key><string>io.github.vyeos.still</string>
  <key>CFBundleExecutable</key><string>still</string>
  <key>CFBundleIconFile</key><string>Still</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>LSApplicationCategoryType</key><string>public.app-category.photography</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Image</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array>
        <string>public.image</string>
        <string>public.png</string>
        <string>public.jpeg</string>
        <string>com.compuserve.gif</string>
        <string>org.webmproject.webp</string>
        <string>com.microsoft.bmp</string>
        <string>public.tiff</string>
        <string>com.microsoft.ico</string>
        <string>public.heic</string>
        <string>public.heif</string>
        <string>public.avif</string>
      </array>
    </dict>
  </array>
</dict>
</plist>
PLIST

# Ad-hoc signature: Apple Silicon refuses to run unsigned code. This is not a
# Developer ID signature, so a copy downloaded with a browser is still blocked
# by Gatekeeper until it is allowed (see the README).
codesign --force --deep --sign - "$app"
echo "Built $app"
