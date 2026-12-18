#!/usr/bin/env bash
# Builds ForeverValidator (lean, CPU only) plus the C shim cpp/fv_shim on Linux and macOS.
# Counterpart of scripts/build-fv.ps1. Verified on Linux x86_64 (WSL2 Arch, g++ 16 and clang++): replay-check C15
# gives 48690 ms like Windows. macOS untested.
#
# Result, where crates/tmf-physics-sys/build.rs looks for it ($TMF_FV_DIST, see tmf_paths::fv_dist_dirs):
#   $TMF_FV_DIST/libfv_shim.so (Linux) or libfv_shim.dylib (macOS), fv_shim.h
# The library is named lib<name> because CMake does so for a target called `fv_shim`; build.rs links `-lfv_shim`.
# OpenSSL and zlib stay system libraries (no copies next to the shim, unlike the Windows DLLs).
#
# Assumptions (mirroring build-fv.ps1):
#   - FV_SOURCE_DIR: ForeverValidator source tree (read only), required unless --fetch is given.
#     --fetch clones the public upstream (MIT) at the pinned commit FV_REF into $TMF_FV_BUILD_DIR/../fv-src
#     (override the URL with FV_GIT_URL); used by CI (.github/workflows/portability.yml).
#   - CMake >= 3.21, a C++17 compiler (Linux: g++ preferred, ForeverValidator's own toolchain; macOS: clang++),
#     Ninja or make, pkg-config.
#   - OpenSSL 3 and zlib development packages found via pkg-config (macOS: Homebrew `openssl@3` is
#     probed with `brew --prefix` when pkg-config does not know it).
#   - -ffp-contract=off is mandatory: ForeverValidator's physics must not use fused multiply-add. FV's and the
#     shim's CMakeLists set it per target (MSVC: /fp:strict); CMAKE_CXX_FLAGS repeats it as a safety net.
#   - -fPIC for all of it (FV libraries are linked into a shared library).
#   - Ground truth is x86_64 (replay-check on testdata/C15-Speed_4869.Replay.Gbx must give 48690 ms). Apple
#     Silicon/arm64 builds are unverified: the compiler may still reorder or fuse differently.
#   - macOS: one architecture per build (--arch arm64|x86_64, default: the shell's `uname -m`); OpenSSL must
#     have the same architecture (Homebrew in /opt/homebrew is arm64 only, /usr/local is x86_64). The dylib
#     gets the install name @rpath/libfv_shim.dylib and an ad-hoc signature (local use only, no notarization).
#     Details and the bit-exactness checklist: docs/befund-macos.md.
#
# Usage:
#   FV_SOURCE_DIR=/path/to/forevervalidator scripts/build-fv.sh [--clean] [--target fv_shim|<cmake target>]
#                                                               [--jobs N] [--fetch] [--dry-run]
#                                                               [--arch arm64|x86_64]   (macOS only)
# Environment: FV_SOURCE_DIR, FV_REF, FV_GIT_URL, TMF_FV_DIST (output), TMF_FV_BUILD_DIR (build tree), CXX,
# CMAKE_GENERATOR, MACOSX_DEPLOYMENT_TARGET (default 11.0), OPENSSL_ROOT_DIR (skips the OpenSSL search).
#
# Afterwards build the Rust side: `cargo build --release -p replay-check` (with TMF_FV_DIST if not the default).
# The loader finds the shim next to the binary through the rpath in .cargo/config.toml ($ORIGIN / @loader_path);
# if RUSTFLAGS is set it replaces that rpath, so add -C link-arg=-Wl,-rpath,$ORIGIN to it or use LD_LIBRARY_PATH.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(dirname "$here")"
shim_src="$repo/cpp/fv_shim"

target="fv_shim"
clean=0
dry=0
fetch=0
jobs=""
arch=""
while [ $# -gt 0 ]; do
    case "$1" in
        --clean) clean=1 ;;
        --dry-run) dry=1 ;;
        --fetch) fetch=1 ;;
        --target) target="${2:?--target needs a value}"; shift ;;
        --jobs) jobs="${2:?--jobs needs a value}"; shift ;;
        --arch) arch="${2:?--arch needs a value}"; shift ;;
        -h|--help) sed -n '2,/^set -euo/p' "$0" | sed '$d;s/^# \{0,1\}//'; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done

