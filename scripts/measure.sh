#!/usr/bin/env bash
# measure.sh - reproducible measurement runner for Cajonera.
#
# Target: Arch Linux + KDE Plasma + Wayland (the real machine).
# WSL2 can run --check and the headless scene section, but WSL numbers are never
# target numbers (docs/architecture.md §14).
#
# What it measures:
#   - headless per-scene wall time (--scenes), with min/p50/p95/max over --reps;
#   - Rune's own headless summary (GPU init, first frame, layout nodes, glyphs);
#   - Rune launch marks and startup spans (CAJONERA_LAUNCH_MARKS=1), parsed
#     from the app log: frame.first.presented, text.complete, input.ready,
#     gpu.adapter/device, startup.* spans, ...;
#   - a windowed run's RSS, thread count and CPU samples;
#   - release (and debug, when built) binary size;
#   - optional cargo test wall time (--tests).
#
# The app has no "open this directory" command-line argument yet, so --fixture
# is only the working directory and report metadata for the windowed run; it is
# not opened. Use --scene for deterministic headless UI content.

set -uo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd)

PROG=$(basename -- "$0")
die() { printf '%s: error: %s\n' "$PROG" "$*" >&2; exit 1; }
note() { printf '  note: %s\n' "$*"; }
have() { command -v "$1" >/dev/null 2>&1; }

# Run with a hard time limit when coreutils timeout is available: a release
# binary without Rune's tooling would otherwise open a window and wait forever.
bounded() {
    local secs=$1
    shift
    if have timeout; then timeout "$secs" "$@"; else "$@"; fi
}

usage() {
    cat <<EOF
Usage: $PROG (--out PATH | --report-docs) [options]

Measures Cajonera on this machine and writes a timestamped markdown report
plus raw logs/samples. --check works anywhere; the rest needs Linux/WSL2.

Options:
  --fixture DIR     working directory + report metadata for the windowed run
                    (the app does not open it yet; optional)
  --out PATH        report path (required unless --report-docs)
  --report-docs     write the report under docs/performance-<stamp>-<host>.md
  --bin PATH        use this binary instead of building
  --no-build        do not build; use target/release/cajonera
  --scene NAME      scene for the windowed run (default: the real session/home)
  --scenes LIST     headless scene timing, comma separated, or "all"
                    (forces a release build with --features rune/tooling)
  --reps N          repetitions per scene (default 10)
  --size WxH        headless viewport (default 1100x720)
  --scale N         headless device scale (default 1)
  --duration SEC    seconds to keep the window open and sampled (default 20)
  --interval SEC    sampling interval (default 0.5)
  --no-window       skip the windowed run (headless scenes only)
  --tests           also time "cargo test -p cajonera"
  --force           overwrite an existing report
  --check           print environment/tool status and exit (works on WSL2)
  -- ARGS...        pass remaining arguments to the app
  -h, --help        show this help

Examples:
  $PROG --check
  $PROG --scenes all --reps 20 --no-window --out /tmp/scenes.md
  $PROG --scenes large,files --scene large --out /tmp/run.md
  $PROG --fixture /var/tmp/cajonera-fixtures/medium-10k --out /tmp/r.md
EOF
}

FIXTURE=""
OUT=""
REPORT_DOCS=0
DO_BUILD=1
BIN=""
SCENE=""
SCENES=""
REPS=10
SIZE="1100x720"
SCALE="1"
DURATION=20
INTERVAL=0.5
RUN_WINDOW=1
RUN_TESTS=0
FORCE=0
CHECK=0
APP_ARGS=()

