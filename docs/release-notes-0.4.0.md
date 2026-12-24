# Cajonera 0.4.0

A pre-1.0 release, published to gather feedback. Native file manager built with
Rust and Rune for Linux and Windows x64.
[Tell me what breaks or what is missing](https://github.com/javicordero/cajonera/issues/new).

## Downloads

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.4.0/Cajonera-0.4.0-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.4.0/cajonera_0.4.0-1_amd64.deb) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.4.0/Cajonera-0.4.0-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.4.0/Cajonera-0.4.0-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.4.0/SHA256SUMS)

## What's new since 0.3.0

- Photos view: the images of a folder as a mosaic, grouped by date, with a month
  picker, multiple selection and drag and drop (`Ctrl+Shift+4`).
- Your colors: accent color, background tint and background image.
- Settings split into tabs.
- Spring-loaded folders open after 75 ms instead of 450 ms.
- Fixes: the spring-loaded panel now shows on every drag, not only the first;
  keyboard navigation scrolls to the cursor.

## Requirements

- Windows 10/11 x64. The installer is per user and unsigned (SmartScreen may
  warn).
- Linux x86_64 with glibc 2.39 or later, a Vulkan driver, libxkbcommon and
  libwayland-client.

## Known limits

- Not validated yet on a real Arch + KDE Plasma + Wayland desktop.
- No undo/redo yet.
- The `.deb` and AppImage do not use the built-in updater.
