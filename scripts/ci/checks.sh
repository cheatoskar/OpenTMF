#!/usr/bin/env bash
# Cross-platform check set used by the macOS CI job (codemagic.yaml) and, with the same arguments, on Windows
# (Git Bash) for the comparison: physics on the campaign replays shipped with TrackMania Nations Forever,
# renders (render-bench), menus/HUD (tmf-client), editors (tmf-editor-app), sound bank decoding.
# Every check is recorded in <out>/results.tsv (name, exit code, seconds); a failing check never stops the run.
# Compatible with the bash 3.2 that ships with macOS.
#
# Usage: scripts/ci/checks.sh <bin-dir> <game-dir> <out-dir>
#   <bin-dir>   cargo release dir (tmf-client, render-bench, replay-check, tmf-editor-app, audio-inspect)
#   <game-dir>  TMNF install root (Packs/, GameData/)
# Environment: CHECKS_SKIP_FPS=1 skips the long render-bench measurements, CHECKS_REFERENCE=N runs the
# Reference physics backend on the first N replays as well (default 10), CHECKS_DEADLINE=<epoch seconds> skips
# every check that would start later (CI time limit; skipped checks are recorded with exit code "skipped").

set -u

bin="$(cd "$1" && pwd)"
game="$(cd "$2" && pwd)"
mkdir -p "$3"
out="$(cd "$3" && pwd)"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
exe=""
case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) exe=".exe" ;; esac

cd "$out" || exit 1
mkdir -p logs shots physics work/user work/data work/cache
touch results.tsv
export TMF_PACKS="$game/Packs"
export TMF_USER_DIR="$out/work/user"
export TMF_DATA_DIR="$out/work/data"
export TMF_CACHE_DIR="$out/work/cache"
export RUST_BACKTRACE=1

camp="$game/GameData/Tracks/Campaigns/Nations"

# with_timeout <seconds> <cmd...>: macOS has no coreutils `timeout`.
with_timeout() {
    local secs=$1
    shift
    "$@" &
    local pid=$!
    # The watchdog must not outlive the check: a leftover `sleep` made Codemagic's publishing step fail.
    (
        sleep "$secs" &
        local s=$!
        trap 'kill "$s" 2>/dev/null; exit 0' TERM
        wait "$s"
        kill -9 "$pid" 2>/dev/null && echo "TIMEOUT after ${secs}s" >&2
    ) &
    local watch=$!
    wait "$pid"
    local rc=$?
    kill "$watch" 2>/dev/null
    wait "$watch" 2>/dev/null
    return $rc
}

# check <name> <timeout> <cmd...>: log to logs/<name>.log, record the result.
check() {
    local name=$1 secs=$2
    shift 2
    local t0 t1 rc
    t0=$(date +%s)
    if [ -n "${CHECKS_DEADLINE:-}" ] && [ "$t0" -ge "$CHECKS_DEADLINE" ]; then
        printf '%s\tskipped\t0\n' "$name" >> results.tsv
        return 125
    fi
    with_timeout "$secs" "$@" > "logs/$name.log" 2>&1
    rc=$?
    t1=$(date +%s)
    printf '%s\t%s\t%s\n' "$name" "$rc" "$((t1 - t0))" >> results.tsv
    echo "[$rc] $name ($((t1 - t0)) s)"
    return $rc
}

# Case-insensitive lookup of a campaign file (the installer mixes .gbx and .Gbx).
find_track() {
    find "$camp" -iname "$1" | head -n 1
}

echo "== system"
{
    uname -a
    case "$(uname -s)" in
        Darwin)
            sw_vers
            sysctl -n machdep.cpu.brand_string hw.memsize hw.ncpu
            system_profiler SPDisplaysDataType 2>/dev/null
            ;;
    esac
} > logs/system.log 2>&1

echo "== physics"
: > physics/finish.tsv
n=0
reference_left=${CHECKS_REFERENCE:-10}
find "$camp" -iname '*.replay.gbx' | sort > physics/replays.txt
while IFS= read -r r; do
    base="$(basename "$r")"
    track="${base%%.*}"
    check "physics-$track" 300 "$bin/replay-check$exe" "$game/Packs" "$r"
    ms="$(sed -n 's/^Finish time: *\([0-9][0-9]*\) ms.*/\1/p' "logs/physics-$track.log" | head -n 1)"
    precise="$(sed -n 's/^Finish time:.*(\(.*\)).*/\1/p' "logs/physics-$track.log" | head -n 1)"
    ref=""
    if [ "$reference_left" -gt 0 ]; then
        reference_left=$((reference_left - 1))
        check "physics-ref-$track" 600 "$bin/replay-check$exe" "$game/Packs" "$r" --reference
        ref="$(sed -n 's/^Finish time: *\([0-9][0-9]*\) ms.*/\1/p' "logs/physics-ref-$track.log" | head -n 1)"
    fi
    printf '%s\t%s\t%s\t%s\n' "$track" "${ms:-none}" "${ref:--}" "${precise:-}" >> physics/finish.tsv
    n=$((n + 1))
done < physics/replays.txt
echo "$n replays"
# The times of 17.12.2026, the same on Windows, Linux and macOS; E04 and E05 finish since physics interface 18, in
# the times their replays carry.
same_times() {
    cut -f1,2 physics/finish.tsv | sort > work/times.tsv
    sort "$here/finish-times.tsv" | tr -d '\r' | diff - work/times.tsv
}
check "physics-expected" 60 same_times

