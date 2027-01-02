# Packaging

Packaging for Cajonera on Linux, Windows x64 and macOS (experimental), following the common
desktop pattern used by Capturador, Marco and Cacharrito. Releases are
published from tags matching the workspace version (0.15.0 is the current release; v1 is
still in development). The product target remains Arch Linux + KDE Plasma +
Wayland.

## Experimental macOS bundles

Run on a Mac with Xcode command line tools and the pinned Rust toolchain.
Run the window test on the target architecture. The package uses the repository product icon.

```sh
cargo build --locked -p cajonera --bin cajonera --features smoke
bash packaging/macos/build.sh target/debug/cajonera
bash packaging/macos/smoke.sh "packaging/out/Cajonera-0.15.0-macos-$(uname -m).zip"
```

An independent Intel job also builds the Apple Silicon ZIP when ARM runners
are busy. To reproduce it on an Intel Mac, run the following commands.

```sh
rustup target add aarch64-apple-darwin
cargo build --locked -p cajonera --bin cajonera --features smoke --target aarch64-apple-darwin
bash packaging/macos/build.sh target/aarch64-apple-darwin/debug/cajonera
```

The cross-build job extracts the ZIP and verifies the ARM64 executable and
bundle signature. Window and keyboard validation still require Apple Silicon.

The smoke test extracts a fresh copy, verifies the ad-hoc signature, renders
the demo file list and waits up to 60 seconds for the first window frame.
It needs a graphical session. `--window-only` skips the demo list, which
release binaries cannot render. CI retains each test ZIP for three days.
The bundles, those of the releases included, have no Developer ID signature or
notarization. Gatekeeper blocks downloaded copies until the user allows them in
System Settings → Privacy & Security. They have no update feed.

