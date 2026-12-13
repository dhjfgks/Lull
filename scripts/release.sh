#!/bin/sh
# Bump the workspace version, tag it, and let GitHub Actions build and
# publish the universal app. The tree must be clean before running.
#
# Usage:
#   scripts/release.sh 0.2.0
#   scripts/release.sh 0.2.0-preview.1
#   DRY_RUN=1 scripts/release.sh 0.2.0
set -eu
cd "$(dirname "$0")/.."

version=${1:-}
if [ -z "$version" ]; then
    echo "usage: scripts/release.sh <x.y.z | x.y.z-preview.n>" >&2
    exit 2
fi

python3 - "$version" <<'PY'
import re
import sys

value = sys.argv[1]
if not re.fullmatch(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-[0-9A-Za-z.-]+)?", value):
    raise SystemExit("version must look like 0.2.0 or 0.2.0-preview.1")
PY

if [ "$(git branch --show-current)" != "main" ]; then
    echo "release from the main branch" >&2
    exit 1
fi
if [ -n "$(git status --porcelain)" ]; then
    echo "working tree is not clean" >&2
    git status --short >&2
    exit 1
fi

tag="v$version"
if git rev-parse -q --verify "refs/tags/$tag" >/dev/null 2>&1; then
    echo "local tag $tag already exists" >&2
    exit 1
fi
if git ls-remote --exit-code --tags origin "refs/tags/$tag" >/dev/null 2>&1; then
    echo "remote tag $tag already exists" >&2
    exit 1
fi

current=$(awk -F'"' '/^version = / {print $2; exit}' Cargo.toml)
changed=0
if [ "$version" != "$current" ]; then
    changed=1
    python3 - "$version" <<'PY'
import re
import sys
from pathlib import Path

path = Path("Cargo.toml")
text = path.read_text()
version = sys.argv[1]
updated, count = re.subn(
    r'(?m)^version = "[^"]+"$',
    f'version = "{version}"',
    text,
    count=1,
)
if count != 1:
    raise SystemExit("could not find the workspace version in Cargo.toml")
path.write_text(updated)
PY
    plutil -replace CFBundleShortVersionString -string "$version" \
        apps/lull-ui/Info.plist
    # Refresh the path-package versions in Cargo.lock.
    cargo check --workspace --quiet
fi

cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
git diff --check

if [ "${DRY_RUN:-0}" = 1 ]; then
    echo "dry run: $tag is ready; no commit, tag, or push was made" >&2
    git status --short
    exit 0
fi

if [ "$changed" = 1 ]; then
    git add Cargo.toml Cargo.lock apps/lull-ui/Info.plist
    git commit -m "chore(release): $tag"
fi

git tag -a "$tag" -m "Lull $tag"
git push origin main
git push origin "$tag"
echo "pushed $tag; GitHub Actions will build and publish the release"
echo "https://github.com/dhjfgks/Lull/actions"
