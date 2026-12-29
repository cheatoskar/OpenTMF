#!/usr/bin/env bash
# Builds the experimental package for this computer's system: Linux x86_64 or macOS arm64.
#
#   TMF_FV_DIST=<folder of build-fv.sh> bash scripts/release/make_unix.sh <folder> [--skip-build]
#
# Result: <folder>/opentmf-linux-x64.tar.gz or opentmf-macos-arm64.tar.gz with its .sha256, and the unpacked folder.
# OPENTMF_LIST ("name#key") is the list of public servers built into the programs; without it there is none.
# Stops if the physics library has another interface version than the source.
set -euo pipefail

[ $# -ge 1 ] || { sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'; exit 1; }
root=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
: "${TMF_FV_DIST:?needs the folder with the physics library (scripts/build-fv.sh)}"
export TMF_FV_DIST CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target}"
case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) name=opentmf-linux-x64 shim=libfv_shim.so origin='$ORIGIN' ;;
    Darwin-arm64) name=opentmf-macos-arm64 shim=libfv_shim.dylib origin=@loader_path ;;
    *) echo "no package for $(uname -sm)" >&2; exit 1 ;;
esac
cd "$root"
python3 scripts/release/fv_abi.py "$TMF_FV_DIST/$shim"
. scripts/release/list-check.sh
list_warning

if [ "${2:-}" != --skip-build ]; then
    # The programs in the target folder keep their symbols, for a crash on a test machine.
    export CARGO_PROFILE_RELEASE_DEBUG=false CARGO_INCREMENTAL=0
    # Replaces the flags of .cargo/config.toml, so the rpath is here again. Separated by \x1f, for a path may have spaces.
    unset RUSTFLAGS
    CARGO_ENCODED_RUSTFLAGS=$(printf -- '-Clink-arg=-Wl,-rpath,%s\x1f--remap-path-prefix=%s=src\x1f--remap-path-prefix=%s=cargo\x1f--remap-path-prefix=%s=rustup' \
        "$origin" "$root" "${CARGO_HOME:-$HOME/.cargo}" "${RUSTUP_HOME:-$HOME/.rustup}")
    export CARGO_ENCODED_RUSTFLAGS
    cargo build --release --locked -p tmf-client --features fv
    # A call of its own: in one call cargo would switch the feature "mods" on for both programs.
    cargo build --release --locked -p tmf-client-mods --features fv
    # The client starts render-bench next to itself for the video export (ffmpeg from PATH).
    cargo build --release --locked -p tmf-render --features video,fv --bin render-bench
    cargo build --release --locked -p tmf-launcher
    # The launcher starts the server next to itself (Servers page).
    cargo build --release --locked -p opentmf-server
    # Starts tmf-client-mods next to itself (docs/MAP-MCP.md).
    cargo build --release --locked -p tmf-map-mcp
    # The tools of a test run, built with the same flags (scripts/ci/macos.sh).
    [ -z "${MAKE_UNIX_ALSO:-}" ] || cargo build --release --locked $MAKE_UNIX_ALSO
fi

