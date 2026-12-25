# Cajonera 0.5.4

A pre-1.0 release, published to gather feedback. Native file manager built with
Rust and Rune for Linux and Windows x64.
[Tell me what breaks or what is missing](https://github.com/javicordero/cajonera/issues/new).

## Downloads

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.5.4/Cajonera-0.5.4-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.5.4/cajonera_0.5.4-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Package (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.5.4/cajonera-0.5.4-1.x86_64.rpm) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.5.4/Cajonera-0.5.4-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.5.4/Cajonera-0.5.4-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.5.4/SHA256SUMS)

## What's new since 0.5.3

- **Context menus on Wayland:** fixed the crash when opening context menus and
  pop-ups on Hyprland and KDE Plasma, keeping the popup anchor inside the
  window at any display scale (#4, #5).
- **Opening files on Linux:** uses the XDG desktop portal's `OpenFile` method
  and waits for its response, falling back to `xdg-open` if the portal fails
  (#4).
- **Undo and redo:** added `Ctrl+Z` / `Ctrl+Shift+Z`, an undo toast after file
  operations, and a History panel covering renames, moves, copies, duplicates,
  and trash (#4).
- **Grid view labels:** long file and folder names without spaces now wrap
  inside their tile instead of overlapping neighboring items (#6).
- **Appearance and custom colors:** added adjustable window opacity (including
  the drawer), filled dividers over background images, and derived row and
  button hover/pressed fills from the custom accent color (#4).
- **Free Up Space — Duplicates:** new Duplicates tab that finds files with
  identical content and verifies them before moving to Trash.
- **Selection and layout:** rubber-band selection now starts from rows and
  inactive panes and stays active while scrolling with the wheel on Linux; the
  toolbar folds before covering the path in narrow panes.
- **AppImage update metadata:** added `X-AppImage-*` keys (`Homepage`, `Name`,
  `Version`, `Arch`, `UpdateURL`) to the AppImage desktop entry alongside the
  `.zsync` delta file (#3).

## Requirements

- Windows 10/11 x64. The installer is per user and unsigned (SmartScreen may
  warn).
- Linux x86_64 with glibc 2.35 or later, a Vulkan driver, libxkbcommon and
  libwayland-client. Video previews need `ffmpeg` on PATH, and CBR, CBT and
  CB7 comics need `bsdtar`.

## Known limits

- Not validated yet on a real Arch + KDE Plasma + Wayland desktop.
- The `.deb`, `.rpm` and AppImage do not use the built-in updater.
