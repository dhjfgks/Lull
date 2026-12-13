#!/bin/sh
# Diagnostic build only: enables LULL_BENCH_OFF isolation in lull-macos.
# Never use for normal runs; output stays under target/quiet-build/.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release -p lull-ui -p lull-macos --features bench-isolation --target-dir target/quiet-build
app=target/quiet-build/Lull.app
mkdir -p "$app/Contents/MacOS"
cp apps/lull-ui/Info.plist "$app/Contents/"
plutil -replace CFBundleIdentifier -string local.dev.lull.isolation "$app/Contents/Info.plist"
plutil -replace CFBundleName -string "Lull Isolation" "$app/Contents/Info.plist"
install -m755 target/quiet-build/release/lull-ui "$app/Contents/MacOS/Lull"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
