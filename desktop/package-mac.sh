#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
binary=target/release/campfire-desktop
version=$(awk -F '"' '/^version = /{print $2; exit}' Cargo.toml)
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
lipo "$binary" -verify_arch arm64
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
app="$stage/Campfire.app/Contents"
mkdir -p "$app/MacOS" "$app/Resources" dist
install -m755 "$binary" "$app/MacOS/Campfire"
install -m644 assets/Campfire.icns "$app/Resources/Campfire.icns"
/usr/libexec/PlistBuddy -c 'Add :CFBundleIdentifier string ru.mb64.campfire' \
  -c 'Add :CFBundleExecutable string Campfire' -c 'Add :CFBundleName string Campfire' \
  -c 'Add :CFBundleIconFile string Campfire.icns' \
  -c 'Add :CFBundlePackageType string APPL' -c "Add :CFBundleShortVersionString string $version" \
  -c 'Add :NSMicrophoneUsageDescription string Campfire uses the microphone when you join a voice call.' \
  -c "Add :CFBundleVersion string $version" "$app/Info.plist"
codesign --force --sign - "$stage/Campfire.app"
ln -s /Applications "$stage/Applications"
image="dist/Campfire-$version-macos-arm64.dmg"
hdiutil create -ov -volname Campfire -srcfolder "$stage" -format UDZO "$image"
hdiutil verify "$image"