while [ $# -gt 0 ]; do
    case "$1" in
        --fixture)    [ $# -ge 2 ] || die "--fixture needs a value"; FIXTURE=$2; shift 2 ;;
        --fixture=*)  FIXTURE=${1#*=}; shift ;;
        --out)        [ $# -ge 2 ] || die "--out needs a value"; OUT=$2; shift 2 ;;
        --out=*)      OUT=${1#*=}; shift ;;
        --bin)        [ $# -ge 2 ] || die "--bin needs a value"; BIN=$2; shift 2 ;;
        --bin=*)      BIN=${1#*=}; shift ;;
        --report-docs) REPORT_DOCS=1; shift ;;
        --no-build)   DO_BUILD=0; shift ;;
        --scene)      [ $# -ge 2 ] || die "--scene needs a value"; SCENE=$2; shift 2 ;;
        --scene=*)    SCENE=${1#*=}; shift ;;
        --scenes)     [ $# -ge 2 ] || die "--scenes needs a value"; SCENES=$2; shift 2 ;;
        --scenes=*)   SCENES=${1#*=}; shift ;;
        --reps)       [ $# -ge 2 ] || die "--reps needs a value"; REPS=$2; shift 2 ;;
        --reps=*)     REPS=${1#*=}; shift ;;
        --size)       [ $# -ge 2 ] || die "--size needs a value"; SIZE=$2; shift 2 ;;
        --size=*)     SIZE=${1#*=}; shift ;;
        --scale)      [ $# -ge 2 ] || die "--scale needs a value"; SCALE=$2; shift 2 ;;
        --scale=*)    SCALE=${1#*=}; shift ;;
        --duration)   [ $# -ge 2 ] || die "--duration needs a value"; DURATION=$2; shift 2 ;;
        --duration=*) DURATION=${1#*=}; shift ;;
        --interval)   [ $# -ge 2 ] || die "--interval needs a value"; INTERVAL=$2; shift 2 ;;
        --interval=*) INTERVAL=${1#*=}; shift ;;
        --no-window)  RUN_WINDOW=0; shift ;;
        --tests)      RUN_TESTS=1; shift ;;
        --force)      FORCE=1; shift ;;
        --check)      CHECK=1; shift ;;
        --)           shift; APP_ARGS=("$@"); break ;;
        -h|--help)    usage; exit 0 ;;
        *)            die "unknown argument: $1 (try --help)" ;;
    esac
done

capture_env() {
    echo '## Environment'
    echo
    echo '```'
    echo "date:      $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "host:      $(uname -n)"
    echo "kernel:    $(uname -srm)"
    ( . /etc/os-release 2>/dev/null; echo "os:        ${PRETTY_NAME:-unknown}" )
    local cpu
    cpu=$(awk -F': ' '/^model name/ {print $2; exit}' /proc/cpuinfo 2>/dev/null)
    [ -n "$cpu" ] || cpu=$(lscpu 2>/dev/null | awk -F': +' '/Model name/ {print $2; exit}')
    echo "cpu:       ${cpu:-unknown}"
    echo "cores:     $(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null || echo unknown)"
    echo "ram:       $(awk '/^MemTotal:/ {printf "%.1f GiB", $2/1048576}' /proc/meminfo 2>/dev/null)"
    local gpu_driver=unknown drv
    for drv in /sys/class/drm/card*/device/driver; do
        [ -e "$drv" ] || continue
        gpu_driver=$(basename "$(readlink -f "$drv")")
        break
    done
    echo "gpu:       $gpu_driver"
    if have lspci; then
        lspci -nn 2>/dev/null | grep -Ei 'vga|3d controller|display controller' | sed 's/^/           /'
    fi
    echo "session:   ${XDG_SESSION_TYPE:-unknown} / ${XDG_CURRENT_DESKTOP:-unknown}"
    echo "rustc:     $(rustc -V 2>/dev/null || echo 'not installed')"
    echo "cargo:     $(cargo -V 2>/dev/null || echo 'not installed')"
    local commit dirty
    if have git; then
        commit=$(git -C "$REPO_ROOT" rev-parse --short HEAD 2>/dev/null) || commit='no commit'
        dirty=$(git -C "$REPO_ROOT" status --porcelain 2>/dev/null | wc -l | tr -d ' ')
    else
        commit='git not installed'
        dirty=0
    fi
    echo "git:       $commit ($dirty dirty path(s), nothing is committed by this script)"
    echo '```'
    echo
    if grep -qi microsoft /proc/version 2>/dev/null; then
        echo '> **WSL2 environment**: virtualized CPU and no target GPU. These numbers are'
        echo '> *not* target performance (docs/architecture.md §14).'
        echo
    fi
    if [ "${XDG_SESSION_TYPE:-}" != wayland ]; then
        echo '> **Warning**: not a Wayland session. Target measurements require KDE Plasma on Wayland.'
        echo
    fi
    case "${XDG_CURRENT_DESKTOP:-}" in
        *KDE*|*Plasma*) ;;
        *) echo '> **Warning**: KDE Plasma not detected in XDG_CURRENT_DESKTOP.'; echo ;;
    esac
}

