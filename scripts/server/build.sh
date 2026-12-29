#!/usr/bin/env bash
# Builds opentmf-server and opentmf-list for a Linux server, on any computer with Rust (Windows: in the Git Bash). They
# need no libraries of the server and run on every distribution. No C compiler is needed, because the management page then
# speaks no TLS; it is reached through ssh (docs/SERVER.md).
#
#   bash scripts/server/build.sh <folder> [aarch64|x86_64]     aarch64 = ARM64, for example Oracle's free machines
#
# OPENTMF_LIST ("name#key") is the list a server reports to unless its settings name another one.
# The folder gets the programs, install.sh, settings for three servers, the football arenas, the co-op tracks, the guide and SHA256SUMS.
set -euo pipefail

[ $# -ge 1 ] || { sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; exit 1; }
target=${2:-aarch64}-unknown-linux-musl
root=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$1"
out=$(cd "$1" && pwd)
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$root/target}

# Paths as the compiler writes them.
native() { if command -v cygpath >/dev/null; then cygpath -w "$1"; else echo "$1"; fi; }
rustup target add "$target"
# The linker that comes with Rust.
name=CARGO_TARGET_$(echo "$target" | tr 'a-z-' 'A-Z_')_LINKER
export "$name=rust-lld"
# Small, and without the folders of this computer. Separated by \x1f, for a path may have spaces.
export CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=symbols
CARGO_ENCODED_RUSTFLAGS=$(printf -- '--remap-path-prefix=%s=src\x1f--remap-path-prefix=%s=cargo\x1f--remap-path-prefix=%s=rustup' \
    "$(native "$root")" "$(native "${CARGO_HOME:-$HOME/.cargo}")" "$(native "${RUSTUP_HOME:-$HOME/.rustup}")")
export CARGO_ENCODED_RUSTFLAGS

cd "$root"
. scripts/release/list-check.sh
list_warning
cargo build --release --locked --target "$target" --no-default-features -p opentmf-server -p opentmf-list
cp "$CARGO_TARGET_DIR/$target/release/opentmf-server" "$CARGO_TARGET_DIR/$target/release/opentmf-list" "$out/"
list_embedded "$out/opentmf-server"
cp scripts/server/install.sh scripts/server/kart-cup.toml scripts/server/football.toml scripts/server/portal-coop.toml docs/PUBLIC-SERVER.md "$out/"
mkdir -p "$out/arenas" "$out/portal-coop"
cp crates/tmf-client/assets/campaigns/portal-coop/*.Challenge.Gbx "$out/portal-coop/"
cp crates/tmf-modes/assets/OpenTMF-Arena-*.Challenge.Gbx "$out/arenas/"
cd "$out"
sha256sum opentmf-server opentmf-list install.sh kart-cup.toml football.toml portal-coop.toml PUBLIC-SERVER.md arenas/* portal-coop/* > SHA256SUMS
cat SHA256SUMS
