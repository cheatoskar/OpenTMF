#!/usr/bin/env bash
# Builds the Android APK (debug signature) without Gradle: cargo for each ABI, aapt2 for the manifest,
# Python's zipfile for the native libraries, zipalign and apksigner from the SDK build-tools.
# The only Java code is one NativeActivity subclass (crates/tmf-android/java, keeps intents for "Open with"):
# javac and d8 build classes.dex directly, Gradle would only add an AGP/download dependency.
#
# Usage (Git Bash or Linux):  bash scripts/build-apk.sh [--abi arm64-v8a|x86_64]... [--out DIR] [--name FILE.apk]
#                             [--release [--unsigned]] [--icon PNG] [--label NAME]
# --release: no debuggable flag; signs with TMF_KEYSTORE (required), password from TMF_KEYSTORE_PASS_FILE,
#            and key alias TMF_KEY_ALIAS (both required).
# --unsigned: with --release, stops before the signature, for a build on a computer without the key.
#            Without --release the APK is debuggable and signed with the SDK debug key.
# --icon: launcher icon for a private build (square PNG, e.g. extracted from the player's own game install);
#         never commit such an image. Without it the APK uses assets/brand/opentmf-icon-192.png.
# --label: launcher name override.
# Needs: the SDK (ANDROID_HOME) with build-tools (d8), a platform and the NDK; a JDK (javac);
#        libfv_shim.so per ABI in $TMF_FV_ANDROID/<abi>/dist (scripts/build-fv-android.ps1);
#        OpenSSL per ABI in $TMF_ANDROID_DEPS/<abi> (scripts/build-openssl-android.sh; native-tls in tmf-tmx).
# Env: OPENTMF_LIST ("name#key" of the public server list, built in), CARGO_TARGET_DIR (default <repo>/target/android), CARGO_BUILD_JOBS (default 2),
#      TMF_FV_ANDROID (default <data dir>/tmnf-fv-build/android), TMF_ANDROID_DEPS (default <data dir>/tmnf-android-deps),
#      <data dir> = $LOCALAPPDATA on Windows, else ${XDG_DATA_HOME:-~/.local/share}.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(dirname "$here")"
abis=()
out=""
name=""
release=0
unsigned=0
icon=""
label=""
while [ $# -gt 0 ]; do
    case "$1" in
        --abi) abis+=("${2:?}"); shift ;;
        --out) out="${2:?}"; shift ;;
        --name) name="${2:?}"; shift ;;
        --release) release=1 ;;
        --unsigned) unsigned=1 ;;
        --icon) icon="${2:?}"; shift ;;
        --label) label="${2:?}"; shift ;;
        -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d;s/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done
