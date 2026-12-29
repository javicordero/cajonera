<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center"><strong>Every folder in its drawer.</strong></p>

<p align="center">Native file manager for Linux, Windows and macOS · Pre-alpha · Project #004 in <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.7.3"><img alt="Linux · 0.7.3" src="https://img.shields.io/badge/Linux-0.7.3-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.7.3"><img alt="Windows x64 · 0.7.3" src="https://img.shields.io/badge/Windows_x64-0.7.3-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.7.3"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.7.3.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Enjoying Cajonera?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Support development on Ko-fi" src="https://img.shields.io/badge/Support%20development%20on%20Ko--fi-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><b>English</b> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#highlights">Highlights</a> ·
  <a href="#customization">Customization</a> ·
  <a href="#my-pc-my-software">The project</a> ·
  <a href="#download-cajonera-073">Download</a> ·
  <a href="#performance">Performance</a> ·
  <a href="#install-with-ai">Install with AI</a> ·
  <a href="#manual-installation">Manual installation</a> ·
  <a href="#shortcuts">Shortcuts</a>
</p>

**Status:** v0.7.3 adds a Filter menu, a search across the whole PC (`Ctrl+P`), colored tags, a home page and a command bar you can customize. [Open an issue](https://github.com/javicordero/cajonera/issues/new) or reach me on [X](https://x.com/javicordero_dev).

[![Cajonera in action: folders that peek, a cascading drag, four panes and a paper ball in the bin](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.webp)](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4)

[Download the video with sound](https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4) · 0:39 · MP4 · 1080p60 · 15 MB

## Highlights

<table>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/cascade.webp" width="560" alt="Dragging a photo through four levels of cascading folders and dropping it inside the last open one in a single gesture"><br><b>Move files between folders and their subfolders</b><br>Hold a file over a folder and its subfolders cascade open. Drop wherever you want in one gesture.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/drawer.webp" width="560" alt="Gathering posters, documents and media from three folders in the drawer, taking one out and moving the rest to a fourth folder"><br><b>The drawer</b><br>Gather files from several folders, then copy or move them all to one place.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" alt="Folders peeking their photos as the cursor passes over them"><br><b>Folders that show what they hold</b><br>Hover and their files peek out.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" alt="Three photos selected with a marquee and dragged as a stack into a folder"><br><b>Drag files as a stack</b><br>Select several and move them all at once.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/panes.webp" alt="Splitting the window up to four panes and dragging photos from one to another"><br><b>Multiple panes</b><br>One, two in columns, two in rows, three or four. Drag files from one to another and save your layouts.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" alt="A folder switching to the Photos view, scrolling through three years and jumping back to a month"><br><b>Photos view</b><br>Your pictures uncropped, with a timeline to jump to any month or year.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" alt="Cleaning safe caches and then picking a large download in Heavy Items"><br><b>Free Up Space</b><br>Clear safe caches and review the heaviest items before deleting anything.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" alt="A document crumpled into a paper ball and thrown into a bin"><br><b>Throw to Trash</b><br>Crumple the file and sink the shot, glorious nonsense.</td>
  </tr>
  <tr>
    <td colspan="2" align="center" valign="top"><img src="docs/assets/features/previews.webp" width="400" alt="A Downloads folder whose icons grow to show the page, cover or frame of each file"><br><b>Know each file at a glance</b><br>See the page, cover or frame it holds, or an icon for its type.</td>
  </tr>
</table>

- **Home page**: a new tab opens your pinned files and folders, favorites, layouts, recent items and disks, with a field to jump to any folder.
- **Search by category**: no index, with thumbnails and keyboard navigation; current folder or subfolders.
- **A context menu you can search**: right-click and type to find an action, and pin the ones you use most to the top.
- **Web bookmarks**: keep links in collections next to your folders.
- **Connected devices**: send files with KDE Connect and browse paired SFTP devices when available.
- **Network locations**: open existing system network mounts and remembered Windows connections from the sidebar; Cajonera does not discover servers or create connections.
- **Views**: details, list, icons and columns, group by kind, folder sizes, tabs and preview (`F11`). Each folder can remember its view and sort order, and apply them to the folders inside (`Ctrl+Shift+S`).
- **More useful details**: see file formats in Properties, use breadcrumb completion and customize folder icons and colors.
- **Your own toolbar**: right click it to choose its actions, their order and which ones show text.
- **Safe operations**: conflicts, progress, cancellation and a Trash you can restore from.
- **Fits your desktop**: dark, light or system theme, in English, Spanish, French, German, Italian, Brazilian Portuguese, Simplified and Traditional Chinese, Japanese and Korean.

## Customization

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/colors.webp" alt="Switching Cajonera from dark to light to dark gray in Settings, then picking an accent color and background tint on color wheels, adding a background image and lowering the window opacity"><br><b>Make it yours</b><br>Choose a light, dark or dark gray theme, pick your accent and background tint, add a background image and adjust the window opacity, all with a live preview.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" alt="Customizing the sidebar in its properties window: showing Tags, dragging Devices to the bottom panel, picking icons and colors on color wheels and turning on section dividers"><br><b>A sidebar your way</b><br>Arrange sections in the top and bottom panels, pick their icons and colors, show tags and recents, and set the density.</td>
  </tr>
</table>

## My PC, My Software

<p align="center"><a href="https://mypcmysoftware.com/en/"><img src="docs/assets/mypc-suite.webp" width="100%" alt="My PC My Software: a vintage computer typing 4 8 15 16 23 42 on its screen"></a></p>

Cajonera is project **#004** in **My PC, My Software**.

The other projects:

- **#001** [Capturador](https://github.com/javicordero/capturador): Batch screenshots.
- **#002** [Cacharrito](https://github.com/javicordero/cacharrito): Terminal that suggests commands as you type.
- **#003** [Marco](https://github.com/javicordero/marco): Image viewer that lets you copy text from a photo.

Here’s the story:

I wanted to build something, but I couldn’t decide what. Then I thought: why not everything?

I started with a bare Arch Linux install and began building every app I needed.

[Explore My PC, My Software →](https://mypcmysoftware.com/en/)

## Download Cajonera 0.7.3

Linux needs glibc 2.35 or later (Ubuntu 22.04 or newer). The Windows installer is per user and unsigned, so SmartScreen may warn.

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.7.3/Cajonera-0.7.3-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.7.3/Cajonera-0.7.3-x64-portable.zip) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.7.3/cajonera_0.7.3-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Package (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.7.3/cajonera-0.7.3-1.x86_64.rpm) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.7.3/Cajonera-0.7.3-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.7.3/Cajonera-0.7.3-x86_64.AppImage) |
| macOS · Apple Silicon (experimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.7.3/Cajonera-0.7.3-macos-arm64.zip) |
| macOS · Intel (experimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.7.3/Cajonera-0.7.3-macos-x86_64.zip) |

