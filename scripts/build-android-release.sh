#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
TAURI_DIR="$ROOT/src-tauri"
ANDROID_DIR="$TAURI_DIR/gen/android"
ANDROID_RES="$ANDROID_DIR/app/src/main/res"
ANDROID_ICONS="$TAURI_DIR/icons/android"
KEYSTORE_DIR="$TAURI_DIR/android-keystore"
DEFAULT_KEYSTORE="$KEYSTORE_DIR/super-todo-release.jks"
CREDENTIALS_FILE="$KEYSTORE_DIR/keystore.properties"
GRADLE_KEYSTORE_PROPERTIES="$ANDROID_DIR/keystore.properties"

SIGN_START='// >>> super-todo release signing >>>'
SIGN_END='// <<< super-todo release signing <<<'
ALL_TARGETS="aarch64 armv7 i686 x86_64"

TARGETS_ARG=""
SPLIT_PER_ABI=0
BUILD_AAB=0
KEYSTORE_ARG=""
ALIAS_ARG=""
VERBOSE=0

usage() {
    cat <<'EOF'
Usage: scripts/build-android-release.sh [options]

Builds a self-signed release Android APK on macOS or Linux.
(Windows users: run scripts\build-android-release.cmd)

Options:
  --targets LIST       Comma-separated ABIs: aarch64,armv7,i686,x86_64 (default: all)
  --split-per-abi      Build separate APKs per ABI instead of one universal APK
  --aab                Also build an Android App Bundle (.aab)
  --keystore PATH      Use an existing JKS/PKCS12 signing keystore
  --key-alias ALIAS    Signing key alias inside the keystore
  -v, --verbose        Pass verbose output to the Tauri CLI
  -h, --help           Show this help

Environment overrides:
  ANDROID_HOME / ANDROID_SDK_ROOT, NDK_HOME / ANDROID_NDK_HOME, JAVA_HOME
  ANDROID_KEYSTORE_PATH, ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_ALIAS, ANDROID_KEY_PASSWORD
EOF
}

die() {
    printf '\nBuild failed: %s\n' "$*" >&2
    exit 1
}

while [ $# -gt 0 ]; do
    case "$1" in
        --targets)
            [ $# -ge 2 ] || die "--targets requires a value"
            TARGETS_ARG="$2"
            shift 2
            ;;
        --targets=*)
            TARGETS_ARG="${1#*=}"
            shift
            ;;
        --split-per-abi)
            SPLIT_PER_ABI=1
            shift
            ;;
        --aab)
            BUILD_AAB=1
            shift
            ;;
        --keystore)
            [ $# -ge 2 ] || die "--keystore requires a path"
            KEYSTORE_ARG="$2"
            shift 2
            ;;
        --keystore=*)
            KEYSTORE_ARG="${1#*=}"
            shift
            ;;
        --key-alias)
            [ $# -ge 2 ] || die "--key-alias requires a value"
            ALIAS_ARG="$2"
            shift 2
            ;;
        --key-alias=*)
            ALIAS_ARG="${1#*=}"
            shift
            ;;
        -v|--verbose)
            VERBOSE=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            die "Unknown option: $1 (run with --help for usage)"
            ;;
    esac
done

parse_targets() {
    if [ -z "$TARGETS_ARG" ]; then
        TARGETS="$ALL_TARGETS"
        return
    fi
    local raw="${TARGETS_ARG// /}"
    local old_ifs="$IFS"
    IFS=','
    TARGETS=""
    for item in $raw; do
        case "$item" in
            aarch64|armv7|i686|x86_64) ;;
            *) IFS="$old_ifs"; die "Unknown target '$item'. Valid targets: aarch64, armv7, i686, x86_64" ;;
        esac
        case " $TARGETS " in
            *" $item "*) ;;
            *) TARGETS="${TARGETS:+$TARGETS }$item" ;;
        esac
    done
    IFS="$old_ifs"
    [ -n "$TARGETS" ] || die "No targets specified"
}

target_rust_name() {
    case "$1" in
        aarch64) printf 'aarch64-linux-android\n' ;;
        armv7) printf 'armv7-linux-androideabi\n' ;;
        i686) printf 'i686-linux-android\n' ;;
        x86_64) printf 'x86_64-linux-android\n' ;;
    esac
}

find_cargo() {
    if command -v cargo >/dev/null 2>&1; then
        command -v cargo
        return 0
    fi
    if [ -x "$HOME/.cargo/bin/cargo" ]; then
        printf '%s\n' "$HOME/.cargo/bin/cargo"
        return 0
    fi
    return 1
}

