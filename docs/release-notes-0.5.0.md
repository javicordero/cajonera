# Cajonera 0.5.0

A pre-1.0 release, published to gather feedback. Native file manager built with
Rust and Rune for Linux and Windows x64.
[Tell me what breaks or what is missing](https://github.com/javicordero/cajonera/issues/new).

## Downloads

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.5.0/Cajonera-0.5.0-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.5.0/cajonera_0.5.0-1_amd64.deb) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.5.0/Cajonera-0.5.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.5.0/Cajonera-0.5.0-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.5.0/SHA256SUMS)

## What's new since 0.4.0

- The drawer: gather files from several folders, tabs and panes, then copy or
  move them all at once (`Ctrl+Alt+B`, or drag them to the bottom).
- File previews in the Icons view: the first page of a PDF, book and comic
  covers, album art, video frames, fonts, and Photoshop and Illustrator files.
- New icons for the rest: each kind of file has its own drawing, with its
  extension in the corner. Linux uses your icon theme first. On Windows,
  programs and shortcuts show their own icon.
- `Ctrl` + wheel changes the icon size.
- Context menus are no longer cut off by a small window.
- Fix: a right click on an empty spot clears the selection and opens the folder
  menu.

## Requirements

- Windows 10/11 x64. The installer is per user and unsigned (SmartScreen may
  warn).
- Linux x86_64 with glibc 2.39 or later, a Vulkan driver, libxkbcommon and
  libwayland-client. Video previews need `ffmpeg` on PATH, and CBR, CBT and
  CB7 comics need `bsdtar`.

## Known limits

- Not validated yet on a real Arch + KDE Plasma + Wayland desktop.
- No undo/redo yet.
- The `.deb` and AppImage do not use the built-in updater.
