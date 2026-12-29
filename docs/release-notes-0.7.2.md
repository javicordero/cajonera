# Cajonera 0.7.2

Cajonera 0.7.2 brings the latest changes from `main` to the pre-alpha release
line:

- **Per-folder views:** folders can remember their view, sort order, icon size
  and grouping. A saved view can apply to folders inside it, and all saved
  folder views can be cleared from Settings. Use `Ctrl+Shift+S` to save the
  current view.
- **Default file manager:** Settings can register or remove Cajonera as the
  current user's default file manager on Linux and Windows. The installer can
  offer the same setup.
- **Better tab drags:** dragging a file over a tab activates that tab when the
  drag has to wait for it. Closed tabs can also be reopened with `Ctrl+Alt+W`
  or from the tab context menu.
- **Network locations:** existing Linux and Windows mounts are shown in the
  sidebar, with remembered SMB connections and a native Connect to Server flow
  where the platform supports it.
- **Photos and online-only files:** browsing never downloads online-only files,
  and Windows avoids unnecessary placeholder metadata work while measuring
  photos. Thumbnail and photo loading also received performance improvements.
- **Windows distribution:** the release includes a portable x64 ZIP. Keep
  `portable.txt` beside the executable to store settings, state and cache in a
  local `data/` directory.
- **Languages and Windows rendering:** the installer and application now cover
  all ten supported languages, and the Windows build enables Rune's DX12
  backend.

[Download Cajonera 0.7.2 for Windows and Linux](https://github.com/javicordero/cajonera/releases/tag/v0.7.2)
