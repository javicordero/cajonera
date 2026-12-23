# Cajonera 0.3.0

A pre-1.0 release, published to gather feedback. Native file manager built with
Rust and Rune for Linux and Windows x64.
[Tell me what breaks or what is missing](https://github.com/javicordero/cajonera/issues/new).

## Downloads

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.3.0/Cajonera-0.3.0-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.3.0/cajonera_0.3.0-1_amd64.deb) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.3.0/Cajonera-0.3.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.3.0/Cajonera-0.3.0-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.3.0/SHA256SUMS)

## What's new since 0.2.0

- Folder hover previews, marquee selection and a stacked drag preview.
- Up to four panes with layout presets, saved layouts, pane swapping by drag and
  direct shortcuts.
- Custom sidebar sections with icons, reordered by dragging.
- Free Up Space: safe caches and a review of heavy items.
- Web bookmarks in collections.
- Search results grouped by category, and view-only grouping by kind.
- Explorer-style command bar.
- Faster thumbnails, decoded off the UI thread.
- Fixes: Windows clipboard paste, folder sizes on Windows local drives, clicks
  in inactive panes.

## Requirements

- Windows 10/11 x64. The installer is per user and unsigned (SmartScreen may
  warn).
- Linux x86_64 with glibc 2.39 or later, a Vulkan driver, libxkbcommon and
  libwayland-client.

## Known limits

- Not validated yet on a real Arch + KDE Plasma + Wayland desktop.
- No undo/redo yet.
- The `.deb` and AppImage do not use the built-in updater.
