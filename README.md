# Cajonera

A native file manager written in Rust with the [Rune](https://github.com/anomalyco/rune) UI framework.

## What is Cajonera

Cajonera is a desktop file manager: it browses folders, opens files, and copies, moves, renames, trashes or deletes them, with tabs, split panes, search, previews and a Trash view. Rune renders the interface; filesystem work runs on native Rust workers, never on the UI thread.

The name is Spanish for *chest of drawers*: many containers organized as one calm piece of furniture.

## Part of "nothing installed. time to build."

Cajonera is project **#003** of **"nothing installed. time to build."**, a project by Javier Cordero.

## Status

**v1 in development, no releases yet.** Today Cajonera is built and run from source.

**Working today:**
- Browsing with streaming directory listings and a second metadata pass.
- Tabs, per-pane history, split view (F3) and orientation (Shift+F3).
- Settings (Ctrl+,): preview Dark, Light or System, change language and save defaults.
- Preview (F11), duplicate (Ctrl+D), and native Trash with restore and confirmed emptying on Linux and Windows.
- Details, List and Icons views with keyboard and mouse selection.
- Breadcrumbs, an editable path bar with inline validation, and live directory watching.
- On-demand recursive search with a results panel.
- File operations from the context menu and shortcuts: copy, cut, paste, rename, trash, permanent delete, and new folder/file, with a conflict dialog.
- Image thumbnails in the file views, drawn from a bounded cache.
- Session restore, a journal-recovery notice at startup, and English/Spanish catalogs.
- Linux desktop integration in the core library (MIME, desktop entries, mounts/udisks2, terminal detection).

**In progress:** drag and drop, undo/redo and packaging/release (the Arch package builds locally but nothing is published yet).

## Features (v1 scope)

This is the full v1 target, not a promise that every item is already in the UI:

- **Navigation:** sidebar with places, devices and favorites, breadcrumbs and an editable path bar, per-pane back/forward/up history.
- **Views:** details, list and icons, all virtualized for large folders.
- **Tabs and split panes:** reorderable tabs and a two-pane split per tab.
- **File operations:** copy, move, duplicate, rename, trash and permanent delete, with conflict resolution, progress, cancellation and retry.
- **Trash:** browse, restore and empty the Trash.
- **Search:** filter the current folder or search subfolders on demand, with no persistent index.
- **Preview:** optional inspector with metadata, image and capped text previews.
- **Themes:** dark by default, light available.
- **Languages:** English and Spanish.

The full behavioral specification is in [docs/features.md](docs/features.md); its status table tracks what is implemented, partial or pending.

## Platform support

- **Linux (primary target):** Arch Linux, KDE Plasma, Wayland.
- **Windows (later):** a Windows platform boundary exists in the code, and Windows is the current development host, but v1 targets Linux first.

## Build and run

Requires Rust **1.100.1** (pinned in `rust-toolchain.toml`) and, on Linux, the libxkbcommon and Wayland client libraries.

```sh
cargo build --release -p cajonera
./target/release/cajonera
```

For the Rune dev loop use `rune dev` (watch-and-restart on Windows; hot patching on Linux when the Dioxus CLI is available). See [docs/build.md](docs/build.md) for prerequisites, tests and troubleshooting, and [docs/install.md](docs/install.md) for installation.

## Documentation

- [Install](docs/install.md) · [Build](docs/build.md)
- [Features](docs/features.md) · [Shortcuts](docs/shortcuts.md)
- [Architecture](docs/architecture.md) · [Design](docs/design.md) · [i18n](docs/i18n.md)
- Research: [Rune](docs/research/rune.md) · [Rust crates](docs/research/rust-crates.md) · [File managers](docs/research/file-managers.md)

## Screenshots

**Pending.** No screenshots yet: the v1 UI is still being built. TODO: add real screenshots once the interface is ready.

## License

**TODO:** the license has not been decided yet.

---

[Español](README.es.md)
