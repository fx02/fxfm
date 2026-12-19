#!/bin/bash
# Universal macOS build of the native (Slint) fxfm: fxfm.app and a DMG.
# The bundle keeps the Tauri app's name, identifier and signing identity ("fxfm local
# signing", ~/.fxfm-signing, not in the repo), so it replaces it in /Applications and
# macOS keeps folder-access grants (TCC).
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/native/Cargo.toml | head -1)
OUT=target/native-macos
APP=$OUT/fxfm.app
DMG=$OUT/fxfm-native_${VERSION}_universal.dmg

for t in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --release -p fxfm-native --target "$t"
done

rm -rf "$OUT"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/fxfm" \
  target/aarch64-apple-darwin/release/fxfm-native target/x86_64-apple-darwin/release/fxfm-native
cp src-tauri/icons/icon.icns "$APP/Contents/Resources/icon.icns"
cat > "$APP/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>English</string>
  <key>CFBundleDisplayName</key><string>fxfm</string>
  <key>CFBundleExecutable</key><string>fxfm</string>
  <key>CFBundleIconFile</key><string>icon.icns</string>
  <key>CFBundleIdentifier</key><string>hr.pvt.fxfm</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>fxfm</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.utilities</string>
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
plutil -lint "$APP/Contents/Info.plist" >/dev/null

KC="$HOME/.fxfm-signing/fxfm-signing.keychain-db"
security unlock-keychain -p "$(cat "$HOME/.fxfm-signing/keychain-pass")" "$KC"
codesign --force --options runtime --timestamp=none --keychain "$KC" \
  --sign "fxfm local signing" "$APP"
codesign --verify --strict "$APP"

STAGE=$OUT/dmg
mkdir -p "$STAGE"
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -quiet -volname "fxfm $VERSION" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$DMG"
rm -rf "$STAGE"
hdiutil verify -quiet "$DMG"

lipo -archs "$APP/Contents/MacOS/fxfm"
echo "$DMG"
