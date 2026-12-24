#!/usr/bin/env bash
# Release helper for Super Todo desktop auto-update (macOS / Windows / Linux).
#
# Usage:
#   ./scripts/release.sh 0.2.0 "Fixes and improvements"
#   On Windows, scripts\release.cmd provides a native PowerShell equivalent.
#
# What it does:
#   1. Bumps the version in tauri.conf.json, src-tauri/Cargo.toml and
#      frontend/Cargo.toml.
#   2. Builds signed desktop bundles for the current operating system
#      (updater artifacts + .sig files).
#   3. Merges this build's entries into src-tauri/latest.json, preserving
#      entries for other platforms from a previous manifest.
#   4. Prints the exact commands to tag and publish the GitHub release.
#
# This script builds one platform at a time. For a full macOS + Windows + Linux
# release, push a `v*` tag and let `.github/workflows/release.yml` build all
# three platforms and merge their signatures into one latest.json.
#
# It intentionally does NOT commit, tag, push or create the release: review the
# generated files first. The private signing key is read from
# TAURI_SIGNING_PRIVATE_KEY or ~/.tauri/super-todo.key (see README).

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="${1:-}"
NOTES="${2:-}"
REPO="quhxuxm/super-todo"

if ! [[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Usage: $0 <major.minor.patch> [release notes]" >&2
  exit 1
fi

HOME_DIR="${HOME:-${USERPROFILE:-}}"
if [ -d "$HOME_DIR/.cargo/bin" ]; then
  export PATH="$HOME_DIR/.cargo/bin:$PATH"
fi
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*)
    if [ -z "${DX_HOME:-}" ]; then
      export DX_HOME="$ROOT/frontend/target/dx-tools"
    fi
    ;;
esac

if ! command -v cargo >/dev/null 2>&1; then
  echo "Missing cargo. Install Rust from https://rustup.rs and reopen the terminal." >&2
  exit 1
fi
if ! cargo tauri --version >/dev/null 2>&1; then
  echo "Missing Tauri CLI. Install it with: cargo install tauri-cli --version '^2' --locked" >&2
  exit 1
fi
if ! command -v dx >/dev/null 2>&1; then
  echo "Missing Dioxus CLI. Install it with: cargo install dioxus-cli --version 0.7.12 --locked" >&2
  exit 1
fi

PYTHON=()
if command -v python3 >/dev/null 2>&1; then
  PYTHON=(python3)
elif command -v python >/dev/null 2>&1; then
  PYTHON=(python)
elif command -v py >/dev/null 2>&1; then
  PYTHON=(py -3)
else
  echo "Missing Python 3 (python3, python or py -3). Install Python 3 to continue." >&2
  exit 1
fi

if [ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]; then
  echo "==> Using signing key from TAURI_SIGNING_PRIVATE_KEY"
else
  KEY="$HOME_DIR/.tauri/super-todo.key"
  if [ ! -f "$KEY" ]; then
    echo "Missing signing key: set TAURI_SIGNING_PRIVATE_KEY or create $KEY" >&2
    echo "Generate one with: cargo tauri signer generate -w $KEY --ci" >&2
    exit 1
  fi
  export TAURI_SIGNING_PRIVATE_KEY="$(cat "$KEY")"
fi
if [ -n "${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}" ]; then
  echo "==> Using signing key password from TAURI_SIGNING_PRIVATE_KEY_PASSWORD"
fi
if [ "$(uname -s)" = "Darwin" ] && [ -n "${APPLE_SIGNING_IDENTITY:-}" ]; then
  echo "==> Using APPLE_SIGNING_IDENTITY=$APPLE_SIGNING_IDENTITY"
fi

echo "==> Bumping version to $VERSION"
"${PYTHON[@]}" - "$ROOT" "$VERSION" <<'PY'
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

echo "==> Building signed desktop bundles"
cd "$ROOT/src-tauri"
cargo tauri build

echo "==> Generating latest.json"
"${PYTHON[@]}" - "$ROOT" "$VERSION" "$NOTES" "$REPO" <<'PY'
import datetime, glob, json, pathlib, platform, sys, urllib.parse

root = pathlib.Path(sys.argv[1])
version = sys.argv[2]
notes = sys.argv[3]
repo = sys.argv[4]
bundle = root / "src-tauri/target/release/bundle"
stamp = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")
out = root / "src-tauri/latest.json"

system = platform.system().lower()
if system.startswith(("mingw", "msys", "cygwin")) or system == "windows":
    os_key = "windows"
elif system == "darwin":
    os_key = "darwin"
else:
    os_key = system

machine = platform.machine().lower()
if machine in ("arm64", "aarch64"):
    arch = "aarch64"
elif machine in ("x86_64", "amd64"):
    arch = "x86_64"
else:
    arch = machine

if os_key == "darwin":
    current_keys = {f"darwin-{arch}"}
elif os_key == "windows":
    current_keys = {f"windows-{arch}", f"windows-{arch}-nsis", f"windows-{arch}-msi"}
elif os_key == "linux":
    current_keys = {
        f"linux-{arch}", f"linux-{arch}-appimage",
        f"linux-{arch}-deb", f"linux-{arch}-rpm",
    }
else:
    current_keys = set()

existing = {}
if out.is_file():
    try:
        doc = json.loads(out.read_text(encoding="utf-8"))
        if isinstance(doc.get("platforms"), dict):
            existing = doc["platforms"]
    except (ValueError, OSError) as exc:
        print(f"  ! could not read existing {out.name} ({exc}); starting fresh")

platforms = {key: value for key, value in existing.items() if key not in current_keys}
added = 0

def add(key, artifact):
    global added
    if artifact is None:
        return
    signature = pathlib.Path(str(artifact) + ".sig")
    if not signature.is_file():
        print(f"  ! missing signature for {artifact.name}, skipping")
        return
    name = urllib.parse.quote(artifact.name)
    platforms[key] = {
        "signature": signature.read_text(encoding="utf-8").strip(),
        "url": f"https://github.com/{repo}/releases/download/v{version}/{name}",
    }
    added += 1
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

if os_key == "darwin":
    # macOS: updater uses the archived .app bundle, not the DMG.
    add(f"darwin-{arch}", find("macos/*.app.tar.gz"))
elif os_key == "windows":
    # Windows: prefer the NSIS installer, also publish MSI when present.
    installer_arch = "x64" if arch == "x86_64" else ("arm64" if arch == "aarch64" else arch)
    nsis = find("nsis/*-setup.exe", contains=installer_arch) or find("nsis/*-setup.exe")
    add(f"windows-{arch}", nsis)
    add(f"windows-{arch}-nsis", nsis)
    msi = find("msi/*.msi", contains=installer_arch) or find("msi/*.msi")
    add(f"windows-{arch}-msi", msi)
elif os_key == "linux":
    # Linux: AppImage supports in-place self-update; deb/rpm use system installers.
    appimage = find("appimage/*.AppImage.tar.gz") or find("appimage/*.AppImage")
    add(f"linux-{arch}", appimage)
    add(f"linux-{arch}-appimage", appimage)
    add(f"linux-{arch}-deb", find("deb/*.deb"))
    add(f"linux-{arch}-rpm", find("rpm/*.rpm"))

if added == 0:
    raise SystemExit("No updater artifacts found. Was the build signed and createUpdaterArtifacts enabled?")

manifest = {
    "version": version,
    "notes": notes,
    "pub_date": stamp,
    "platforms": platforms,
}
out.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
print(f"  wrote {out} ({added} local entries, {len(platforms) - added} preserved)")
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
