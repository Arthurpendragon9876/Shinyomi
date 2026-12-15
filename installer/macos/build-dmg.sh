#!/bin/bash
# usage: build-dmg.sh arm64|x64   (run on macOS after cargo build --release)
set -euo pipefail
ARCH="$1"
VERSION=$(grep -m1 '^version' crates/app/Cargo.toml | cut -d'"' -f2)
(cd extjs && npm ci --omit=dev --no-audit --no-fund)
APP=dist/dmg/ShinYomi.app/Contents
mkdir -p "$APP/MacOS" "$APP/Resources/shinyomi" dist/icon.iconset
cp target/release/shinyomi LICENSE README.md THIRD_PARTY_NOTICES.md "$APP/Resources/shinyomi/"
cp -R renderer extjs electron "$APP/Resources/shinyomi/"
cp build/icon.png "$APP/Resources/shinyomi/electron/"
cp installer/macos/launcher.sh "$APP/MacOS/ShinYomi"
chmod +x "$APP/MacOS/ShinYomi"
for size in 16 32 128 256 512; do
  sips -z $size $size build/icon.png --out "dist/icon.iconset/icon_${size}x${size}.png" >/dev/null
done
iconutil -c icns dist/icon.iconset -o "$APP/Resources/icon.icns"
cat > "$APP/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>ShinYomi</string>
  <key>CFBundleIdentifier</key><string>app.shinyomi</string>
  <key>CFBundleExecutable</key><string>ShinYomi</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
</dict></plist>
PLIST
codesign --force --deep --sign - dist/dmg/ShinYomi.app
ln -s /Applications dist/dmg/Applications
OUT="shinyomi-setup-macos-$ARCH.dmg"
hdiutil create -volname ShinYomi -srcfolder dist/dmg -ov -format UDZO "$OUT"
shasum -a 256 "$OUT" > "$OUT.sha256"
