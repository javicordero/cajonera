# Cajonera 0.15.1

Mount rclone remotes and browse cloud storage from a new Cloud sidebar section,
protect files in CipherNest Secret Folders, run KDE/KIO Service Menus on Linux,
and sort and customize folders in more ways.

This release supersedes the unpublished `v0.15.0` tag after fixing two
cross-platform test issues on macOS and Windows.

## Cloud & Secret Folders

- **Cloud sidebar section:** Detects cloud storage roots automatically (Windows
  Cloud Files API sync roots and Google Drive for Desktop, macOS File Provider
  roots under `~/Library/CloudStorage/`, and Linux `fuse.rclone` /
  `fuse.google-drive-ocamlfuse` mounts).
- **rclone remotes:** Connect to Server can mount configured `rclone` remotes,
  and mounted remotes can be disconnected directly from the sidebar.
- **Secret Folders:** Integrated CipherNest encrypted vaults let you create,
  unlock, browse, open files from, and lock encrypted folders inside Cajonera.

## Linux & Packaging

- **KDE/KIO Service Menus:** Discovers `*.desktop` Service Menus from standard
  KDE directories on Linux, shows matching actions in context menus, and lets
  you toggle or reorder them alongside user actions in **Settings → Actions**.
- **Nix flake (Linux):** Build and run Cajonera on NixOS or any Linux Nix setup
  directly from the repository (`nix run`, `nix build`, `nix develop`).

## Navigation, Sorting & Customization

- **More sort keys:** Sort files by extension, created time, accessed time,
  permissions, owner, or group.
- **Folder and section customization:** Use local images for sidebar section
  icons, edit folders with the unified quick folder editor, and jump straight
  there from the **Customize Folder** context-menu shortcut.
- **Path bar pinning:** Drag folders from the path bar (or its `…` menu) onto
  Favorites, other sidebar sections, or the Home page to pin them.
- **Slow second-click rename:** Click an already-selected item's name again
  after 500 ms to rename it inline.
- **Larger icons and Quick Look:** Raised the icon size limit from 128 px to
  256 px, enlarged Quick Look and fixed zoom behavior, moved the Photos sort
  toggle, and made menu spacing configurable.

## Test Fixes

- **macOS `secret_e2e` test:** Uses `/usr/bin/true` when present instead of
  hardcoding `/bin/true`.
- **Windows search cancel test:** Avoids a parallel-walker timing race on
  `result.scanned < 2400` after the first partial batch.

Cajonera is a pre-alpha. The macOS packages remain experimental.

[Download Cajonera 0.15.1 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.15.1)