To install a built `.app` or `.zip` into `~/Applications` on macOS:

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.15.0-macos-$(uname -m).zip"
```

The bundle declares `public.folder` (`LSHandlerRank=Alternate`) in `Info.plist`.
`packaging/macos/install.sh` asks interactively (default: No) whether to set
Cajonera as the user's default file manager (`NSFileViewer` + `public.folder`
in LaunchServices), or accepts `--default-file-manager` /
`--no-default-file-manager`. It saves a backup under
`~/Library/Application Support/cajonera/default-file-manager-backup.json` and
reverts cleanly to Finder with:

```sh
bash packaging/macos/install.sh --restore-default-file-manager
```

Before distributing a build, check Finder reveal, Trash, Terminal, user
permission prompts and a removable drive interactively with disposable data.
The managed updater requires a stable, notarized bundle in `~/Applications`,
an HTTPS feed, a public update key, `RUNE_UPDATE_MAC_BUNDLE=Cajonera.app`
and a Developer ID team in `RUNE_UPDATE_MAC_TEAM` at compile time. Test
upgrade and rollback with two signed versions before enabling a feed.

## Artifacts

| Artifact | Platform and channel | Updates |
| --- | --- | --- |
| `Cajonera-<version>-x64-setup.exe` | Windows x64 per-user installer (Inno Setup 6) | Signed in-app updates |
| `Cajonera-<version>-x64-portable.zip` | Windows x64 portable archive | Download a new archive |
| `cajonera_<version>-1_amd64.deb` | Debian/Ubuntu system package | Package manager |
| `cajonera-<version>-1.x86_64.rpm` | Fedora/openSUSE system package | Package manager |
| `Cajonera-<version>-x86_64.tar.gz` | Linux per-user install under `~/.local` | Signed in-app updates |
| `Cajonera-<version>-x86_64.AppImage` | Linux portable AppImage | `AppImageUpdate`, or download the new file |
| `Cajonera-<version>-x86_64.AppImage.zsync` | Delta updates for the AppImage | Consumed by AppImageUpdate, not a user download |
| `Cajonera-<version>-macos-<arch>.zip` | macOS app for `arm64` or `x86_64`, ad-hoc signed (experimental) | Download a new archive |
| `cajonera-<platform>-x86_64.bin` + `.update` | Signed updater channel (stable only) | Consumed by the app, not a user download |
| `SHA256SUMS` | Checksums for the user artifacts above | Verify with `sha256sum -c` |

The Arch `PKGBUILD` in `packaging/arch/` remains an unpublished template;
it is not part of the release workflow yet.

The Nix flake at the repository root builds a Linux package from source.
It is not a GitHub Release artifact and Cajonera is not in nixpkgs. See
[docs/install.md](../docs/install.md#nix-flake).

## Build locally

Linux (needs the release binary first: `cargo build --release --locked -p cajonera`):

```sh
bash packaging/linux/build-tarball.sh --skip-build
bash packaging/linux/build-deb.sh --skip-build
bash packaging/linux/build-rpm.sh --skip-build
bash packaging/linux/build-appimage.sh --skip-build   # needs linuxdeploy + appimagetool
```

Outputs land in `packaging/linux/out/` with a `.sha256` sidecar each; the
release workflow consolidates them into one `SHA256SUMS`. `.deb` packages
built on Arch pick up that host's glibc floor; release artifacts are built on
Ubuntu 22.04 (glibc 2.35) in the workflow. The AppImage needs `linuxdeploy`
and `appimagetool` in `PATH` (or `LINUXDEPLOY` / `APPIMAGETOOL`); with
`--appdir-only` the script stops after staging `Cajonera.AppDir`.

The AppImage embeds its update information and, when `zsyncmake` (package
`zsync`) is installed, the script also writes `<AppImage>.zsync`. The release
publishes that file so tools such as AppImageUpdate download only what changed.
Its desktop entry also carries `X-AppImage-*` keys (homepage, name, version,
architecture and update URL) for AppImage managers; the version comes from
`Cargo.toml`. `check-appimage.sh` verifies all of this on the built file, and
both workflows run it.

### RPM package

`build-rpm.sh` packages the same files as the `.deb` for Fedora, openSUSE and
relatives. It needs `rpmbuild` (package `rpm` on Debian/Ubuntu, `rpm-build` on
Fedora and openSUSE, `rpm-tools` on Arch). Dependencies are library names, so
one package serves every distribution; those loaded with `dlopen` are declared
by hand in the script. The package is not signed:

```sh
sudo dnf install ./cajonera-<version>-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-<version>-1.x86_64.rpm      # openSUSE
```

### Windows

Windows needs the MSVC x64 toolchain; the installer also needs Inno Setup 6. The workspace links the MSVC runtime statically for Windows x64:


```powershell
.\packaging\build-installer.ps1          # add -SkipBuild to reuse an existing binary
.\packaging\build-portable.ps1           # add -SkipBuild to reuse the same binary
```

The installer output lands in `packaging\out\`. It installs per user (no UAC)
into `%LOCALAPPDATA%\Programs\cajonera`, which matches the managed path
expected by `vendor/rune-updater` for the app string `cajonera`. Start menu
shortcuts are created; the desktop shortcut and setting Cajonera as the default
file manager are optional tasks (both unchecked by default). No PATH entries
are changed. The installer is unsigned (no Authenticode certificate), so
SmartScreen may warn. The plan to sign it is in the
[code signing policy](../docs/code-signing-policy.md).

It asks for one of the ten languages of the app and preselects the Windows
display language, or English when it is not among them. The Chinese setup
messages live in `packaging/windows/languages/`, because Inno Setup 6.7 does not
install them; the rest come with the compiler.

The portable ZIP contains the same executable, `portable.txt` and `LICENSE`. Extract it to a writable folder; the marker enables `data/config`, `data/state` and `data/cache` beside the executable. Removing the marker returns to `%APPDATA%` and `%LOCALAPPDATA%` without migrating data. Outside the managed install directory, update by downloading a new archive and preserving `data/`.

The executable icon is embedded by `crates/cajonera/build.rs` from
`packaging/windows/cajonera.ico` (generated by
`packaging/icons/build-windows-icon.py` from the product PNG icons in
`assets/icons/png/`). Without the Windows SDK `rc.exe` the executable builds
without an embedded icon but the installer keeps its own.

## Release workflow

Pushing a `v<version>` tag that matches the workspace version in
`Cargo.toml` and `AppVersion` in `packaging/cajonera.iss` runs
`.github/workflows/release.yml`. It tests and builds on Ubuntu 22.04 and
Windows, packages every artifact above, builds the macOS ZIPs with
`.github/workflows/macos-package.yml`, signs the updater manifests for Linux and
Windows on stable tags and publishes them together with
`docs/release-notes-<version>.md` when present. Versions with a suffix such as
`v0.1.0-rc1` publish as GitHub pre-releases without the signed `.bin` channel.

The workflow only sets the updater feed
URL when the repository is public, as it is now, so credentials never ship in a binary.
Managed installs recognized by the updater are `~/.local/bin/cajonera` on
Linux and `%LOCALAPPDATA%\Programs\cajonera` on Windows. System `.deb`
packages and the AppImage stay outside the built-in updater.

### Publish an already tested candidate

1. After merging the release PR, run **Signed desktop release** manually on
   `main` with `verify_only` unchecked. This builds and tests the four platform
   artifacts without signing or publishing. Linux and Windows run their release
   tests in parallel with packaging. A failed test blocks publication.
2. Wait for a successful first attempt. Review the four artifacts and test
   the candidate. The **Prepare review ticket** summary includes the exact
   commit and annotated tag commands. Run those commands only after approval,
   within the three-day artifact retention period.
3. The tag workflow verifies the commit, build and test jobs, artifact inventory,
   update key, repository visibility and ZIP digests before signing and publishing.
   A mismatched ticket stops publication. Prepare another candidate if the commit
   changes, artifacts expire or the run needs a retry.

A normal version tag without a candidate ticket still runs the entire build.
Measure candidate preparation separately from the time between tag and publication.

### macOS checks

Pull requests whose branch name contains `macos` run native Apple Silicon
core, updater and keyboard tests. Only pushes to `main` affecting dependencies,
the toolchain or the macOS workflow seed the shared test cache. Run
**Experimental macOS build** manually for both native window checks, snapshots,
cross-compilation and release ZIP validation. Every fresh release build still
checks both ZIPs.

## Nix flake

Needs Nix with `nix-command` and `flakes` enabled. The outputs are Linux
only (`x86_64-linux` and `aarch64-linux`):

```sh
nix build
nix run
nix develop
nix build .#cajonera
```

`nix/package.nix` builds the `cajonera` binary with `rustPlatform.buildRustPackage`,
installs the desktop entry, hicolor icons, polkit policy and LICENSE, and wraps
the binary with the libraries Rune loads at run time. The Rune git revision is
pinned through `Cargo.lock` and `outputHashes`. `nixosModules.default` adds
`programs.cajonera.enable`.

The flake copies only files tracked by git. Stage new files before `nix build`.
The store path is not an updater-managed install.

## Arch package (unpublished template)

Prerequisites: `base-devel`, plus `rust`/`cargo` (installed by makepkg as
makedepends). The PKGBUILD still has a placeholder source/URL and
`license=('custom')`; do not publish it as-is.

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
- `$PREFIX/share/icons/hicolor/{16x16,...,512x512,scalable,symbolic}/apps/cajonera.*`

Rerunning it is safe (idempotent). The installed launcher uses an absolute executable path and `%f` for one local folder, even when Plasma has a different `PATH`.
Use `CAJONERA_BINARY=/path/to/cajonera` to install a binary from elsewhere.

## KDE integration

The desktop entry and icons are standard freedesktop files, so Plasma picks
them up without plugins:

- Desktop entry: `/usr/share/applications/` (package) or
  `~/.local/share/applications/` (manual install).
- Icons: hicolor theme directories; Plasma's Breeze theme falls back to
  hicolor for missing icons.
- Polkit policy (system packages `.deb`, `.rpm`, Arch `PKGBUILD`):
  `packaging/linux/org.cajonera.fileops.policy` is installed to
  `/usr/share/polkit-1/actions/org.cajonera.fileops.policy` so punctual
  administrator retries via `pkexec /usr/bin/cajonera --cajonera-admin-helper`
  show Cajonera's prompt (`allow_active=auth_admin`, asked every time and never
  for the whole UI). Per-user installs under `~/.local/bin/cajonera` use
  polkit's default `org.freedesktop.policykit.exec` action when `pkexec` is
  available on `PATH`.
- Refresh caches if the menu does not update: `update-desktop-database` for
  entries, `gtk-update-icon-cache` for icons, and `kbuildsycoca6` on Plasma 6.
  `install.sh` runs whichever of these exist.

`StartupWMClass` is deliberately omitted: on Wayland the `app_id` (matching
the `cajonera.desktop` basename) is used. Verify the X11/XWayland WM_CLASS on a
real Plasma session before adding it.

## Set Cajonera as the default file manager

Only on explicit user action, never silently:

### Linux

```bash
# Back up first; this file holds your current associations.
cp ~/.config/mimeapps.list ~/.config/mimeapps.list.bak
xdg-mime default cajonera.desktop inode/directory
```

`install.sh` (both `packaging/install.sh` and the tarball's `install.sh`) asks
interactively (default: No), supports `--default-file-manager` and
`--no-default-file-manager`, backs up `mimeapps.list` before writing, uses
`xdg-mime` (falling back to `gio mime`) and refreshes `kbuildsycoca6` when
present. KDE Plasma may still use its own component chooser; check **System
Settings > Applications > Default Applications** instead of overriding it. No
system-wide defaults are touched.

No package installs a D-Bus service file for `org.freedesktop.FileManager1`
("Show in folder" from other programs): every file manager shares that name and
two packages cannot both own it. Neither does `install.sh`. Settings > General >
System integration writes one for the user who chooses it, and removes it when
the previous file manager is restored. Restore it before uninstalling;
otherwise delete
`~/.local/share/dbus-1/services/org.freedesktop.FileManager1.service`, which
would keep pointing to a program that is gone.

### Windows

The Inno Setup installer offers an optional task (unchecked by default) to set
Cajonera as the default file manager for the current user. When selected, it
registers a dedicated `cajonera` verb under
`HKCU\Software\Classes\Directory\shell` and
`HKCU\Software\Classes\Drive\shell` (leaving virtual shell folders such as
Control Panel and Recycle Bin on Explorer), backs up any previous default verb
under `HKCU\Software\Cajonera\Installer`, and restores it on uninstall. No UAC
elevation or system-wide registry writes are performed.

A second optional task (also unchecked) opens Cajonera with `Win+E`. The
installer does not write those keys itself: it runs
`cajonera.exe --win-e enable`, and `--win-e disable` on uninstall. On Windows
versions that need the background listener, an upgrade runs `--win-e stop`
before it replaces the program and `--win-e resume` afterwards; the updater
does the same.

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
  both runs succeed (idempotent), installs binary (755) + desktop entry and 10
  icons (644), generates a valid `mimeinfo.cache`
  (`inode/directory=cajonera.desktop`), and writes no `mimeapps.list` without a
  TTY/confirmation.
- `makepkg --nodeps` build in WSL2 Arch (x86_64), never installed: a temporary
  `cajonera-0.1.0.tar.gz` was generated from this repo and `sha256sums=('SKIP')`
  was used, since no upstream release exists. Result: `cajonera 0.1.0-1`
  package built successfully; contents are exactly `usr/bin/cajonera` (755),
  the desktop entry and the 10 hicolor icons (644), with `.PKGINFO` carrying the
  declared `depends`.
- Runtime linkage of the packaged binary: only glibc/libgcc are hard `NEEDED`
  entries; `libxkbcommon` and `libwayland-client` are loaded at runtime and are
  the two declared `depends` (hiding either makes the app panic/fail to start).
- Local release packaging scripts on Arch Linux (2026-12-20): the tarball
  `Cajonera-0.1.0-x86_64.tar.gz` extracts and its `install.sh` installs the
  binary, desktop entry and icons under a temporary `PREFIX`; the `.deb`
  `cajonera_0.1.0-1_amd64.deb` uses the built-in ar writer on hosts without
  `dpkg-deb` and lists the expected control fields and file tree; the AppImage
  script stages `Cajonera.AppDir` with `--appdir-only`. Windows cross-build
  validation with the MSVC target and Inno Setup remains pending.

Not verified: runtime behavior on a real Plasma/Wayland session, visual
icon/desktop appearance, and publishing (AUR or repo).

## Pending

- License decision (then update `license=`, install the LICENSE file).
- Real upstream URL and a source tarball (or switch to `-git`).
- Real checksum via `makepkg -g`.
- Visual check on Plasma: icon resolution, window class/app_id, menu entry.
