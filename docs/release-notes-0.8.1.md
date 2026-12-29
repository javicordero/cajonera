# Cajonera 0.8.1

Cajonera 0.8.1 brings the changes merged into `main` since 0.8.0 to the
pre-alpha release line.

## New

- **Custom actions:** add your own entries to the context menus with `.action`
  or `.nemo_action` files, and manage them in Settings with a live preview of the
  command.
- **Batch rename (`F2` on several items):** templates, find and replace and case
  changes with a live preview. The batch is all or nothing and undoes in one step.
- **Richer Quick Look:** formatted Markdown, the contents of ZIP, TAR and 7z
  archives, and font samples, also in the preview panel.
- **Disk usage map:** Free Up Space can show a folder or drive as a treemap or a
  sunburst, with the list of its largest items.
- **Paste a clipboard image** as a PNG file in the active folder.
- **File picker mode (`--pick`)**, with an optional setup on Linux for
  `xdg-desktop-portal-termfilechooser`.
- **Retry as Administrator (Linux):** operations denied by permissions can be
  retried through `pkexec`.
- **Disk health (Linux):** SMART status and temperature in the sidebar when
  `udisks2` reports them.
- **Tags:** tinted sidebar icons, and dropping files or folders on a tag assigns
  it.

## Fixes

- Linux: bind mounts of a filesystem already listed no longer repeat in the
  sidebar.
- macOS: the command bar and menus show the Command shortcuts, and the preview
  of a tab dragged outside the window follows the pointer.
- Windows: opening a terminal works, and Settings has a terminal command.
- New tabs and panes use the location and view defaults you accepted.
- Saving settings only merges the keys you changed into `config.toml`.

## Performance

- Thumbnail workers and the global index start only when first needed.
- Decoded thumbnails are shared across panes and windows, up to 64 MiB.
- Folder sizes are recalculated by listing only the folders that changed.
- Lighter search index loading and theme icon rendering, and thin LTO builds.

[Download Cajonera 0.8.1 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.8.1)