# pctl FILE Q: the Q percentile (0..1) of one number per line, nearest rank.
pctl() {
    sort -n "$1" | awk -v q="$2" '{ a[NR] = $1 } END {
        if (NR == 0) { print "n/a"; exit }
        i = int(q * NR + 0.999999)
        if (i < 1) i = 1
        if (i > NR) i = NR
        printf "%.1f", a[i]
    }'
}

# Field from the last matching Rune summary line, e.g. "first frame 18.77 ms".
rune_field() { # LOG PATTERN
    grep -oE "$2" "$1" 2>/dev/null | tail -n 1
}

# Selected launch marks as a markdown table (all marks stay in the raw log).
mark_table() { # LOG
    awk '/^cajonera-mark / { m[$2] = $3 } END {
        split("loop.built text.begin app.setup.done window.created frame.first.presented text.complete input.ready startup.ready.end startup.hooks.end gpu.device gpu.window.warmed frame.first.build frame.first.encoded frame.first.on_display", names, " ")
        for (i = 1; i in names; i++) if (names[i] in m) printf "| %s | %.1f ms |\n", names[i], m[names[i]]
    }' "$1"
}

span_table() { # LOG
    awk '/^cajonera-span / { printf "| %s | %.1f ms |\n", $2, $3 }' "$1"
}

if [ "$CHECK" -eq 1 ]; then
    echo 'Cajonera measurement environment check'
    echo
    capture_env
    echo '## Tools'
    echo
    for tool in cargo rustc timeout awk sort seq lspci wtype ydotool grim magick convert; do
        if have "$tool"; then printf '  [ok]   %s\n' "$tool"; else printf '  [miss] %s\n' "$tool"; fi
    done
    echo
    echo 'Headless scene timing needs a built binary; windowed runs need a Wayland session.'
    exit 0
fi

[ "$RUN_WINDOW" -eq 1 ] || [ -n "$SCENES" ] || die "nothing to measure: pass --scenes and/or drop --no-window"
[ -n "$FIXTURE" ] && [ ! -d "$FIXTURE" ] && die "fixture is not a directory: $FIXTURE"
[ -n "$FIXTURE" ] && FIXTURE=$(cd -- "$FIXTURE" && pwd -P)

if [ "$REPORT_DOCS" -eq 1 ] && [ -n "$OUT" ]; then
    die "use either --out or --report-docs, not both"
fi
if [ "$REPORT_DOCS" -eq 0 ] && [ -z "$OUT" ]; then
    die "--out PATH is required (or pass --report-docs to write under docs/)"
fi

stamp=$(date -u +%Y%m%dT%H%M%SZ)
if [ "$REPORT_DOCS" -eq 1 ]; then
    OUT=$REPO_ROOT/docs/performance-${stamp}-$(uname -n).md
fi
case "$OUT" in
    /|"${HOME:-/nonexistent}") die "refusing output path: $OUT" ;;
esac
[ -d "$OUT" ] && die "--out is a directory: $OUT"
if [ -e "$OUT" ] && [ "$FORCE" -ne 1 ]; then
    die "refusing to overwrite $OUT (pass --force)"
fi
mkdir -p -- "$(dirname -- "$OUT")" || die "cannot create output directory for $OUT"

if [ -z "$BIN" ]; then
    if [ "$DO_BUILD" -eq 1 ]; then
        have cargo || die "cargo not found (build on the target machine or pass --bin)"
        build_args=(--release -p cajonera)
        [ -n "$SCENES" ] && build_args+=(--features rune/tooling)
        ( cd "$REPO_ROOT" && cargo build "${build_args[@]}" ) || die "release build failed"
    fi
    BIN=$REPO_ROOT/target/release/cajonera
