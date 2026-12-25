# Cajonera 0.5.3

A pre-1.0 release, published to gather feedback. Native file manager built with
Rust and Rune for Linux and Windows x64.
[Tell me what breaks or what is missing](https://github.com/javicordero/cajonera/issues/new).

## Downloads

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.5.3/Cajonera-0.5.3-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.5.3/cajonera_0.5.3-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Package (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.5.3/cajonera-0.5.3-1.x86_64.rpm) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.5.3/Cajonera-0.5.3-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.5.3/Cajonera-0.5.3-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.5.3/SHA256SUMS)

## What's new since 0.5.2

- **Fedora and openSUSE:** there is now an `.rpm` package. It is not signed, so
  openSUSE needs an extra option:

  ```sh
  sudo dnf install ./cajonera-0.5.3-1.x86_64.rpm                            # Fedora
  sudo zypper install --allow-unsigned-rpm ./cajonera-0.5.3-1.x86_64.rpm    # openSUSE
  ```

- **System theme:** Cajonera follows the light or dark theme of your system
  until you choose one. A theme you already saved is kept.
- **Icon view:** dragging a selection box now selects the icons it covers. In
  large folders it used to drift by one gap per row and column.
- **Updatable AppImage:** from this version on, AppImageUpdate can update the
  file without a manual download.

## Requirements

- Windows 10/11 x64. The installer is per user and unsigned (SmartScreen may
  warn).
- Linux x86_64 with glibc 2.35 or later, a Vulkan driver, libxkbcommon and
  libwayland-client. Video previews need `ffmpeg` on PATH, and CBR, CBT and
  CB7 comics need `bsdtar`.

## Known limits

- Not validated yet on a real Arch + KDE Plasma + Wayland desktop.
- No undo/redo yet.
- The `.deb`, `.rpm` and AppImage do not use the built-in updater.
