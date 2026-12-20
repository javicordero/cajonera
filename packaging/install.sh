#!/usr/bin/env bash
# Cajonera user-local installer (no package manager required).
#
# Installs the already-built binary, the desktop entry and the hicolor icons.
# Idempotent: rerunning it overwrites the same files. It never changes the
# default file manager (or any other system default) without an explicit
# interactive confirmation.
set -euo pipefail

ROOT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
PREFIX="${PREFIX:-$HOME/.local}"
BINARY="${CAJONERA_BINARY:-$ROOT_DIR/target/release/cajonera}"

BIN_DIR="$PREFIX/bin"
APPS_DIR="$PREFIX/share/applications"
ICON_ROOT="$PREFIX/share/icons/hicolor"

die() { printf 'error: %s\n' "$*" >&2; exit 1; }

[[ -x "$BINARY" ]] || die "cajonera binary not found at $BINARY; build it first with: cargo build --release"

install -Dm755 "$BINARY" "$BIN_DIR/cajonera"
# Plasma may have a different PATH from the user's shell. Quote the absolute
# executable for the desktop entry, including the second layer of key escaping.
executable=$(realpath -- "$BIN_DIR/cajonera")
[[ "$executable" != *$'\n'* && "$executable" != *$'\r'* ]] || die 'Unsupported newline in install path'
executable=${executable//\\/\\\\}
executable=${executable//\"/\\\"}
executable=${executable//\$/\\\$}
executable=${executable//\`/\\\`}
executable=${executable//\\/\\\\}
executable=${executable//%/%%}
install -d "$APPS_DIR"
entry=$(mktemp "$APPS_DIR/.cajonera.XXXXXXXX")
trap 'rm -f -- "$entry"' EXIT
while IFS= read -r line || [[ -n "$line" ]]; do
  case "$line" in
    Exec=*) printf 'Exec="%s" %%f\n' "$executable" ;;
    *) printf '%s\n' "$line" ;;
  esac
done < "$ROOT_DIR/assets/linux/cajonera.desktop" > "$entry"
chmod 644 "$entry"
mv -fT -- "$entry" "$APPS_DIR/cajonera.desktop"
trap - EXIT
install -Dm644 "$ROOT_DIR/assets/icons/cajonera.svg" "$ICON_ROOT/scalable/apps/cajonera.svg"
for size in 16 24 32 48 64 128 256 512; do
  install -Dm644 "$ROOT_DIR/assets/icons/png/cajonera-$size.png" \
    "$ICON_ROOT/${size}x${size}/apps/cajonera.png"
done

# Refresh desktop/icon caches when the tools exist; missing tools are fine.
if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$APPS_DIR" || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -q -t "$ICON_ROOT" || true
fi
if command -v kbuildsycoca6 >/dev/null 2>&1; then
  kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
fi

case ":$PATH:" in
  *":$BIN_DIR:"*) ;;
  *) printf 'warning: %s is not on PATH; add it or run %s/cajonera directly.\n' "$BIN_DIR" "$BIN_DIR" >&2 ;;
esac

printf 'Installed Cajonera into %s\n' "$PREFIX"

# Optional: default file manager. Only on explicit user action.
if [[ -t 0 ]] && command -v xdg-mime >/dev/null 2>&1; then
  printf '\nSet Cajonera as the default file manager for this user?\n'
  printf 'This writes inode/directory associations to ~/.config/mimeapps.list (backed up first).\n'
  read -r -p 'Continue? [y/N] ' answer || answer=n
  case "$answer" in
    [yY] | [yY][eE][sS])
      mimeapps="${XDG_CONFIG_HOME:-$HOME/.config}/mimeapps.list"
      if [[ -f "$mimeapps" ]]; then
        cp -- "$mimeapps" "$mimeapps.bak.$(date +%Y%m%d-%H%M%S)"
        printf 'Backed up %s\n' "$mimeapps"
      fi
      # Arch ships qtpaths outside PATH; xdg-mime's KDE backend needs it.
      if [[ ${KDE_SESSION_VERSION:-} == 6 && -x /usr/lib/qt6/bin/qtpaths ]]; then
        export PATH="$PATH:/usr/lib/qt6/bin"
      fi
      xdg-mime default cajonera.desktop inode/directory
      if [[ "$(xdg-mime query default inode/directory)" == cajonera.desktop ]]; then
        printf 'Cajonera is now the default handler for inode/directory.\n'
      else
        printf 'Could not verify the folder association. Check your desktop settings.\n' >&2
      fi
      printf 'Note: KDE Plasma may still use its own component chooser; see System Settings > Applications > Default Applications.\n'
      ;;
    *)
      printf 'Keeping the current default file manager.\n'
      ;;
  esac
else
  printf '\nTo make Cajonera the default file manager later, run:\n'
  printf '  xdg-mime default cajonera.desktop inode/directory\n'
fi
