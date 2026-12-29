#!/usr/bin/env bash
# Per-user macOS installer for Cajonera.app.
# Installs into ~/Applications by default and optionally configures Cajonera
# as the user's default file manager (NSFileViewer + public.folder) with backup
# and clean restore to Finder.
set -euo pipefail

BUNDLE_ID="com.github.javicordero.cajonera"
APP_NAME="Cajonera.app"
DEST_DIR="${DEST_DIR:-$HOME/Applications}"
BACKUP_DIR="$HOME/Library/Application Support/cajonera"
BACKUP_FILE="$BACKUP_DIR/default-file-manager-backup.json"
LS_PLIST="$HOME/Library/Preferences/com.apple.LaunchServices/com.apple.launchservices.secure.plist"

SOURCE=""
DEFAULT_FM="ask"
RESTORE_ONLY=0

usage() {
    cat <<'EOF'
Usage: packaging/macos/install.sh [OPTIONS]

Install Cajonera.app for the current macOS user (default: ~/Applications).

Options:
  --app PATH                     Path to Cajonera.app or a Cajonera-*.zip archive.
  --dest DIR                     Destination folder (default: ~/Applications).
  --default-file-manager         Set Cajonera as default file manager (no prompt).
  --no-default-file-manager      Keep the current default file manager (no prompt).
  --restore-default-file-manager Restore previous default file manager (Finder) and exit.
  -h, --help                     Show this help message.
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --app)
            SOURCE="${2:?--app requires a path}"
            shift 2
            ;;
        --dest)
            DEST_DIR="${2:?--dest requires a directory}"
            shift 2
            ;;
        --default-file-manager)
            DEFAULT_FM="yes"
            shift
            ;;
        --no-default-file-manager)
            DEFAULT_FM="no"
            shift
            ;;
        --restore-default-file-manager)
            RESTORE_ONLY=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "Unknown option: $1" >&2
            usage >&2
            exit 1
            ;;
    esac
done

update_lshandlers_set() {
    python3 - "$LS_PLIST" "$BACKUP_FILE" "$BUNDLE_ID" <<'PY'
import json
import os
import plistlib
import sys

ls_plist, backup_file, bundle_id = sys.argv[1:4]

data = {}
if os.path.exists(ls_plist):
    with open(ls_plist, "rb") as f:
        data = plistlib.load(f)

handlers = list(data.get("LSHandlers", []))
prev_folder_handlers = [
    h for h in handlers
    if isinstance(h, dict) and h.get("LSHandlerContentType") == "public.folder"
]

if os.path.exists(backup_file):
    with open(backup_file, "r", encoding="utf-8") as f:
        backup = json.load(f)
else:
    backup = {}

if "previous_public_folder_handlers" not in backup:
    backup["previous_public_folder_handlers"] = prev_folder_handlers
    os.makedirs(os.path.dirname(backup_file), exist_ok=True)
    with open(backup_file, "w", encoding="utf-8") as f:
        json.dump(backup, f, indent=2)

# Replace any existing public.folder handler idempotently with Cajonera.
filtered = [
    h for h in handlers
    if not (isinstance(h, dict) and h.get("LSHandlerContentType") == "public.folder")
]
filtered.append({
    "LSHandlerContentType": "public.folder",
    "LSHandlerRoleAll": bundle_id,
})
data["LSHandlers"] = filtered
os.makedirs(os.path.dirname(ls_plist), exist_ok=True)
with open(ls_plist, "wb") as f:
    plistlib.dump(data, f, fmt=plistlib.FMT_BINARY)
PY
}

update_lshandlers_restore() {
    python3 - "$LS_PLIST" "$BACKUP_FILE" "$BUNDLE_ID" <<'PY'
import json
import os
import plistlib
import sys

ls_plist, backup_file, bundle_id = sys.argv[1:4]

prev_handlers = []
if os.path.exists(backup_file):
    with open(backup_file, "r", encoding="utf-8") as f:
        backup = json.load(f)
    prev_handlers = backup.get("previous_public_folder_handlers", [])

if not os.path.exists(ls_plist):
    sys.exit(0)

with open(ls_plist, "rb") as f:
    data = plistlib.load(f)

handlers = list(data.get("LSHandlers", []))
filtered = [
    h for h in handlers
    if not (
        isinstance(h, dict)
        and h.get("LSHandlerContentType") == "public.folder"
        and h.get("LSHandlerRoleAll") == bundle_id
    )
]
if prev_handlers:
    # Avoid duplicating restored handlers if already present.
    for h in prev_handlers:
        if h not in filtered:
            filtered.append(h)

data["LSHandlers"] = filtered
with open(ls_plist, "wb") as f:
    plistlib.dump(data, f, fmt=plistlib.FMT_BINARY)
PY
}

