#!/bin/sh
# Builds the Cajonera RPM package (Fedora, openSUSE and relatives) on Linux.
#
# The version always comes from Cargo.toml; the binary is the release build of
# this repository unless --binary points to an already built ELF executable.
# The package carries the same files as the .deb. Its dependencies are library
# names (sonames), not package names, because each RPM distribution names its
# packages differently. Needs rpmbuild (package rpm on Debian/Ubuntu, rpm-build
# on Fedora and openSUSE, rpm-tools on Arch).
#
# Usage:
#   packaging/linux/build-rpm.sh                  # cargo build --release --locked -p cajonera
#   packaging/linux/build-rpm.sh --skip-build     # reuse target/release/cajonera
#   packaging/linux/build-rpm.sh --binary path    # package an existing ELF
#   packaging/linux/build-rpm.sh --output dir

set -eu

LINUX_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
. "$LINUX_DIR/common.sh"

RPM_NAME=cajonera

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
        *)
            die "unknown option: $1 (see --help)"
            ;;
    esac
done

command -v rpmbuild >/dev/null 2>&1 || die "rpmbuild not found; install rpm-build (rpm on Debian/Ubuntu)"
ARCH=$(uname -m)
case $ARCH in
    x86_64 | aarch64) ;;
    *) die "unsupported machine $ARCH; the RPM is built on x86_64 or aarch64" ;;
esac

VERSION=$(app_version)
RPM_REVISION=${RPM_REVISION:-1}
# RPM versions cannot contain a hyphen, and a tilde sorts before the final
# release: 0.2.0-beta.3 becomes 0.2.0~beta.3.
RPM_VERSION=$(printf '%s' "$VERSION" | tr '-' '~')
# File name only: GitHub release assets replace '~' with '.', which would break
# SHA256SUMS and the download links. dnf and zypper read the inner version.
RPM_FILE=$RPM_NAME-$(printf '%s' "$VERSION" | tr '-' '.')-$RPM_REVISION.$ARCH.rpm

TARGET_DIR=${CARGO_TARGET_DIR:-$REPO_ROOT/target}
if [ -z "$BINARY" ]; then
    BINARY=$TARGET_DIR/release/$APP_NAME
    if [ "$SKIP_BUILD" -eq 0 ]; then
        command -v cargo >/dev/null 2>&1 || die "cargo not found; install Rust or pass --binary"
        note "Building $APP_NAME $VERSION: cargo build --release --locked -p cajonera"
        (cd "$REPO_ROOT" && cargo build --release --locked -p cajonera)
    elif [ ! -f "$BINARY" ]; then
        die "--skip-build: $BINARY does not exist"
    fi
fi
[ -f "$BINARY" ] || die "binary not found: $BINARY"
check_elf "$BINARY"

mkdir -p "$OUTPUT_DIR"
OUTPUT_DIR=$(CDPATH= cd -- "$OUTPUT_DIR" && pwd)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/$APP_NAME-rpm.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM HUP
STAGE=$WORK/stage
mkdir -p "$STAGE"

note "Staging $RPM_NAME $RPM_VERSION ($ARCH) in $STAGE"
install_binary "$STAGE" "$BINARY"
install_metadata "$STAGE"
install_docs "$STAGE"
validate_metadata "$STAGE"
# A checkout on a Windows mount marks every file as executable.
find "$STAGE/usr/share" -type f -exec chmod 644 {} +

# Every installed file, plus the directories that belong only to this package.
{
    printf '%%defattr(-,root,root,-)\n'
    (cd "$STAGE" && find usr -type d -path "*/$APP_NAME*" | sort | sed 's|.*|%dir "/&"|')
    (cd "$STAGE" && find usr ! -type d | sort | sed -e '/\/LICENSE$/s|.*|%license "/&"|' -e '/^usr/s|.*|"/&"|')
} > "$WORK/files"

SPEC=$WORK/$RPM_NAME.spec
{
    # The binary is packaged as built: no stripping, no debug subpackages.
    # xz payloads install on every supported distribution.
    cat <<'SPEC'
%global debug_package %{nil}
%global __os_install_post %{nil}
%global _build_id_links none
%global _binary_payload w6.xzdio
%global _buildhost localhost
SPEC
    if [ -n "${SOURCE_DATE_EPOCH:-}" ]; then
        printf '%%global use_source_date_epoch_as_buildtime 1\n'
        printf '%%global clamp_mtime_to_source_date_epoch 1\n'
    fi
    printf 'Name: %s\n' "$RPM_NAME"
    printf 'Version: %s\n' "$RPM_VERSION"
    printf 'Release: %s\n' "$RPM_REVISION"
    printf 'URL: %s\n' "$(project_url)"
    cat <<'SPEC'
Summary: Native file manager built with Rust and Rune
License: MIT
SPEC
    # rpmbuild finds the linked libraries and the glibc floor by itself. These
    # are loaded with dlopen, so they never appear in the binary.
    for lib in libfontconfig.so.1 libxkbcommon.so.0 libxkbcommon-x11.so.0 libwayland-client.so.0 libX11.so.6 libX11-xcb.so.1 libxcb.so.1 libXcursor.so.1 libXi.so.6 libvulkan.so.1; do
        printf 'Requires: %s()(64bit)\n' "$lib"
    done
    cat <<'SPEC'
Recommends: mesa-vulkan-drivers
Recommends: fontconfig
Recommends: /usr/bin/ffmpeg
Recommends: (gstreamer1-plugins-base or gstreamer-plugins-base)
Recommends: (gstreamer1-plugins-good or gstreamer-plugins-good)
Recommends: (gstreamer1-plugins-bad-free or gstreamer-plugins-bad)
Recommends: (gstreamer1-plugin-libav or gstreamer-plugins-libav)
Recommends: /usr/bin/pkexec
Recommends: hicolor-icon-theme

%description
Cajonera is a native desktop file manager: it lists folders in streaming,
previews and edits files, searches on demand, and integrates with the Linux
desktop (MIME types, Trash, volumes and terminal).

%install
SPEC
    printf 'mkdir -p "%%{buildroot}"\n'
    printf 'cp -a "%s/usr" "%%{buildroot}/"\n' "$STAGE"
    printf '\n%%files -f %s/files\n' "$WORK"
} > "$SPEC"

rpmbuild -bb --quiet --define "_topdir $WORK/rpmbuild" --define "_rpmdir $WORK/rpms" "$SPEC"

RPM=$OUTPUT_DIR/$RPM_FILE
rm -f "$RPM" "$RPM.sha256"
mv "$WORK/rpms/$ARCH/"*.rpm "$RPM"
(cd "$OUTPUT_DIR" && sha256sum "$RPM_FILE" > "$RPM_FILE.sha256")

note ""
note "RPM package: $RPM"
note "  bytes:  $(wc -c < "$RPM" | tr -d ' ')"
note "  sha256: $(cut -d' ' -f1 "$RPM.sha256")"
note "  inspect: rpm -qpil --requires \"$RPM\""
