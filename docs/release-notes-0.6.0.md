# Cajonera 0.6.0

A pre-1.0 release, published to gather feedback. Native file manager built with
Rust and Rune for Linux and Windows x64.
[Tell me what breaks or what is missing](https://github.com/javicordero/cajonera/issues/new).

## Downloads

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.6.0/Cajonera-0.6.0-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.6.0/cajonera_0.6.0-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Package (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.6.0/cajonera-0.6.0-1.x86_64.rpm) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.6.0/Cajonera-0.6.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.6.0/Cajonera-0.6.0-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.6.0/SHA256SUMS)

## What's new since 0.5.6

- **Customizable sidebar & Sidebar Properties window:** open *Sidebar Properties*
  from any right-click on the sidebar to reorder sections, move sections and
  bottom tools (*Free Up Space*, *Trash*) between the Top Panel and Bottom Panel
  with animated drag-and-drop, toggle section visibility, and customize icons
  and colors using interactive HSV color wheels (#25).
- **Default icons, aliases, devices & display modes:** *Bookmarks* and *Devices*
  now ship with default header icons, pinned folders support custom display
  aliases without renaming folders on disk, individual drives can be hidden or
  shown, and the sidebar supports *Normal*, *Compact* and *Icons Only* density
  modes, section dividers, and per-drive capacity bars (#25).
- **Optional Color Tags & Recent Folders:** opt-in sidebar sections to tag files
  and folders with colors, filter tagged items in the main pane, and jump back
  to recently visited folders (#25).
- **UI polish:** removed sidebar count badges and suppressed the focus ring on
  tabs focused programmatically (#22).

## Requirements

- Windows 10/11 x64. The installer is per user and unsigned (SmartScreen may
  warn).
- Linux x86_64 with glibc 2.35 or later, a Vulkan driver, libxkbcommon and
  libwayland-client. Video previews need `ffmpeg` on PATH, and CBR, CBT and
  CB7 comics need `bsdtar`.

## Known limits

- Side columns are not watched for changes: they are checked again when the
  current folder is listed again.
- Not validated yet on a real Arch + KDE Plasma + Wayland desktop.
- The `.deb`, `.rpm` and AppImage do not use the built-in updater.