[ ${#abis[@]} -gt 0 ] || abis=(arm64-v8a x86_64)

if [ "$release" = 1 ] && [ "$unsigned" = 0 ]; then
    : "${TMF_KEYSTORE:?--release needs TMF_KEYSTORE}"
    : "${TMF_KEYSTORE_PASS_FILE:?--release needs TMF_KEYSTORE_PASS_FILE}"
    : "${TMF_KEY_ALIAS:?--release needs TMF_KEY_ALIAS}"
fi

. "$here/android-env.sh"
data_dir="${LOCALAPPDATA:-${XDG_DATA_HOME:-$HOME/.local/share}}"
: "${CARGO_TARGET_DIR:=$repo/target/android}"
: "${CARGO_BUILD_JOBS:=2}"
: "${TMF_FV_ANDROID:=$data_dir/tmnf-fv-build/android}"
: "${TMF_ANDROID_DEPS:=$data_dir/tmnf-android-deps}"
[ -n "$out" ] || out="$CARGO_TARGET_DIR/apk-out"
export CARGO_TARGET_DIR CARGO_BUILD_JOBS
export OPENSSL_STATIC=1

bt="$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -n1)"
platform="$(ls -d "$ANDROID_HOME"/platforms/android-* | sort -V | tail -n1)"
strip="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$host/bin/llvm-strip$exe"
work="$CARGO_TARGET_DIR/apk"
# Paths as the compiler writes them.
native() { if command -v cygpath > /dev/null; then cygpath -w "$1"; else echo "$1"; fi; }
rm -rf "$work"
mkdir -p "$work/lib" "$out"
. "$here/release/list-check.sh"
list_warning
for abi in "${abis[@]}"; do python -I "$here/release/fv_abi.py" "$TMF_FV_ANDROID/$abi/dist/libfv_shim.so"; done

for abi in "${abis[@]}"; do
    case "$abi" in
        arm64-v8a) triple=aarch64-linux-android ;;
        x86_64) triple=x86_64-linux-android ;;
        *) echo "unsupported ABI: $abi" >&2; exit 2 ;;
    esac
    var="$(echo "$triple" | tr 'a-z-' 'A-Z_')"
    export "${var}_OPENSSL_DIR=$TMF_ANDROID_DEPS/$abi"
    # The flags of android-env.sh, and without the folders of this computer in the messages of a panic.
    flags="CARGO_TARGET_${var}_RUSTFLAGS"
    export CARGO_ENCODED_RUSTFLAGS="$(printf '%s' "${!flags}" | sed 's/-C /-C/g; s/ /\x1f/g')$(printf -- \
        '\x1f--remap-path-prefix=%s=src\x1f--remap-path-prefix=%s=cargo\x1f--remap-path-prefix=%s=rustup' \
        "$(native "$repo")" "$(native "${CARGO_HOME:-$HOME/.cargo}")" "$(native "${RUSTUP_HOME:-$HOME/.rustup}")")"
    TMF_FV_DIST="$TMF_FV_ANDROID/$abi/dist" cargo build --release -p tmf-android --target "$triple"
    mkdir -p "$work/lib/$abi"
    "$strip" --strip-debug -o "$work/lib/$abi/libtmf_android.so" "$CARGO_TARGET_DIR/$triple/release/libtmf_android.so"
    list_embedded "$work/lib/$abi/libtmf_android.so"
    "$strip" --strip-debug -o "$work/lib/$abi/libfv_shim.so" "$TMF_FV_ANDROID/$abi/dist/libfv_shim.so"
    if grep -aoiE '([A-Z]:[\\/]+Users|/home|/Users)[\\/]+[^\\/<>|"]+[\\/]' "$work/lib/$abi"/*.so | grep -viE '[\\/](x+|user|name|public|default)[\\/]$' | sort | uniq -c | grep .; then
        [ "$release" = 0 ] || { echo "folders of a user in the libraries; no release APK" >&2; exit 1; }
    fi
done

manifest="$repo/crates/tmf-android/AndroidManifest.xml"
res_args=()
# Default: the OpenTMF icon from the repo (192 px = xxxhdpi launcher size).
[ -z "$icon" ] && icon="$repo/assets/brand/opentmf-icon-192.png"
if [ -n "$icon" ]; then
    mkdir -p "$work/res/mipmap-xxxhdpi"
    cp "$icon" "$work/res/mipmap-xxxhdpi/ic_launcher.png"
    "$bt/aapt2$exe" compile --dir "$work/res" -o "$work/res.zip"
    res_args=(-R "$work/res.zip")
    sed 's|<application|<application android:icon="@mipmap/ic_launcher"|' "$manifest" > "$work/AndroidManifest.xml"
    manifest="$work/AndroidManifest.xml"
fi
if [ -n "$label" ]; then
    sed "s|android:label=\"[^\"]*\"|android:label=\"$label\"|" "$manifest" > "$work/AndroidManifest.label.xml"
    manifest="$work/AndroidManifest.label.xml"
fi
# One version for the app and its update check: the manifest's name would stay behind.
version="$(sed -n 's/^version = "\(.*\)"/\1/p' "$repo/crates/tmf-android/Cargo.toml" | head -n1)"
debug_args=(--debug-mode)
[ "$release" = 1 ] && debug_args=()
"$bt/aapt2$exe" link --manifest "$manifest" -I "$platform/android.jar" ${res_args[@]+"${res_args[@]}"} \
    --version-name "$version" --replace-version --min-sdk-version "$TMF_ANDROID_API" --target-sdk-version "${platform##*android-}" ${debug_args[@]+"${debug_args[@]}"} \
    -o "$work/base.apk"
mkdir -p "$work/classes" "$work/dex"
javac --release 11 -nowarn -classpath "$platform/android.jar" -d "$work/classes" \
    $(find "$repo/crates/tmf-android/java" -name '*.java')
d8="$bt/d8"
[ -f "$d8.bat" ] && d8="$d8.bat"
"$d8" --release --min-api "$TMF_ANDROID_API" --lib "$platform/android.jar" --output "$work/dex" \
    $(find "$work/classes" -name '*.class')
python -I - "$work/base.apk" "$work/lib" "$work/dex/classes.dex" <<'EOF'
import os, sys, zipfile
apk, lib, dex = sys.argv[1], sys.argv[2], sys.argv[3]
with zipfile.ZipFile(apk, "a", zipfile.ZIP_DEFLATED) as z:
    z.write(dex, "classes.dex")
    for root, _, files in os.walk(lib):
        for f in sorted(files):
            full = os.path.join(root, f)
            z.write(full, "lib/" + os.path.relpath(full, lib).replace(os.sep, "/"))
EOF
"$bt/zipalign$exe" -f -P 16 4 "$work/base.apk" "$work/aligned.apk"

if [ "$release$unsigned" = 11 ]; then
    cp "$work/aligned.apk" "$out/${name:-opentmf-unsigned.apk}"
    ls -l "$out/${name:-opentmf-unsigned.apk}"
    exit 0
fi
apksigner="$bt/apksigner"
[ -f "$apksigner.bat" ] && apksigner="$apksigner.bat"
if [ "$release" = 1 ]; then
    [ -n "$name" ] || name="opentmf.apk"
    "$apksigner" sign --ks "$TMF_KEYSTORE" --ks-key-alias "$TMF_KEY_ALIAS" \
        --ks-pass "file:$TMF_KEYSTORE_PASS_FILE" \
        --out "$out/$name" "$work/aligned.apk"
else
    keystore="${ANDROID_USER_HOME:-$HOME/.android}/debug.keystore"
    if [ ! -f "$keystore" ]; then
        mkdir -p "$(dirname "$keystore")"
        keytool -genkeypair -keystore "$keystore" -storepass android -keypass android -alias androiddebugkey \
            -keyalg RSA -keysize 2048 -validity 10000 -dname "CN=Android Debug,O=Android,C=US"
    fi
    [ -n "$name" ] || name="opentmf-debug.apk"
    "$apksigner" sign --ks "$keystore" --ks-pass pass:android --key-pass pass:android --out "$out/$name" "$work/aligned.apk"
fi
"$apksigner" verify "$out/$name"
ls -l "$out/$name"
