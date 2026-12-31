#!/bin/sh
# Builds the Cajonera Debian package (.deb) on Linux.
#
# The version always comes from Cargo.toml; the binary is the release build of
# this repository unless --binary points to an already built ELF executable.
# The .deb is assembled by hand (AppDir layout + DEBIAN/control) and packed
# with dpkg-deb when available, or with tar + a small ar writer otherwise.
#
# Usage:
#   packaging/linux/build-deb.sh                  # cargo build --release --locked -p cajonera
#   packaging/linux/build-deb.sh --skip-build     # reuse target/release/cajonera
#   packaging/linux/build-deb.sh --binary path    # package an existing ELF
#   packaging/linux/build-deb.sh --output dir
#   packaging/linux/build-deb.sh --arch arm64
#   packaging/linux/build-deb.sh --maintainer "Name <mail>"
#   packaging/linux/build-deb.sh --keep-stage

set -eu

LINUX_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$LINUX_DIR/common.sh"

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

OUTPUT_DIR=$LINUX_DIR/out
BINARY=
SKIP_BUILD=0
ARCH=
MAINTAINER=${DEB_MAINTAINER:-Javier Cordero <javicordero@users.noreply.github.com>}
KEEP_STAGE=0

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
        --arch)
            [ $# -ge 2 ] || die "--arch needs a Debian architecture (amd64, arm64...)"
            ARCH=$2
            shift 2
            ;;
        --maintainer)
            [ $# -ge 2 ] || die "--maintainer needs a value"
            MAINTAINER=$2
            shift 2
            ;;
        --keep-stage)
            KEEP_STAGE=1
            shift
            ;;
        -h | --help)
            usage
            exit 0
            ;;
        *)
            die "unknown option: $1 (see --help)"
            ;;
    esac
done

command -v cargo >/dev/null 2>&1 || [ -n "$BINARY" ] ||
    die "cargo not found; install Rust or pass --binary"

VERSION=$(app_version)
# Debian packaging revision, not the application version.
DEB_REVISION=${DEB_REVISION:-1}
DEB_VERSION=$VERSION-$DEB_REVISION
# DEB_VERSION follows Debian's sorting for pre-releases (0.1.0-rc1 -> 0.1.0~rc1-1).
case "$VERSION" in
    *-*) DEB_VERSION="${VERSION%%-*}~${VERSION#*-}-${DEB_REVISION}" ;;
esac
[ -n "$ARCH" ] || ARCH=$(debian_arch)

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
if [ "$KEEP_STAGE" -eq 1 ]; then
    STAGE=$OUTPUT_DIR/stage
    rm -rf "$STAGE"
    mkdir -p "$STAGE"
else
    STAGE=$(mktemp -d "${TMPDIR:-/tmp}/cajonera-deb.XXXXXX")
    trap 'rm -rf "$STAGE"' EXIT INT TERM HUP
fi

note "Staging $APP_NAME $VERSION ($ARCH) in $STAGE"
install_binary "$STAGE" "$BINARY"
install_metadata "$STAGE"
install_docs "$STAGE"
validate_metadata "$STAGE"

SIZE=$(installed_size_kib "$STAGE/usr")
DEPENDS=$(runtime_depends "$BINARY")
[ -n "$DEPENDS" ] || DEPENDS=libc6
HOME_URL=$(project_url)

mkdir -p "$STAGE/DEBIAN"
{
    printf 'Package: %s\n' "$APP_NAME"
    printf 'Version: %s\n' "$DEB_VERSION"
    printf 'Architecture: %s\n' "$ARCH"
    printf 'Maintainer: %s\n' "$MAINTAINER"
    printf 'Installed-Size: %s\n' "$SIZE"
    printf 'Depends: %s\n' "$DEPENDS"
    printf 'Recommends: mesa-vulkan-drivers, fontconfig, hicolor-icon-theme, dbus-user-session, ffmpeg, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad, gstreamer1.0-libav, pkexec | policykit-1\n'
    printf 'Section: utils\n'
    printf 'Priority: optional\n'
    if [ -n "$HOME_URL" ]; then printf 'Homepage: %s\n' "$HOME_URL"; fi
    printf 'Description: native file manager built with Rust and Rune\n'
    printf ' Cajonera is a native desktop file manager: it lists folders in\n'
    printf ' streaming, previews and edits files, searches on demand, and\n'
    printf ' integrates with the Linux desktop (MIME types, Trash, volumes and\n'
    printf ' terminal).\n'
    printf ' .\n'
    printf ' The product target is Arch Linux + KDE Plasma 6 + Wayland.\n'
} > "$STAGE/DEBIAN/control"
chmod 644 "$STAGE/DEBIAN/control"

(cd "$STAGE" && find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums)
chmod 644 "$STAGE/DEBIAN/md5sums"

# Minimal ar(5) writer: no ar binary is required and headers are deterministic.
# Args: output, member files...
write_ar() {
    out=$1
    shift
    epoch=${SOURCE_DATE_EPOCH:-$(date +%s)}
    {
        printf '!<arch>\n'
        for member in "$@"; do
            name=$(basename "$member")
            size=$(wc -c < "$member" | tr -d ' ')
            printf '%-16s%-12s%-6s%-6s%-8s%-10s' "$name" "$epoch" 0 0 100644 "$size"
            printf '`\n'
            cat "$member"
            if [ $((size % 2)) -eq 1 ]; then printf '\n'; fi
        done
    } > "$out"
}

build_deb_without_dpkg() {
    stage=$1
    deb=$2
    tmp=$(mktemp -d "${TMPDIR:-/tmp}/cajonera-ar.XXXXXX")
    make_tar "$stage/DEBIAN" "$tmp/control.tar.gz" .
    make_tar "$stage" "$tmp/data.tar.gz" ./usr
    printf '2.0\n' > "$tmp/debian-binary"
    write_ar "$deb" "$tmp/debian-binary" "$tmp/control.tar.gz" "$tmp/data.tar.gz"
    rm -rf "$tmp"
}

DEB=$OUTPUT_DIR/${APP_NAME}_${DEB_VERSION}_${ARCH}.deb
rm -f "$DEB" "$DEB.sha256"

if command -v dpkg-deb >/dev/null 2>&1; then
    if dpkg-deb --help 2>&1 | grep -q 'root-owner-group'; then
        dpkg-deb --root-owner-group --build "$STAGE" "$DEB" >/dev/null
    else
        dpkg-deb --build "$STAGE" "$DEB" >/dev/null
    fi
else
    note "dpkg-deb not found; packing with tar and the built-in ar writer"
    build_deb_without_dpkg "$STAGE" "$DEB"
fi

( cd "$OUTPUT_DIR" && sha256sum "$(basename "$DEB")" > "$(basename "$DEB").sha256" )

note ""
note "Debian package: $DEB"
note "  bytes:  $(wc -c < "$DEB" | tr -d ' ')"
note "  sha256: $(cut -d' ' -f1 "$DEB.sha256")"
note "  inspect: dpkg-deb -c \"$DEB\" && dpkg-deb -I \"$DEB\""
if [ "$KEEP_STAGE" -eq 1 ]; then note "  stage:  $STAGE (kept)"; fi
exit 0