set_default_file_manager() {
    mkdir -p "$BACKUP_DIR"

    if [[ ! -f "$BACKUP_FILE" ]]; then
        prev_viewer=""
        if prev_viewer=$(defaults read -g NSFileViewer 2>/dev/null); then
            python3 - "$BACKUP_FILE" "$prev_viewer" <<'PY'
import json, sys
with open(sys.argv[1], "w", encoding="utf-8") as f:
    json.dump({"previous_ns_file_viewer": sys.argv[2]}, f, indent=2)
PY
        else
            python3 - "$BACKUP_FILE" <<'PY'
import json, sys
with open(sys.argv[1], "w", encoding="utf-8") as f:
    json.dump({"previous_ns_file_viewer": None}, f, indent=2)
PY
        fi
    fi

    defaults write -g NSFileViewer -string "$BUNDLE_ID"
    update_lshandlers_set

    echo "Cajonera set as default file manager (NSFileViewer + public.folder)."
    echo "Backup saved to: $BACKUP_FILE"
    echo "To restore Finder later, run: packaging/macos/install.sh --restore-default-file-manager"
}

restore_default_file_manager() {
    if [[ -f "$BACKUP_FILE" ]]; then
        prev_viewer=$(python3 - "$BACKUP_FILE" <<'PY'
import json, sys
with open(sys.argv[1], "r", encoding="utf-8") as f:
    val = json.load(f).get("previous_ns_file_viewer")
print("" if val is None else val)
PY
)
        if [[ -n "$prev_viewer" ]]; then
            defaults write -g NSFileViewer -string "$prev_viewer"
        else
            defaults delete -g NSFileViewer 2>/dev/null || true
        fi
        update_lshandlers_restore
        rm -f "$BACKUP_FILE"
        echo "Restored previous default file manager configuration."
    else
        current=$(defaults read -g NSFileViewer 2>/dev/null || true)
        if [[ "$current" == "$BUNDLE_ID" ]]; then
            defaults delete -g NSFileViewer 2>/dev/null || true
        fi
        update_lshandlers_restore
        echo "Cleared Cajonera default file manager settings (Finder restored)."
    fi
}

if [[ "$RESTORE_ONLY" -eq 1 ]]; then
    restore_default_file_manager
    exit 0
fi

# Locate source app bundle or zip if not explicitly passed.
if [[ -z "$SOURCE" ]]; then
    if [[ -d "./$APP_NAME" ]]; then
        SOURCE="./$APP_NAME"
    else
        repo_root="$(cd "$(dirname "$0")/../.." && pwd)"
        latest_zip=$(ls -t "$repo_root"/packaging/out/Cajonera-*-macos-*.zip 2>/dev/null | head -n 1 || true)
        if [[ -n "$latest_zip" ]]; then
            SOURCE="$latest_zip"
        else
            echo "No Cajonera.app or macOS ZIP found. Pass --app <path>." >&2
            exit 1
        fi
    fi
fi

tmp_dir=""
cleanup() {
    if [[ -n "$tmp_dir" && -d "$tmp_dir" ]]; then
        rm -rf "$tmp_dir"
    fi
}
trap cleanup EXIT

app_src="$SOURCE"
if [[ -f "$SOURCE" && "$SOURCE" == *.zip ]]; then
    tmp_dir=$(mktemp -d "${TMPDIR:-/tmp}/cajonera-install.XXXXXXXX")
    ditto -x -k "$SOURCE" "$tmp_dir"
    app_src="$tmp_dir/$APP_NAME"
fi

if [[ ! -d "$app_src" || ! -f "$app_src/Contents/Info.plist" ]]; then
    echo "Invalid app bundle: $app_src" >&2
    exit 1
fi

mkdir -p "$DEST_DIR"
target_app="$DEST_DIR/$APP_NAME"
rm -rf "$target_app"
ditto "$app_src" "$target_app"
echo "Installed: $target_app"

LSREGISTER="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ -x "$LSREGISTER" ]]; then
    "$LSREGISTER" -f "$target_app" >/dev/null 2>&1 || true
fi

case "$DEFAULT_FM" in
    yes)
        set_default_file_manager
        ;;
    no)
        echo "Keeping current default file manager."
        ;;
    ask)
        if [[ -t 0 ]]; then
            printf "Set Cajonera as your default file manager for folders? [y/N] "
            read -r reply
            case "$reply" in
                [yY]|[yY][eE][sS]|[sS]|[sS][iI])
                    set_default_file_manager
                    ;;
                *)
                    echo "Keeping current default file manager."
                    ;;
            esac
        else
            echo "Non-interactive session: leaving default file manager unchanged."
            echo "Pass --default-file-manager to set Cajonera as default."
        fi
        ;;
esac
