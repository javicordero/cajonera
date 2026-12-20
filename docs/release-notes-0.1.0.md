# Cajonera 0.1.0

First public release of Cajonera, still pre-alpha (0.1.0, not 1.0). It is a
native file manager built with Rust and Rune for Linux (product target Arch
Linux + KDE Plasma 6 + Wayland) and Windows x64 (experimental validation
pending). Every folder in its drawer.

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.1.0/Cajonera-0.1.0-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.1.0/cajonera_0.1.0-1_amd64.deb) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.1.0/Cajonera-0.1.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.1.0/Cajonera-0.1.0-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.1.0/SHA256SUMS)

## What's included

- **Tabs and two panes.** Tabs with per-pane history and a split view (F3)
  with a switchable orientation (Shift+F3).
- **Large folders stay responsive.** Directory listings stream in, metadata
  fills a second pass and the Details, List and Icons views are virtualized.
- **Move files without losing them.** Copy, move, rename, duplicate, trash and
  permanent delete with conflict resolution, progress, cancellation and an
  operation journal.
- **Browse and empty the Trash on purpose.** Browse the system Trash, restore
  items and empty it only after confirmation.
- **Search without an index.** Filter the current folder as you type or search
  subfolders on demand with streaming results and a Stop button. On Linux,
  ordinary recursive searches use a low-allocation directory walk.
- **Preview and Properties.** F11 opens the preview panel; Alt+Enter opens
  contextual Properties with permissions, metadata, integrity checks and
  optional media/PDF details when ffprobe or pdfinfo is available.
- **Fits the desktop.** Dark, Light or System theme, English and Spanish, plus
  Linux integration for MIME types, default applications, mounted volumes and
  the terminal.
- **Managed updates.** The Windows installer and Linux per-user tarball support
  signed in-app updates on stable releases. The .deb updates with the package
  manager; the AppImage updates by downloading the new file.

## Requirements

- **Windows x64:** Windows 10/11 x64 is the build target; native installation
  and desktop integration are still pending validation. The installer is
  unsigned (SmartScreen may warn) and installs per user without administrator
  access under `%LOCALAPPDATA%\Programs\cajonera`.
- **Linux:** artifacts are built on Ubuntu 24.04, so glibc 2.39 or later is
  required, plus a Vulkan driver and libxkbcommon, libwayland-client, libxcb
  and libfontconfig at run time. Optional ffprobe and pdfinfo enable multimedia
  and PDF details in Properties. The product target remains Arch Linux + KDE
  Plasma 6 + Wayland, whose validation on the real target machine is pending.

## Choose one download

- **Windows x64:** verify the checksum, then run
  `Cajonera-0.1.0-x64-setup.exe`. It installs per user; open Cajonera from
  Start. Uninstalling removes the binary, shortcuts and known updater scratch
  files; your data stays.
- **Linux x86_64, per user:** verify the checksum, extract
  `Cajonera-0.1.0-x86_64.tar.gz` and run
  `bash Cajonera-0.1.0-x86_64/install.sh`. It installs under `~/.local`;
  answer the optional prompt if you want it as the default file manager.
- **Debian/Ubuntu amd64:** run
  `sudo apt install ./cajonera_0.1.0-1_amd64.deb`. This is a system package
  updated by your package manager and stays outside the built-in updater.
- **Linux x86_64, AppImage:** make it executable with
  `chmod +x Cajonera-0.1.0-x86_64.AppImage` and run it. It is portable and
  does not use the built-in updater.

## Verification and updates

Compare the download with `SHA256SUMS` from this release. On Linux, run
`sha256sum --check --ignore-missing SHA256SUMS` in the download directory. On
Windows, compare
`Get-FileHash .\Cajonera-0.1.0-x64-setup.exe -Algorithm SHA256` with the
installer entry, and stop if the hash differs.

Stable releases sign the updater manifests for both Linux and Windows. Manage
updates from the app; your files stay on your machine and search has no
persistent index.

## Known limits

- Pre-alpha: validation on a real Arch + KDE Plasma + Wayland desktop and on a
  physical Windows machine is still pending, especially Windows attributes,
  permissions, associations and drives.
- No license has been decided yet and this release ships no LICENSE file; see
  the License section of the [README](https://github.com/javicordero/cajonera/blob/v0.1.0/README.md).
- The Windows installer has no Authenticode signature. The signed updater
  manifests protect in-app updates, not the installer itself.
