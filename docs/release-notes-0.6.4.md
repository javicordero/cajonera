# Cajonera 0.6.4

A pre-1.0 release, published to gather feedback. Native file manager built with
Rust and Rune for Linux and Windows x64.
[Tell me what breaks or what is missing](https://github.com/javicordero/cajonera/issues/new).

## Downloads

| Platform | Direct download |
| --- | --- |
| Windows x64 | [Installer (.exe)](https://github.com/javicordero/cajonera/releases/download/v0.6.4/Cajonera-0.6.4-x64-setup.exe) |
| Debian / Ubuntu amd64 | [Package (.deb)](https://github.com/javicordero/cajonera/releases/download/v0.6.4/cajonera_0.6.4-1_amd64.deb) |
| Fedora / openSUSE x86_64 | [Package (.rpm)](https://github.com/javicordero/cajonera/releases/download/v0.6.4/cajonera-0.6.4-1.x86_64.rpm) |
| Linux x86_64 | [Per-user install (.tar.gz)](https://github.com/javicordero/cajonera/releases/download/v0.6.4/Cajonera-0.6.4-x86_64.tar.gz) |
| Linux x86_64 | [AppImage](https://github.com/javicordero/cajonera/releases/download/v0.6.4/Cajonera-0.6.4-x86_64.AppImage) |

[SHA256SUMS](https://github.com/javicordero/cajonera/releases/download/v0.6.4/SHA256SUMS)

## What's new since 0.6.2

- Calculate release artifact and updater manifest checksums on Python 3.10.

- **Redesigned tabs:** taller tab strip (`42px`), roomier tabs (`36px` tall,
  `180–260px` wide) with an attached active tab surface, right-aligned `24×24`
  close button, and a larger, clearer `14px` `×` glyph (#34).
- **Command bar and toolbar layout:** moved the view mode switcher, split
  layout button, settings gear, and overflow (`•••`) menu to the right side of
  the command bar; removed the redundant wrench button from the bar (still in
  `•••`); added a `Sort` / `Ordenar` dropdown after Trash; enlarged the toolbar
  (`48px`), buttons (`32px`), breadcrumbs, search pill, and command bar (`44px`);
  and folded the command bar labels when a pane gets tight (#34).
- **Details view spacing and path edit alignment:** increased the Details row
  rhythm (`28 / 34 / 38px`) and vertically centered the path editor text (#34).
- **Folder size sorting:** directories sorted by Size now reorder using their
  calculated folder totals when available, keeping unknown totals last and
  tie-breaking by name, while syncing the Details header sort indicator (#34).
- **Inactive split-pane click handling:** clicking controls in an inactive
  split pane's command bar now activates that pane on the first press (#34).
- **CI and release pipeline:** guarded release cache warming, coordinated
  builds, candidate provenance verification (#32), and affected-crate CI
  selection (#33).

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
