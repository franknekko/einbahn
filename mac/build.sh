#!/bin/bash
# Builds dist/Einbahn.app on the Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo test --release --lib
cargo build --release
A=dist/Einbahn.app; rm -rf "$A"; mkdir -p "$A/Contents/MacOS" "$A/Contents/Resources"
cp target/release/einbahn target/release/einbahn-cli "$A/Contents/MacOS/"
T=$(mktemp -d); I="$T/icon.iconset"; mkdir "$I"
for s in 16 32 128 256 512; do
  sips -z $s $s mac/icon.png --out "$I/icon_${s}x${s}.png" >/dev/null
  sips -z $((s*2)) $((s*2)) mac/icon.png --out "$I/icon_${s}x${s}@2x.png" >/dev/null
done
iconutil -c icns "$I" -o "$A/Contents/Resources/icon.icns"; rm -rf "$T"
cat > "$A/Contents/Info.plist" <<'P'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleDevelopmentRegion</key><string>en</string>
<key>CFBundleLocalizations</key><array><string>en</string><string>de</string></array>
<key>CFBundleName</key><string>Einbahn</string>
<key>CFBundleIdentifier</key><string>local.einbahn.app</string>
<key>CFBundleExecutable</key><string>einbahn</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.8.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>LSMinimumSystemVersion</key><string>12.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>LSAppNapIsDisabled</key><true/>
</dict></plist>
P
codesign --force --deep --sign - "$A"
echo "Done: $PWD/$A"
