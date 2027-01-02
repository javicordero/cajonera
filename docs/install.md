# Installing Cajonera

**Status:** v1 is in development. [GitHub Releases](https://github.com/javicordero/cajonera/releases) publish pre-1.0 versions (0.14.0 is the current release) with a Windows x64 installer and portable ZIP, a `.deb`, an `.rpm`, a per-user tarball and an AppImage for Linux, and experimental ZIPs for macOS; see [Packaging](../packaging/README.md). The packages and the installer are not signed. There is no AUR package: the Arch `PKGBUILD` remains an unpublished template. NixOS and other Nix setups can build the Linux package from the flake in this repository; Cajonera is not in nixpkgs.

## Requirements

- **Rust toolchain 1.100.1.** It is pinned in `rust-toolchain.toml`; [rustup](https://rustup.rs/) installs and selects it automatically.
- **Rune UI framework.** Fetched from git at the pinned rev by Cargo during the build (see [build.md](build.md)); no manual step.
- **Linux:** `libxkbcommon` and `wayland` (the two `depends` declared by the Arch package, verified by real library load), plus a working Vulkan graphics driver.
- **Windows x64:** MSVC toolchain and Windows SDK to build; Inno Setup 6 to make the installer. Native Windows validation is done (see [build.md](build.md)).

## Audio and video playback on Linux

Quick Look (`Space`) plays audio and video through the GStreamer 1.0 installed on the system, loaded at run time. Without its plugins everything else works, but media files show "Missing GStreamer codecs to play this file". Install the plugins and restart Cajonera:

| Distribution | Command |
|---|---|
| Arch Linux | `sudo pacman -S --needed gst-plugins-base gst-plugins-good gst-plugins-bad gst-libav` |
| Debian, Ubuntu | `sudo apt install gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav` |
| Fedora | `sudo dnf install gstreamer1-plugins-base gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-plugin-libav` |
| openSUSE | `sudo zypper install gstreamer-plugins-base gstreamer-plugins-good gstreamer-plugins-bad gstreamer-plugins-libav` |

MP4 files usually need `good` (container) and `libav` (H.264 and AAC). Fedora and openSUSE leave some patented codecs out of their own repositories, so those files may also need the FFmpeg libraries from a third-party one. The `.deb` and the `.rpm` recommend these packages and the Arch package lists them as optional; the tarball and the AppImage use whatever the system has.

## What is verified today

- Building and running from source (below).
- Building the Arch package locally with `makepkg --nodeps` (below). It was never installed.
- `packaging/install.sh` smoke-tested twice into a temporary prefix: idempotent. Not verified in a real desktop session.
- Local Linux release packaging scripts for the tarball, `.deb`, `.rpm` and AppDir; native Windows validation is done (see [Packaging](../packaging/README.md)).

## Build from source

```sh
cargo build --release -p cajonera
```

The binary is `target/release/cajonera` (`target\release\cajonera.exe` on Windows). See [build.md](build.md) for prerequisites, tests and troubleshooting.

## Build release packages locally

On Linux, the release scripts produce a per-user tarball, a Debian/Ubuntu `.deb`, a Fedora/openSUSE `.rpm` and a portable AppImage in `packaging/linux/out/`:

```sh
cargo build --release --locked -p cajonera
bash packaging/linux/build-tarball.sh --skip-build
bash packaging/linux/build-deb.sh --skip-build
bash packaging/linux/build-rpm.sh --skip-build
bash packaging/linux/build-appimage.sh --skip-build
```

On Windows x64, Inno Setup 6 builds the per-user installer in `packaging/out/`:

```powershell
cargo build --release --locked -p cajonera
.\packaging\build-installer.ps1 -SkipBuild
.\packaging\build-portable.ps1 -SkipBuild
```

The Windows portable ZIP can be extracted to a writable directory. Its `portable.txt` marker enables storage in `data/config`, `data/state` and `data/cache` next to the executable; removing it returns to `%APPDATA%` and `%LOCALAPPDATA%` without migrating data. To update a portable copy outside the managed install directory, download a new archive and keep `data/`.

The `.deb` and the `.rpm` install system-wide under `/usr` and update with the package manager; the tarball, Windows installer and signed updater channel are per-user managed installs; the AppImage is portable and updates with AppImageUpdate or a compatible AppImage manager, or by downloading the new file. The Windows installer is unsigned (SmartScreen may warn). See [Packaging](../packaging/README.md) for details.

## Install the binary, desktop entry and icons

| Item | Source | User install | System install |
|---|---|---|---|
| Binary | `target/release/cajonera` | `~/.local/bin/cajonera` | `/usr/local/bin/cajonera` |
| Desktop entry | `assets/linux/cajonera.desktop` | `~/.local/share/applications/` | `/usr/share/applications/` |
| Icons | `assets/icons/` (SVG + 8 PNG sizes, 16–512) | `~/.local/share/icons/hicolor/` | `/usr/share/icons/hicolor/` |

The desktop entry passes `desktop-file-validate` (exit 0; with `--warn-kde` it reports two hints: `FileManager` and `System` are both main categories, so the entry may appear twice in menus).

### Manual install script

```sh
cargo build --release
./packaging/install.sh
```

It installs into `~/.local` by default (override with `PREFIX=/some/prefix`) and is idempotent. `CAJONERA_BINARY=/path/to/cajonera` installs a binary from elsewhere. The launcher uses the absolute executable path and accepts one local folder (`%f`).

Smoke test performed: two runs with a fake binary and `PREFIX=/tmp/...` both succeeded (idempotent), installing the binary (755), the desktop entry and the 9 icons (644), generating a valid `mimeinfo.cache` (`inode/directory=cajonera.desktop`), and writing no `mimeapps.list` without a TTY confirmation. A real install on a Plasma session is **PENDING**.

### Arch Linux package

`packaging/arch/PKGBUILD` and `.SRCINFO` exist, and `.SRCINFO` is synchronized with the PKGBUILD (`makepkg --printsrcinfo` produces identical output).

**Verified locally:** `makepkg --nodeps` in WSL2 Arch Linux (x86_64), against a temporary `cajonera-0.1.0.tar.gz` generated from this repo (with `sha256sums=('SKIP')`, since there is no upstream release), exited 0 and produced `cajonera-0.1.0-1-x86_64.pkg.tar.zst` (27.5 MB) in `/tmp`. The package was **never installed**. It contains `usr/bin/cajonera` (755), the desktop entry and the 9 hicolor icons (644), and its `.PKGINFO` carries `depends = libxkbcommon, wayland`.

**Not publishable yet:** it still has a placeholder `source`, `url="https://example.invalid/cajonera"`, `sha256sums=('SKIP')` and `license=('custom')` without a LICENSE, and the package is unsigned. There is no AUR package and no release tarball. See `packaging/README.md` for the release-tarball and `-git` workflows and the full validation log; once those are filled:

```sh
cd packaging/arch
makepkg -si
```

### Nix flake

The repository ships a Linux flake (`flake.nix`, `flake.lock`, `nix/`). It is not a release artifact: Nix builds Cajonera from the tracked sources, pins nixpkgs, and wraps the binary with Wayland, libxkbcommon, Vulkan, fontconfig and GStreamer. Windows and macOS are out of scope for this flake. Cajonera is not packaged in nixpkgs.

Nix needs the experimental `nix-command` and `flakes` features. From a checkout, or directly from GitHub:

```sh
nix run github:javicordero/cajonera
nix build github:javicordero/cajonera
nix develop
```

`nix run` starts the wrapped binary. `nix build` writes `./result`. `nix develop` opens a shell with the pinned Rust toolchain pieces from nixpkgs, pkg-config and the Linux libraries. Uncommitted files are left out of a flake build until they are staged.

On NixOS, add the flake input and enable the module:

```nix
{
  inputs.cajonera.url = "github:javicordero/cajonera";
  outputs = { nixpkgs, cajonera, ... }: {
    nixosConfigurations.host = nixpkgs.lib.nixosSystem {
      modules = [
        cajonera.nixosModules.default
        { programs.cajonera.enable = true; }
      ];
    };
  };
}
```

The Nix build does not use the in-app updater: the store path is immutable, so update by rebuilding the flake. Quick Look still needs a working Vulkan driver on the host. The wrapped package already includes GStreamer plugins for playback.

## Set as default file manager (explicit action only)

In **Settings → General → System integration**, use the confirmed action to set Cajonera as the default or restore the previous association. Linux stores an association-specific backup; when none exists, restoring clears Cajonera’s user association so the desktop can select another handler. KDE Plasma users can also review their choice in **System Settings → Applications → Default Applications**.

On **Linux**, the interactive installer (`packaging/install.sh` and the tarball's `install.sh`) asks whether to open local folders in Cajonera. The default is No (pass `--default-file-manager` or `--no-default-file-manager` to decide non-interactively). With confirmation, it backs up an existing user `mimeapps.list` before setting `inode/directory` via `xdg-mime` (or `gio mime`) and refreshes `kbuildsycoca6` when available. Package installs and unattended installs leave the choice to the user. On Plasma choose **System Settings → Applications → Default Applications → File Manager** or run:

```sh
xdg-mime default cajonera.desktop inode/directory
```

The command alone does not back up your settings. Check the result with `xdg-mime query default inode/directory`. KDE settings can take precedence.

Setting it in Settings also makes "Show in folder" in other programs open Cajonera, through a D-Bus service file in your own `~/.local/share/dbus-1/services/`. The installers and the command above do not. A file manager that is already answering keeps doing so until it closes. Restore the previous file manager before uninstalling Cajonera, so that file goes too.

On **Windows**, the Inno Setup installer includes an optional task (unchecked by default) to set Cajonera as the default file manager for folders and drives for the current user (`HKCU\Software\Classes\Directory\shell` and `Drive\shell`, without UAC and without intercepting virtual shell folders like Control Panel or Recycle Bin). Any previous default verb is backed up and restored when Cajonera is uninstalled. In **Settings → General → System integration**, an installed copy can also set Cajonera or restore the previous defaults after confirmation.

**Win+E** is a separate choice, because setting the default file manager only changes how folders and drives open. Turn it on with the unchecked installer task or with **Open Cajonera with Win+E** in **Settings → General → System integration**. On recent versions of Windows 11, which open File Explorer directly, it adds a small Cajonera process that starts with your session (`Cajonera Win+E` in Task Manager → Startup apps). Uninstalling restores the shortcut. With the portable ZIP, turn it off before you move, replace or delete the program.

On macOS (experimental), `packaging/macos/install.sh` installs `Cajonera.app` into `~/Applications` and asks interactively (default: No) whether to set Cajonera as the user's default file manager (`NSFileViewer` and `public.folder` in LaunchServices; non-interactive flags: `--default-file-manager` / `--no-default-file-manager`). It backs up the previous setting under `~/Library/Application Support/cajonera/default-file-manager-backup.json` and restores Finder cleanly with:

```sh
bash packaging/macos/install.sh --restore-default-file-manager
```

## Configuration and data locations

On Linux, Cajonera uses the XDG paths:

| Purpose | Path |
|---|---|
| Config | `$XDG_CONFIG_HOME/cajonera/config.toml` (default `~/.config/cajonera/`) |
| Cache | `$XDG_CACHE_HOME/cajonera/` (thumbnails, icon manifests) |
| State | `$XDG_STATE_HOME/cajonera/` (session, operation journal, logs) |
| Data | `$XDG_DATA_HOME/cajonera/` (reserved; no database in v1) |

Development builds use `cajonera-dev` instead of `cajonera` in the configuration, state and cache roots of every platform, so trying a branch never changes the settings or the session of the installed application. A development build is any debug build, or a release build that is run from Cargo's output directory (`target/release`). Nothing is copied between the two directories. Once installed or packaged, the same release executable uses `cajonera`.

## Uninstall

- **Manual install:** remove the binary, the desktop entry and the installed icons.
- **Arch package (once published and installed):** `pacman -R cajonera`.
- **Optional cleanup:** delete `~/.config/cajonera/`, `~/.cache/cajonera/`, `~/.local/state/cajonera/` and `~/.local/share/cajonera/`. This removes settings, session and cached thumbnails; trashed files live in the system Trash, not here, and are not removed.
- The locally built package in `/tmp` was never installed, so it has nothing to uninstall.
