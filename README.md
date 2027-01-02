<h1 align="center">Cajonera</h1>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/cajonera-header-light.png">
    <img src="docs/assets/cajonera-icon.png" alt="Cajonera" width="72">
  </picture>
</p>

<p align="center">Native file manager for Linux, Windows and macOS · Pre-alpha · Project #004 in <em>My PC, My Software</em></p>

<p align="center">
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.1"><img alt="Linux · 0.15.1" src="https://img.shields.io/badge/Linux-0.15.1-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=linux&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.1"><img alt="Windows x64 · 0.15.1" src="https://img.shields.io/badge/Windows_x64-0.15.1-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=windows&amp;logoColor=B9A5FF"></a>
  <a href="https://github.com/javicordero/cajonera/releases/tag/v0.15.1"><img alt="macOS · experimental" src="https://img.shields.io/badge/macOS-experimental-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=apple&amp;logoColor=B9A5FF"></a>
  <a href="Cargo.toml"><img alt="Rust + Rune" src="https://img.shields.io/badge/Rust-Rune-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=rust&amp;logoColor=B9A5FF"></a>
  <a href="docs/release-notes-0.15.1.md"><img alt="Pre-alpha" src="https://img.shields.io/badge/Pre--alpha-5542BA?style=flat-square&amp;labelColor=141724"></a><br>
  <a href="https://x.com/javicordero_dev"><img alt="X: @javicordero_dev" src="https://img.shields.io/badge/-@javicordero__dev-5542BA?style=flat-square&amp;labelColor=141724&amp;logo=x&amp;logoColor=B9A5FF"></a>
</p>

<p align="center">
  <strong>Enjoying Cajonera?</strong><br>
  <a href="https://ko-fi.com/javicordero"><img alt="Support development on Ko-fi" src="https://img.shields.io/badge/Support%20development%20on%20Ko--fi-5542BA?style=flat&amp;logo=ko-fi&amp;logoColor=white" height="26"></a>
</p>

<p align="center"><b>English</b> · <a href="README.es.md">Español</a> · <a href="README.fr.md">Français</a> · <a href="README.de.md">Deutsch</a> · <a href="README.it.md">Italiano</a> · <a href="README.pt-BR.md">Português (Brasil)</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <a href="README.ja.md">日本語</a> · <a href="README.ko.md">한국어</a></p>

<p align="center">
  <a href="#features">Features</a> ·
  <a href="#performance">Performance</a> ·
  <a href="#make-it-yours">Make it yours</a> ·
  <a href="#download">Download</a> ·
  <a href="#installation">Installation</a> ·
  <a href="#shortcuts">Shortcuts</a> ·
  <a href="#my-pc-my-software">The project</a>
</p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><img src="Cajonera-004.webp" width="100%" alt="Cajonera in action: files gathered in the drawer, tabs dragged into split panes, folders that peek, six themes and a paper ball in the bin"></a></p>

<p align="center"><a href="https://raw.githubusercontent.com/javicordero/cajonera/main/Cajonera-004.mp4"><b>▶ Watch the video with sound</b></a> · 2:06 · 1080p60 · 30 MB</p>

