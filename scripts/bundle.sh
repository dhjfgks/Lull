#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
version=${LULL_VERSION:-$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)}
channel=${LULL_CHANNEL:-stable}
build=${LULL_BUILD:-1}
[ -n "$version" ] || { echo "missing LULL_VERSION or workspace version" >&2; exit 1; }
LULL_VERSION="$version" LULL_CHANNEL="$channel" \
    cargo build --locked --release -p lull-ui --target-dir target
app=target/Lull.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp apps/lull-ui/Info.plist "$app/Contents/"
plutil -replace CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -replace CFBundleVersion -string "$build" "$app/Contents/Info.plist"
cp apps/lull-ui/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
install -m755 target/release/lull-ui "$app/Contents/MacOS/Lull"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
