#!/usr/bin/env bash
# Builds a static, position-independent OpenSSL libcrypto for Android (arm64-v8a, x86_64), the one
# dependency of ForeverValidator that the NDK does not ship (zlib comes with the NDK sysroot).
#
# Runs on Linux (also WSL2). With a Linux NDK its clang is used; otherwise (Windows NDK seen from WSL via
# /mnt/...) the host clang compiles against the NDK sysroot, which is the same on every host. Only a static
# archive is produced, so no Android linker is needed here.
#
# Usage:
#   bash scripts/build-openssl-android.sh --ndk <sdk>/ndk/<ver> --src openssl-3.6.3.tar.gz \
#        --out <deps> [--api 28] [--abi arm64-v8a|x86_64]... [--jobs N]
# Result: <out>/<abi>/lib/libcrypto.a and <out>/<abi>/include/openssl/*.h

set -euo pipefail

ndk=""
src=""
out=""
api=28
abis=()
jobs="$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)"

while [ $# -gt 0 ]; do
    case "$1" in
        --ndk) ndk="${2:?}"; shift ;;
        --src) src="${2:?}"; shift ;;
        --out) out="${2:?}"; shift ;;
        --api) api="${2:?}"; shift ;;
        --abi) abis+=("${2:?}"); shift ;;
        --jobs) jobs="${2:?}"; shift ;;
        -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d;s/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done
[ ${#abis[@]} -gt 0 ] || abis=(arm64-v8a x86_64)
[ -n "$ndk" ] && [ -n "$src" ] && [ -n "$out" ] || { echo "--ndk, --src and --out are required" >&2; exit 2; }

prebuilt="$(find "$ndk/toolchains/llvm/prebuilt" -mindepth 1 -maxdepth 1 -type d | head -n1)"
sysroot="$prebuilt/sysroot"
[ -d "$sysroot/usr/include" ] || { echo "no NDK sysroot below $ndk" >&2; exit 1; }
if [ -x "$prebuilt/bin/clang" ]; then
    clang="$prebuilt/bin/clang"; ar="$prebuilt/bin/llvm-ar"; ranlib="$prebuilt/bin/llvm-ranlib"
else
    clang="$(command -v clang)"; ar="$(command -v llvm-ar)"; ranlib="$(command -v llvm-ranlib)"
fi

for abi in "${abis[@]}"; do
    case "$abi" in
        arm64-v8a) triple=aarch64-linux-android; target=linux-aarch64 ;;
        x86_64) triple=x86_64-linux-android; target=linux-x86_64 ;;
        *) echo "unsupported ABI: $abi" >&2; exit 2 ;;
    esac
    work="$out/build/openssl-$abi"
    prefix="$out/$abi"
    rm -rf "$work"
    mkdir -p "$work" "$prefix"
    tar -xzf "$src" -C "$work" --strip-components=1
    (
        cd "$work"
        # no-asm: the C code is all that is portable across both ABIs and every host clang; FV only needs
        # Blowfish, the EVP digests and HMAC, whose speed is irrelevant next to pack decoding.
        CC="$clang --target=$triple$api --sysroot=$sysroot" AR="$ar" RANLIB="$ranlib" \
            ./Configure "$target" no-asm no-shared no-module no-dso no-engine no-tests no-apps no-docs \
            no-ui-console no-afalgeng no-secure-memory -fPIC \
            --prefix="$prefix" --libdir=lib
        make -j"$jobs" build_libs >/dev/null
        make install_dev >/dev/null
    )
    echo "Done: $prefix/lib/libcrypto.a"
done
