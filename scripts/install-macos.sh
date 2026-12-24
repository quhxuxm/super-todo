#!/usr/bin/env bash
# Install the latest Super Todo on macOS without a Developer ID certificate.
#
# Browsers tag downloaded DMGs with com.apple.quarantine, which makes Gatekeeper
# reject ad-hoc signed apps ("已损坏，无法打开"). Downloading with curl does not
# add that attribute, so this installs cleanly and the built-in updater keeps
# working automatically afterwards.
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/quhxuxm/super-todo/main/scripts/install-macos.sh | bash
#   curl -fsSL .../install-macos.sh | bash -s -- v0.1.2   # specific version

set -euo pipefail

REPO="${SUPER_TODO_REPO:-quhxuxm/super-todo}"
TAG="${1:-latest}"
TMP="$(mktemp -d)"
MNT="$TMP/mount"
cleanup() {
  hdiutil detach "$MNT" >/dev/null 2>&1 || true
  rm -rf "$TMP"
}
trap cleanup EXIT

if [ "$TAG" = "latest" ]; then
  API="https://api.github.com/repos/$REPO/releases/latest"
else
  API="https://api.github.com/repos/$REPO/releases/tags/$TAG"
fi

URL="$(curl -fsSL "$API" | python3 -c '
import json, sys
assets = json.load(sys.stdin).get("assets", [])
dmg = [a["browser_download_url"] for a in assets if a["name"].endswith(".dmg") and "aarch64" in a["name"]]
if not dmg:
    dmg = [a["browser_download_url"] for a in assets if a["name"].endswith(".dmg")]
print(dmg[0] if dmg else "")
')"
if [ -z "$URL" ]; then
  echo "No DMG asset found for $TAG in $REPO." >&2
  exit 1
fi

echo "==> Downloading $URL"
curl -fL --retry 3 -o "$TMP/SuperTodo.dmg" "$URL"

mkdir -p "$MNT"
hdiutil attach -nobrowse -readonly -mountpoint "$MNT" "$TMP/SuperTodo.dmg" >/dev/null
APP="$MNT/Super Todo.app"
if [ ! -d "$APP" ]; then
  echo "Super Todo.app not found inside the DMG." >&2
  exit 1
fi

DEST="/Applications/Super Todo.app"
if [ -d "$DEST" ]; then
  echo "==> Replacing $DEST"
  rm -rf "$DEST"
fi
cp -R "$APP" "$DEST"
xattr -dr com.apple.quarantine "$DEST" 2>/dev/null || true
hdiutil detach "$MNT" >/dev/null 2>&1 || true

echo "==> Installed $DEST"
open "$DEST"