detect_android_sdk() {
    local candidate
    for candidate in "${ANDROID_HOME:-}" "${ANDROID_SDK_ROOT:-}"; do
        if [ -n "$candidate" ] && [ -d "$candidate" ]; then
            printf '%s\n' "$candidate"
            return 0
        fi
    done
    if [ -f "$ANDROID_DIR/local.properties" ]; then
        candidate="$(awk -F= '/^sdk\.dir=/{print substr($0, 9); exit}' "$ANDROID_DIR/local.properties" 2>/dev/null || true)"
        candidate="${candidate//\\:/:}"
        candidate="${candidate//\\\\/\\}"
        if [ -n "$candidate" ] && [ -d "$candidate" ]; then
            printf '%s\n' "$candidate"
            return 0
        fi
    fi
    for candidate in \
        "$HOME/Library/Android/sdk" \
        "$HOME/Android/Sdk" \
        "$HOME/Android/sdk" \
        "/opt/android-sdk" \
        "/usr/lib/android-sdk"; do
        if [ -d "$candidate" ]; then
            printf '%s\n' "$candidate"
            return 0
        fi
    done
    return 1
}

detect_ndk() {
    local sdk="$1" candidate version
    for candidate in "${NDK_HOME:-}" "${ANDROID_NDK_HOME:-}"; do
        if [ -n "$candidate" ] && [ -d "$candidate" ]; then
            printf '%s\n' "$candidate"
            return 0
        fi
    done
    if [ -d "$sdk/ndk" ]; then
        version="$(ls -1 "$sdk/ndk" 2>/dev/null | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1 || true)"
        if [ -n "$version" ] && [ -d "$sdk/ndk/$version" ]; then
            printf '%s\n' "$sdk/ndk/$version"
            return 0
        fi
    fi
    if [ -d "$sdk/ndk-bundle" ]; then
        printf '%s\n' "$sdk/ndk-bundle"
        return 0
    fi
    return 1
}

detect_java_home() {
    local candidate java_path
    if [ -n "${JAVA_HOME:-}" ] && [ -d "$JAVA_HOME" ]; then
        printf '%s\n' "$JAVA_HOME"
        return 0
    fi
    for candidate in \
        "/Applications/Android Studio.app/Contents/jbr/Contents/Home" \
        "$HOME/android-studio/jbr" \
        "/opt/android-studio/jbr" \
        "/usr/lib/jvm/default-java"; do
        if [ -x "$candidate/bin/java" ]; then
            printf '%s\n' "$candidate"
            return 0
        fi
    done
    if command -v java >/dev/null 2>&1; then
        java_path="$(command -v java)"
        candidate="$(cd "$(dirname "$java_path")/.." 2>/dev/null && pwd || true)"
        if [ -n "$candidate" ] && [ -x "$candidate/bin/java" ]; then
            printf '%s\n' "$candidate"
            return 0
        fi
    fi
    return 0
}

