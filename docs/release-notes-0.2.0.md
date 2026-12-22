# Cajonera 0.2.0

Second release of Cajonera, still pre-alpha (0.2.0, not 1.0). It is a native
file manager built with Rust and Rune for Linux (product target Arch Linux +
KDE Plasma 6 + Wayland) and Windows x64 (experimental validation pending).
Every folder in its drawer.

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Portable (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.2.0/Cajonera-0.2.0-x64.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.2.0/cajonera_0.2.0-1_amd64.deb) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.2.0/Cajonera-0.2.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.2.0/Cajonera-0.2.0-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.2.0/SHA256SUMS)

## What's new since 0.1.0

- **Drag a file several folders deep in one gesture.** Hovering a folder while
  dragging opens cascade panels: downward from the first folder in Details
  and List, then sideways level by level (left only when the first anchor
  sits in the right quarter of the window; Icons opens sideways from the
  tile). Dropping on a folder row, anywhere in an open panel listing, or on
  a sidebar favorite moves the items there (`Ctrl`/`Cmd` copies). While
  hovering a listing, an insertion gap shows where the items would land:
  folders never shift, only files below the gap move down, and a
  folders-only panel only offers its very bottom slot.
- **Folder sizes.** Settings → Folder sizes: Off, On demand (default: click a
  folder's dash to calculate it) or Smart (visible folders calculate
  automatically while you are not navigating, with time/step budgets, a
  low-priority worker, partial `≥` results that resume on click, and battery
  suspension). Sizes are never calculated in the Grid view.
- **License.** The project is now MIT-licensed (see `LICENSE`).

## Manual build caveat

GitHub Actions is currently blocked by an account spending limit, so this
release was built and published manually instead of by the release workflow:

- Linux artifacts were built on Arch Linux and require glibc 2.44 or later
  (the .deb declares it); Ubuntu 24.04 builds will return with CI.
- Windows_x64 ships as a portable `Cajonera-0.2.0-x64.exe` cross-built with
  zigbuild/Zig CC for `x86_64-pc-windows-gnu`, not the Inno Setup installer.
  It is unsigned (SmartScreen may warn) and has not been validated on a
  physical Windows machine yet.
- No signed updater manifests (`.bin`/`.update`) are included, so in-app
  autoupdate will not prompt for this release yet. Signed stable releases
  resume once Actions billing works again.

## Requirements

- **Windows x64:** Windows 10/11 x64 is the build target; native validation
  is still pending. The portable executable is unsigned (SmartScreen may
  warn); run it from any folder, no installation step.
- **Linux:** glibc 2.44 or later for these manual artifacts, plus a Vulkan
  driver and libxkbcommon, libwayland-client, libxcb and libfontconfig at
  run time. The product target remains Arch Linux + KDE Plasma 6 + Wayland.

## Choose one download

- **Windows x64:** verify the checksum, then run `Cajonera-0.2.0-x64.exe`.
- **Linux x86_64, per user:** verify the checksum, extract
  `Cajonera-0.2.0-x86_64.tar.gz` and run
  `bash Cajonera-0.2.0-x86_64/install.sh`. It installs under `~/.local`;
  answer the optional prompt if you want it as the default file manager.
- **Debian/Ubuntu amd64:** run
  `sudo apt install ./cajonera_0.2.0-1_amd64.deb`. This is a system package
  updated by your package manager and stays outside the built-in updater.
  Note the manual build's glibc 2.44 floor above.
- **Linux x86_64, AppImage:** make it executable with
  `chmod +x Cajonera-0.2.0-x86_64.AppImage` and run it. It is portable and
  does not use the built-in updater.

## Verification and updates

Compare the download with `SHA256SUMS` from this release. On Linux, run
`sha256sum --check --ignore-missing SHA256SUMS` in the download directory. On
Windows, compare `Get-FileHash .\Cajonera-0.2.0-x64.exe -Algorithm SHA256`
with the portable executable entry, and stop if the hash differs.

## Known limits

- Pre-alpha: validation on a real Arch + KDE Plasma + Wayland desktop and on
  a physical Windows machine is still pending, especially Windows attributes,
  permissions, associations and drives.
- This manual release has no Inno installer and no signed updater manifests
  (see the caveat above); the portable Windows executable has no Authenticode
  signature.
- Drag and drop between panes, tabs and the OS drag-out keep working as in
  0.1.0; the cascade covers in-app folder rows, panels and sidebar favorites.
