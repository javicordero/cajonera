# Packaging

Linux packaging for Cajonera v1 (target: Arch Linux + KDE Plasma + Wayland).
Windows packaging is out of scope here.

```text
packaging/
  arch/PKGBUILD    Arch package (builds from source with cargo)
  arch/.SRCINFO    Generated from the PKGBUILD; regenerate after every edit
  install.sh       User-local installer for manual installs (idempotent)
```

## Current status

The project is v0.1.0 and unreleased: there is no public source tarball or
upstream URL yet, and the license is undecided (`license=('custom')` with a
TODO). The PKGBUILD is syntactically valid and a local `makepkg` build was
verified against a temporary source tarball generated from this repo (see
*Validation performed*). There is still no release tarball, real checksum or
installable package to publish, so no release claim is made here.

## Build the Arch package

Prerequisites: `base-devel`, plus `rust`/`cargo` (installed by makepkg as
makedepends).

1. Obtain a source archive (no release exists yet):
   - **Release tarball**: place `cajonera-0.1.0.tar.gz` next to the PKGBUILD
     (the archive must contain a top-level `cajonera-0.1.0/` directory).
   - **-git style**: switch `source` to
     `("$pkgname::git+https://example.invalid/cajonera.git")`, keep
     `sha256sums=('SKIP')`, add a `pkgver()` function and use
     `cd "$srcdir/$pkgname"` in `build()`/`package()`. The header of the
     PKGBUILD has the exact snippet.
2. Fill the checksum (release tarball only; never ship `SKIP` for a release):

   ```bash
   cd packaging/arch
   makepkg -g
   ```

   Copy the printed `sha256sums=('...')` line and replace the placeholder
   line in the PKGBUILD (do not append a second array).
3. Build and install:

   ```bash
   cd packaging/arch
   makepkg -si
   ```

   `-s` installs missing dependencies, `-i` installs the resulting package.
   Use `makepkg -s` only to build the `.pkg.tar.zst` without installing.
4. Regenerate metadata before publishing (AUR or a repo):

   ```bash
   makepkg --printsrcinfo > .SRCINFO
   ```

The build needs network access: the `rune` UI dependency is fetched from git.
`--locked` requires the committed `Cargo.lock`.

## Install manually (no package manager)

Build first, then run the installer:

```bash
cargo build --release
./packaging/install.sh
```

It installs into `~/.local` by default (override with `PREFIX=/some/prefix`):

- `$PREFIX/bin/cajonera`
- `$PREFIX/share/applications/cajonera.desktop`
- `$PREFIX/share/icons/hicolor/{16x16,...,512x512,scalable}/apps/cajonera.*`

Rerunning it is safe (idempotent). The installed launcher uses an absolute executable path and `%f` for one local folder, even when Plasma has a different `PATH`.
Use `CAJONERA_BINARY=/path/to/cajonera` to install a binary from elsewhere.

## KDE integration

The desktop entry and icons are standard freedesktop files, so Plasma picks
them up without plugins:

- Desktop entry: `/usr/share/applications/` (package) or
  `~/.local/share/applications/` (manual install).
- Icons: hicolor theme directories; Plasma's Breeze theme falls back to
  hicolor for missing icons.
- Refresh caches if the menu does not update: `update-desktop-database` for
  entries, `gtk-update-icon-cache` for icons, and `kbuildsycoca6` on Plasma 6.
  `install.sh` runs whichever of these exist.

`StartupWMClass` is deliberately omitted: on Wayland the `app_id` (matching
the `cajonera.desktop` basename) is used. Verify the X11/XWayland WM_CLASS on a
real Plasma session before adding it.

## Set Cajonera as the default file manager

Only on explicit user action, never silently:

```bash
# Back up first; this file holds your current associations.
cp ~/.config/mimeapps.list ~/.config/mimeapps.list.bak
xdg-mime default cajonera.desktop inode/directory
```

`install.sh` asks interactively (default: No) and backs up `mimeapps.list`
before writing. KDE Plasma may still use its own component chooser; check
**System Settings > Applications > Default Applications** instead of
overriding it. No system-wide defaults are touched.

## Validation performed

On WSL2 Arch Linux (x86_64), using the files in this repo:

- `bash -n packaging/install.sh` -> OK
- `shellcheck packaging/install.sh` -> OK (no findings)
- `desktop-file-validate assets/linux/cajonera.desktop` -> exit 0
  (`--warn-kde` included; two hints: `FileManager`/`System` are both main
  categories; the entry may appear twice in menus. Kept as specified in
  architecture §12.1.)
- `bash -n packaging/arch/PKGBUILD` -> OK
- `makepkg --printsrcinfo` -> OK, output identical to the committed `.SRCINFO`
- `install.sh` smoke test with a fake binary and `PREFIX=/tmp/...`, run twice:
  both runs succeed (idempotent), installs binary (755) + desktop entry and 9
  icons (644), generates a valid `mimeinfo.cache`
  (`inode/directory=cajonera.desktop`), and writes no `mimeapps.list` without a
  TTY/confirmation.
- `makepkg --nodeps` build in WSL2 Arch (x86_64), never installed: a temporary
  `cajonera-0.1.0.tar.gz` was generated from this repo and `sha256sums=('SKIP')`
  was used, since no upstream release exists. Result: `cajonera 0.1.0-1`
  package built successfully; contents are exactly `usr/bin/cajonera` (755),
  the desktop entry and the 9 hicolor icons (644), with `.PKGINFO` carrying the
  declared `depends`.
- Runtime linkage of the packaged binary: only glibc/libgcc are hard `NEEDED`
  entries; `libxkbcommon` and `libwayland-client` are loaded at runtime and are
  the two declared `depends` (hiding either makes the app panic/fail to start).

Not verified: runtime behavior on a real Plasma/Wayland session, visual
icon/desktop appearance, and publishing (AUR or repo).

## Pending

- License decision (then update `license=`, install the LICENSE file).
- Real upstream URL and a source tarball (or switch to `-git`).
- Real checksum via `makepkg -g`.
- Visual check on Plasma: icon resolution, window class/app_id, menu entry.
