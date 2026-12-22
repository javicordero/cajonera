<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center"><strong>Every folder in its drawer.</strong></p>

<p align="center">Native file manager for Linux and Windows · Pre-alpha · Project #003 in <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.2.0"><img alt="Linux · 0.2.0" src="https://img.shields.io/badge/Linux-0.2.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.2.0"><img alt="Windows x64 · 0.2.0" src="https://img.shields.io/badge/Windows_x64-0.2.0-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.2.0.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center"><b>English</b> · <a href="README.es.md">Español</a></p>

<p align="center">
  <a href="#download-cajonera-020">Download</a> · <a href="#my-pc-my-software">The project</a> · <a href="#install-with-ai">Install with AI</a> · <a href="#manual-installation">Manual installation</a> · <a href="#highlights">Highlights</a> · <a href="#shortcuts">Shortcuts</a> · <a href="#performance">Performance</a> · <a href="#documentation">Documentation</a>
</p>

**Status:** v0.2.0 is the latest release, still pre-alpha while v1 is in development. Linux is the primary target, with Arch Linux, KDE Plasma and Wayland as the reference desktop; Windows x64 packages are experimental until validated on a physical Windows machine. See [Release notes](docs/release-notes-0.2.0.md) or build from source below.

**Try it from a checkout:** build with `cargo build --release -p cajonera`, run `./target/release/cajonera` and press `Ctrl+T` for a second tab. `F11` opens the preview panel for the selected file.

## Download Cajonera 0.2.0

Second release, still pre-alpha (0.2.0, not 1.0), built manually while GitHub Actions billing is blocked: Linux artifacts were built on Arch Linux and need glibc 2.44 or later; the product target remains Arch Linux + KDE Plasma 6 + Wayland, whose validation on the real target machine is still pending. On Windows this ships a portable .exe (not the Inno installer): unsigned, so SmartScreen may warn, and native Windows validation is pending.

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Portable (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.2.0/Cajonera-0.2.0-x64.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.2.0/cajonera_0.2.0-1_amd64.deb) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.2.0/Cajonera-0.2.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.2.0/Cajonera-0.2.0-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.2.0/SHA256SUMS) · [Release notes](docs/release-notes-0.2.0.md)

The Linux per-user tarball is a managed install and can check for signed updates in the app on signed stable releases; this manual 0.2.0 ships without signed updater manifests, so no in-app update prompt appears yet. The .deb updates with your package manager and the AppImage by downloading the new file; your configuration is kept either way.

## My PC, My Software

