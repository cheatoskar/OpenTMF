#!/usr/bin/env bash
# Cross-compiles ForeverValidator (lean, CPU only) plus cpp/fv_shim for aarch64-unknown-linux-gnu.
# Counterpart of scripts/build-fv.sh for ARM64 verification under QEMU (or real ARM64 Linux).
#
# Result (point TMF_FV_DIST here when building Rust for aarch64-unknown-linux-gnu):
#   $TMF_FV_DIST/libfv_shim.so, fv_shim.h
#
# Assumptions:
#   - Cross-compiler: aarch64-linux-gnu-gcc / aarch64-linux-gnu-g++ (override CC / CXX).
#   - Sysroot with aarch64 static -fPIC zlib and OpenSSL (libz.a, libcrypto.a, headers) in
#     $TMF_ARM_SYSROOT (default: $HOME/tmnf-arm/sysroot). Static -fPIC avoids runtime .so
#     dependencies on OpenSSL/zlib under qemu-aarch64 -L /usr/aarch64-linux-gnu.
#   - FV_SOURCE_DIR: ForeverValidator source tree (read only), required unless --fetch is given.
#   - -ffp-contract=off is mandatory on ARM64 to prevent FMA contraction (fmadd/fmsub).
#
# Usage:
#   FV_SOURCE_DIR=/path/to/forevervalidator bash scripts/build-fv-aarch64.sh [--clean] [--target fv_shim|<cmake target>]
#                                                                            [--jobs N] [--fetch] [--dry-run]
#                                                                            [--sysroot DIR]
# Environment: FV_SOURCE_DIR, FV_REF, FV_GIT_URL, TMF_ARM_SYSROOT, TMF_FV_DIST, TMF_FV_BUILD_DIR,
#              CC, CXX, CMAKE_GENERATOR

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(dirname "$here")"
shim_src="$repo/cpp/fv_shim"

target="fv_shim"
clean=0
dry=0
fetch=0
jobs=""
sysroot="${TMF_ARM_SYSROOT:-$HOME/tmnf-arm/sysroot}"

while [ $# -gt 0 ]; do
    case "$1" in
        --clean) clean=1 ;;
        --dry-run) dry=1 ;;
        --fetch) fetch=1 ;;
        --target) target="${2:?--target needs a value}"; shift ;;
        --jobs) jobs="${2:?--jobs needs a value}"; shift ;;
        --sysroot) sysroot="${2:?--sysroot needs a value}"; shift ;;
        -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d;s/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done

data_home="${XDG_DATA_HOME:-$HOME/.local/share}"
cache_home="${XDG_CACHE_HOME:-$HOME/.cache}"
dist="${TMF_FV_DIST:-$data_home/tmnf-rust/fv-dist-aarch64}"
build="${TMF_FV_BUILD_DIR:-$cache_home/tmnf-rust/fv-build-aarch64}"
fv_source="${FV_SOURCE_DIR:-}"
fv_ref="${FV_REF:-6a51fdfb80872424d40abb3f57f55e1a13f635f1}"
fv_url="${FV_GIT_URL:-https://github.com/Skycrafter-dev/ForeverValidator.git}"
if [ -z "$jobs" ]; then
    jobs="$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)"
fi

cc="${CC:-aarch64-linux-gnu-gcc}"
cxx="${CXX:-aarch64-linux-gnu-g++}"

run() {
    echo ">> $*"
    if [ "$dry" -eq 0 ]; then "$@"; fi
}

need() { command -v "$1" >/dev/null 2>&1 || { echo "missing tool: $1" >&2; exit 1; }; }

if [ "$fetch" -eq 1 ] && [ -z "$fv_source" ]; then
    fv_source="$(dirname "$build")/fv-src"
    if [ "$dry" -eq 0 ]; then need git; fi
    have="$(git -C "$fv_source" rev-parse HEAD 2>/dev/null || true)"
    if [ "$have" != "$fv_ref" ]; then
        [ -d "$fv_source/.git" ] || { run mkdir -p "$fv_source"; run git -C "$fv_source" init -q; }
        run git -C "$fv_source" fetch -q --depth 1 "$fv_url" "$fv_ref"
        run git -C "$fv_source" checkout -q FETCH_HEAD
    fi
fi

if [ "$dry" -eq 0 ]; then
    need cmake
    need "$cc"
    need "$cxx"
    [ -n "$fv_source" ] && [ -f "$fv_source/CMakeLists.txt" ] || {
        echo "FV_SOURCE_DIR must point to a ForeverValidator source tree (got '$fv_source')" >&2
        exit 1
    }
    [ -f "$shim_src/CMakeLists.txt" ] || { echo "missing $shim_src/CMakeLists.txt" >&2; exit 1; }
    [ -f "$sysroot/lib/libcrypto.a" ] || {
        echo "missing aarch64 OpenSSL static library: $sysroot/lib/libcrypto.a (set TMF_ARM_SYSROOT or --sysroot)" >&2
        exit 1
    }
    [ -f "$sysroot/lib/libz.a" ] || {
        echo "missing aarch64 zlib static library: $sysroot/lib/libz.a (set TMF_ARM_SYSROOT or --sysroot)" >&2
        exit 1
    }
fi

