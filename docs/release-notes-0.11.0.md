# Cajonera 0.11.0

You can now tag files and folders from the status bar, even when the sidebar is hidden.

## Tag the selection

Select one or more items and click the tag button on the right of the status bar.
You can also press `Ctrl+Shift+T` on Windows and Linux or `⌘⇧T` on macOS, or open
the panel from the command palette.

- Click a tag to apply it to the whole selection. Click again to remove it. A dash means only some items have that tag.
- Type to filter tags or create a new one. Pick a color or let Cajonera suggest one of the least used colors.
- Turn on tag names in the panel or in **Settings → Tags** to see names alongside colors.

## Release builds

Package builds and tests now run in parallel while the release PR is open.
When the merged files match the tested revision, the publishing workflow verifies
the packages and reuses them.

Cajonera is a pre-alpha. The macOS packages remain experimental.

[Download Cajonera 0.11.0 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.11.0)