I put Arch Linux and KDE Plasma on an old HP Pavilion and stopped just before installing my usual apps. What if I built the tools I needed myself, using Rust and [Rune](https://github.com/anomalyco/rune)?

Cajonera is project **#003**. Its name is Spanish for a chest of drawers: many containers organized as one calm piece of furniture.

![My PC, My Software: the project laptop and seven project cards, with #003 Cajonera highlighted in lavender](docs/assets/desktop-en.png)

### How would I tidy a week of downloads?

| Project | One step |
| :--- | :--- |
| `#001` Capturador | Capture the screenshots. |
| `#003` **[Cajonera](#highlights)** | **Move them into folders and send the rest to the Trash.** |
| `#005` Papelillo | Write the notes in Markdown. |
| `#004` Chivato | Check which processes are using the CPU. |
| `#002` Cacharrito | Run the cleanup in the terminal. |
| `#000` My PC, My Software | Publish the entry in English and Spanish. |

## Install with AI

**Linux:** paste this into an agent with terminal access. The repository is private, so the agent needs access to it. The build is verified on Arch Linux under WSL2; a real install on KDE Plasma is still pending.

```text
Install Cajonera for my Linux user from the private repository
github.com/javicordero/cajonera (main). You need access to the repository.
Check the requirements in docs/install.md: rustup selects Rust 1.100.1 from
rust-toolchain.toml, and Linux needs libxkbcommon, wayland and a working
Vulkan driver. Use a clean checkout and do not overwrite my work.
From the repository root:
cargo build --release -p cajonera
./packaging/install.sh
Verify the executable and the desktop entry:
test -x ~/.local/bin/cajonera
test -f ~/.local/share/applications/cajonera.desktop
Tell me how to launch it or what is missing.
```

## Manual installation

Requirements: [rustup](https://rustup.rs/) (the repository pins Rust **1.100.1** in `rust-toolchain.toml`), Git to fetch Rune at its pinned revision, and on Linux `libxkbcommon`, `wayland` and a working Vulkan driver. Windows x64 builds are experimental; native validation is pending. Optional `ffprobe` (FFmpeg) and `pdfinfo` (Poppler) on PATH enable additional media and PDF details in [Properties](docs/features.md#416-properties).

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release -p cajonera
./packaging/install.sh
~/.local/bin/cajonera
```

The install script writes to `~/.local` by default (`PREFIX` overrides it) and installs the binary, the desktop entry and the hicolor icons. The launcher uses the absolute path. To open local folders in Cajonera, answer `y` when the installer asks. To choose it later in KDE Plasma, go to **System Settings → Applications → Default Applications → File Manager**.

<details>
<summary>Build the release packages locally</summary>

On Linux, after `cargo build --release --locked -p cajonera`:

```sh
bash packaging/linux/build-tarball.sh --skip-build
bash packaging/linux/build-deb.sh --skip-build
bash packaging/linux/build-appimage.sh --skip-build
```

On Windows x64, with Inno Setup 6:

```powershell
.\packaging\build-installer.ps1 -SkipBuild
```

Outputs land in `packaging/linux/out/` and `packaging/out/`. The workflows build both platforms for future tags, but there are no public releases yet. See [Packaging](packaging/README.md).

</details>

<details>
<summary>Run the Rune dev loop</summary>

From `crates/cajonera`, where `rune.toml` lives:

```sh
rune dev
```

On Windows this is watch-and-restart; on Linux it can hot patch when Dioxus CLI 0.7.10 is installed. `rune check` verifies the Rune pins.

</details>

<details>
<summary>Arch package (local only)</summary>

`packaging/arch/PKGBUILD` builds locally, but it is not publishable yet: the source URL is a placeholder, the checksum is `SKIP` and the license is `custom` with no LICENSE file. Nothing is published. See [Packaging](packaging/README.md).

</details>

## Highlights

- **Tabs and two panes.** Tabs, per-pane history and a split view (`F3`) with a switchable orientation (`Shift+F3`).
- **Large folders stay responsive.** Directory listings stream in, metadata fills a second pass and the Details, List and Icons views are virtualized.
- **Move files without losing them.** Copy, move, rename, duplicate, trash and permanent delete, with a conflict dialog, progress, cancellation and an operation journal. Drag a file over a folder and hold: nested folders cascade open so you can drop several levels deep in one drag.

- **Empty the Trash on purpose.** Browse the system Trash, restore items and empty it only after confirmation.
- **Search without an index.** Filter the current folder as you type, or search subfolders on demand with streaming results and a Stop button.
- **Fits your desktop.** Dark, Light or System theme, English and Spanish, plus Linux integration for MIME types, mounted volumes and the terminal.

## Shortcuts

Defaults on Linux and Windows (`mod` = `Ctrl`). Only bindings wired in the app today are listed.

| Action | Keys |
| --- | --- |
| New tab / close tab | `Ctrl+T` / `Ctrl+W` |
| Next / previous tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Edit location | `Ctrl+L` |
| Search in folder | `Ctrl+F` |
| Search including subfolders | `Ctrl+Shift+F` |
| Toggle hidden files | `Ctrl+H` |
| Back / forward / up | `Alt+Left` / `Alt+Right` / `Alt+Up` |
| Open terminal here | `F4` |
| Reload | `F5` or `Ctrl+R` |
| Split view / orientation | `F3` / `Shift+F3` |
| Properties | `Alt+Enter` |
| Preview panel | `F11` |
| Settings | `Ctrl+,` |

Shortcut overrides in `config.toml` (`[keymap.override]`) are parsed and preserved, but no resolver applies them yet.

## Performance

There are no measurements on the reference laptop (HP Pavilion 15) yet. The reproducible method is in [scripts/measure.sh](scripts/measure.sh); the baseline in [docs/performance.md](docs/performance.md) was taken on the Windows development machine, not the target.

## Documentation

- [Installation](docs/install.md) · [Build](docs/build.md) · [Packaging](packaging/README.md)
- [Features](docs/features.md) · [Shortcuts](docs/shortcuts.md)
- [Architecture](docs/architecture.md) · [Design](docs/design.md) · [i18n](docs/i18n.md)
- [Linux platform layer](docs/platform-linux.md) · [Performance baseline](docs/performance.md)
- Research: [Rune](docs/research/rune.md) · [Rust crates](docs/research/rust-crates.md) · [File managers](docs/research/file-managers.md)

## Data and privacy

Cajonera keeps its configuration, session and cached thumbnails on your computer, in the XDG directories (`~/.config/cajonera/`, `~/.local/state/cajonera/` and `~/.cache/cajonera/`). Deleted files go to the system Trash. Search has no persistent index.

## License

The license is not decided yet; there is no `LICENSE` file. The Arch package uses `license=('custom')` until that changes.

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a></p>