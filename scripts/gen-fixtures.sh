#!/usr/bin/env bash
# gen-fixtures.sh - reproducible Cajonera fixture trees for Linux / WSL2.
#
# Creates the standard fixture sets under an explicitly passed target directory:
#   empty/  small-N/  medium-N/  large-N/  deep/  mixed/  photos/
#
# Sizes are parameterized. The run is idempotent: a set whose parameters did not
# change since the last run is skipped, unless --recreate is passed.
#
# Safety: the target must be an explicit absolute path. It is refused when it is
# a system root, $HOME, an ancestor of $HOME, or a Windows system directory under
# /mnt/<drive>. Nothing is written outside the target directory.
#
# Usage: see --help or scripts/README.md.

set -uo pipefail

PROG=$(basename -- "$0")

die() { printf '%s: error: %s\n' "$PROG" "$*" >&2; exit 1; }
note() { printf '  note: %s\n' "$*"; }

usage() {
    cat <<EOF
Usage: $PROG --target DIR [options]

Generates reproducible fixture trees for Cajonera inside DIR.

Options:
  --target DIR          required, absolute path; created if missing
  --sets "a b c"        subset of: empty small medium large deep mixed photos
                        (default: all of them)
  --small N             files in small-N        (default 100)
  --medium N            files in medium-N       (default 10000)
  --large N             files in large-N        (default 100000)
  --deep-levels N       nesting levels in deep/ (default 50)
  --photos N            images in photos/       (default 200)
  --large-file-mb N     size of the big files in mixed/ (default 10)
  --recreate            delete and regenerate every requested set
  -h, --help            show this help

The generated counts are recorded in DIR/.cajonera-fixtures/manifest;
re-running with the same parameters skips the work.
EOF
}

TARGET=""
SETS="empty small medium large deep mixed photos"
SMALL=100
MEDIUM=10000
LARGE=100000
DEEP_LEVELS=50
PHOTOS=200
LARGE_FILE_MB=10
RECREATE=0

while [ $# -gt 0 ]; do
    case "$1" in
        --target)      [ $# -ge 2 ] || die "--target needs a value"; TARGET=$2; shift 2 ;;
        --target=*)    TARGET=${1#*=}; shift ;;
        --sets)        [ $# -ge 2 ] || die "--sets needs a value"; SETS=$2; shift 2 ;;
        --sets=*)      SETS=${1#*=}; shift ;;
        --small)       [ $# -ge 2 ] || die "--small needs a value"; SMALL=$2; shift 2 ;;
        --small=*)     SMALL=${1#*=}; shift ;;
        --medium)      [ $# -ge 2 ] || die "--medium needs a value"; MEDIUM=$2; shift 2 ;;
        --medium=*)    MEDIUM=${1#*=}; shift ;;
        --large)       [ $# -ge 2 ] || die "--large needs a value"; LARGE=$2; shift 2 ;;
        --large=*)     LARGE=${1#*=}; shift ;;
        --deep-levels) [ $# -ge 2 ] || die "--deep-levels needs a value"; DEEP_LEVELS=$2; shift 2 ;;
        --deep-levels=*) DEEP_LEVELS=${1#*=}; shift ;;
        --photos)      [ $# -ge 2 ] || die "--photos needs a value"; PHOTOS=$2; shift 2 ;;
        --photos=*)    PHOTOS=${1#*=}; shift ;;
        --large-file-mb) [ $# -ge 2 ] || die "--large-file-mb needs a value"; LARGE_FILE_MB=$2; shift 2 ;;
        --large-file-mb=*) LARGE_FILE_MB=${1#*=}; shift ;;
        --recreate)    RECREATE=1; shift ;;
        -h|--help)     usage; exit 0 ;;
        *)             die "unknown argument: $1 (try --help)" ;;
    esac
done

