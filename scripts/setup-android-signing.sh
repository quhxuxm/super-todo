#!/usr/bin/env bash
# One-time setup for persistent self-signed Android release signing in CI.
#
# Generates a self-signed JKS keystore (or uses an existing one via --keystore)
# and uploads it to GitHub Actions secrets so every Android APK built by the
# release workflow shares the same signing identity and can be upgraded in place.
#
# Usage:
#   ./scripts/setup-android-signing.sh
#   ./scripts/setup-android-signing.sh --keystore /path/to/release.jks \
#     --password '<store password>' --alias my-alias [--key-password '<key password>']
#
# Optional: --repo owner/name (auto-detected when omitted).

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
REPO=""
KEYSTORE_ARG=""
STORE_PASS=""
KEY_ALIAS=""
KEY_PASS=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --repo) REPO="${2:?--repo needs owner/name}"; shift 2 ;;
    --keystore) KEYSTORE_ARG="${2:?--keystore needs a path}"; shift 2 ;;
    --password) STORE_PASS="${2:?--password needs a value}"; shift 2 ;;
    --alias) KEY_ALIAS="${2:?--alias needs a value}"; shift 2 ;;
    --key-password) KEY_PASS="${2:?--key-password needs a value}"; shift 2 ;;
    *) echo "Unknown argument: $1" >&2; exit 1 ;;
  esac
done

for cmd in gh openssl python3; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "Missing $cmd. Install it and re-run." >&2
    exit 1
  fi
done
if ! gh auth status >/dev/null 2>&1; then
  echo "Not logged in to GitHub. Run 'gh auth login' first." >&2
  exit 1
fi

if [ -z "$REPO" ]; then
  REPO="$(gh repo view --json nameWithOwner -q .nameWithOwner 2>/dev/null || true)"
fi
if [ -z "$REPO" ]; then
  echo "Could not detect the GitHub repository. Pass --repo owner/name." >&2
  exit 1
fi
export GH_REPO="$REPO"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

KEYTOOL=""
if [ -n "${JAVA_HOME:-}" ] && [ -x "$JAVA_HOME/bin/keytool" ]; then
  KEYTOOL="$JAVA_HOME/bin/keytool"
elif command -v keytool >/dev/null 2>&1; then
  KEYTOOL="$(command -v keytool)"
else
  echo "keytool not found. Install a JDK (17+) and set JAVA_HOME." >&2
  exit 1
fi

if [ -n "$KEYSTORE_ARG" ]; then
  [ -f "$KEYSTORE_ARG" ] || { echo "Keystore not found: $KEYSTORE_ARG" >&2; exit 1; }
  [ -n "$STORE_PASS" ] || { echo "With --keystore, pass --password for the keystore." >&2; exit 1; }
  cp "$KEYSTORE_ARG" "$TMP/release.jks"
  KEY_ALIAS="${KEY_ALIAS:-supertodo}"
  KEY_PASS="${KEY_PASS:-$STORE_PASS}"
else
  KEY_ALIAS="${KEY_ALIAS:-supertodo}"
  STORE_PASS="$(openssl rand -hex 24)"
  KEY_PASS="$STORE_PASS"
  echo "==> Generating self-signed Android release keystore"
  "$KEYTOOL" -genkeypair -v \
    -keystore "$TMP/release.jks" \
    -storetype PKCS12 \
    -alias "$KEY_ALIAS" \
    -keyalg RSA \
    -keysize 2048 \
    -validity 10000 \
    -storepass "$STORE_PASS" \
    -keypass "$KEY_PASS" \
    -dname "CN=Super Todo, OU=Super Todo, O=Super Todo, L=Local, ST=Local, C=US" \
    -noprompt >/dev/null 2>&1
fi

if ! "$KEYTOOL" -list -keystore "$TMP/release.jks" -storepass "$STORE_PASS" -alias "$KEY_ALIAS" >/dev/null 2>&1; then
  echo "Keystore validation failed: check --password and --alias." >&2
  exit 1
fi

openssl base64 -A -in "$TMP/release.jks" -out "$TMP/release.jks.b64"

echo "==> Uploading Android signing secrets to $REPO"
gh secret set ANDROID_KEYSTORE_BASE64 < "$TMP/release.jks.b64"
printf '%s' "$STORE_PASS" | gh secret set ANDROID_KEYSTORE_PASSWORD
printf '%s' "$KEY_ALIAS" | gh secret set ANDROID_KEY_ALIAS

echo
echo "==> Done. Please back up this keystore offline; losing it means future APKs cannot upgrade installed ones."
echo "    The release workflow will now sign every Android APK with this identity."
