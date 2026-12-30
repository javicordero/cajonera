# Cajonera 0.9.1

Cajonera 0.9.1 lets you take text out of a file without opening it, set the size
and spacing of the interface, and connect to WebDAV servers. It is a pre-alpha.

The 0.9.0 tag did not publish, because a test failed on the Windows build machine.

## Quick Look and zoom

- **Copy text from Quick Look:** select and copy the text of plain text files,
  Markdown and archive lists without opening them.
- **Zoom:** `Ctrl` + `+` / `-` / `0` and `Ctrl` + wheel (`⌘` on macOS) zoom text and
  pictures in Quick Look, from 50% to 300%. Drag an enlarged picture to move
  around it. Pictures are enlarged from their thumbnail, so they lose sharpness.
- **The same keys in Icons and Photos** change the size of the icons and how many
  photos fit side by side.
- **Selected text** is now clearly marked, and the right-click menu of text follows
  the language of the app.

## Views and windows

- **Sizes and spacing:** new sliders in Settings → Appearance for file rows, grid and
  photo gaps, sidebar, toolbar, tabs and status bar. A folder can keep its own.
- **Startup:** choose whether Cajonera opens the last session, the Home page, your home
  folder, the devices or a folder of your choice.
- **Windows:** each window remembers its size, position and maximized state. Wayland
  does not reveal positions.
- **Choose folders and images inside Cajonera:** settings, custom icons and the
  background image no longer open the system file dialog.
- **Audio covers** appear as vinyl sleeves in the icon grid.

## Network

- **WebDAV:** connect to WebDAV servers on Windows and Linux, with a name for each
  saved connection. Windows needs its WebClient service, and Linux needs GVfs with its
  WebDAV module. By [@trilltheo](https://github.com/trilltheo).

## Performance on Windows

- Copying, moving, deleting and listing very large folders does less work per file.

## Fixes

- Settings are saved even if another program is reading the file, and Cajonera tells
  you when they cannot be saved.
- The last choice of "verify after copy" is kept.
- The saved default view also applies to panes that are already open.
- In the Columns view, right-clicking a file in another column could open no menu.
- File names in WebDAV folders on Windows no longer carry invisible characters. By
  [@trilltheo](https://github.com/trilltheo).

[Download Cajonera 0.9.1 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.9.1)
