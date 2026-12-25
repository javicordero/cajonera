# Cajonera 0.5.5

A pre-1.0 release, published to gather feedback. Native file manager built with
Rust and Rune for Linux and Windows x64.
[Tell me what breaks or what is missing](https://github.com/javicordero/cajonera/issues/new).

## Downloads

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.5.5/Cajonera-0.5.5-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.5.5/cajonera_0.5.5-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Package (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.5.5/cajonera-0.5.5-1.x86_64.rpm) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.5.5/Cajonera-0.5.5-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.5.5/Cajonera-0.5.5-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.5.5/SHA256SUMS)

## What's new since 0.5.4

- **Journal recovery and clean shutdown:** Cajonera now shuts down its core
  workers cleanly on exit so active operations do not leave orphaned journals
  behind. Startup recovery alerts now include a **Review** action, show up in
  the status bar, and can be dismissed in one click when no leftover temporary
  files remain (#16).
- **Compact toasts with severity levels:** notifications now have info,
  success, warning, and error styling with individual close buttons and never
  cover the drawer (#15).
- **No console window on Windows:** fixed the background console window that
  opened alongside the app on Windows (#13).
- **Performance and responsiveness:** bounded the metadata worker pool,
  offloaded thumbnail stat calls from the UI thread, compacted `ListingSlot`,
  and made the throw overlay lazy (#14, #9).
- **Throw to Trash polish:** the crumpled paper ball now uses the real file
  icon tinted and pitched by file type (#12).
- **Clearer I/O error messages:** file operation errors now include the
  underlying OS error details.

## Requirements

- Windows 10/11 x64. The installer is per user and unsigned (SmartScreen may
  warn).
- Linux x86_64 with glibc 2.35 or later, a Vulkan driver, libxkbcommon and
  libwayland-client. Video previews need `ffmpeg` on PATH, and CBR, CBT and
  CB7 comics need `bsdtar`.

## Known limits

- Not validated yet on a real Arch + KDE Plasma + Wayland desktop.
- The `.deb`, `.rpm` and AppImage do not use the built-in updater.