os="$(uname -s)"
case "$os" in
    Linux) lib="libfv_shim.so"; data_home="${XDG_DATA_HOME:-$HOME/.local/share}"; cache_home="${XDG_CACHE_HOME:-$HOME/.cache}" ;;
    Darwin) lib="libfv_shim.dylib"; data_home="$HOME/Library/Application Support"; cache_home="$HOME/Library/Caches" ;;
    *) echo "unsupported OS: $os (Windows: scripts/build-fv.ps1)" >&2; exit 1 ;;
esac

if [ "$os" = Darwin ]; then
    arch="${arch:-$(uname -m)}"
    case "$arch" in
        arm64|x86_64) ;;
        *) echo "--arch must be arm64 or x86_64 (got '$arch'); universal builds need a universal OpenSSL" >&2; exit 2 ;;
    esac
elif [ -n "$arch" ]; then
    echo "--arch is only used on macOS" >&2; exit 2
fi

# Same defaults as tmf_paths (data dir `tmnf-rust`, subfolder fv-dist).
dist="${TMF_FV_DIST:-$data_home/tmnf-rust/fv-dist}"
build="${TMF_FV_BUILD_DIR:-$cache_home/tmnf-rust/fv-build}"
fv_source="${FV_SOURCE_DIR:-}"
# Must be the tree build-fv.ps1 uses on Windows (ForeverTAS-MCP's _deps checkout): the shim needs its API
# (PhysicsSandboxCarState::rpm etc. are missing in 0.2.2 = 688071fa).
fv_ref="${FV_REF:-6a51fdfb80872424d40abb3f57f55e1a13f635f1}"
fv_url="${FV_GIT_URL:-https://github.com/Skycrafter-dev/ForeverValidator.git}"
if [ -z "$jobs" ]; then
    jobs="$(getconf _NPROCESSORS_ONLN 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 2)"
fi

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
    need pkg-config
    [ -n "$fv_source" ] && [ -f "$fv_source/CMakeLists.txt" ] || {
        echo "FV_SOURCE_DIR must point to a ForeverValidator source tree (got '$fv_source')" >&2
        exit 1
    }
    [ -f "$shim_src/CMakeLists.txt" ] || { echo "missing $shim_src/CMakeLists.txt" >&2; exit 1; }
fi

