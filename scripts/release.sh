#!/usr/bin/env bash
# Release helper for Super Todo desktop auto-update (macOS / Windows / Linux).
#
# Usage:
#   ./scripts/release.sh 0.2.0 "Fixes and improvements"
#
# What it does:
#   1. Bumps the version in tauri.conf.json, src-tauri/Cargo.toml and
#      frontend/Cargo.toml.
#   2. Builds signed desktop bundles for the current operating system
#      (updater artifacts + .sig files).
#   3. Writes src-tauri/latest.json for the updater endpoint with entries for
#      every updater artifact produced on this machine.
#   4. Prints the exact commands to tag and publish the GitHub release.
#
# This script builds one platform at a time. For a full macOS + Windows + Linux
# release, push a `v*` tag and let `.github/workflows/release.yml` build all
# three platforms and merge their signatures into one latest.json.
#
# It intentionally does NOT commit, tag, push or create the release: review the
# generated files first. The private signing key must exist at
# ~/.tauri/super-todo.key (see README).

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="${1:-}"
NOTES="${2:-}"
REPO="quhxuxm/super-todo"

if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Usage: $0 <major.minor.patch> [release notes]" >&2
  exit 1
fi

KEY="$HOME/.tauri/super-todo.key"
if [ ! -f "$KEY" ]; then
  echo "Missing signing key: $KEY" >&2
  echo "Generate one with: cargo tauri signer generate -w $KEY --ci" >&2
  exit 1
fi

echo "==> Bumping version to $VERSION"
python3 - "$ROOT" "$VERSION" <<'PY'
import json, pathlib, re, sys

root = pathlib.Path(sys.argv[1])
version = sys.argv[2]

conf = root / "src-tauri/tauri.conf.json"
data = json.loads(conf.read_text())
data["version"] = version
conf.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n")

for name in ("src-tauri/Cargo.toml", "frontend/Cargo.toml"):
    path = root / name
    text = path.read_text()
    text, count = re.subn(r'(?m)^version = "[^"]+"', f'version = "{version}"', text, count=1)
    if count != 1:
        raise SystemExit(f"Could not bump version in {name}")
    path.write_text(text)
PY

echo "==> Building signed desktop bundles"
export TAURI_SIGNING_PRIVATE_KEY="$(cat "$KEY")"
cd "$ROOT/src-tauri"
cargo tauri build

echo "==> Generating latest.json"
python3 - "$ROOT" "$VERSION" "$NOTES" "$REPO" <<'PY'
import datetime, glob, json, pathlib, platform, sys, urllib.parse

root = pathlib.Path(sys.argv[1])
version = sys.argv[2]
notes = sys.argv[3]
repo = sys.argv[4]
bundle = root / "src-tauri/target/release/bundle"
stamp = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")

platforms = {}

def base_name(path):
    return path.name

def add(key, artifact):
    if artifact is None:
        return
    signature = pathlib.Path(str(artifact) + ".sig")
    if not signature.is_file():
        print(f"  ! missing signature for {artifact.name}, skipping")
        return
    name = urllib.parse.quote(artifact.name)
    platforms[key] = {
        "signature": signature.read_text().strip(),
        "url": f"https://github.com/{repo}/releases/download/v{version}/{name}",
    }
    print(f"  + {key}: {artifact.name}")

def find(pattern, contains=None):
    matches = [
        pathlib.Path(raw)
        for raw in sorted(glob.glob(str(bundle / pattern)))
        if not raw.endswith(".sig")
    ]
    if contains is not None:
        matches = [path for path in matches if contains in path.name]
    return matches[0] if matches else None

machine = platform.machine().lower()
if machine in ("arm64", "aarch64"):
    arch = "aarch64"
elif machine in ("x86_64", "amd64"):
    arch = "x86_64"
else:
    arch = machine

# macOS: updater uses the archived .app bundle, not the DMG.
add(f"darwin-{arch}", find("macos/*.app.tar.gz"))

# Windows: prefer the NSIS installer, also publish MSI when present.
nsis_arch = "x64" if arch == "x86_64" else ("arm64" if arch == "aarch64" else arch)
nsis = find("nsis/*-setup.exe", contains=nsis_arch)
if nsis is None:
    nsis = find("nsis/*-setup.exe")
add(f"windows-{arch}", nsis)
add(f"windows-{arch}-nsis", nsis)

msi_arch = "x64" if arch == "x86_64" else ("arm64" if arch == "aarch64" else arch)
msi = find("msi/*.msi", contains=msi_arch)
if msi is None:
    msi = find("msi/*.msi")
add(f"windows-{arch}-msi", msi)

# Linux: AppImage supports in-place self-update; deb/rpm use system installers.
appimage = find("appimage/*.AppImage.tar.gz")
if appimage is None:
    appimage = find("appimage/*.AppImage")
add(f"linux-{arch}", appimage)
add(f"linux-{arch}-appimage", appimage)
add(f"linux-{arch}-deb", find("deb/*.deb"))
add(f"linux-{arch}-rpm", find("rpm/*.rpm"))

if not platforms:
    raise SystemExit("No updater artifacts found. Was the build signed and createUpdaterArtifacts enabled?")

manifest = {
    "version": version,
    "notes": notes,
    "pub_date": stamp,
    "platforms": platforms,
}
out = root / "src-tauri/latest.json"
out.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n")
print(f"  wrote {out}")
PY

echo
echo "==> Review, then publish:"
echo "    git add src-tauri/tauri.conf.json src-tauri/Cargo.toml frontend/Cargo.toml src-tauri/Cargo.lock frontend/Cargo.lock"
echo "    git commit -m 'chore: release v$VERSION'"
echo "    git tag v$VERSION && git push && git push origin v$VERSION"
echo
echo "To build macOS, Windows and Linux together, pushing the tag triggers"
echo ".github/workflows/release.yml, which merges all platforms into latest.json"
echo "and creates the GitHub Release."
echo
echo "For a single-platform release, run:"
echo "    gh release create v$VERSION --title 'Super Todo v$VERSION' --notes \"$NOTES\" \\"
echo "      src-tauri/latest.json \\"
echo "      <every artifact listed in latest.json and its matching .sig file>"
echo
echo "Note: also upload the .sig files for every platform-specific artifact listed in latest.json."
