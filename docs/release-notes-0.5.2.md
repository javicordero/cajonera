# Cajonera 0.5.2

A pre-1.0 release, published to gather feedback. Native file manager built with
Rust and Rune for Linux and Windows x64.
[Tell me what breaks or what is missing](https://github.com/javicordero/cajonera/issues/new).

## Downloads

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.5.2/Cajonera-0.5.2-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.5.2/cajonera_0.5.2-1_amd64.deb) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.5.2/Cajonera-0.5.2-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.5.2/Cajonera-0.5.2-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.5.2/SHA256SUMS)

## What's new since 0.5.1

- The Linux downloads now run on Ubuntu 22.04 and other systems with glibc 2.35
  or later, instead of 2.39.
- The AppImage opens on X11 systems without `libxkbcommon-x11`. It carries a
  copy and uses it only when the system does not have one.
- The Debian package declares the X11 libraries the app loads at startup, so
  `apt` installs them.

Nothing else changes in the app.
[What arrived in 0.5.1](release-notes-0.5.1.md)

## Requirements

- Windows 10/11 x64. The installer is per user and unsigned (SmartScreen may
  warn).
- Linux x86_64 with glibc 2.35 or later, a Vulkan driver, libxkbcommon and
  libwayland-client. Video previews need `ffmpeg` on PATH, and CBR, CBT and
  CB7 comics need `bsdtar`.

## Known limits

- Not validated yet on a real Arch + KDE Plasma + Wayland desktop.
- No undo/redo yet.
- The `.deb` and AppImage do not use the built-in updater.