# FV is built from a patched copy (cpp/fv_patches/*.patch: pure speed-ups and shim hooks, no change to any physics
# result), like build-fv.ps1: made once per build tree and again whenever FV's HEAD or a patch changes. The copy lives
# in $build/fv-src; a build tree configured against another source tree needs --clean.
patches=()
for p in "$repo"/cpp/fv_patches/*.patch; do [ -f "$p" ] && patches+=("$p"); done
fv_original="$fv_source"
patched_src=""
if [ "${#patches[@]}" -gt 0 ]; then
    patched_src="$build/fv-src"
    fv_source="$patched_src"
fi

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then sha256sum "$@" | cut -d' ' -f1; else shasum -a 256 "$@" | cut -d' ' -f1; fi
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
    # Own throwaway repo: inside another checkout (CI builds under the repo) git apply would resolve paths against
    # that repo's root and silently skip every file.
    git -C "$patched_src" init -q
    for p in "${patches[@]}"; do
        # --ignore-whitespace: a checkout with CRLF line endings (Windows copy) still takes the LF patches.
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

cxx="${CXX:-}"
if [ -z "$cxx" ]; then
    if [ "$os" = Linux ]; then order="g++ clang++ c++"; else order="clang++ g++ c++"; fi
    # g++ 13 and 14 (Ubuntu 24.04, GitHub's ubuntu-latest) reject FV's AVX2 traversal: its GCC-only
    # optimize("no-inline-functions") attribute breaks always_inline target("avx2") callees ("target specific option
    # mismatch"). g++ 16 and clang++ 18 build it; both give C15 = 48690 ms (docs/befund-linux-test.md).
    if [ "$os" = Linux ] && command -v g++ >/dev/null 2>&1 &&
        [ "$(g++ -dumpversion 2>/dev/null | cut -d. -f1)" -lt 16 ] 2>/dev/null; then
        order="clang++ g++ c++"
    fi
    for c in $order; do
        if command -v "$c" >/dev/null 2>&1; then cxx="$c"; break; fi
    done
fi

cmake_args=(
    -S "$shim_src" -B "$build"
    -DCMAKE_BUILD_TYPE=Release
    -DFV_SOURCE_DIR="$fv_source"
    "-DCMAKE_CXX_FLAGS=-ffp-contract=off -fPIC"
    -DCMAKE_POSITION_INDEPENDENT_CODE=ON
    -DCMAKE_INSTALL_PREFIX="$dist"
)
[ -n "$generator" ] && cmake_args+=(-G "$generator")
[ -n "$cxx" ] && cmake_args+=(-DCMAKE_CXX_COMPILER="$cxx")
if [ "$os" = Darwin ]; then
    cmake_args+=(
        -DCMAKE_OSX_ARCHITECTURES="$arch"
        -DCMAKE_OSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
        -DCMAKE_MACOSX_RPATH=ON
    )
    # A build tree configured for the other architecture would silently be reused.
    if [ -f "$build/CMakeCache.txt" ] && ! grep -q "^CMAKE_OSX_ARCHITECTURES:STRING=$arch\$" "$build/CMakeCache.txt"; then
        echo "$build was configured for another architecture; use --clean or TMF_FV_BUILD_DIR" >&2
        exit 1
    fi
fi

# OpenSSL and zlib via pkg-config; the prefix is handed to CMake's FindOpenSSL/FindZLIB.
if [ "$dry" -eq 0 ]; then
    ssl_prefix="${OPENSSL_ROOT_DIR:-}"
    # macOS: Homebrew's keg-only openssl@3 first; a pkg-config hit there could be a different OpenSSL/LibreSSL.
    if [ -z "$ssl_prefix" ] && [ "$os" = Darwin ] && command -v brew >/dev/null 2>&1; then
        ssl_prefix="$(brew --prefix openssl@3 2>/dev/null || true)"
        [ -f "$ssl_prefix/include/openssl/evp.h" ] || ssl_prefix=""
    fi
    if [ -z "$ssl_prefix" ] && pkg-config --exists openssl; then
        ssl_prefix="$(pkg-config --variable=prefix openssl)"
    fi
    [ -n "$ssl_prefix" ] || { echo "OpenSSL development files not found (pkg-config openssl)" >&2; exit 1; }
    if [ "$os" = Darwin ]; then
        crypto="$(ls "$ssl_prefix"/lib/libcrypto.*.dylib 2>/dev/null | head -n 1)"
        if [ -n "$crypto" ] && ! lipo -archs "$crypto" 2>/dev/null | grep -qw "$arch"; then
            echo "$crypto has no $arch slice ($(lipo -archs "$crypto" 2>/dev/null)); set OPENSSL_ROOT_DIR to an $arch OpenSSL" >&2
            exit 1
        fi
    fi
    pkg-config --exists zlib || [ "$os" = Darwin ] || { echo "zlib development files not found (pkg-config zlib)" >&2; exit 1; }
    cmake_args+=(-DOPENSSL_ROOT_DIR="$ssl_prefix" -DOPENSSL_USE_STATIC_LIBS=OFF)
    # On macOS pkg-config points zlib at the SDK's usr; as ZLIB_ROOT that puts SDK/usr/include ahead of libc++'s
    # headers and breaks <cstddef>. CMake finds the SDK's zlib on its own.
    if [ "$os" != Darwin ] && pkg-config --exists zlib; then cmake_args+=(-DZLIB_ROOT="$(pkg-config --variable=prefix zlib)"); fi
else
    cmake_args+=(-DOPENSSL_ROOT_DIR="<pkg-config openssl prefix>" -DOPENSSL_USE_STATIC_LIBS=OFF -DZLIB_ROOT="<pkg-config zlib prefix>")
fi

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
        built="$build/$lib"
        [ -f "$built" ] || built="$(find "$build" -maxdepth 2 -name "$lib" -print -quit)"
        [ -n "$built" ] && [ -f "$built" ] || { echo "build finished but $lib not found below $build" >&2; exit 1; }
        cp -f "$built" "$dist/$lib"
        cp -f "$shim_src/fv_shim.h" "$dist/fv_shim.h"
        if [ "$os" = Darwin ]; then
            # Binaries find the shim through their rpath (@loader_path, see .cargo/config.toml).
            install_name_tool -id "@rpath/$lib" "$dist/$lib"
            # install_name_tool invalidates the linker's ad-hoc signature; arm64 refuses to load unsigned code.
            codesign --force --sign - "$dist/$lib"
            echo "architectures: $(lipo -archs "$dist/$lib")"
            otool -L "$dist/$lib"
        fi
        echo "Done: $dist"
        ls -l "$dist"
    else
        echo ">> cp $build/$lib $dist/ ; cp $shim_src/fv_shim.h $dist/"
        if [ "$os" = Darwin ]; then
            echo ">> install_name_tool -id @rpath/$lib $dist/$lib ; codesign --force --sign - $dist/$lib"
        fi
    fi
fi
