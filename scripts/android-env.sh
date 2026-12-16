#!/usr/bin/env bash
# Environment for `cargo build --target aarch64-linux-android|x86_64-linux-android` with the NDK's clang as C
# compiler and linker. Source it:  . scripts/android-env.sh
#
# ANDROID_HOME (default: ANDROID_SDK_ROOT, else the Android Studio location), ANDROID_NDK_HOME (default: newest NDK
# below the SDK), TMF_ANDROID_API (minSdk, default 28: the NDK zlib has uncompress2 from API 28, used by ForeverValidator).
# 16 KB page alignment (-z max-page-size=16384) is required for Android 15+ devices with 16 KB pages.

if [ -z "${ANDROID_HOME:-}" ]; then
    if [ -n "${ANDROID_SDK_ROOT:-}" ]; then ANDROID_HOME="$ANDROID_SDK_ROOT"
    elif [ -n "${LOCALAPPDATA:-}" ]; then ANDROID_HOME="$LOCALAPPDATA/Android/Sdk"
    elif [ "$(uname -s)" = Darwin ]; then ANDROID_HOME="$HOME/Library/Android/sdk"
    else ANDROID_HOME="$HOME/Android/Sdk"; fi
fi
if [ -z "${ANDROID_NDK_HOME:-}" ]; then
    ANDROID_NDK_HOME="$(ls -d "$ANDROID_HOME"/ndk/* 2>/dev/null | sort -V | tail -n1)"
fi
: "${TMF_ANDROID_API:=28}"
export ANDROID_HOME ANDROID_NDK_HOME TMF_ANDROID_API

case "$(uname -s)" in
    MINGW*|MSYS*|CYGWIN*) host=windows-x86_64; exe=.exe ;;
    Darwin) host=darwin-x86_64; exe= ;;
    *) host=linux-x86_64; exe= ;;
esac
ndk_bin="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$host/bin"
[ -x "$ndk_bin/clang$exe" ] || echo "android-env: no NDK clang in $ndk_bin" >&2

for triple in aarch64-linux-android x86_64-linux-android; do
    var="$(echo "$triple" | tr 'a-z-' 'A-Z_')"
    low="$(echo "$triple" | tr '-' '_')"
    export "CC_$low=$ndk_bin/clang$exe"
    export "CXX_$low=$ndk_bin/clang++$exe"
    export "AR_$low=$ndk_bin/llvm-ar$exe"
    export "CFLAGS_$low=--target=$triple$TMF_ANDROID_API"
    export "CXXFLAGS_$low=--target=$triple$TMF_ANDROID_API"
    export "CARGO_TARGET_${var}_LINKER=$ndk_bin/clang$exe"
    export "CARGO_TARGET_${var}_RUSTFLAGS=-C link-arg=--target=$triple$TMF_ANDROID_API -C link-arg=-Wl,-z,max-page-size=16384"
done