resolve_path() {
    local value="$1"
    case "$value" in
        "~/"*) value="$HOME/${value#\~/}" ;;
    esac
    case "$value" in
        /*) printf '%s\n' "$value" ;;
        *) printf '%s\n' "$PWD/$value" ;;
    esac
}

prop_get() {
    local file="$1" key="$2"
    [ -f "$file" ] || return 0
    awk -v key="$key" 'index($0, key "=") == 1 { print substr($0, length(key) + 2); exit }' "$file"
}

generate_password() {
    if command -v openssl >/dev/null 2>&1; then
        openssl rand -hex 24
    else
        LC_ALL=C od -An -N24 -tx1 /dev/urandom | tr -d ' \n'
    fi
}

ensure_android_project() {
    if [ ! -d "$ANDROID_DIR" ]; then
        echo "Android project is missing; generating src-tauri/gen/android ..."
        "$CARGO" tauri android init --ci
    fi
    [ -d "$ANDROID_DIR" ] || die "Failed to locate src-tauri/gen/android after initialization."
}

ensure_rust_targets() {
    local rustup target installed missing
    if ! command -v rustup >/dev/null 2>&1; then
        if [ -x "$HOME/.cargo/bin/rustup" ]; then
            rustup="$HOME/.cargo/bin/rustup"
        else
            echo "Warning: rustup was not found; skipping Rust Android target check."
            return 0
        fi
    else
        rustup="$(command -v rustup)"
    fi
    installed="$("$rustup" target list --installed)"
    missing=""
    for target in $TARGETS; do
        rust_name="$(target_rust_name "$target")"
        if ! printf '%s\n' "$installed" | grep -qx "$rust_name"; then
            missing="${missing:+$missing }$rust_name"
        fi
    done
    if [ -n "$missing" ]; then
        echo "Installing missing Rust targets: $missing"
        # shellcheck disable=SC2086
        "$rustup" target add $missing
    fi
}

sync_android_icons() {
    [ -d "$ANDROID_ICONS" ] || die "Missing Android icon resources at $ANDROID_ICONS"
    [ -d "$ANDROID_RES" ] || die "Missing Android resource directory at $ANDROID_RES"
    local rel source destination count=0
    while IFS= read -r rel; do
        [ -n "$rel" ] || continue
        source="$ANDROID_ICONS/$rel"
        destination="$ANDROID_RES/$rel"
        mkdir -p "$(dirname "$destination")"
        if [ ! -f "$destination" ] || ! cmp -s "$source" "$destination"; then
            cp -f "$source" "$destination"
            count=$((count + 1))
        fi
    done < <(cd "$ANDROID_ICONS" && find . -type f | sed 's#^\./##' | sort)
    echo "Synced Android launcher icons ($count updated)."
}

ensure_keystore() {
    mkdir -p "$KEYSTORE_DIR"
    chmod 700 "$KEYSTORE_DIR" 2>/dev/null || true

    local existing_alias existing_password existing_key_password existing_record
    existing_alias="$(prop_get "$CREDENTIALS_FILE" keyAlias)"
    existing_password="$(prop_get "$CREDENTIALS_FILE" password)"
    existing_key_password="$(prop_get "$CREDENTIALS_FILE" keyPassword)"
    existing_record="$(prop_get "$CREDENTIALS_FILE" keystoreFile)"

    local keystore_path=""
    if [ -n "$KEYSTORE_ARG" ]; then
        keystore_path="$(resolve_path "$KEYSTORE_ARG")"
    elif [ -n "${ANDROID_KEYSTORE_PATH:-}" ]; then
        keystore_path="$(resolve_path "${ANDROID_KEYSTORE_PATH}")"
    elif [ -n "$existing_record" ]; then
        case "$existing_record" in
            /*) keystore_path="$existing_record" ;;
            *) keystore_path="$ROOT/$existing_record" ;;
        esac
        if [ ! -f "$keystore_path" ] && [ -f "$DEFAULT_KEYSTORE" ]; then
            keystore_path="$DEFAULT_KEYSTORE"
        fi
    else
        keystore_path="$DEFAULT_KEYSTORE"
    fi

    local alias="${ALIAS_ARG:-${ANDROID_KEY_ALIAS:-${existing_alias:-supertodo}}}"
    local password="${ANDROID_KEYSTORE_PASSWORD:-$existing_password}"
    local key_password="${ANDROID_KEY_PASSWORD:-${existing_key_password:-$password}}"

    if [ -f "$keystore_path" ]; then
        if [ -z "$password" ]; then
            die "A signing keystore already exists at $keystore_path, but its password is unknown.
Set ANDROID_KEYSTORE_PASSWORD (and optionally ANDROID_KEY_ALIAS / ANDROID_KEY_PASSWORD)."
        fi
        [ -n "$key_password" ] || key_password="$password"
    else
        if [ -z "$password" ]; then
            password="$(generate_password)"
        fi
        key_password="$password"
        local keytool_path
        keytool_path="$(command -v keytool 2>/dev/null || true)"
        if [ -z "$keytool_path" ] && [ -n "${JAVA_HOME:-}" ] && [ -x "$JAVA_HOME/bin/keytool" ]; then
            keytool_path="$JAVA_HOME/bin/keytool"
        fi
        [ -n "$keytool_path" ] || die "keytool was not found. Install a JDK (17+) and make sure JAVA_HOME or keytool is on PATH."
        mkdir -p "$(dirname "$keystore_path")"
        "$keytool_path" -genkeypair -v \
            -keystore "$keystore_path" \
            -storetype PKCS12 \
            -alias "$alias" \
            -keyalg RSA \
            -keysize 2048 \
            -validity 10000 \
            -storepass "$password" \
            -keypass "$password" \
            -dname "CN=Super Todo, OU=Super Todo, O=Super Todo, L=Local, ST=Local, C=US" \
            -noprompt
    fi

    local keystore_record="$keystore_path"
    case "$keystore_record" in
        "$ROOT"/*) keystore_record="${keystore_record#"$ROOT"/}" ;;
    esac
    (
        umask 077
        {
            echo "# Generated by scripts/build-android-release.sh; do not commit."
            echo "keystoreFile=$keystore_record"
            echo "keyAlias=$alias"
            echo "password=$password"
            echo "keyPassword=$key_password"
        } > "$CREDENTIALS_FILE"
    )
    chmod 600 "$CREDENTIALS_FILE" 2>/dev/null || true

    local store_file_value
    if [ "$keystore_path" = "$DEFAULT_KEYSTORE" ]; then
        store_file_value="../../android-keystore/super-todo-release.jks"
    else
        store_file_value="$keystore_path"
    fi
    (
        umask 077
        {
            echo "# Generated by scripts/build-android-release.sh; do not commit."
            echo "storeFile=$store_file_value"
            echo "keyAlias=$alias"
            echo "password=$password"
            echo "keyPassword=$key_password"
        } > "$GRADLE_KEYSTORE_PROPERTIES"
    )
    chmod 600 "$GRADLE_KEYSTORE_PROPERTIES" 2>/dev/null || true
    echo "Using signing keystore: $keystore_path"
}

patch_gradle_signing() {
    local gradle_file="$ANDROID_DIR/app/build.gradle.kts"
    local stripped="${gradle_file}.stripped.$$"
    local patched="${gradle_file}.patched.$$"
    [ -f "$gradle_file" ] || die "Missing Gradle script at $gradle_file"

    awk -v start="$SIGN_START" -v end="$SIGN_END" '
        index($0, start) { skipping = 1; next }
        skipping { if (index($0, end)) skipping = 0; next }
        { print }
    ' "$gradle_file" > "$stripped"

    grep -q '^android {$' "$stripped" || { rm -f "$stripped"; die "Unexpected build.gradle.kts: android block not found"; }
    grep -q '^    buildTypes {$' "$stripped" || { rm -f "$stripped"; die "Unexpected build.gradle.kts: buildTypes block not found"; }
    [ "$(grep -c 'getByName("release") {' "$stripped")" -eq 1 ] || { rm -f "$stripped"; die "Unexpected build.gradle.kts: release buildType not found uniquely"; }

    while IFS= read -r line || [ -n "$line" ]; do
        if [ "$line" = "android {" ]; then
            printf '%s\n' "$SIGN_START"
            printf '%s\n' 'val superTodoKeystorePropertiesFile = rootProject.file("keystore.properties")'
            printf '%s\n' 'val superTodoKeystoreProperties = Properties().apply {'
            printf '%s\n' '    if (superTodoKeystorePropertiesFile.exists()) {'
            printf '%s\n' '        superTodoKeystorePropertiesFile.inputStream().use { load(it) }'
            printf '%s\n' '    }'
            printf '%s\n' '}'
            printf '%s\n' 'val hasSuperTodoReleaseKeystore = superTodoKeystorePropertiesFile.exists()'
            printf '%s\n' "$SIGN_END"
        fi
        if [ "$line" = "    buildTypes {" ]; then
            printf '%s\n' "    $SIGN_START"
            printf '%s\n' '    signingConfigs {'
            printf '%s\n' '        if (hasSuperTodoReleaseKeystore) {'
            printf '%s\n' '            create("release") {'
            printf '%s\n' '                keyAlias = superTodoKeystoreProperties.getProperty("keyAlias")'
            printf '%s\n' '                keyPassword = superTodoKeystoreProperties.getProperty("keyPassword")'
            printf '%s\n' '                    ?: superTodoKeystoreProperties.getProperty("password")'
            printf '%s\n' '                storeFile = rootProject.file(superTodoKeystoreProperties.getProperty("storeFile"))'
            printf '%s\n' '                storePassword = superTodoKeystoreProperties.getProperty("password")'
            printf '%s\n' '                // Keep v1+v2+v3 signatures: some OEM installers and older'
            printf '%s\n' '                // Android versions reject v2-only APKs with a missing packageInfo error.'
            printf '%s\n' '                enableV1Signing = true'
            printf '%s\n' '                enableV2Signing = true'
            printf '%s\n' '                enableV3Signing = true'
            printf '%s\n' '            }'
            printf '%s\n' '        }'
            printf '%s\n' '    }'
            printf '%s\n' "    $SIGN_END"
        fi
        printf '%s\n' "$line"
        case "$line" in
            '        getByName("release") {'*)
                printf '%s\n' "            $SIGN_START"
                printf '%s\n' '            if (hasSuperTodoReleaseKeystore) {'
                printf '%s\n' '                signingConfig = signingConfigs.getByName("release")'
                printf '%s\n' '            }'
                printf '%s\n' "            $SIGN_END"
                ;;
        esac
    done < "$stripped" > "$patched"

    mv "$patched" "$gradle_file"
    rm -f "$stripped"
}

build_apk() {
    local args=(tauri android build --apk)
    if [ "$BUILD_AAB" -eq 1 ]; then
        args+=(--aab)
    fi
    if [ "$SPLIT_PER_ABI" -eq 1 ]; then
        args+=(--split-per-abi)
    fi
    local count=0 target
    for target in $TARGETS; do
        count=$((count + 1))
    done
    if [ "$count" -lt 4 ]; then
        args+=(--target)
        for target in $TARGETS; do
            args+=("$target")
        done
    fi
    if [ "$VERBOSE" -eq 1 ]; then
        args+=(-v)
    fi
    "$CARGO" "${args[@]}"
}

report_apks() {
    local sdk="$1"
    local apk_root="$ANDROID_DIR/app/build/outputs/apk"
    if [ ! -d "$apk_root" ]; then
        echo "Build finished, but no APK output directory was found at $apk_root"
        return
    fi
    local release_apks
    release_apks="$(find "$apk_root" -type f -name '*.apk' -path '*/release/*' -print 2>/dev/null || true)"
    if [ -z "$release_apks" ]; then
        release_apks="$(find "$apk_root" -type f -name '*.apk' -print 2>/dev/null || true)"
    fi
    if [ -z "$release_apks" ]; then
        echo "Build finished, but no APK was produced."
        return
    fi
    echo ""
    echo "Release APK output:"
    local apk first_apk=""
    while IFS= read -r apk; do
        [ -n "$apk" ] || continue
        [ -n "$first_apk" ] || first_apk="$apk"
        printf '  %s (%s bytes)\n' "$apk" "$(wc -c < "$apk" | tr -d ' ')"
    done <<EOF
$release_apks
EOF

    local version apksigner_path=""
    version="$(ls -1 "$sdk/build-tools" 2>/dev/null | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1 || true)"
    if [ -n "$version" ] && [ -x "$sdk/build-tools/$version/apksigner" ]; then
        apksigner_path="$sdk/build-tools/$version/apksigner"
    fi
    if [ -z "$apksigner_path" ]; then
        echo "apksigner was not found; skipping signature verification."
        return
    fi
    "$apksigner_path" verify --print-certs "$first_apk" || echo "Warning: apksigner verification failed."
}

parse_targets

CARGO="$(find_cargo || true)"
[ -n "$CARGO" ] || die "Rust/Cargo was not found. Install Rust from https://rustup.rs and reopen the terminal."
if ! "$CARGO" tauri --version >/dev/null 2>&1; then
    die "Tauri CLI was not found. Install it with:
  cargo install tauri-cli --version '^2' --locked"
fi

SDK="$(detect_android_sdk || true)"
[ -n "$SDK" ] || die "Android SDK was not found. Set ANDROID_HOME (or ANDROID_SDK_ROOT) to your Android SDK directory."
NDK="$(detect_ndk "$SDK" || true)"
JAVA_HOME_DETECTED="$(detect_java_home || true)"

echo "Android SDK: $SDK"
if [ -n "$NDK" ]; then
    echo "Android NDK: $NDK"
else
    echo "Warning: Android NDK was not found under the SDK; Tauri may fail to compile Rust targets."
fi
if [ -n "$JAVA_HOME_DETECTED" ]; then
    echo "Java home: $JAVA_HOME_DETECTED"
fi

export ANDROID_HOME="$SDK"
export ANDROID_SDK_ROOT="$SDK"
if [ -n "$NDK" ]; then
    export NDK_HOME="$NDK"
    export ANDROID_NDK_HOME="$NDK"
fi
if [ -n "$JAVA_HOME_DETECTED" ]; then
    export JAVA_HOME="$JAVA_HOME_DETECTED"
    export PATH="$JAVA_HOME/bin:$PATH"
fi
export PATH="$HOME/.cargo/bin:$PATH"

ensure_android_project
ensure_rust_targets
sync_android_icons
ensure_keystore
patch_gradle_signing
build_apk
report_apks "$SDK"
