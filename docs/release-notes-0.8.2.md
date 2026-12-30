# Cajonera 0.8.2

Cajonera 0.8.2 brings all changes merged into `main` since 0.8.0 to the
pre-alpha release line. (The 0.8.1 tag did not publish because the macOS arm64
runners were unavailable at the time.)

## New since 0.8.1

- **Command palette (`Ctrl+J`, `⌘J` on macOS):** searchable list of every
  action from the action catalog, showing recent actions first, dimmed
  unavailable actions, and preserving user-assigned shortcuts.
- **Archive browsing and parallel archive ops:** browse ZIP, TAR and 7z
  archives as read-only folders, run compress/extract in parallel, and pick
  destinations with an in-app folder picker.
- **Safer file operations:** conflict pre-scan before copying or moving,
  `NewerOnly` and `RenameExisting` conflict policies, and optional
  verify-after-copy checksum checks.

## Performance since 0.8.1

- **Mapped PC search index:** queries read from immutable memory-mapped
  segments in place instead of copying the index into private memory, cutting
  memory use and avoiding duplicate copies during refreshes.
- **Incremental PC index updates:** Quick Open shows the saved index
  immediately and checks directory modification times tier by tier, rewriting
  only changed segments instead of rescanning the whole PC.
- **Preview process pool:** preview helpers are reused from an on-demand pool
  rather than respawned for every preview.

## Build & CI

- macOS packages now build on `macos-15-intel` to avoid arm64 runner
  cancellations.
- Release workflows support reusing reviewed release candidates and renew the
  release cache when the release profile changes.

## Included from 0.8.1

- Custom context menu actions (`.action` / `.nemo_action`), batch rename with
  `F2`, richer Quick Look previews (Markdown, archives, fonts), disk usage map
  (treemap/sunburst), paste clipboard image as PNG, file picker mode (`--pick`),
  retry as administrator via `pkexec` on Linux, SMART disk health in the sidebar
  on Linux, and tinted/droppable sidebar tags.
- Fixes for Linux bind mounts, macOS Command shortcuts and detached tab
  previews, Windows terminal opening, accepted default tab/pane settings, and
  partial `config.toml` saves.
- On-demand thumbnail workers and global index, shared 64 MiB decoded thumbnail
  LRU, incremental folder size recalculation, lighter SVG icon rendering, and
  thin LTO builds.

[Download Cajonera 0.8.2 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.8.2)