[ -n "$TARGET" ] || die "--target DIR is required"
[ "$DEEP_LEVELS" -ge 1 ] 2>/dev/null || die "--deep-levels must be >= 1"
for pair in "small:$SMALL" "medium:$MEDIUM" "large:$LARGE" "photos:$PHOTOS" "large-file-mb:$LARGE_FILE_MB"; do
    name=${pair%%:*}; value=${pair#*:}
    case "$value" in ''|*[!0-9]*) die "--$name must be a non-negative integer (got '$value')" ;; esac
done

# ---------------------------------------------------------------------------
# safety: refuse dangerous roots
# ---------------------------------------------------------------------------

case "$TARGET" in
    /*) ;;
    *) die "use an absolute target path (got '$TARGET')" ;;
esac

if command -v realpath >/dev/null 2>&1; then
    TARGET=$(realpath -m -- "$TARGET")
else
    TARGET=${TARGET%/}; [ -n "$TARGET" ] || TARGET=/
fi

[ "$TARGET" != "/" ] || die "refusing to use / as target"

if [ -z "${HOME:-}" ]; then
    HOME=$(getent passwd "$(id -u)" 2>/dev/null | cut -d: -f6)
fi
if [ -n "${HOME:-}" ]; then
    home=$HOME
    command -v realpath >/dev/null 2>&1 && home=$(realpath -m -- "$HOME")
    [ "$TARGET" != "$home" ] || die "refusing to use \$HOME as target"
    case "$home/" in
        "$TARGET"/*) die "refusing target $TARGET because it contains \$HOME ($home)" ;;
    esac
fi

for sysdir in /bin /boot /dev /etc /home /lib /lib32 /lib64 /mnt /proc /root /run /sbin /sys /tmp /usr /var; do
    [ "$TARGET" != "$sysdir" ] || die "refusing system directory $sysdir as target"
done

case "$TARGET" in
    /mnt/[A-Za-z]/Windows|/mnt/[A-Za-z]/Windows/*|/mnt/[A-Za-z]/"Program Files"|/mnt/[A-Za-z]/"Program Files"/*|/mnt/[A-Za-z]/"Program Files (x86)"|/mnt/[A-Za-z]/"Program Files (x86)"/*|/mnt/[A-Za-z]/ProgramData|/mnt/[A-Za-z]/ProgramData/*)
        die "refusing Windows system directory $TARGET" ;;
esac

mkdir -p -- "$TARGET" || die "cannot create target: $TARGET"
[ -d "$TARGET" ] || die "target is not a directory: $TARGET"
[ -w "$TARGET" ] || die "target is not writable: $TARGET"

# ---------------------------------------------------------------------------
# manifest (idempotency)
# ---------------------------------------------------------------------------

MANIFEST_DIR=$TARGET/.cajonera-fixtures
MANIFEST=$MANIFEST_DIR/manifest
mkdir -p -- "$MANIFEST_DIR"

declare -A M_DIR=() M_DESC=() M_ITEMS=()
if [ -f "$MANIFEST" ]; then
    while IFS='|' read -r s d desc items; do
        [ -n "${s:-}" ] || continue
        M_DIR[$s]=$d
        M_DESC[$s]=$desc
        M_ITEMS[$s]=${items:-}
    done < "$MANIFEST"
fi

fmt_count() {
    local n=$1
    if [ "$n" -ge 1000 ] && [ $((n % 1000)) -eq 0 ]; then
        local k=$((n / 1000))
        if [ "$k" -ge 1000 ] && [ $((k % 1000)) -eq 0 ]; then
            printf '%dm' $((k / 1000))
        else
            printf '%dk' "$k"
        fi
    else
        printf '%s' "$n"
    fi
}

now_ms() { date +%s%3N; }

# ---------------------------------------------------------------------------
# generators
# ---------------------------------------------------------------------------

gen_files() { # dir count
    local dir=$1 count=$2 i name
    mkdir -p -- "$dir"
    for ((i = 0; i < count; i++)); do
        printf -v name 'file-%06d.dat' "$i"
        printf 'fixture %s\n' "$name" > "$dir/$name"
    done
    printf '%s' "$count"
}

gen_deep() { # dir levels
    local dir=$1 levels=$2 p l name
    mkdir -p -- "$dir"
    p=$dir
    for ((l = 1; l <= levels; l++)); do
        printf -v name 'level-%02d' "$l"
        p=$p/$name
        mkdir -p -- "$p"
        printf 'level %d\n' "$l" > "$p/level.txt"
    done
    printf 'bottom\n' > "$p/deepest.txt"
    printf '%s' $((levels + 1))
}

gen_mixed() { # dir large_mb
    local dir=$1 mb=$2 count=0 n
    mkdir -p -- "$dir"
    local names=(
        'file with spaces.txt'
        'Ünïcødé-ñ.txt'
        '日本語-ファイル.txt'
        'emoji-😀.txt'
        'plain.txt'
        '.hidden-file'
        '.env'
    )
    for n in "${names[@]}"; do
        printf 'mixed fixture: %s\n' "$n" > "$dir/$n"
        count=$((count + 1))
    done
    mkdir -p -- "$dir/.hidden-dir" "$dir/dir with spaces"
    printf 'hidden dir\n' > "$dir/.hidden-dir/inside.txt"; count=$((count + 1))
    printf 'spaces\n' > "$dir/dir with spaces/inside.txt"; count=$((count + 1))
    dd if=/dev/zero of="$dir/large-a.bin" bs=1M count="$mb" status=none; count=$((count + 1))
    dd if=/dev/zero of="$dir/large-b.bin" bs=1M count="$mb" status=none; count=$((count + 1))
    printf 'read-only\n' > "$dir/readonly.txt"
    chmod 444 -- "$dir/readonly.txt"
    count=$((count + 1))
    ln -sfn -- 'plain.txt' "$dir/link-to-file.txt"; count=$((count + 1))
    ln -sfn -- '.hidden-dir' "$dir/link-to-dir"; count=$((count + 1))
    ln -sfn -- 'does-not-exist.txt' "$dir/broken-link.txt"; count=$((count + 1))
    printf '%s' "$count"
}

gen_photos() { # dir count
    local dir=$1 count=$2 i tool="" name
    mkdir -p -- "$dir"
    if command -v magick >/dev/null 2>&1; then tool=magick
    elif command -v convert >/dev/null 2>&1; then tool=convert
    elif command -v ffmpeg >/dev/null 2>&1; then tool=ffmpeg
    elif command -v python3 >/dev/null 2>&1 && python3 -c 'import PIL' >/dev/null 2>&1; then tool=python3
    fi

    if [ -n "$tool" ]; then
        for ((i = 0; i < count; i++)); do
            printf -v name 'photo-%03d.png' "$i"
            case "$tool" in
                magick|convert)
                    "$tool" -size 64x64 "xc:hsl($((i * 7 % 360)),70%,50%)" "$dir/$name" ;;
                ffmpeg)
                    ffmpeg -loglevel error -y -f lavfi -i "color=c=0x$(printf '%06x' $(((i * 2654435761) & 0xffffff))):s=64x64" -frames:v 1 "$dir/$name" ;;
                python3)
                    python3 - "$dir/$name" "$i" <<'PY'
from PIL import Image
import sys
path, i = sys.argv[1], int(sys.argv[2])
Image.new('RGB', (64, 64), ((i * 37) % 256, (i * 91) % 256, (i * 53) % 256)).save(path)
PY
                    ;;
            esac
        done
        printf 'photos generated with %s\n' "$tool" >&2
    else
        for ((i = 0; i < count; i++)); do
            printf -v name 'photo-%03d.txt' "$i"
            printf 'photo placeholder %d\n' "$i" > "$dir/$name"
        done
        {
            printf 'No image generation tool (magick/convert/ffmpeg/Pillow) was available.\n'
            printf 'Wrote %d plain text placeholders instead of PNGs.\n' "$count"
        } > "$dir/NOTE.txt"
    fi
    printf '%s' "$count"
}

# ---------------------------------------------------------------------------
# main loop
# ---------------------------------------------------------------------------

results=""
total_sets=0
total_seconds=0

for set in $SETS; do
    case "$set" in
        empty)  dir="empty";             desc="empty" ;;
        small)  dir="small-$(fmt_count "$SMALL")";   desc="files=$SMALL" ;;
        medium) dir="medium-$(fmt_count "$MEDIUM")"; desc="files=$MEDIUM" ;;
        large)  dir="large-$(fmt_count "$LARGE")";   desc="files=$LARGE" ;;
        deep)   dir="deep";              desc="levels=$DEEP_LEVELS" ;;
        mixed)  dir="mixed";             desc="largeMb=$LARGE_FILE_MB" ;;
        photos) dir="photos";            desc="photos=$PHOTOS" ;;
        *) die "unknown set '$set' (valid: empty small medium large deep mixed photos)" ;;
    esac

    cur_dir=${M_DIR[$set]:-}
    cur_desc=${M_DESC[$set]:-}
    started=$(now_ms)

    if [ "$RECREATE" -eq 0 ] && [ "$cur_dir" = "$dir" ] && [ "$cur_desc" = "$desc" ] && [ -d "$TARGET/$dir" ]; then
        status=skipped
        items=${M_ITEMS[$set]:--}
        elapsed=$(( $(now_ms) - started ))
        printf '%-6s %-14s %8s items  %-8s %6sms\n' "$set" "$dir" "$items" "$status" "$elapsed"
        continue
    fi

    # remove the previous directory for this set (validated name only)
    if [ -n "$cur_dir" ]; then
        case "$cur_dir" in
            *[!A-Za-z0-9._-]*|.|..) note "ignoring suspicious manifest entry '$cur_dir'" ;;
            *) [ -d "$TARGET/$cur_dir" ] && rm -rf -- "$TARGET/$cur_dir" ;;
        esac
    fi
    [ -d "$TARGET/$dir" ] && rm -rf -- "$TARGET/$dir"

    printf 'generating %s (%s) ...\n' "$dir" "$desc" >&2
    mkdir -p -- "$TARGET/$dir"

    case "$set" in
        empty)  items=0 ;;
        small)  items=$(gen_files "$TARGET/$dir" "$SMALL") ;;
        medium) items=$(gen_files "$TARGET/$dir" "$MEDIUM") ;;
        large)  items=$(gen_files "$TARGET/$dir" "$LARGE") ;;
        deep)   items=$(gen_deep "$TARGET/$dir" "$DEEP_LEVELS") ;;
        mixed)  items=$(gen_mixed "$TARGET/$dir" "$LARGE_FILE_MB") ;;
        photos)
            items=$(gen_photos "$TARGET/$dir" "$PHOTOS")
            [ -f "$TARGET/$dir/NOTE.txt" ] && note "photos: no image tool; wrote plain placeholders, see $dir/NOTE.txt"
            ;;
    esac

    M_DIR[$set]=$dir
    M_DESC[$set]=$desc
    M_ITEMS[$set]=$items

    elapsed=$(( $(now_ms) - started ))
    total_seconds=$((total_seconds + elapsed))
    total_sets=$((total_sets + 1))
    printf '%-6s %-14s %8s items  %-8s %6sms\n' "$set" "$dir" "$items" created "$elapsed"
done

# persist the manifest (union of previous and current entries)
{
    for key in "${!M_DIR[@]}"; do
        printf '%s|%s|%s|%s\n' "$key" "${M_DIR[$key]}" "${M_DESC[$key]}" "${M_ITEMS[$key]:-}"
    done | sort
} > "$MANIFEST.tmp" && mv -- "$MANIFEST.tmp" "$MANIFEST"

printf '\nFixture root: %s\n' "$TARGET"
printf 'Done: %s set(s) created, %sms total. Manifest: %s\n' "$total_sets" "$total_seconds" "$MANIFEST"