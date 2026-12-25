#!/usr/bin/env bash
# One-time fully automatic signing setup for Super Todo releases.
#
# Given an App Store Connect API key (Key ID + Issuer ID + .p8 private key),
# this script:
#   1. Creates a Developer ID Application certificate via the App Store
#      Connect API and exports a valid .p12 with its private key
#      (or uses an existing .p12 passed with --cert).
#   2. Validates the .p12 and its password locally.
#   3. Uploads all Apple signing / notarization secrets to GitHub Actions.
#   4. Generates and uploads the Tauri updater signing key if missing.
#
# After this runs once, every version bump pushed to main is built, signed,
# notarized and published automatically by .github/workflows/release.yml.
#
# Usage:
#   APPLE_API_KEY=ABC1234567 APPLE_API_ISSUER=xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx \
#     APPLE_API_KEY_P8_FILE="$HOME/Downloads/AuthKey_ABC1234567.p8" \
#     ./scripts/setup-signing.sh
#
# Or with an existing .p12:
#   APPLE_CERTIFICATE_PASSWORD='p12-password' \
#     APPLE_API_KEY=... APPLE_API_ISSUER=... APPLE_API_KEY_P8_FILE=... \
#     ./scripts/setup-signing.sh --cert "$HOME/Downloads/DeveloperIDApplication.p12"
#
# Optional: --repo owner/name (auto-detected from git remote when omitted).

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CERT_PATH=""
REPO=""
P8_FILE="${APPLE_API_KEY_P8_FILE:-}"
P8_CONTENT="${APPLE_API_KEY_P8:-}"
CERT_PASSWORD="${APPLE_CERTIFICATE_PASSWORD:-}"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --cert)
      CERT_PATH="${2:?--cert needs a path}"
      shift 2
      ;;
    --repo)
      REPO="${2:?--repo needs owner/name}"
      shift 2
      ;;
    *)
      echo "Unknown argument: $1" >&2
      exit 1
      ;;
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
cleanup() {
  rm -rf "$TMP"
}
trap cleanup EXIT

echo "==> Repository: $REPO"

# ---------------------------------------------------------------------------
# 1. App Store Connect API key (needed for notarization, and for certificate
#    creation when --cert is not supplied).
# ---------------------------------------------------------------------------
if [ -z "${APPLE_API_KEY:-}" ] || [ -z "${APPLE_API_ISSUER:-}" ] || { [ -z "$P8_FILE" ] && [ -z "$P8_CONTENT" ]; }; then
  echo "Missing Apple credentials. Set APPLE_API_KEY, APPLE_API_ISSUER and" >&2
  echo "APPLE_API_KEY_P8_FILE (path to the .p8) or APPLE_API_KEY_P8 (its content)." >&2
  exit 1
fi

if [ -n "$P8_FILE" ]; then
  [ -f "$P8_FILE" ] || { echo "P8 file not found: $P8_FILE" >&2; exit 1; }
  P8_CONTENT="$(cat "$P8_FILE")"
fi
printf '%s\n' "$P8_CONTENT" > "$TMP/AuthKey.p8"
chmod 600 "$TMP/AuthKey.p8"

# ---------------------------------------------------------------------------
# 2. Obtain a valid PKCS#12 Developer ID Application certificate + private key.
# ---------------------------------------------------------------------------
if [ -n "$CERT_PATH" ]; then
  [ -f "$CERT_PATH" ] || { echo "Certificate not found: $CERT_PATH" >&2; exit 1; }
  [ -n "$CERT_PASSWORD" ] || {
    echo "With --cert, set APPLE_CERTIFICATE_PASSWORD to the .p12 export password." >&2
    exit 1
  }
  cp "$CERT_PATH" "$TMP/apple.p12"
else
  if [ -z "$CERT_PASSWORD" ]; then
    CERT_PASSWORD="$(openssl rand -base64 32 | tr -d '[:space:]')"
  fi
  echo "==> Creating Developer ID Application certificate via App Store Connect API"
  APPLE_API_KEY="$APPLE_API_KEY" APPLE_API_ISSUER="$APPLE_API_ISSUER" \
  TMP_DIR="$TMP" python3 - <<'PY'
import base64, datetime, json, os, subprocess, sys, urllib.error, urllib.request

key_id = os.environ["APPLE_API_KEY"]
issuer_id = os.environ["APPLE_API_ISSUER"]
tmp = os.environ["TMP_DIR"]
p8 = os.path.join(tmp, "AuthKey.p8")

def b64url(raw: bytes) -> str:
    return base64.urlsafe_b64encode(raw).rstrip(b"=").decode()

now = int(datetime.datetime.now(datetime.timezone.utc).timestamp())
header = b64url(json.dumps({"alg": "ES256", "kid": key_id, "typ": "JWT"},
                           separators=(",", ":")).encode())
payload = b64url(json.dumps({"iss": issuer_id, "iat": now, "exp": now + 1200,
                             "aud": "appstoreconnect-v1"}, separators=(",", ":")).encode())
sig = subprocess.check_output(["openssl", "dgst", "-sha256", "-sign", p8],
                              input=f"{header}.{payload}".encode())
token = f"{header}.{payload}.{b64url(sig)}"

subprocess.run([
    "openssl", "req", "-new", "-newkey", "rsa:2048", "-nodes",
    "-keyout", os.path.join(tmp, "cert-key.pem"),
    "-out", os.path.join(tmp, "cert.csr"),
    "-subj", "/CN=Super Todo Developer ID",
], check=True, capture_output=True)
csr_pem = open(os.path.join(tmp, "cert.csr"), encoding="utf-8").read()

