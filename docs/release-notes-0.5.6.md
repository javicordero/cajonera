# Cajonera 0.5.6

A pre-1.0 release, published to gather feedback. Native file manager built with
Rust and Rune for Linux and Windows x64.
[Tell me what breaks or what is missing](https://github.com/javicordero/cajonera/issues/new).

## Downloads

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.5.6/Cajonera-0.5.6-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.5.6/cajonera_0.5.6-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Package (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.5.6/cajonera-0.5.6-1.x86_64.rpm) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.5.6/Cajonera-0.5.6-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.5.6/Cajonera-0.5.6-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.5.6/SHA256SUMS)

## What's new since 0.5.5

- **Columns view:** a new view mode shows the parent folders, the current folder
  and a preview side by side. `Left` goes to the parent folder and `Right` enters
  the selected one (#18).
- **View shortcuts:** `Ctrl+Shift+4` now opens Columns, and Photos moves to
  `Ctrl+Shift+5` (#18).
- **Smart folder sizes by default:** folder sizes in Details and List are now
  calculated in the background for visible folders on recognized local drives.
  A mode already set in your configuration is kept (#19).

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
