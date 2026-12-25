#!/bin/sh
# Checks the update metadata of a built Cajonera AppImage: the X-AppImage-*
# desktop keys, the embedded update information and the .zsync file.
#
# Usage:
#   packaging/linux/check-appimage.sh [path/to/Cajonera.AppImage]
#
# Without a path it checks the AppImage of the current version in
# packaging/linux/out/. It runs the AppImage runtime, but not the app.

set -eu

LINUX_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$LINUX_DIR/common.sh"

VERSION=$(app_version)
ARCH=$(appimage_arch)
APPIMAGE=${1:-$LINUX_DIR/out/Cajonera-$VERSION-$ARCH.AppImage}
[ -f "$APPIMAGE" ] || die "AppImage not found: $APPIMAGE"
APPIMAGE=$(CDPATH= cd -- "$(dirname -- "$APPIMAGE")" && pwd)/$(basename -- "$APPIMAGE")

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
(cd "$WORK" && "$APPIMAGE" --appimage-extract >/dev/null)

# Both copies: the one at the root may be a link to the other.
for file in "$APP_DESKTOP" "usr/share/applications/$APP_DESKTOP"; do
    for entry in \
        "X-AppImage-Homepage=$(project_url)" \
        "X-AppImage-Name=Cajonera" \
        "X-AppImage-Version=$VERSION" \
        "X-AppImage-Arch=$ARCH" \
        "X-AppImage-UpdateURL=$(project_url)"; do
        grep -Fqx -- "$entry" "$WORK/squashfs-root/$file" || die "$file lacks: $entry"
    done
done

expected="gh-releases-zsync|javicordero|cajonera|latest|Cajonera-*-$ARCH.AppImage.zsync"
actual=$("$APPIMAGE" --appimage-updateinformation)
[ "$actual" = "$expected" ] || die "unexpected update information: $actual"

[ -s "$APPIMAGE.zsync" ] || die "missing $APPIMAGE.zsync (is zsyncmake installed?)"
# The header is text; the rest of the file is binary.
sha1=$(sha1sum "$APPIMAGE" | cut -d' ' -f1)
head -c 2048 "$APPIMAGE.zsync" | grep -aFqx "SHA-1: $sha1" ||
    die "$APPIMAGE.zsync does not match the AppImage"

note "AppImage update metadata OK: $APPIMAGE"