fi
[ -x "$BIN" ] || die "binary not executable: $BIN"
BIN=$(cd -- "$(dirname -- "$BIN")" && pwd -P)/$(basename -- "$BIN")

LOG=${OUT}.app.log
SAMPLES=${OUT}.samples.tsv
SCENE_DIR=${OUT}.scenes
: > "$LOG"
printf 'elapsed_s\trss_kb\tthreads\tcpu_pct\n' > "$SAMPLES"

RUST_LOG=${RUST_LOG:-info,cajonera=debug,cajonera_core=debug}
export RUST_LOG
export CAJONERA_LAUNCH_MARKS=1
export RUNE_STARTUP_SPANS=1

# ---- headless scenes ---------------------------------------------------------
scene_rows=""
if [ -n "$SCENES" ]; then
    mkdir -p "$SCENE_DIR" || die "cannot create $SCENE_DIR"
    if [ "$SCENES" = all ]; then
        SCENES=$(bounded 15 "$BIN" --list-scenes 2>/dev/null | paste -sd, -)
        [ -n "$SCENES" ] || die "--list-scenes printed nothing; pass explicit --scenes"
    fi
    IFS=, read -r -a scene_list <<< "$SCENES"
    for scene in "${scene_list[@]}"; do
        [ -n "$scene" ] || continue
        ms_file=$SCENE_DIR/$scene.ms
        : > "$ms_file"
        for i in $(seq 1 "$REPS"); do
            start_ns=$(date +%s%N)
            bounded 180 "$BIN" --snap "$SCENE_DIR/$scene.png" --scene "$scene" --settle \
                --size "$SIZE" --scale "$SCALE" \
                > "$SCENE_DIR/$scene.$i.log" 2>&1
            code=$?
            end_ns=$(date +%s%N)
            [ "$code" -eq 0 ] || note "scene $scene rep $i exited $code (see $SCENE_DIR/$scene.$i.log)"
            awk -v ns=$(( end_ns - start_ns )) 'BEGIN { printf "%.1f\n", ns / 1e6 }' >> "$ms_file"
        done
        first=$(head -n 1 "$ms_file")
        mean=$(awk '{ s += $1 } END { if (NR) printf "%.1f", s/NR; else print "n/a" }' "$ms_file")
        last_log=$SCENE_DIR/$scene.$REPS.log
        gpu_init=$(rune_field "$last_log" 'gpu init [0-9.]+ ms')
        first_frame=$(rune_field "$last_log" 'first frame [0-9.]+ ms')
        nodes=$(rune_field "$last_log" 'layout nodes [0-9]+')
        glyphs=$(rune_field "$last_log" 'glyphs [0-9]+')
        scene_rows+="| $scene | $REPS | $first | $(pctl "$ms_file" 0.5) | $(pctl "$ms_file" 0.95) | $(sort -n "$ms_file" | tail -n 1) | $mean | ${gpu_init:-n/a} | ${first_frame:-n/a} | ${nodes:-n/a} | ${glyphs:-n/a} |"$'\n'
    done
    note "scenes measured: $SCENES (logs and raw ms under $SCENE_DIR)"
fi

