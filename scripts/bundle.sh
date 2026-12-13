#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release -p lull-ui --target-dir target
app=target/Lull.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp apps/lull-ui/Info.plist "$app/Contents/"
cp apps/lull-ui/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
install -m755 target/release/lull-ui "$app/Contents/MacOS/Lull"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
