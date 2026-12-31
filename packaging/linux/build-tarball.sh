#!/bin/sh
# Builds the portable Cajonera tarball (.tar.gz) on Linux.
#
# Layout of Cajonera-<version>-<uname -m>.tar.gz:
#   cajonera        release binary
#   install.sh      per-user install into ~/.local (no root)
#   README.txt
#   usr/share/...   desktop entry and hicolor icons
#
# Usage:
#   packaging/linux/build-tarball.sh
#   packaging/linux/build-tarball.sh --skip-build
#   packaging/linux/build-tarball.sh --binary path/to/cajonera
#   packaging/linux/build-tarball.sh --output dir
#
# Linux-only for the real binary; the archive layout can be staged anywhere.

set -eu

LINUX_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$LINUX_DIR/common.sh"

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

OUTPUT_DIR=$LINUX_DIR/out
BINARY=
SKIP_BUILD=0

while [ $# -gt 0 ]; do
    case $1 in
        --binary)
            [ $# -ge 2 ] || die "--binary needs a path"
            BINARY=$2
            shift 2
            ;;
        --output)
            [ $# -ge 2 ] || die "--output needs a directory"
            OUTPUT_DIR=$2
            shift 2
            ;;
        --skip-build)
            SKIP_BUILD=1
            shift
            ;;
        -h | --help)
            usage
            exit 0
            ;;
        *) die "unknown option: $1 (see --help)" ;;
    esac
done

VERSION=$(app_version)
MACHINE=$(uname -m)
TARGET_DIR=${CARGO_TARGET_DIR:-$REPO_ROOT/target}
if [ -z "$BINARY" ]; then
    BINARY=$TARGET_DIR/release/$APP_NAME
    if [ "$SKIP_BUILD" -eq 0 ]; then
        note "Building $APP_NAME $VERSION: cargo build --release --locked -p cajonera"
        (cd "$REPO_ROOT" && cargo build --release --locked -p cajonera)
    elif [ ! -f "$BINARY" ]; then
        die "--skip-build: $BINARY does not exist"
    fi
fi
[ -f "$BINARY" ] || die "binary not found: $BINARY"
check_elf "$BINARY"

mkdir -p "$OUTPUT_DIR"
STAGE=$(mktemp -d "${TMPDIR:-/tmp}/cajonera-tarball.XXXXXX")
trap 'rm -rf "$STAGE"' EXIT INT TERM HUP
NAME=Cajonera-${VERSION}-${MACHINE}
ROOT=$STAGE/$NAME

install -Dm755 "$BINARY" "$ROOT/$APP_NAME"
install_metadata "$ROOT"
install_docs "$ROOT"
install -Dm644 "$REPO_ROOT/LICENSE" "$ROOT/LICENSE"

cat > "$ROOT/install.sh" <<'INSTALL'
#!/usr/bin/env bash
# Installs Cajonera for the current user under ${PREFIX:-$HOME/.local}.
set -euo pipefail
here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
prefix="${PREFIX:-$HOME/.local}"
bin_dir="$prefix/bin"
apps_dir="$prefix/share/applications"
icon_root="$prefix/share/icons/hicolor"
default_fm_mode="ask"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --default-file-manager)
      default_fm_mode="yes"
      shift
      ;;
    --no-default-file-manager)
      default_fm_mode="no"
      shift
      ;;
    -h | --help)
      printf 'Usage: %s [--default-file-manager | --no-default-file-manager]\n' "$0"
      printf 'Installs Cajonera under PREFIX (default: ~/.local).\n'
      exit 0
      ;;
    *)
      printf 'error: unknown option: %s (see --help)\n' "$1" >&2
      exit 1
      ;;
  esac
done

install -Dm755 "$here/cajonera" "$bin_dir/cajonera"
cp -R "$here/usr/." "$prefix/"