# ---- windowed run -----------------------------------------------------------
app_exit="skipped"
samples_n=0
peak_rss=0
mean_cpu="n/a"
max_cpu="n/a"
peak_threads=0
if [ "$RUN_WINDOW" -eq 1 ]; then
    note "launching $(basename -- "$BIN")${SCENE:+ --scene $SCENE}"
    launch_args=()
    [ -n "$SCENE" ] && launch_args+=(--scene "$SCENE")
    launch_args+=("${APP_ARGS[@]+"${APP_ARGS[@]}"}")
    if [ -n "$FIXTURE" ]; then
        ( cd "$FIXTURE" && exec "$BIN" "${launch_args[@]+"${launch_args[@]}"}" ) >"$LOG" 2>&1 &
    else
        "$BIN" "${launch_args[@]+"${launch_args[@]}"}" >"$LOG" 2>&1 &
    fi
    pid=$!

    hz=$(getconf CLK_TCK 2>/dev/null || echo 100)
    start_ns=$(date +%s%N)
    prev_ns=$start_ns
    prev_ticks=0

    while kill -0 "$pid" 2>/dev/null; do
        now_ns=$(date +%s%N)
        rss=0
        threads=0
        if [ -r "/proc/$pid/status" ]; then
            rss=$(awk '/^VmRSS:/ {print $2}' "/proc/$pid/status")
            threads=$(awk '/^Threads:/ {print $2}' "/proc/$pid/status")
        fi
        ticks=0
        if [ -r "/proc/$pid/stat" ]; then
            ticks=$(awk '{ n = $0; sub(/^.*\) /, "", n); split(n, f, " "); print f[12] + f[13] }' "/proc/$pid/stat" 2>/dev/null)
        fi
        dt_ms=$(( (now_ns - prev_ns) / 1000000 ))
        dcpu=$(( ${ticks:-0} - prev_ticks ))
        cpu_pct=0
        if [ "$dt_ms" -gt 0 ] && [ "$dcpu" -ge 0 ]; then
            cpu_pct=$(awk -v d="$dcpu" -v hz="$hz" -v ms="$dt_ms" 'BEGIN { printf "%.1f", (d/hz)/(ms/1000)*100 }')
        fi
        elapsed_s=$(( (now_ns - start_ns) / 1000000000 ))
        printf '%s\t%s\t%s\t%s\n' "$elapsed_s" "${rss:-0}" "${threads:-0}" "$cpu_pct" >> "$SAMPLES"
        prev_ns=$now_ns
        prev_ticks=${ticks:-0}

        if [ "$elapsed_s" -ge "$DURATION" ]; then
            kill -TERM "$pid" 2>/dev/null
            for _ in $(seq 1 50); do
                kill -0 "$pid" 2>/dev/null || break
                sleep 0.1
            done
            kill -KILL "$pid" 2>/dev/null
            break
        fi
        sleep "$INTERVAL"
    done

    wait "$pid" 2>/dev/null
    app_exit=$?

    samples_n=$(( $(wc -l < "$SAMPLES") - 1 ))
    peak_rss=$(awk -F'\t' 'NR > 1 && $2 > m { m = $2 } END { print m + 0 }' "$SAMPLES")
    mean_cpu=$(awk -F'\t' 'NR > 1 { s += $4; n++ } END { if (n) printf "%.1f", s/n; else print "0.0" }' "$SAMPLES")
    max_cpu=$(awk -F'\t' 'NR > 1 && $4 > m { m = $4 } END { printf "%.1f", m + 0 }' "$SAMPLES")
    peak_threads=$(awk -F'\t' 'NR > 1 && $3 > m { m = $3 } END { print m + 0 }' "$SAMPLES")
fi

# ---- optional tests ---------------------------------------------------------
tests_wall=""
tests_result=""
if [ "$RUN_TESTS" -eq 1 ]; then
    have cargo || die "--tests needs cargo"
    test_start=$(date +%s%N)
    ( cd "$REPO_ROOT" && cargo test -p cajonera ) > "$OUT.tests.log" 2>&1
    test_code=$?
    test_end=$(date +%s%N)
    tests_wall=$(awk -v ns=$(( test_end - test_start )) 'BEGIN { printf "%.1f s", ns / 1e9 }')
    tests_result=$(grep -E '^test result:' "$OUT.tests.log" | tail -n 1)
    [ "$test_code" -eq 0 ] || tests_result="${tests_result:-failed} (cargo exit $test_code)"
fi

