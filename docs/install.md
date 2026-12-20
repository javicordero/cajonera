# Installing Cajonera

**Status (2026-12-12):** v1 is in development and there are no releases yet. Packaging has been **verified locally** on WSL2 Arch Linux (the Arch package builds), but there is **no publishable package and no release**: the PKGBUILD still has a placeholder `source`, `url="https://example.invalid/cajonera"`, `sha256sums=('SKIP')` and `license=('custom')` with no LICENSE file. The built package was never installed and is unsigned, and nothing is published (no AUR, no release tarball, no signature).

## Requirements

- **Rust toolchain 1.100.1.** It is pinned in `rust-toolchain.toml`; [rustup](https://rustup.rs/) installs and selects it automatically.
- **Rune UI framework.** Fetched from git at the pinned rev by Cargo during the build (see [build.md](build.md)); no manual step.
- **Linux:** `libxkbcommon` and `wayland` (the two `depends` declared by the Arch package, verified by real library load), plus a working Vulkan graphics driver.
- **Windows:** a development target only for now (see [build.md](build.md)).

## What is verified today

- Building and running from source (below).
- Building the Arch package locally with `makepkg --nodeps` (below). It was never installed.
- `packaging/install.sh` smoke-tested twice into a temporary prefix: idempotent. Not verified in a real desktop session.

## Build from source

```sh
cargo build --release -p cajonera
```

The binary is `target/release/cajonera` (`target\release\cajonera.exe` on Windows). See [build.md](build.md) for prerequisites, tests and troubleshooting.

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

## Set as default file manager (explicit action only)

The interactive installer asks whether to open local folders in Cajonera. The default is No. With confirmation, it backs up an existing user `mimeapps.list` before setting `inode/directory`. Package installs and unattended installs leave the choice to the user. On Plasma choose **System Settings → Applications → Default Applications → File Manager** or run:

```sh
xdg-mime default cajonera.desktop inode/directory
```

The command alone does not back up your settings. Check the result with `xdg-mime query default inode/directory`. KDE settings can take precedence. The in-app Settings action is still pending.

## Configuration and data locations

On Linux, Cajonera uses the XDG paths:

| Purpose | Path |
|---|---|
| Config | `$XDG_CONFIG_HOME/cajonera/config.toml` (default `~/.config/cajonera/`) |
| Cache | `$XDG_CACHE_HOME/cajonera/` (thumbnails, icon manifests) |
| State | `$XDG_STATE_HOME/cajonera/` (session, operation journal, logs) |
| Data | `$XDG_DATA_HOME/cajonera/` (reserved; no database in v1) |

## Uninstall

- **Manual install:** remove the binary, the desktop entry and the installed icons.
- **Arch package (once published and installed):** `pacman -R cajonera`.
- **Optional cleanup:** delete `~/.config/cajonera/`, `~/.cache/cajonera/`, `~/.local/state/cajonera/` and `~/.local/share/cajonera/`. This removes settings, session and cached thumbnails; trashed files live in the system Trash, not here, and are not removed.
- The locally built package in `/tmp` was never installed, so it has nothing to uninstall.