# Plasma may have a different PATH from the user's shell. Quote the absolute
# executable for the desktop entry, including the second layer of key escaping.
executable="$(realpath -- "$bin_dir/cajonera")"
[[ "$executable" != *$'\n'* && "$executable" != *$'\r'* ]] || {
  printf 'error: unsupported newline in install path\n' >&2
  exit 1
}
executable=${executable//\\/\\\\}
executable=${executable//\"/\\\"}
executable=${executable//\$/\\\$}
executable=${executable//\`/\\\`}
executable=${executable//\\/\\\\}
executable=${executable//%/%%}
install -d "$apps_dir"
entry=$(mktemp "$apps_dir/.cajonera.XXXXXXXX")
trap 'rm -f -- "$entry"' EXIT
while IFS= read -r line || [[ -n "$line" ]]; do
  case "$line" in
    Exec=*) printf 'Exec="%s" %%f\n' "$executable" ;;
    *) printf '%s\n' "$line" ;;
  esac
done < "$here/usr/share/applications/cajonera.desktop" > "$entry"
chmod 644 "$entry"
mv -fT -- "$entry" "$apps_dir/cajonera.desktop"
trap - EXIT

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$apps_dir" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t "$icon_root" || true
fi
if command -v kbuildsycoca6 >/dev/null 2>&1; then
  kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
fi

case ":$PATH:" in
  *":$bin_dir:"*) ;;
  *) printf 'warning: %s is not on PATH; add it or run %s/cajonera directly.\n' "$bin_dir" "$bin_dir" >&2 ;;
esac

printf 'Installed Cajonera into %s\n' "$prefix"

# Optional: default file manager. Only on explicit user action.
set_default_file_manager() {
  local mimeapps backup current
  mimeapps="${XDG_CONFIG_HOME:-$HOME/.config}/mimeapps.list"
  if [[ -f "$mimeapps" ]]; then
    backup="$mimeapps.bak.$(date +%Y%m%d-%H%M%S)"
    cp -- "$mimeapps" "$backup"
    printf 'Backed up %s to %s\n' "$mimeapps" "$backup"
  fi
  if command -v xdg-mime >/dev/null 2>&1; then
    # Arch ships qtpaths outside PATH; xdg-mime's KDE backend needs it.
    if [[ ${KDE_SESSION_VERSION:-} == 6 && -x /usr/lib/qt6/bin/qtpaths ]]; then
      export PATH="$PATH:/usr/lib/qt6/bin"
    fi
    xdg-mime default cajonera.desktop inode/directory
    current="$(xdg-mime query default inode/directory || true)"
  elif command -v gio >/dev/null 2>&1; then
    gio mime inode/directory cajonera.desktop >/dev/null
    current="$(gio mime inode/directory 2>/dev/null | awk 'NR==1 { print $NF }' || true)"
  else
    printf 'Could not set the default file manager: neither xdg-mime nor gio is installed.\n' >&2
    return 1
  fi
  if command -v kbuildsycoca6 >/dev/null 2>&1; then
    kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
  fi
  if [[ "$current" == cajonera.desktop ]]; then
    printf 'Cajonera is now the default handler for inode/directory.\n'
  else
    printf 'Could not verify the folder association. Check your desktop settings.\n' >&2
  fi
  printf 'Note: KDE Plasma may still use its own component chooser; see System Settings > Applications > Default Applications.\n'
}

has_mime_tool=0
if command -v xdg-mime >/dev/null 2>&1 || command -v gio >/dev/null 2>&1; then
  has_mime_tool=1
fi

case "$default_fm_mode" in
  yes)
    set_default_file_manager
    ;;
  no)
    printf 'Keeping the current default file manager.\n'
    ;;
  ask)
    if [[ -t 0 && "$has_mime_tool" -eq 1 ]]; then
      printf '\nSet Cajonera as the default file manager for this user?\n'
      printf 'This writes inode/directory associations to ~/.config/mimeapps.list (backed up first).\n'
      read -r -p 'Continue? [y/N] ' answer || answer=n
      case "$answer" in
        [yY] | [yY][eE][sS])
          set_default_file_manager
          ;;
        *)
          printf 'Keeping the current default file manager.\n'
          ;;
      esac
    else
      printf '\nTo make Cajonera the default file manager later, run:\n'
      printf '  xdg-mime default cajonera.desktop inode/directory\n'
    fi
    ;;
esac
INSTALL
chmod 755 "$ROOT/install.sh"

{
    printf 'Cajonera %s (%s)\n' "$VERSION" "$MACHINE"
    printf '\n'
    printf 'Portable tarball for Linux.\n'
    printf '\n'
    printf 'Install for the current user (no root):\n'
    printf '  ./install.sh\n'
    printf '\n'
    printf 'Or manually:\n'
    printf '  install -Dm755 cajonera ~/.local/bin/cajonera\n'
    printf '  cp -R usr/. ~/.local/\n'
    printf '\n'
    printf 'Requires a working Vulkan driver and libxkbcommon, libwayland-client,\n'
    printf 'libxcb and libfontconfig at run time. The product target is\n'
    printf 'Arch Linux + KDE Plasma 6 + Wayland.\n'
    printf 'Optional: ffprobe (FFmpeg) and pdfinfo (Poppler) enable additional\n'
    printf 'media and PDF details in the Properties panel. The GStreamer 1.0 base,\n'
    printf 'good, bad and libav plugins enable audio and video playback in Quick Look.\n'
    printf '\n'
    printf 'Source: %s\n' "$(project_url)"
    printf 'License: MIT (see the LICENSE file at the archive root).\n'
} > "$ROOT/README.txt"

ARCHIVE=$OUTPUT_DIR/$NAME.tar.gz
rm -f "$ARCHIVE" "$ARCHIVE.sha256"
make_tar "$STAGE" "$ARCHIVE" "$NAME"
( cd "$OUTPUT_DIR" && sha256sum "$(basename "$ARCHIVE")" > "$(basename "$ARCHIVE").sha256" )

note ""
note "Tarball: $ARCHIVE"
note "  bytes:  $(wc -c < "$ARCHIVE" | tr -d ' ')"
note "  sha256: $(cut -d' ' -f1 "$ARCHIVE.sha256")"
exit 0
