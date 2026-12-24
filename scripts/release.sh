#!/usr/bin/env bash
# One-command fully automatic release.
#
#   ./scripts/release.sh 0.2.0 "Fixes and improvements"
#
# Bumps the version in tauri.conf.json / src-tauri/Cargo.toml /
# frontend/Cargo.toml, commits and pushes to main. That is all:
# .github/workflows/release.yml detects the new version, creates the tag,
# builds all platforms, signs and notarizes macOS, and publishes the GitHub
# Release + latest.json consumed by the in-app updater.
#
# One-time prerequisite: ./scripts/setup-signing.sh (configures all secrets).

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VERSION="${1:-}"
NOTES="${2:-}"
if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Usage: $0 <major.minor.patch> [release notes]" >&2
  exit 1
fi

BRANCH="$(git branch --show-current)"
if [ "$BRANCH" != "main" ]; then
  echo "Switch to main before releasing (currently on $BRANCH)." >&2
  exit 1
fi
if [ -n "$(git status --porcelain)" ]; then
  echo "Working tree is not clean. Commit or stash your changes first." >&2
  exit 1
fi

CURRENT="$(python3 -c 'import json; print(json.load(open("src-tauri/tauri.conf.json"))["version"])')"
if [ "$CURRENT" = "$VERSION" ]; then
  echo "Version is already $VERSION; bump it to trigger a new release." >&2
  exit 1
fi

python3 - "$ROOT" "$VERSION" <<'PY'
import json, pathlib, re, sys

root = pathlib.Path(sys.argv[1])
version = sys.argv[2]

conf = root / "src-tauri/tauri.conf.json"
data = json.loads(conf.read_text(encoding="utf-8"))
data["version"] = version
conf.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

for name in ("src-tauri/Cargo.toml", "frontend/Cargo.toml"):
    path = root / name
    text = path.read_text(encoding="utf-8")
    text, count = re.subn(r'(?m)^version = "[^"]+"', f'version = "{version}"', text, count=1)
    if count != 1:
        raise SystemExit(f"Could not bump version in {name}")
    path.write_text(text, encoding="utf-8")
PY

git add src-tauri/tauri.conf.json src-tauri/Cargo.toml frontend/Cargo.toml
if [ -n "$NOTES" ]; then
  git commit -m "chore: release v$VERSION" -m "$NOTES"
else
  git commit -m "chore: release v$VERSION"
fi
git push origin main

echo
echo "==> Pushed v$VERSION to main. The release workflow is now running:"
echo "    https://github.com/quhxuxm/super-todo/actions/workflows/release.yml"
