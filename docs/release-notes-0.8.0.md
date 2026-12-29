# Cajonera 0.8.0

Cajonera 0.8.0 brings per-panel tab management, split docking, multi-window tab
dragging and a network listing fix from `main` to the pre-alpha release line:

- **Per-panel tab bars:** each split panel now has its own independent tab
  strip. Open, close, switch, reopen (`Ctrl+Alt+W`) and reorder tabs
  (`Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown`, drag or the tab menu) within a
  panel or across panels.
- **Split docking:** drag a tab to the edge of a panel to dock it into a new
  split with live docking guides (up to four split panels per window). Closing
  the last tab of a split panel closes that panel.
- **Multi-window tab drag and New Window (`Ctrl+N`):** open additional windows,
  drag tabs between Cajonera windows, or drop a tab outside to tear it off into
  a new window. Hold `Ctrl` (`⌘` on macOS) while dragging to copy the tab
  instead of moving it.
- **Network listing fix:** unwatching a network path no longer cancels its
  in-progress directory listing.

[Download Cajonera 0.8.0 for Windows, Linux and macOS](https://github.com/javicordero/cajonera/releases/tag/v0.8.0)