url = "https://api.appstoreconnect.apple.com/v1/certificates"
body = {"data": {"type": "certificates", "attributes": {
    "certificateType": "DEVELOPER_ID_APPLICATION",
    "csrContent": csr_pem,
}}}

def post(payload_obj):
    req = urllib.request.Request(url, data=json.dumps(payload_obj).encode(), method="POST", headers={
        "Authorization": f"Bearer {token}",
        "Content-Type": "application/json",
    })
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            return json.load(resp)
    except urllib.error.HTTPError as err:
        detail = err.read().decode(errors="replace")
        try:
            errors = json.loads(detail).get("errors", [])
            detail = "; ".join(f"{e.get('title', '')}: {e.get('detail', '')}" for e in errors)
        except ValueError:
            pass
        raise RuntimeError(f"App Store Connect API {err.code}: {detail}") from err

try:
    doc = post(body)
except RuntimeError as err:
    # Some API versions expect base64-encoded CSR content instead of raw PEM.
    if "csrContent" not in str(err):
        raise
    body["data"]["attributes"]["csrContent"] = base64.b64encode(csr_pem.encode()).decode()
    doc = post(body)

attrs = doc["data"]["attributes"]
with open(os.path.join(tmp, "cert.cer"), "wb") as f:
    f.write(base64.b64decode(attrs["certificateContent"]))
print("    Created:", attrs.get("displayName"), "| expires:", attrs.get("expirationDate"))
PY

  echo "==> Exporting PKCS#12 signing certificate"
  openssl pkcs12 -export \
    -inkey "$TMP/cert-key.pem" -in "$TMP/cert.cer" \
    -out "$TMP/apple.p12" -passout "pass:$CERT_PASSWORD" \
    -name "Developer ID Application"
fi

if ! openssl pkcs12 -in "$TMP/apple.p12" -passin "env:CERT_PASSWORD" -noout -info >/dev/null 2>&1; then
  echo "::error::The .p12 file is invalid or APPLE_CERTIFICATE_PASSWORD does not match." >&2
  exit 1
fi

IDENTITY="$(openssl pkcs12 -in "$TMP/apple.p12" -passin "env:CERT_PASSWORD" -clcerts -nokeys \
  | openssl x509 -noout -subject -nameopt RFC2253 \
  | sed -E 's/^subject= *CN=//; s/\\:/:/g')"
echo "    Signing identity: $IDENTITY"
openssl base64 -A -in "$TMP/apple.p12" -out "$TMP/apple.p12.b64"

# ---------------------------------------------------------------------------
# 3. Upload all Apple secrets to GitHub Actions.
# ---------------------------------------------------------------------------
echo "==> Uploading Apple secrets to $REPO"
gh secret set APPLE_CERTIFICATE < "$TMP/apple.p12.b64"
printf '%s' "$CERT_PASSWORD" | gh secret set APPLE_CERTIFICATE_PASSWORD
printf '%s' "$IDENTITY" | gh secret set APPLE_SIGNING_IDENTITY
printf '%s' "$APPLE_API_KEY" | gh secret set APPLE_API_KEY
printf '%s' "$APPLE_API_ISSUER" | gh secret set APPLE_API_ISSUER
printf '%s\n' "$P8_CONTENT" | gh secret set APPLE_API_KEY_P8

# ---------------------------------------------------------------------------
# 4. Ensure the Tauri updater signing key is configured.
# ---------------------------------------------------------------------------
if gh secret list | grep -q '^TAURI_SIGNING_PRIVATE_KEY[[:space:]]'; then
  echo "==> TAURI_SIGNING_PRIVATE_KEY already configured"
else
  echo "==> Generating Tauri updater signing key"
  TAURI_KEY_PASS="$(openssl rand -base64 24 | tr -d '[:space:]')"
  if ! command -v cargo >/dev/null 2>&1 || ! cargo tauri --version >/dev/null 2>&1; then
    echo "cargo tauri CLI is needed to generate the updater key." >&2
    echo "Install it with: cargo install tauri-cli --version 2.13.0 --locked" >&2
    echo "Then re-run this script." >&2
    exit 1
  fi
  cargo tauri signer generate -w "$TMP/super-todo.key" -p "$TAURI_KEY_PASS" --ci
  printf '%s' "$TAURI_KEY_PASS" | gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD
  gh secret set TAURI_SIGNING_PRIVATE_KEY < "$TMP/super-todo.key"
  python3 - "$ROOT/src-tauri/tauri.conf.json" "$TMP/super-todo.key.pub" <<'PY'
import json, pathlib, sys
conf = pathlib.Path(sys.argv[1])
pub = pathlib.Path(sys.argv[2]).read_text().strip()
doc = json.loads(conf.read_text(encoding="utf-8"))
doc["plugins"]["updater"]["pubkey"] = pub
conf.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
print("    Updated plugins.updater.pubkey in", conf)
PY
fi

echo
echo "==> Done. Next version bump pushed to main will be built, signed, notarized and published automatically."
echo "    ./scripts/release.sh <major.minor.patch> [notes]"
echo "    scripts\\release.cmd <major.minor.patch> [notes]   (Windows)"
echo "    Workflow: https://github.com/$REPO/actions/workflows/release.yml"
