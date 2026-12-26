# Cajonera 0.6.1

A pre-1.0 release, published to gather feedback. Native file manager built with
Rust and Rune for Linux and Windows x64.
[Tell me what breaks or what is missing](https://github.com/javicordero/cajonera/issues/new).

## Downloads

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.6.1/Cajonera-0.6.1-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.6.1/cajonera_0.6.1-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Package (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.6.1/cajonera-0.6.1-1.x86_64.rpm) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.6.1/Cajonera-0.6.1-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.6.1/Cajonera-0.6.1-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.6.1/SHA256SUMS)

## What's new since 0.6.0

- **Native out-of-window context and toolbar menus on Windows:** force background
  GPU handover (`CpuFirst::Gpu`) so software-only Windows setups (WARP, VMs,
  RDP, older GPUs) no longer stay on CPU rendering without a live popup surface,
  automatically promote menus opened during startup handover, log any fallback
  at `warn`, and cleanly rebind the popup host across transparency window
  rebuilds (#28).
- **Floating toolbar overflow menu:** the single-pane toolbar overflow menu
  (`⋮`) now opens in a native OS popup surface outside the window instead of
  being clipped inside small windows (#28).
- **Safer in-window fallback sizing:** hardened `context_menu`, `overflow_menu`
  and `layouts_popover` with `.anchored_fit(...)` and chrome-aware height caps
  so headless or fallback environments never clip at the window edge (#28).
- **CI release improvements:** warmed release test dependencies and sped up
  Linux runner disk cleanup (#27).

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