patches=()
for p in "$repo"/cpp/fv_patches/*.patch; do [ -f "$p" ] && patches+=("$p"); done
fv_original="$fv_source"
patched_src=""
if [ "${#patches[@]}" -gt 0 ]; then
    patched_src="$build/fv-src"
    fv_source="$patched_src"
fi

sha256_of() {
    sha256sum "$@" | cut -d' ' -f1
}

apply_patches() {
    local head stamp p
    if [ "$dry" -eq 1 ]; then
        echo ">> copy $fv_original (without .git, build) to $patched_src and git apply: ${patches[*]}"
        return 0
    fi
    head="$(git -C "$fv_original" rev-parse HEAD 2>/dev/null || echo unknown)"
    stamp="$head;$(sha256_of "${patches[@]}" | tr '\n' ',')"
    if [ -f "$patched_src/.tmnf-patched" ] && [ "$(cat "$patched_src/.tmnf-patched")" = "$stamp" ]; then
        return 0
    fi
    echo "Patching ForeverValidator copy: $patched_src"
    rm -rf "$patched_src"
    mkdir -p "$patched_src"
    (cd "$fv_original" && tar --exclude=./.git --exclude=./build -cf - .) | (cd "$patched_src" && tar -xf -)
    for p in "${patches[@]}"; do
        git -C "$patched_src" apply --whitespace=nowarn "$p" ||
            git -C "$patched_src" apply --whitespace=nowarn --ignore-whitespace "$p" || {
            echo "patch does not apply: $p" >&2
            rm -rf "$patched_src"
            exit 1
        }
    done
    printf '%s\n' "$stamp" > "$patched_src/.tmnf-patched"
}

generator="${CMAKE_GENERATOR:-}"
if [ -z "$generator" ] && command -v ninja >/dev/null 2>&1; then generator="Ninja"; fi

# Isolate pkg-config to the cross sysroot so FindOpenSSL does not pick up host Libs.private (e.g. brotli/zstd).
export PKG_CONFIG_PATH=""
export PKG_CONFIG_LIBDIR="$sysroot/lib/pkgconfig"

cmake_args=(
    -S "$shim_src" -B "$build"
    -DCMAKE_BUILD_TYPE=Release
    -DCMAKE_SYSTEM_NAME=Linux
    -DCMAKE_SYSTEM_PROCESSOR=aarch64
    -DCMAKE_C_COMPILER="$cc"
    -DCMAKE_CXX_COMPILER="$cxx"
    -DCMAKE_FIND_ROOT_PATH="$sysroot"
    -DCMAKE_FIND_ROOT_PATH_MODE_PROGRAM=NEVER
    -DCMAKE_FIND_ROOT_PATH_MODE_LIBRARY=ONLY
    -DCMAKE_FIND_ROOT_PATH_MODE_INCLUDE=ONLY
    -DCMAKE_FIND_ROOT_PATH_MODE_PACKAGE=ONLY
    -DFV_SOURCE_DIR="$fv_source"
    "-DCMAKE_C_FLAGS=-ffp-contract=off -fPIC"
    "-DCMAKE_CXX_FLAGS=-ffp-contract=off -fPIC"
    -DCMAKE_POSITION_INDEPENDENT_CODE=ON
    -DOPENSSL_ROOT_DIR="$sysroot"
    -DOPENSSL_INCLUDE_DIR="$sysroot/include"
    -DOPENSSL_CRYPTO_LIBRARY="$sysroot/lib/libcrypto.a"
    -DOPENSSL_SSL_LIBRARY="$sysroot/lib/libssl.a"
    -DOPENSSL_USE_STATIC_LIBS=ON
    -DZLIB_ROOT="$sysroot"
    -DZLIB_INCLUDE_DIR="$sysroot/include"
    -DZLIB_LIBRARY="$sysroot/lib/libz.a"
    -DCMAKE_INSTALL_PREFIX="$dist"
)
[ -n "$generator" ] && cmake_args+=(-G "$generator")

if [ "$clean" -eq 1 ]; then run rm -rf "$build"; fi
run mkdir -p "$build" "$dist"
if [ -n "$patched_src" ]; then
    if [ "$dry" -eq 0 ] && [ -f "$build/CMakeCache.txt" ] &&
        ! grep -q "^FV_SOURCE_DIR:[A-Z]*=$patched_src\$" "$build/CMakeCache.txt"; then
        echo "$build was configured against another FV source tree; use --clean or TMF_FV_BUILD_DIR" >&2
        exit 1
    fi
    apply_patches
fi
if [ ! -f "$build/CMakeCache.txt" ] || [ "$dry" -eq 1 ]; then run cmake "${cmake_args[@]}"; fi
run cmake --build "$build" --target "$target" --parallel "$jobs"

if [ "$target" = "fv_shim" ]; then
    if [ "$dry" -eq 0 ]; then
        built="$build/libfv_shim.so"
        [ -f "$built" ] || built="$(find "$build" -maxdepth 2 -name "libfv_shim.so" -print -quit)"
        [ -n "$built" ] && [ -f "$built" ] || { echo "build finished but libfv_shim.so not found below $build" >&2; exit 1; }
        cp -f "$built" "$dist/libfv_shim.so"
        cp -f "$shim_src/fv_shim.h" "$dist/fv_shim.h"
        echo "Done: $dist"
        ls -l "$dist"
        file "$dist/libfv_shim.so" || true
    else
        echo ">> cp $build/libfv_shim.so $dist/ ; cp $shim_src/fv_shim.h $dist/"
    fi
fi
