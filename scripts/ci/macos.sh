#!/usr/bin/env bash
# macOS CI job (codemagic.yaml): build the ForeverValidator shim and the Rust tools for arm64, fetch the free
# TrackMania Nations Forever installer from Ubisoft's download host, unpack it (7-Zip SFX around an Inno Setup
# installer) and run scripts/ci/checks.sh. Everything lands in $CM_BUILD_DIR/out (artifacts).
# Build failures are recorded in out/results.tsv like any other check; the job itself only fails on setup errors
# so that caches and artifacts are always kept.

set -uo pipefail
job_start=$(date +%s)

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
out="$repo/out"
cache="${CI_CACHE_DIR:-$HOME/tmnf-ci-cache}"
mkdir -p "$out/logs" "$cache"
: > "$out/results.tsv"

step() { # <name> <cmd...>: like checks.sh `check`, without timeout
    local name=$1 t0 rc
    shift
    t0=$(date +%s)
    "$@" > "$out/logs/$name.log" 2>&1
    rc=$?
    printf '%s\t%s\t%s\n' "$name" "$rc" "$(($(date +%s) - t0))" >> "$out/results.tsv"
    echo "[$rc] $name ($(($(date +%s) - t0)) s)"
    tail -n 5 "$out/logs/$name.log"
    return $rc
}

installer_url="https://nadeo-download.cdn.ubi.com/trackmaniaforever/tmnationsforever_setup.exe"
installer_sha="2f659138ed4409da404970841e18f03d29921beaf6a424824c8312ddb20f6355"
game="$cache/tmnf/app"

tools() {
    export HOMEBREW_NO_AUTO_UPDATE=1 HOMEBREW_NO_INSTALL_UPGRADE=1 HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK=1
    brew install cmake ninja pkg-config openssl@3 innoextract sevenzip || return 1
    if ! command -v cargo > /dev/null; then
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal || return 1
    fi
    . "$HOME/.cargo/env"
    rustc -V && cargo -V && cmake --version | head -n 1 && clang --version | head -n 1 && innoextract --version | head -n 1
}

game_data() {
    if [ -f "$game/Packs/Stadium.pak" ]; then
        echo "game data from cache"
        return 0
    fi
    local dl="$cache/dl"
    rm -rf "$dl" "$cache/tmnf"
    mkdir -p "$dl"
    curl -fsSL --retry 3 -o "$dl/setup.exe" "$installer_url" || return 1
    echo "$installer_sha  $dl/setup.exe" | shasum -a 256 -c - || return 1
    7zz x -y -o"$dl/sfx" "$dl/setup.exe" > /dev/null || return 1
    innoextract -s -d "$cache/tmnf" "$dl/sfx/TmNationsForever_Setup_Tmp.exe" || return 1
    rm -rf "$dl"
    ls "$game" "$game/Packs"
}

shim() {
    local stamp
    stamp="$(cat "$repo/scripts/build-fv.sh" "$repo"/cpp/fv_shim/* "$repo"/cpp/fv_patches/* 2> /dev/null | shasum -a 256 | cut -c1-16)"
    if [ -f "$TMF_FV_DIST/libfv_shim.dylib" ] && [ "$(cat "$TMF_FV_DIST/.stamp" 2> /dev/null)" = "$stamp" ]; then
        echo "shim from cache ($stamp)"
        return 0
    fi
    bash "$repo/scripts/build-fv.sh" --fetch || return 1
    python3 "$repo/scripts/release/fv_abi.py" "$TMF_FV_DIST/libfv_shim.dylib" || return 1
    echo "$stamp" > "$TMF_FV_DIST/.stamp"
    otool -L "$TMF_FV_DIST/libfv_shim.dylib"
    # FMA check: -ffp-contract=off must leave the physics without fused multiply-add.
    echo "fmadd/fmsub in the shim: $(otool -tv "$TMF_FV_DIST/libfv_shim.dylib" | grep -cE '\bf(n)?m(add|sub)\b')"
}

# The package players get, and with the same flags the tools the checks need.
build() {
    cd "$repo" && MAKE_UNIX_ALSO="-p replay-check -p tmf-editor-app -p tmf-audio --bins" \
        bash scripts/release/make_unix.sh "$repo/pack"
}

