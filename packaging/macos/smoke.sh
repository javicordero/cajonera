#!/usr/bin/env bash
# Usage: smoke.sh ZIP [--window-only]. Release binaries cannot render snapshots.
set -euo pipefail
tmp=$(mktemp -d)
pid=
cleanup() {
    if [[ -n "$pid" ]]; then
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    fi
    rm -rf "$tmp"
}
trap cleanup EXIT
ditto -x -k "${1:?expected a Cajonera zip}" "$tmp"
app="$tmp/Cajonera.app"
codesign --verify --deep --strict "$app"
bin="$app/Contents/MacOS/cajonera"
if [[ "${2:-}" != --window-only ]]; then
echo 'Rendering the files scene'
python3 - "$bin" "$tmp/files.png" <<'PY'
import subprocess
import sys

subprocess.run([sys.argv[1], "--snap", sys.argv[2], "--scene", "files", "--settle"],
               check=True, timeout=180)
PY
test -s "$tmp/files.png"
sips -g pixelWidth -g pixelHeight "$tmp/files.png"
fi
echo 'Checking native window presentation'
CAJONERA_LAUNCH_MARKS=1 "$bin" --scene files >"$tmp/window.log" 2>&1 &
pid=$!
for ((i=0; i<60; i++)); do
    kill -0 "$pid" 2>/dev/null || break
    if grep -q '^cajonera-first-frame$' "$tmp/window.log"; then
        echo 'Window presented its first frame'
        exit 0
    fi
    sleep 1
done
cat "$tmp/window.log" >&2
exit 1