rel="$CARGO_TARGET_DIR/release"
stage="$out/$name"
rm -rf "$stage"
mkdir -p "$stage/addons"
cp "$rel/tmf-client" "$rel/tmf-client-mods" "$rel/render-bench" "$rel/opentmf-server" "$rel/opentmf-map-mcp" "$stage/"
cp "$rel/tmf-launcher" "$stage/opentmf"
cp "$TMF_FV_DIST/$shim" "$stage/"
list_embedded "$stage/tmf-client" "$stage/tmf-client-mods" "$stage/opentmf-server"
for f in tmf-client tmf-client-mods render-bench opentmf-server opentmf-map-mcp opentmf; do strip "$stage/$f"; done
# The built-in add-ons for other launchers (TM Horizon): list and pictures.
cp crates/tmf-launcher/assets/addons/addons.json "$stage/"
cp crates/tmf-launcher/assets/addons/*.jpg "$stage/addons/"
# License texts: repository root in the public tree, docs/release/public in the development repository.
for d in . docs/release/public; do
    for f in LICENSE THIRD_PARTY_LICENSES.md CHANGELOG.md; do
        if [ -f "$d/$f" ] && [ ! -e "$stage/$f" ]; then cp "$d/$f" "$stage/"; fi
    done
    if [ -d "$d/LICENSES" ] && [ ! -e "$stage/LICENSES" ]; then cp -R "$d/LICENSES" "$stage/"; fi
done
[ -f "$stage/LICENSE" ] && [ -d "$stage/LICENSES" ] || { echo "license texts missing" >&2; exit 1; }

if [ "$name" = opentmf-macos-arm64 ]; then
    # Homebrew's OpenSSL is not on a user's Mac: ship libcrypto next to the shim and load it via @loader_path.
    crypto_ref="$(otool -L "$stage/$shim" | awk '/libcrypto/ {print $1; exit}')"
    if [ -n "$crypto_ref" ]; then
        crypto="$(basename "$crypto_ref")"
        cp "$(brew --prefix openssl@3)/lib/$crypto" "$stage/"
        chmod u+w "$stage/$crypto" "$stage/$shim"
        install_name_tool -id "@rpath/$crypto" "$stage/$crypto"
        install_name_tool -change "$crypto_ref" "@loader_path/$crypto" "$stage/$shim"
    fi
    for f in "$stage"/*.dylib "$stage/tmf-client" "$stage/tmf-client-mods" "$stage/render-bench" "$stage/opentmf" "$stage/opentmf-server" "$stage/opentmf-map-mcp"; do
        codesign --force --sign - "$f"
        if otool -L "$f" | tail -n +2 | grep -E '/(opt/homebrew|usr/local)/'; then
            echo "$f still references a Homebrew library" >&2; exit 1
        fi
    done
    run_line='Run: xattr -dr com.apple.quarantine . && ./opentmf   (unsigned, not notarized: Gatekeeper blocks it otherwise)'
    needs_line='Needs: macOS 11+ on Apple Silicon (arm64).'
else
    for f in "$stage/tmf-client" "$stage/tmf-client-mods" "$stage/opentmf" "$stage/$shim"; do
        if ldd "$f" | grep 'not found'; then echo "$f: library missing" >&2; exit 1; fi
    done
    glibc=$(cat "$stage"/{tmf-client,tmf-client-mods,render-bench,opentmf,opentmf-server,opentmf-map-mcp,"$shim"} | grep -aoE 'GLIBC_2\.[0-9]+' | sort -uV | tail -n1)
    run_line='Run: ./opentmf   (launcher; Play starts ./tmf-client or ./tmf-client-mods next to it)'
    needs_line="Needs: x86_64 Linux (glibc ${glibc#GLIBC_}+) with a Vulkan driver, OpenSSL 3, zlib, libasound2, libudev1."
fi
# The library loads: --help ends before any work on the graphics card. 126 and more = not started.
rc=0; "$stage/render-bench" --help > /dev/null 2>&1 || rc=$?
[ "$rc" -lt 126 ] || { echo "render-bench failed to start ($rc)" >&2; exit 1; }

version=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/tmf-client/Cargo.toml | head -n1)
cat > "$stage/README-$name.txt" <<EOF
OpenTMF $version, $name - EXPERIMENTAL, unsigned.

$run_line
$needs_line
Game data is NOT included: OpenTMF reads it from your own TrackMania Nations/United Forever install.
Copy the whole TmUnitedForever (or TmNationsForever) folder (Packs, GameData and Nadeo.ini) to ~/Games/TmUnitedForever,
or point to it with TMF_GAME_DIR=/path/to/TmUnitedForever. Without Nadeo.ini and your Documents/TrackMania folder
(copy it to ~/Documents/TrackMania: Config holds the key registration, Profiles your progress) only Nations is offered.
Wine/Proton/CrossOver installs are found automatically. Command line: ./tmf-client --help
Physics: libfv_shim (ForeverValidator, MIT) next to the binaries. Licenses: LICENSE, THIRD_PARTY_LICENSES.md, LICENSES/.
EOF
# A tarball keeps the executable bits.
tar -C "$out" -czf "$out/$name.tar.gz" "$name"
cd "$out"
if command -v sha256sum > /dev/null; then sha256sum "$name.tar.gz"; else shasum -a 256 "$name.tar.gz"; fi | tee "$name.tar.gz.sha256"
ls -l "$stage"
