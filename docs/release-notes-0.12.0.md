# Cajonera 0.12.0

Quick Look now plays audio and video inline and renders syntax-highlighted code,
CSV/TSV tables and collapsible JSON trees. File operations also handle busy
files, slow transfers and disconnected drives more cleanly.

## Rich Quick Look

- Play audio and video inline with play/pause, seek and volume controls.
- Preview source code with syntax highlighting, inspect CSV and TSV files as
  tables, and browse JSON as a collapsible tree.

## File operations and drives

- Transfers, deletion and Trash operations show live speed and estimated time
  remaining.
- When a file is locked or a mount is busy, Cajonera shows which program is
  holding it.
- Copies and moves wait when a removable drive or network share disconnects so
  they can resume once it returns.
- Connected network shares appear in the sidebar with their connection name and
  a disconnect button.
- On Linux, ejecting via `udisks2` unmounts partitions and powers off USB drives.

## Navigation and integration

- Middle-click path segments, folders and sidebar places to open them in a new
  tab.
- Reveal files from the command line with `--select` and handle Show in Folder
  requests on Linux.
- Type-ahead cycles through matches when a letter repeats and keeps focus on the
  listing after opening a folder with a click.

Cajonera is a pre-alpha. The macOS packages remain experimental.

[Download Cajonera 0.12.0 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.12.0)