tests() {
    cd "$repo" && cargo test --release --locked --no-fail-fast -p tmf-physics-sys -p tmf-physics -p tmf-mp -p tmf-modes \
        -p tmf-client --features tmf-client/fv || return 1
    # The portal campaign under the real physics: every recorded run reaches the finish in its time.
    TMF_PACKS="$game/Packs" cargo test --release --locked -p tmf-client --features tmf-client/fv \
        -- --ignored --nocapture --test-threads 1 the_recorded_runs_reach_the_finish every_fall_goes_on_at_the_last_checkpoint
}

export TMF_FV_DIST="$cache/fv-dist"
# Only the shim, the game data and the cargo registry are cached (personal plan: 3 GB per workflow).
export TMF_FV_BUILD_DIR="$HOME/fv-work/build"
# Outside the clone: with the target inside it, Codemagic failed to gather the artifacts.
export CARGO_TARGET_DIR="$HOME/cargo-target"
export MACOSX_DEPLOYMENT_TARGET=11.0
# An inherited RUSTFLAGS would replace the rpath of .cargo/config.toml; set it explicitly.
export RUSTFLAGS="-C link-arg=-Wl,-rpath,@loader_path"
# Without debug info the target stays a few GB smaller (disk space of the build machine).
export CARGO_PROFILE_RELEASE_DEBUG=0

step tools tools || exit 1
. "$HOME/.cargo/env"
step game-data game_data || exit 1
step shim shim
step build build

rel="$CARGO_TARGET_DIR/release"
if [ -x "$rel/replay-check" ]; then
    # tmf-physics-sys/build.rs should copy the shim next to the binaries (rpath @loader_path); on the first
    # macOS runs it was missing there, so record that and copy it.
    {
        echo "shim next to binaries after build: $(ls "$rel"/libfv_shim.dylib 2>&1)"
        find "$CARGO_TARGET_DIR" -name 'libfv_shim*' 2>&1 | head
        echo "build-script dirs of tmf-physics-sys (cargo build-dir layout):"
        find "$rel/build" -maxdepth 3 -path '*tmf-physics-sys*' -name out 2>&1 | head
        ls -la "$TMF_FV_DIST"
    } > "$out/logs/shim-copy.log" 2>&1
    cat "$out/logs/shim-copy.log"
    [ -f "$rel/libfv_shim.dylib" ] || cp "$TMF_FV_DIST/libfv_shim.dylib" "$rel/"
    {
        ls -la "$rel"
        otool -L "$rel/replay-check"
        otool -l "$rel/replay-check" | grep -A3 LC_RPATH
        "$rel/replay-check" --help
        echo "exit $?"
    } > "$out/logs/loader.log" 2>&1
    grep -v '^[-d]' "$out/logs/loader.log" | head -n 40
    # max_build_duration is 60 min: stop starting checks 52 min after the job began, so artifacts are kept.
    CHECKS_DEADLINE=$((job_start + 52 * 60)) bash "$repo/scripts/ci/checks.sh" "$CARGO_TARGET_DIR/release" "$game" "$out"
    # Compiles for minutes: only while the job has time left.
    if [ $(($(date +%s) - job_start)) -lt $((30 * 60)) ]; then
        # The time limit keeps the job, and with it the artifacts, below 60 minutes.
        export repo game
        export -f tests
        step tests perl -e 'alarm shift; exec @ARGV' 1200 bash -c tests
        pkill -x cargo 2> /dev/null
    else printf 'tests\tskipped\t0\n' >> "$out/results.tsv"; fi
fi
# macOS writes these for every crash, with the stacks of all threads.
mkdir -p "$out/crashes"
cp "$HOME"/Library/Logs/DiagnosticReports/*.ips "$out/crashes/" 2> /dev/null
python3 "$repo/scripts/ci/report.py" summary "$out"
for l in physics-C15-Speed rb-C15-Speed-0.4 fps-1080p-msaa4 client-menu-main client-race-hud editor-simple audio-bank build tests physics-expected; do
    echo "---- $l"
    tail -n 12 "$out/logs/$l.log" 2> /dev/null
done
cat "$out/physics/finish.tsv" 2> /dev/null
# One archive as the artifact (fewer files to publish and download).
rm -rf "$out/work"
# Free the disk before Codemagic gathers the artifacts (the publishing step failed on every full run).
df -h "$HOME" | tail -n 1
rm -rf "$CARGO_TARGET_DIR" "$HOME/fv-work"
df -h "$HOME" | tail -n 1
(cd "$out" && zip -qr ../macos-results.zip .) && ls -la "$repo/macos-results.zip"
# Nothing may keep running into the publishing step (left-over processes made it fail).
pkill -P $$ 2> /dev/null
pgrep -fl 'sleep|tmf-|render-bench|replay-check' || true
exit 0