# ---- report -----------------------------------------------------------------
{
    echo '# Cajonera measurement report'
    echo
    echo "- generated: \`$stamp\`"
    echo "- fixture (working directory only): \`${FIXTURE:-none}\`"
    echo "- windowed scene: \`${SCENE:-real session/home}\` (windowed run: $RUN_WINDOW)"
    echo "- binary: \`$BIN\`"
    echo "- window sampling: ${DURATION}s every ${INTERVAL}s"
    [ -n "$SCENES" ] && echo "- headless scenes: \`$SCENES\`, $REPS reps, ${SIZE} at scale ${SCALE}"
    echo
    capture_env
    echo '## Build and binary'
    echo
    echo '```'
    echo "binary:   $BIN"
    echo "size:     $(stat -c '%s bytes' "$BIN" 2>/dev/null || echo unknown) ($(awk -v b="$(stat -c '%s' "$BIN" 2>/dev/null || echo 0)" 'BEGIN { printf "%.1f", b/1048576 }') MiB)"
    if [ -e "$REPO_ROOT/target/debug/cajonera" ]; then
        echo "debug:    $(stat -c '%s bytes' "$REPO_ROOT/target/debug/cajonera" 2>/dev/null) ($(awk -v b="$(stat -c '%s' "$REPO_ROOT/target/debug/cajonera" 2>/dev/null || echo 0)" 'BEGIN { printf "%.1f", b/1048576 }') MiB)"
    fi
    echo "rustc:    $(rustc -V 2>/dev/null || echo unknown)"
    echo "cargo:    $(cargo -V 2>/dev/null || echo unknown)"
    echo '```'
    echo
    if [ -n "$SCENES" ]; then
        echo '## Headless scenes (wall time, ms)'
        echo
        echo '_Wall time of one process: startup, GPU init, scene build, layout, render, readback and PNG write._'
        echo
        echo '| scene | n | first | p50 | p95 | max | mean | gpu init | first frame | layout nodes | glyphs |'
        echo '|---|---|---|---|---|---|---|---|---|---|---|'
        printf '%s' "$scene_rows"
        echo
    fi
    if [ "$RUN_WINDOW" -eq 1 ]; then
        echo '## Startup marks (windowed run)'
        echo
        echo '_Milliseconds since process start, from Rune launch marks. Full list in the app log._'
        echo
        echo '| mark | time |'
        echo '|---|---|'
        mark_table "$LOG"
        echo
        if [ -n "$(span_table "$LOG")" ]; then
            echo '| startup span | duration |'
            echo '|---|---|'
            span_table "$LOG"
            echo
        fi
        echo '## Process samples'
        echo
        echo '| metric | value |'
        echo '|---|---|'
        printf '| samples | %s |\n' "$samples_n"
        printf '| peak RSS | %.1f MiB |\n' "$(awk -v kb="$peak_rss" 'BEGIN { print kb/1024 }')"
        printf '| mean CPU | %s %% |\n' "$mean_cpu"
        printf '| max CPU | %s %% |\n' "$max_cpu"
        printf '| peak threads | %s |\n' "$peak_threads"
        printf '| app exit code | %s |\n' "$app_exit"
        echo
        echo "Raw samples: \`$SAMPLES\`"
        echo
    fi
    if [ "$RUN_TESTS" -eq 1 ]; then
        echo '## Tests'
        echo
        echo "- \`cargo test -p cajonera\`: $tests_wall"
        echo "- $tests_result"
        echo "- log: \`$OUT.tests.log\`"
        echo
    fi
    echo '## Limitations'
    echo
    echo '- Headless runs use an offscreen GPU surface: no window, no real frame pacing, no input.'
    echo '- Wall time includes process startup and PNG encoding; compare runs, not absolute frames.'
    echo '- Windowed RSS/CPU are sampled from /proc; CPU is percent of one core.'
    echo '- A windowed run cannot be pointed at a fixture yet: the app has no path argument.'
    echo '- WSL2 has a virtualized CPU and no target GPU; never report these as target numbers.'
    echo '- Real 60/120 Hz frame times under scrolling and interaction need input automation + --trace.'
    echo
    echo '## App log'
    echo
    echo "Full log: \`$LOG\` (RUST_LOG=$RUST_LOG, CAJONERA_LAUNCH_MARKS=1)"
} > "$OUT"

printf 'Report: %s\n' "$OUT"
if [ "$RUN_WINDOW" -eq 1 ]; then
    printf 'Samples: %s (%s samples, peak RSS %.1f MiB, mean CPU %s%%)\n' "$SAMPLES" "$samples_n" "$(awk -v kb="$peak_rss" 'BEGIN { print kb/1024 }')" "$mean_cpu"
fi