**Status:** v0.15.1 is a pre-alpha. Mount rclone remotes from a new Cloud sidebar section, protect files in CipherNest Secret Folders, use KDE/KIO Service Menus on Linux, and sort and customize folders in more ways. [Open an issue](https://github.com/javicordero/cajonera/issues/new) or reach me on [X](https://x.com/javicordero_dev).

## Features

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/drawer.webp" width="100%" alt="Files from January, Portraits and Design dropped into the drawer and copied together into Picks"><br><b>The drawer</b><br>Pick up files from different folders, keep browsing with the drawer open, then copy or move them all to one place.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/tabs.webp" width="100%" alt="Tabs dragged beside, below and above to build four panes, and one copied by holding Ctrl"><br><b>Tabs that become panes</b><br>Drag a tab to any edge and it docks there, up to four panes with their own tabs. Hold <code>Ctrl</code> to copy it.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/cascade.webp" width="100%" alt="A photo held over a folder: its subfolders open one after another until it is dropped three levels down"><br><b>Cascading folders</b><br>Hold a file over a folder and its subfolders open in a row. Drop it as deep as you want in a single drag.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/search.webp" width="100%" alt="Ctrl+P pressed inside the Design folder: typing Luna finds a photo stored in Archive, August, and jumps to it"><br><b>Search the whole PC with <code>Ctrl+P</code></b><br>Wherever you are, it finds files and folders anywhere on the computer and takes you there.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/palette.webp" width="100%" alt="Ctrl+J opens the palette: typing split r divides the window and typing photos changes the view"><br><b>Any action with <code>Ctrl+J</code></b><br>Type what you want to do, such as splitting the pane, sorting by size or creating a folder, and press <code>Enter</code>. It also shows you its shortcut.</td>
  </tr>
</table>

## Performance

Cajonera is written in Rust on [Rune](https://github.com/anomalyco/rune), with no embedded browser. Large folders stream in, views only draw what is visible, and caches and background workers release memory as soon as they go idle.

**Time until the window appears.** Under 50 ms, whether the folder is empty or holds a million files.

<p align="center"><img src="docs/assets/performance/window.webp" width="100%" alt="Time until the window appears. Empty folder: Cajonera 40 ms, RustyFiles 53 ms, Arke 165 ms, File Explorer 357 ms. 1,000 files: Cajonera 44 ms, RustyFiles 59 ms, Arke 167 ms, File Explorer 375 ms. 10,000 files: Cajonera 44 ms, RustyFiles 57 ms, Arke 168 ms, File Explorer 398 ms. 100,000 files: Cajonera 46 ms, RustyFiles 54 ms, Arke 171 ms, File Explorer 615 ms. 1,000,000 files: Cajonera 42 ms, RustyFiles 61 ms, Arke 173 ms, File Explorer 2,692 ms. 2,000 photos: Cajonera 40 ms, RustyFiles 62 ms, Arke 167 ms, File Explorer 428 ms"></p>

**Time to move, delete and copy.** 20,000 files moved in 4.02 s. File Explorer takes 70.06 s. Cajonera also comes first at deleting and sending to the Recycle Bin. With the engine in development, not released yet, it also comes first at copying 10,001 and 20,011 small files (preliminary).

<p align="center"><img src="docs/assets/performance/file-operations.webp" width="100%" alt="Time to move, delete and copy. Move 20,000 empty files: Cajonera 4.02 s, RustyFiles 8.95 s, Arke 14.63 s, File Explorer 70.06 s. Permanently delete 20,011 files: Cajonera 0.66 s, Arke 0.77 s, RustyFiles 0.88 s, File Explorer 7.46 s. Send 20,011 files to the Recycle Bin: Cajonera 0.24 s, RustyFiles 0.25 s, Arke 0.35 s, File Explorer 3.02 s. Copy one 2 GB file*: RustyFiles 0.43 s, Cajonera 0.45 s, File Explorer 0.48 s, Arke not comparable. Copy 10,001 small files*: Cajonera 1.29 s, RustyFiles 1.43 s, File Explorer 18.98 s, Arke not comparable. Copy 20,011 small files*: Cajonera 2.72 s, RustyFiles 3.10 s, Arke 3.57 s, File Explorer 43.69 s"></p>

**Time to extract and list.** A ZIP of 10,019 files in 1.28 s. File Explorer takes 28.62 s. Cajonera also comes first with 7z, and lists a million files in half a second. With the engine in development, it lists and sorts 100,000 files in 29.1 ms, also ahead (preliminary).

<p align="center"><img src="docs/assets/performance/archives.webp" width="100%" alt="Time to extract and list. Extract a ZIP with 10,019 files: Cajonera 1.28 s, RustyFiles 1.62 s, Arke 7.11 s, File Explorer 28.62 s. Extract a 7z with 10,000 files: Cajonera 2.03 s, RustyFiles 2.24 s. List and sort 100,000 files*: Cajonera 29.1 ms, RustyFiles 34.1 ms, Arke 51.7 ms. List and sort 1,000,000 files: Cajonera 521 ms, RustyFiles 532 ms"></p>

Windows 11 x64 · Ryzen 7 7800X3D · NVMe SSD · Microsoft Defender on

The charts are a selection of the tests. [Method and detail](docs/performance.md). \* [What changes in the engine and its limits](docs/performance.md#windows-engine-in-development-2026-12-31-preliminary).

### More features

<table>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/archives.webp" width="100%" alt="Cats.7z opened like a folder, extracted into Picks from a Cajonera window, and the Portraits folder compressed to RAR"><br><b>Your archive manager, built into the explorer</b><br>Open ZIP, 7z, RAR and TAR like any other folder, extract wherever you want and compress to six formats. No other program to install.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-extract.webp" width="100%" alt="Two photos picked inside Cats.7z and extracted on their own"><br><b>Take out only what you need</b><br>Go into the archive, pick a few files and extract just those.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/archives-compress.webp" width="100%" alt="The Portraits folder compressed with its own name, as 7z and at the maximum level"><br><b>Compress it your way</b><br>Choose the name, format and level: fast, normal or maximum. It uses all your processor cores but one.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/windows.webp" width="100%" alt="A tab dragged out of the window becomes a new window and then goes back"><br><b>Tabs between windows</b><br>Drag one outside and it opens in its own window. Drag it back whenever you like.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/stack.webp" width="100%" alt="Three photos dragged as a stack, switching tabs before dropping them"><br><b>Drag files as a stack</b><br>Move several at once, and switch tabs without letting go.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/peek.webp" width="100%" alt="Folders whose photos peek out as the cursor passes over them"><br><b>Folders that show what they hold</b><br>Hover over a folder and its files peek out, without opening it.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/quick-look.webp" width="100%" alt="The space bar opens a photo and then a text file in a quick preview"><br><b>Quick preview</b><br>Press <code>Space</code> to look at a photo or read a text file, and again to close it.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-copy.webp" width="100%" alt="A phrase selected and copied from a note in the preview, then a photo enlarged and dragged to move around it"><br><b>Copy text, zoom in and move around photos, without opening anything</b><br>Press <code>Space</code>, select what you need and copy it. In photos, zoom in with <code>Ctrl</code> + wheel and drag to move around.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/quick-look-code.webp" width="100%" alt="Quick preview showing Rust code with syntax colors and line numbers, a CSV table with sticky header and plain-text toggle, a collapsible JSON tree and an invalid JSON error banner"><br><b>Code, CSV tables, JSON trees and media right in the preview</b><br>Preview code with syntax colors and line numbers, browse CSV and TSV as tables, explore JSON as a tree with error markers and play audio or video in Quick Look.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/photos.webp" width="100%" alt="The Photos view with panoramic, vertical and square pictures, scrolling through the months"><br><b>Photos view</b><br>Every picture uncropped, with a timeline to jump to any month.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/previews.webp" width="100%" alt="Icons growing to show the cover of a PDF, a spreadsheet, a photo, a video frame and a book cover"><br><b>Know each file at a glance</b><br>The page, cover or frame it holds, or an icon for its type. <code>Ctrl</code> + wheel changes the size.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/space.webp" width="100%" alt="Free Up Space finding two copies of the same photo and selecting one of them"><br><b>Free Up Space</b><br>Clear safe caches, review the heaviest files and find duplicates. One copy always stays.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/throw.webp" width="100%" alt="A sketch crumpled into a paper ball that touches the rim and drops into the bin"><br><b>Throw to Trash</b><br>Crumple the file and sink the shot. Glorious nonsense.</td>
  </tr>
  <tr>
    <td colspan="2" valign="top"><img src="docs/assets/features/copies-wait.webp" width="100%" alt="A copy pauses when USB Drive disconnects, waits in the Task Center and status bar, then resumes automatically and finishes"><br><b>Copies that wait</b><br>If a drive or network share disconnects mid-copy, the job pauses without failing file by file and resumes on its own as soon as the same drive returns.</td>
  </tr>
</table>

## Make it yours

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/themes.webp" width="100%" alt="The same window in purple, light pink, green, light blue, light peach and midnight"><br><b>Your colors</b><br>Dark, light or gray, with your accent, background tint, image and opacity.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/views.webp" width="100%" alt="Remember Here keeps one folder in photos and another as a list"><br><b>Each folder, its own view</b><br>Photos here, a list there. It remembers the view and the order, and can apply them to the folders inside.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/home.webp" width="100%" alt="A folder pinned to the Home page and a hidden block shown again"><br><b>A Home page</b><br>Pinned items, favorites, layouts, recents, disks and tags in every new tab. Move or hide each block.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/menu.webp" width="100%" alt="Typing in the context menu to find Add to Drawer and pinning it to the top"><br><b>A menu you can search</b><br>Right-click, type to find an action and pin the ones you use most.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/toolbar.webp" width="100%" alt="The Share button dragged into the toolbar"><br><b>Your own toolbar</b><br>Choose its buttons, their order and which ones show text.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/shortcuts.webp" width="100%" alt="The PC-wide search shortcut changed from Ctrl+P to Ctrl+K"><br><b>Your own shortcuts</b><br>Change the keys for each action from Settings.</td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/assets/features/identity.webp" width="100%" alt="A folder painted pink, another with a cat as its icon and a file with a tag"><br><b>Colors, icons and tags</b><br>Paint a folder, give it a picture as its icon and tag your files.</td>
    <td width="50%" valign="top"><img src="docs/assets/features/sidebar.webp" width="100%" alt="The sidebar section icons changing from purple to orange on a color wheel"><br><b>A sidebar your way</b><br>Arrange its sections in two panels and choose their icons, colors and density.</td>
  </tr>
</table>

## And much more

**Browse and find**

- **Four views:** details, list, icons and columns, with folder sizes and hidden files (`Ctrl+H`).
- **Filters:** by type, date and size, and you can save the ones you repeat.
- **Search in a folder:** as you type, with or without subfolders (`Ctrl+Shift+F`).
- **Preview panel:** picture, text and details of the selected file (`F11`).
- **Saved layouts:** open your set of panes and folders whenever you need it.
- **Session:** it reopens with the same tabs and panes. `Ctrl+Alt+W` brings back a closed tab.
- **Web bookmarks:** links in collections, next to your folders.

**Work with files**

- **Undo and redo:** `Ctrl+Z` and `Ctrl+Shift+Z`, with a history (`Ctrl+Alt+Z`).
- **Copies under control:** progress, cancellation and a choice for each conflict: skip, rename, keep both, merge or replace.
- **Paste images:** `Ctrl+V` saves a screenshot or copied image as a PNG in the current folder.
- **Archives:** browse `.zip`, `.tar`, `.tar.gz`, `.tar.xz`, `.tar.zst`, `.7z`, `.rar` (and `.iso` when `bsdtar` is available) as read-only folders, open files inside them, extract safely with an in-app folder picker, and compress in parallel to ZIP, tar.gz, tar.xz, tar.zst, 7z and RAR.
- **Trash:** see what is inside and restore it.
- **Properties:** size on disk, permissions, photo, video and PDF details, and SHA-256.

**Your computer and beyond**

- **Drives:** free space at a glance. On Linux, mount and eject them from the sidebar.
- **Network:** opens network folders already mounted on your system (SMB, NFS, SSHFS, WebDAV) and the Windows connections it remembers. On Windows and Linux it can also connect to SMB, WebDAV and SFTP servers, and look for SMB servers when you ask.
- **Phones:** sends files with KDE Connect and browses paired devices, on Linux.
- **Your system:** open with any app, a terminal in the folder (`F4`) and Cajonera as your default file manager, if you want.
- **Ten languages:** English, Spanish, French, German, Italian, Brazilian Portuguese, Simplified and Traditional Chinese, Japanese and Korean.

## Download

**Cajonera 0.15.1**

Linux needs glibc 2.35 or later (Ubuntu 22.04 or newer). The Windows installer is per user and unsigned, so SmartScreen may warn. Free signing through SignPath Foundation is being requested: [Code signing policy](docs/code-signing-policy.md).

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x64-setup.exe) |
| Windows x64 | [Portable ZIP](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x64-portable.zip) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/cajonera_0.15.1-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Package (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/cajonera-0.15.1-1.x86_64.rpm) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-x86_64.AppImage) |
| macOS · Apple Silicon (experimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-macos-arm64.zip) |
| macOS · Intel (experimental) | [.app (.zip)](https://github.com/javicordero/cajonera/releases/download/v0.15.1/Cajonera-0.15.1-macos-x86_64.zip) |

Windows portable ZIP builds can be extracted to a writable folder. Keep `portable.txt` beside the executable to store settings, state and cache in `data/`; removing it returns to `%APPDATA%` and `%LOCALAPPDATA%` without migrating data. Update by downloading a new ZIP and preserving `data/`.

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.15.1/SHA256SUMS) · [Release notes](docs/release-notes-0.15.1.md)

It still needs testing on a real KDE Plasma desktop and on more Windows machines: any report helps.

## Installation

On Windows, open the installer. On Linux, run the command for your distribution next to the package you downloaded (the `.rpm` is not signed):

```sh
sudo apt install ./cajonera_0.15.1-1_amd64.deb                               # Debian / Ubuntu
sudo dnf install ./cajonera-0.15.1-1.x86_64.rpm                              # Fedora
sudo zypper install --allow-unsigned-rpm ./cajonera-0.15.1-1.x86_64.rpm      # openSUSE
```

On NixOS, or on another Linux system with Nix flakes enabled:

```sh
nix run github:javicordero/cajonera
```

See [Installing Cajonera](docs/install.md#nix-flake) for `nix build`, `nix develop` and the NixOS module. Cajonera is not in nixpkgs.

<details>
<summary><b>macOS (experimental)</b></summary>

macOS support is experimental on Apple Silicon (`aarch64`) and Intel (`x86_64`). It uses Metal rendering and native `⌘` shortcuts. The integrated Trash view reads `~/.Trash`; it also provides a direct shortcut to Privacy Settings for Full Disk Access and a Finder fallback. Cajonera can reveal items in Finder, open Terminal, and browse external volumes.

Get the ZIP for your Mac from the [downloads](#download), open it and move `Cajonera.app` to `~/Applications`. Apple has not checked the app, so macOS blocks it the first time: after trying to open it, go to **System Settings → Privacy & Security** and press **Open Anyway**.

You can also build the app from source and package the ZIP:

```sh
cargo build --release -p cajonera
bash packaging/macos/build.sh target/release/cajonera
```

Install for the current user in `~/Applications`. The installer asks interactively, with `[y/N]` defaulting to No, before changing the default file manager; it creates an automatic backup and can cleanly restore Finder:

```sh
bash packaging/macos/install.sh --app "packaging/out/Cajonera-0.15.1-macos-$(uname -m).zip"
bash packaging/macos/install.sh --restore-default-file-manager
```

The bundle has a provisional ad-hoc signature only: it has no Developer ID signature or notarization. The app does not update itself: download the new ZIP of each version.

</details>

<details>
<summary><b>Build from source</b></summary>

You need [rustup](https://rustup.rs/) (the repository pins Rust **1.100.1**), Git and, on Linux, `libxkbcommon`, `wayland` and a working Vulkan driver. With `ffprobe` and `pdfinfo` on PATH, Properties shows extra media and PDF details.

```sh
git clone https://github.com/javicordero/cajonera.git
cd cajonera
cargo build --release --locked -p cajonera
./packaging/install.sh      # Linux, installs into ~/.local
```

On Windows x64 the executable is `target\release\cajonera.exe`. To build the packages, see [Packaging](packaging/README.md).

</details>

<details>
<summary><b>Install with AI</b></summary>

To install from source on Linux, paste this block into an agent with terminal access.

```text
Install Cajonera for my Linux user from the public repository
https://github.com/javicordero/cajonera (v0.15.1).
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

</details>

## Shortcuts

| Action | Keys |
| --- | --- |
| New tab / close tab | `Ctrl+T` / `Ctrl+W` |
| Move tab left / right | `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown` |
| New Window | `Ctrl+N` |
| Split right / down | `Alt+Shift+→` / `Alt+Shift+↓` |
| 1, 2 vertical, 2 horizontal, 3 or 4 panes | `Alt+Shift+U` / `V` / `H` / `T` / `C` |
| Focus pane 1–4 / close pane | `Alt+1…4` / `Alt+Shift+W` |
| Search the whole PC | `Ctrl+P` |
| Find and run any action | `Ctrl+J` |
| Edit location / search | `Ctrl+L` / `Ctrl+F` |
| Search subfolders | `Ctrl+Shift+F` |
| Hidden files | `Ctrl+H` |
| Quick preview | `Space` |
| Undo / redo | `Ctrl+Z` / `Ctrl+Shift+Z` |
| Preview / properties | `F11` / `Alt+Enter` |
| Terminal here / settings | `F4` / `Ctrl+,` |

[All shortcuts](docs/shortcuts.md).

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

## Documentation and privacy

Cajonera has no accounts and no telemetry. Settings, session and thumbnails stay on your computer, and deleted files go to the system Trash. `Ctrl+P` keeps a local index of file and folder names, never of their contents. It also remembers there what you open most, to show it first; you can turn that off or clear it in Settings.

[Install](docs/install.md) · [Build](docs/build.md) · [Features](docs/features.md) · [Architecture](docs/architecture.md) · [Design](docs/design.md) · [Performance](docs/performance.md) · [Code signing policy](docs/code-signing-policy.md) · [MIT License](LICENSE)

---

<p align="center"><a href="https://github.com/javicordero"><strong>Javier Cordero</strong></a> · <a href="https://x.com/javicordero_dev">X</a></p>