Windows portable ZIP builds can be extracted to a writable folder. Keep `portable.txt` beside the executable to store settings, state and cache in `data/`; removing it returns to `%APPDATA%` and `%LOCALAPPDATA%` without migrating data. Update by downloading a new ZIP and preserving `data/`.

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.7.3/SHA256SUMS) · [Release notes](docs/release-notes-0.7.3.md)

It still needs testing on a real KDE Plasma desktop and on more Windows machines: any report helps.

## Experimental macOS support

macOS support is experimental on Apple Silicon (`aarch64`) and Intel (`x86_64`). It uses Metal rendering and native `⌘` shortcuts. The integrated Trash view reads `~/.Trash`; it also provides a direct shortcut to Privacy Settings for Full Disk Access and a Finder fallback. Cajonera can reveal items in Finder, open Terminal, and browse external volumes.

Get the ZIP for your Mac from the [downloads](#download-cajonera-073), open it and move `Cajonera.app` to `~/Applications`. Apple has not checked the app, so macOS blocks it the first time: after trying to open it, go to **System Settings → Privacy & Security** and press **Open Anyway**.

You can also build the app from source and package the ZIP:

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

Install for the current user in `~/Applications`. The installer asks interactively, with `[y/N]` defaulting to No, before changing the default file manager; it creates an automatic backup and can cleanly restore Finder:

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.7.3-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

The bundle has a provisional ad-hoc signature only: it has no Developer ID signature or notarization. The app does not update itself: download the new ZIP of each version.

## Performance

Cajonera is written in Rust on [Rune](https://github.com/anomalyco/rune), with no embedded browser. Large folders stream in and views only draw what is visible.

**Windows 11 · desktop · Ryzen 7 7800X3D · RTX 4080 SUPER**

| Measure | Result |
| :--- | ---: |
| First frame (median, 6 launches) | **0.23 s** |
| Memory at rest | **115 MiB** |
| Memory with 10,000 entries | **121 MiB** |
| CPU at rest | **0.1%** of one core |

These are demo scenes, not real folders, on a fast machine: the reference laptop (HP Pavilion 15) has not been measured yet. [Method and detail](docs/performance.md).

## Install with AI

To install from source on Linux, paste this block into an agent with terminal access.

```text
Install Cajonera for my Linux user from the public repository
https://github.com/javicordero/cajonera (v0.7.3).
Check the requirements in docs/install.md: rustup selects Rust 1.100.1
from rust-toolchain.toml, and Linux needs libxkbcommon, wayland and a
working Vulkan driver. Use a clean copy and do not use sudo.
From the repository root, stop if any step fails:
cargo build --release --locked -p cajonera
./packaging/install.sh
Check the executable and the desktop entry:
test -x ~/.local/bin/cajonera
test -f ~/.local/share/applications/cajonera.desktop
Tell me how to open it or what is missing.
```

## Manual installation

With a Linux package from the [downloads](#download-cajonera-073), run the command for your distribution. The `.rpm` is not signed:

```sh
sudo apt install ./cajonera_0.7.3-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.7.3-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.7.3-1.x86_64.rpm      # openSUSE
```

To build it yourself:

You need [rustup](https://rustup.rs/) (the repository pins Rust **1.100.1**), Git and, on Linux, `libxkbcommon`, `wayland` and a working Vulkan driver. With `ffprobe` and `pdfinfo` on PATH, Properties shows extra media and PDF details.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, installs into ~/.local
```

On Windows x64 the executable is `target\release\cajonera.exe`. To build the packages, see [Packaging](packaging/README.md).

## Shortcuts

| Action | Keys |
| --- | --- |
| New tab / close tab | `Ctrl+T` / `Ctrl+W` |
| Move tab left / right | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| New Window | `Ctrl+N` |
| Split right / down | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1, 2 vertical, 2 horizontal, 3 or 4 panes | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| Focus pane 1–4 / close pane | `Alt+1…4` / `Alt+Shift+W` |
| Edit location / search | `Ctrl+L` / `Ctrl+F` |
| Search subfolders | `Ctrl+Shift+F` |
| Hidden files | `Ctrl+H` |
| Preview / properties | `F11` / `Alt+Enter` |
| Terminal here / settings | `F4` / `Ctrl+,` |

[All shortcuts](docs/shortcuts.md).

## Documentation and privacy

Cajonera has no accounts and no telemetry. Settings, session and thumbnails stay on your computer, deleted files go to the system Trash and search keeps no index.

[Install](docs/install.md) · [Build](docs/build.md) · [Features](docs/features.md) · [Architecture](docs/architecture.md) · [Design](docs/design.md) · [Performance](docs/performance.md) · [MIT License](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
