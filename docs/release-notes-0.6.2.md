# Cajonera 0.6.2

A pre-1.0 release, published to gather feedback. Native file manager built with
Rust and Rune for Linux and Windows x64.
[Tell me what breaks or what is missing](https://github.com/javicordero/cajonera/issues/new).

## Downloads

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.6.2/Cajonera-0.6.2-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.6.2/cajonera_0.6.2-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Package (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.6.2/cajonera-0.6.2-1.x86_64.rpm) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.6.2/Cajonera-0.6.2-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.6.2/Cajonera-0.6.2-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.6.2/SHA256SUMS)

## What's new since 0.6.1

- **Rune and `rune-kit` upgraded to `fe9b5cf`:** bumped `rune`, `rune-kit`
  and `vendor/rune-settings` to revision `fe9b5cfd5409a32d66958d3ecad4645197ae2c75`
  and removed the five `[patch.crates-io]` overrides that are no longer needed
  on this pin (#30).
- **Lean feature sets:** disabled default features on `rune` and enabled only
  the required features including `cpu-boot` (omitting `retained-paint` due to
  a span mismatch with `virtual-list` in debug builds); trimmed `rune-kit` to
  `table` and `vendor/rune-settings` to `icons` (#30).
- **Build profiles and lints:** configured `[profile.dev]` with
  `line-tables-only` debuginfo, disabled debuginfo for dependencies, enabled
  `strip = true` in `[profile.release]`, and denied `await_holding_lock` and
  `dbg_macro` via Clippy (#30).
- **Duplicates last-copy actions fix:** left the last copy row enabled in
  `duplicates/view.rs` so child buttons (such as Reveal) remain clickable while
  keeping row selection disabled (#30).
- **Stable sibling keys:** added `.key(column)` to details grid cells and
  unique keys per preferences section group (#30).
- **Avoid redundant scroll commits:** stopped `folder_sizes::poll` from marking
  state as changed when scrolling within the same pane and generation with no
  cached values to clear, covered by a unit test (#30).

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