echo "== renders"
rb="$bin/render-bench$exe"
shot_bench() { # <name> <replay> <extra args...>
    local name=$1 replay=$2
    shift 2
    check "rb-$name" 120 "$rb" --fv --packs "$game/Packs" --replay "$replay" --size 1280x720 --frames 10 --warmup 0 \
        --anim-time 0 --screenshot "shots/rb-$name.png" "$@"
}
for t in A01-Race B04-Acrobatic C15-Speed D08-Speed; do
    r="$(find_track "$t.Replay.gbx")"
    [ -n "$r" ] || { printf 'rb-%s\tmissing\t0\n' "$t" >> results.tsv; continue; }
    for p in 0.15 0.4 0.65 0.9; do
        shot_bench "$t-$p" "$r" --shot-at "$p"
    done
done
c15="$(find_track 'C15-Speed.Replay.gbx')"
a01="$(find_track 'A01-Race.Replay.gbx')"
for m in sunrise day sunset night; do
    shot_bench "mood-$m" "$c15" --shot-at 0.4 --mood "$m"
done
shot_bench "ghost" "$a01" --shot-time 6 --ghost-time 6.5
shot_bench "postfx" "$c15" --shot-at 0.4 --postfx
check "rb-retina2x" 120 "$rb" --fv --packs "$game/Packs" --replay "$c15" --size 2560x1440 --frames 10 --warmup 0 \
    --anim-time 0 --screenshot "shots/rb-retina2x.png" --shot-at 0.4

if [ "${CHECKS_SKIP_FPS:-0}" != 1 ]; then
    echo "== fps"
    check "fps-1080p-msaa4" 240 "$rb" --fv --packs "$game/Packs" --replay "$c15" --size 1920x1080 --frames 1500 --warmup 150
    check "fps-1440p-msaa8" 240 "$rb" --fv --packs "$game/Packs" --replay "$c15" --size 2560x1440 --msaa 8 --frames 1500 --warmup 150
    check "fps-1080p-postfx" 240 "$rb" --fv --packs "$game/Packs" --replay "$c15" --size 1920x1080 --postfx --frames 1500 --warmup 150
fi

echo "== client"
cl="$bin/tmf-client$exe"
client_shot() { # <name> <args...>
    local name=$1
    shift
    check "client-$name" 90 "$cl" --no-audio --size 1280x720 --frames 120 --screenshot "shots/client-$name.png" "$@"
}
client_shot menu-main
client_shot solo --menu-script 'go:CardSolo'
client_shot campaign --menu-script 'go:CardSolo,go:GridCampaigns#0'
client_shot campaign-tracks --menu-script 'go:CardSolo,go:GridCampaigns#0,go:CardDifficultyNormal'
client_shot profile --menu-script 'go:CardProfile'
client_shot options-advanced --menu-script 'go:CardProfile,go:CardAdvanced'
client_shot options-inputs --menu-script 'go:CardProfile,go:CardInputs'
client_shot editors --menu-script 'go:CardEditor'
client_shot editor-new --menu-script 'go:CardEditor,go:CardCreateTrack'
client_shot settings-modern --menu settings
a01c="$(find_track 'A01-Race.Challenge.Gbx')"
check "client-race-hud" 90 "$cl" --no-audio --size 1280x720 --ui original --replay "$a01c" --countdown 0 \
    --frames 240 --screenshot "shots/client-race-hud.png"
check "client-replay-hud" 90 "$cl" --no-audio --size 1280x720 --ui original --replay "$a01" \
    --screenshot-time 8 --screenshot "shots/client-replay-hud.png"
check "client-replay-retina" 90 "$cl" --no-audio --size 2560x1440 --ui original --replay "$a01" \
    --screenshot-time 8 --screenshot "shots/client-replay-retina.png"
check "client-fps" 120 "$cl" --no-audio --size 1920x1080 --replay "$c15" --frames 3000 --profile

echo "== editors"
ed="$bin/tmf-editor-app$exe"
check "editor-simple" 120 "$ed" --simple --new Stadium --size 1280x720 --script "$here/editor-simple.txt"
check "editor-advanced" 120 "$ed" --new Stadium --size 1280x720 --script "$here/editor-advanced.txt"
check "editor-open" 120 "$ed" --open "$a01c" --size 1280x720 --script "$here/editor-open.txt"
check "editor-mediatracker" 120 "$ed" --replay "$a01" --size 1280x720 --script "$here/editor-mediatracker.txt"
check "editor-painter" 120 "$ed" --painter Stadium --size 1280x720 --script "$here/editor-painter.txt"

# Leaving the advanced editor many times (GitHub issue 21): as its own program and inside the client.
for i in 1 2 3 4 5 6 7 8 9 10; do
    check "editor-exit-$i" 60 "$ed" --new Stadium --size 1280x720 --script "$here/editor-exit.txt"
    check "client-editor-exit-$i" 90 env TMF_EDITOR_SCRIPT="$here/editor-exit.txt" "$cl" --no-audio --size 1280x720 --frames 20 \
        --menu-script 'go:CardEditor,wait,go:CardCreateTrack,wait,wait,go:ButtonAdvanced,wait,wait,go:CardsGrid#1,wait,wait,wait'
done

echo "== audio"
check "audio-bank" 120 "$bin/audio-inspect$exe" --bank Stadium
check "audio-sounds" 120 "$bin/audio-inspect$exe" --sounds Stadium

echo "done: $(wc -l < results.tsv) checks"
