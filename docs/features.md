# Cajonera v1 — Feature Specification

**Project:** Cajonera, a native file manager written in Rust with the Rune UI framework (Anomaly).
**Status:** v1 behavioral specification. This document is normative: **must** = v1 requirement, **later** = explicitly deferred (§13).
**Targets:** Linux first (Arch Linux, KDE Plasma, Wayland), then Windows.
**Companions:** `docs/shortcuts.md` (default keymap), `docs/i18n.md` (string catalog).

## Implementation status (2026-12-12)

This is a status note, not part of the normative specification: the sections below still define v1. It reflects the working tree on 2026-12-12 (all tests inline, no release).

| Area (§) | Status | What exists today |
|---|---|---|
| Shell, tabs, panes (1.4, 1.5, 8) | **Partial** | Window shell, per-panel tab strips (open, close, reopen, switch and reorder within or across split panels), per-pane toolbar and up to four split panels per window. F3 toggles the split and Shift+F3 switches orientation. Waiting on a tab with an internal file drag activates it (4.7). Keyboard resizing of dividers is pending. |
| Sidebar (1.1) | **Partial** | Favorites (pin/unpin via context menu and drag-drop, persisted in config) and mounted volumes render; clicking navigates. Trash opens a virtualized native list on Windows and Linux. Unmount/eject actions are wired with confirmation through udisks2; a capacity hint shows for the first volume with capacity. Folder icons also appear in file views and Properties. |
| Path bar and breadcrumbs (1.2) | **Partial** | Breadcrumb trail, editable path field, Enter/Escape, and inline validation of the typed path: `PathError` reports a missing path or a non-folder in the field. Suggestions appear as you type. |
| Back/forward/up, history (1.3) | **Implemented** | Per-pane history with buttons and Alt+Left/Right/Up; history menu and selection snapshots are partial. |
| Views and sorting (2.1, 2.2) | **Implemented** | Details (rune-kit Table), List and Icons grid, virtualized; header sorting; empty/loading/error states. Icon zoom keys work; column width persistence is pending. |
| Views of each folder (2.7) | **Implemented** | Own and inherited views, menu, status bar sign and clearing from Settings. Run on Windows only. |
| Hidden files (2.3) | **Partial** | Toggle in the toolbar overflow menu and Ctrl+H. |
| Icons and thumbnails (2.4) | **Partial** | Theme or bundled file-type icons, plus thumbnails of images, videos, PDF pages, audio and book covers and fonts, drawn in the file views from a bounded per-pane cache fed by the thumbnail worker; the icon is the fallback. |
| Status bar (2.5) | **Partial** | The region renders item/selection/operation/queued/tasks fields; several figures (free space, trash count, read-only) are not fed yet. |
| Large directories and watching (2.6) | **Partial** | Streaming listing in batches + metadata pass, generation checks, virtualized views, watcher with coalesced re-listing and rescan on overflow. Changes are applied by re-listing, not incrementally per event. |
| Selection (3) | **Implemented** | Click/Ctrl/Shift, arrows, Ctrl+arrows, Shift+arrows, PageUp/Down, Home/End, Space, Ctrl+A, Ctrl+Shift+A, marquee in every view. |
| File operations (4) | **Partial** | Core engine implements copy, move, duplicate, trash, restore, delete, rename and create with conflicts, progress, cancellation and journal, and is heavily tested. The UI starts copy, cut, paste, rename, trash, permanent delete and new folder/file from the context menu and their shortcuts, shows progress/finished events, and answers conflicts in a dialog (Skip, Rename, Keep both, Merge, Replace, Cancel, apply-to-all). Duplicate, restore from Trash, and undo/redo with a history panel are available; undo has only been run on Windows. The drawer (4.19) gathers items from several folders and copies or moves them together. |
| Archives (4.22) | **Implemented** | Read-only browsing, opening one file through the cache, extraction with zip-slip protection and compression to ZIP, tar.gz, tar.xz, tar.zst, 7z and RAR. `.iso` needs `bsdtar`. The interface has only been run on Windows. |
| Trash view (5) | **Partial** | On-demand listing, restore by native item, confirmed purge of a revalidated snapshot. |
| Search (6) | **Partial** | Typing filters the current listing in place; Enter returns focus to local matches or, with subfolders enabled, starts recursive search in the core worker, hits stream into the pane's main file area in place of the listing, the status bar shows the count, cancellation works, and the subfolders toggle is wired in the toolbar and Ctrl+Shift+F. |
| Preview panel (7) | **Partial** | F11 toggles metadata, thumbnails and bounded UTF-8 previews. |
| Session (9) | **Partial** | Session restore and debounced atomic save work. Each window's size, position and maximized state are restored; Wayland does not reveal positions. Preview state is not restored. |
| Settings (10) | **Partial** | Live theme preview, language, icon size, hidden files, search defaults, tags, custom actions (`.action` / `.nemo_action` manager with live command preview) and shortcuts; asynchronous atomic save. |
| Custom actions (11.8) | **Implemented** | `.action` / `.nemo_action` loader from user data directory plus Linux KDE/KIO Service Menus (`kio/servicemenus` and legacy `kservices5/ServiceMenus`), selection/extension/MIME/dependency matching, safe shell-free execution (`Command`), explicit shell quoting, context-menu integration (with `Group` / `X-KDE-Submenu` submenus) above Properties, and Settings → Actions management. |
| Integrations (11) | **Partial** | Core: MIME, desktop entries, mimeapps writer, mounts, udisks2 mount/unmount/eject, terminal detection, platform layer, per-extension picker directory store (`picker-dirs.json`) and optional Linux `xdg-desktop-portal-termfilechooser` config/backup writer (tested). App: volumes in the sidebar, opening files, watcher, terminal launch (F4/menu), dedicated `--pick` file-picker mode (`file\|files\|dir\|save`). Open-with submenu (including setting the default app), confirmed default-file-manager action and optional `termfilechooser` portal integration in Settings are wired; KDE/Wayland runtime behavior is unverified on target hardware. |
| Command palette (1.9) | **Implemented** | `Ctrl+J` opens a searchable list of every action, with recent ones first. Run on Windows only; Linux and macOS are pending. |
| Accessibility (12) | **Partial** | Roles, labels and focus rings are set in the views; no target-hardware audit has been done. |
| i18n | **Partial** | 1288 keys in ten languages (en, es, fr, de, it, pt-BR, zh-CN, zh-TW, ja, ko) with parity; startup negotiates CAJONERA_LANG → setting → system locale → English. Settings switches between them. The eight newest translations are pending native review. |

---

## 0. Conventions

| Term | Meaning |
|---|---|
| **Entry** | A file, folder, symlink, or other directory item. |
| **Location** | What a pane shows: the home page (§1.7) or an absolute filesystem path. |
| **Pane** | An independent browser view with its own location, history, view mode, and selection. |
| **Tab** | A location and its navigation state in a panel’s tab strip. |
| **Active pane** | The pane that receives keyboard input. |
| **View** | What a pane displays: Details, List, or Icons. |
| **Job** | One queued filesystem operation (copy, move, trash, delete, restore, empty trash). |
| **Session** | The persisted window/tab/pane layout restored on launch. |

Rules that hold everywhere:

- **The UI thread never blocks on IO.** Directory reads, metadata, thumbnails, search, watching, and every filesystem operation run in workers and deliver results through bounded channels.
- **Nothing is destroyed without a policy.** `Delete` moves to trash. Permanent deletion always requires an explicit confirmation. Copy/move/restore never silently overwrite.
- **Every failure is actionable.** An error names the path, the operation, the OS error, and at least one recovery action (Retry, Skip, Show in folder, Open terminal).
- **Paths** are displayed with `~` for the home directory where unambiguous; filesystem calls always use absolute paths (on Windows, `\\?\` for IO and `dunce` for display).
- **File names are data, never UI strings.** They are not translated, sanitized, or re-encoded for display beyond invalid-UTF-8 replacement with `�`.
- **Platform parity.** The same behavior is required on Linux and Windows; platform differences are noted inline (trash backend, terminal, default file manager registration, hidden-file attribute, reserved names).
- **Keyboard and mouse.** Every feature's bindings are listed in `docs/shortcuts.md`; where a behavior depends on a specific binding, the binding is named inline.

---

## 1. Navigation

### 1.1 Sidebar

**Purpose:** One-click access to pinned folders and devices; also a drop target.

**Sections (top to bottom):**

1. **Favorites:** The folders the user pinned; always first and always present, even when empty (it stays visible as a drop target with a hint). Pin three ways: "Add to Favorites" in a folder's context menu ("Remove from Favorites" when already pinned), the same via a Favorites row's context menu, or by dragging folders from the file view or the path bar (§1.2) onto the section — dropping a file pins nothing. Only folders can be pinned. The list is Cajonera's own (`[favorites] paths` in `config.toml`, §10; absolute paths, insertion order, deduplicated by safely resolved local path when possible and lexically otherwise); GTK bookmarks are never read. There is no fixed Places section: Home, Desktop and the other XDG folders appear only when pinned. A pinned folder that no longer exists stays listed; activating it shows the usual listing error in the pane, and it can still be removed from its context menu.
2. **Devices & drives:** Every mounted local filesystem from `/proc/mounts` (Linux) that is user-facing: real block-device mounts plus `tmpfs` mounts under `/mnt`, `/media` or `/run/media`. Pseudo filesystems (`proc`, `sysfs`, `devtmpfs`, `cgroup*`, `overlay`, `squashfs` snap mounts) and system `tmpfs` mounts (`/run`, `/dev/shm`) are hidden. A bind mount of a subdirectory is hidden too when another listed mount of the same filesystem already contains it; `/` and btrfs subvolumes always keep their own rows. Removable devices additionally come from `udisks2` when available (label, model, capacity, mount action). Windows: local drive letters. Each mounted volume also carries its filesystem UUID (from `/dev/disk/by-uuid`) and backing device path, used as stable identity for custom icons and mount actions.
3. **Cloud:** Detected cloud storage providers and mounted cloud filesystems when available. On Windows, reads registered Cloud Files API sync roots (`SyncRootManager`: Google Drive, OneDrive, Dropbox, iCloud, etc.) and Google Drive for Desktop's configured mount point without hydrating online-only files. On macOS, enumerates File Provider roots under `~/Library/CloudStorage/`. On Linux, enumerates active `fuse.rclone` and `fuse.google-drive-ocamlfuse` mounts. Mounted cloud remotes (`rclone`) can be disconnected directly from the sidebar.
4. **Network:** Existing network locations when available.
5. **Trash:** Always present.

**Behavior:**
- Click navigates the active pane (pushes history). Middle-click opens the location in a new tab. Ctrl+click opens in a new tab (foreground).
- **Connect to Server:** Select SMB and enter a host, `smb://server` or `\\server` to browse visible disk shares. Local discovery fills the server address. Choose a share, then connect, or enter a full path such as `smb://server/share/folder` directly. Only the share root is mounted. A saved connection remembers its starting folder. Linux uses `smbclient` for listing with a GIO fallback and GVfs SMB with FUSE for mounting. Windows lists shares under the current session. Experimental macOS support uses `smbutil` with system credentials and delegates mounting to macOS. If listing is restricted, enter the full share address. WebDAV, SFTP and Cloud (`rclone`) addresses use separate protocol options. SFTP works on Linux (GVfs) and Windows (WinFsp and SSHFS-Win), with a password or an SSH key; on Linux, the first connection to a server shows its key fingerprint for the user to accept. Cloud (`rclone`) lists remotes configured in `rclone` (Google Drive, OneDrive, Dropbox, etc.) and mounts them on demand with `rclone mount` on Linux, Windows (WinFsp) and macOS.
- **Network:** A separate section appears when existing network locations are available. Linux lists mounted CIFS/SMB, NFS, SSHFS and WebDAV filesystems and network automounts configured in fstab or paired systemd units. Configured locations without a live mount or autofs trigger appear disabled to avoid opening the underlying local directory. An active autofs trigger with a matching network mount unit can be opened on demand. Windows lists mapped drives with their share and server names when available, plus known active or remembered UNC connections. A local drive takes precedence over a stale mapping at the same letter. A mounted filesystem replaces its autofs placeholder at the same path. The section and individual rows support visibility and icon preferences. Network rows have no capacity, properties or mount, unmount or eject controls. Opening a row is the first access to its path; discovery does not browse servers, configure connections or manage credentials. Network folders are not watched in the background; refresh their listing manually. A network tab restored from a previous session stays unopened until Retry or another explicit open action; unknown FUSE filesystems are deferred too. Symlinked drop-in directories, systemd unit fragments linked outside their search directories and desktop-managed GVfs resources that do not appear in mountinfo are not enumerated.
- **Names of network folders:** A share with a saved connection shows the name of that connection in Favorites, custom sections, Recent, Network, tabs, the path bar and the home page. In Favorites, custom sections and the home page, an alias set with **Rename Alias…** comes first.

- Device rows show a capacity bar and "X free of Y" tooltip when capacity is known. Bars and sizes line up in columns, with or without an eject button. On Linux with `udisks2`, block-device rows also query disk model, current temperature (°C, normalized from Kelvin), power-on hours, and SMART health asynchronously in the background worker, showing them in the row tooltip and displaying a small indicator dot in `color.warning` (≥ 55 °C, failing attributes, or bad sectors) or `color.danger` (≥ 70 °C, SMART failing, or NVMe critical warning). On Windows and on disks without SMART data (such as simple USB drives or virtual devices), no indicator or empty fields are shown. Hovering a removable device reveals Unmount/Eject buttons. Unmount is refused with a clear message when the device is busy.
- Unmounted removable devices (udisks2 only) appear dimmed with a Mount action; mounting is done by udisks2 (polkit prompt allowed). Without udisks2, only mounted filesystems are shown.
- The Favorites section is a drop target: dropping folders from the file view pins them; dropping files pins nothing. (Dropping entries on a device/place to move or copy them there is not wired.)
- Right-click menus: Favorites rows offer Open, Change/Reset icon, Remove from Favorites and Properties; device rows offer Open, Change/Reset icon, Unmount/Eject (confirmed, udisks2) and volume Properties. The eject glyph on a removable row asks for the same confirmation.
- Custom icons: "Change icon…" opens a Cajonera window to choose the image (§11.9); the chosen image is normalized to a PNG of at most 256 px by the thumbnail pipeline on a worker, copied to `<state_dir>/icons/<content-hash>.png`, and mapped in `[icon-overrides]` (§10) — Favorites by normalized absolute folder path, devices by filesystem UUID (mount point when no UUID). Moving or deleting the source image afterwards does not affect the copy; "Reset icon" removes the mapping and deletes the PNG when no other key references it. An invalid image reports an error and leaves the config untouched.
- Sidebar width is resizable (140–480 px, default 200 px) and the whole sidebar can be hidden (Ctrl+B).

**States:** normal row, hovered, focused, active (current location), dimmed (unmounted device), busy (unmounting).

**Acceptance criteria**
- Navigating to a favorite updates the active pane path bar and history.
- A pinned folder that no longer exists stays in the list; activating it shows a listing error instead of crashing, and it can be removed from its context menu.
- Dropping folders onto Favorites pins them (once each, in drop order); dropping a file pins nothing.
- Favorites persist in `config.toml` across restarts; a missing or malformed config starts with an empty list.
- Unmounting a busy device fails with a message that names the programs using it, when they can be found (§4.12), and leaves the device mounted.
- Sidebar visibility and width survive a restart.

### 1.2 Path bar and breadcrumbs

Each pane has its own path bar.

**States:**
- **Breadcrumb (default):** one segment per path component, starting at `/` (Linux) or the drive (Windows). Clicking a segment navigates there; middle-clicking it, in the trail or in the `…` menu, opens it in a new tab (§1.6). Dragging it, from either place, onto Favorites, another section of pinned folders or the Home page pins its folder there. Clicking the empty area after the last segment, or Ctrl+L, switches to edit mode. Segments that do not fit collapse from the left into a `…` menu listing the hidden ancestors.
- **Editing:** a single-line text field pre-filled with the current path, text fully selected. Accepts absolute paths, `~`, and relative paths (resolved against the current directory). Up to seven matching folders appear as you type. Up and Down highlight an option. Click or press Right at the end to complete it. Enter navigates. Escape or focus loss restores the breadcrumbs.
- **Invalid path:** the field stays open with an inline error (`This location does not exist: <path>` or `This is not a folder: <path>`) and the text is not lost.
- **Completion popup:** open/closed; keyboard navigable; closes on Escape or focus loss.

**Behavior:** navigation to a file path opens its containing folder and selects the file. Navigating adds a history entry. Trailing slashes are normalized. Case sensitivity follows the filesystem.

**Acceptance criteria**
- Ctrl+L focuses the path field with the full path selected.
- Typing `~/Documents` + Enter navigates to the Documents folder.
- Entering a path to a regular file opens the parent folder with the file selected.
- Entering a nonexistent path shows an inline error and keeps the text.
- Collapsed breadcrumbs expose every hidden ancestor in the `…` menu.
- Middle-clicking a segment opens that folder in a new tab of the same panel, also inside an archive, and leaves the current tab where it is.
- Dropping a segment on a section of pinned folders, or on the Home page, pins its folder where it lands. It never moves or copies the folder, and dropping it anywhere else does nothing. Segments inside an archive cannot be dragged.

### 1.3 Back, forward, up, history

- **Back/Forward** (`Alt+Left` / `Alt+Right`, mouse back/forward buttons): per-pane history stack, limit 100 entries. Back/forward restores the previous location, and, when the location matches, the previous selection and scroll position.
- **Up** (`Alt+Up`): navigates to the parent directory. At a filesystem root the action is disabled.
- **History menu:** clicking the dropdown arrow next to the back button opens a list of the last 25 entries with icons; selecting one jumps there. Forward history is cleared when navigating to a new location from a history entry.
- Buttons show disabled states at the ends of the stack. Ctrl+click on Back opens the previous location in a new tab (later; not v1). Middle-click on Back is not bound.

**Acceptance criteria**
- Back after navigating restores the prior folder and the prior selection.
- Up at `/` is disabled.
- History is per pane and does not leak between split panes.
- The home page (§1.7) is an entry like any folder: Back and Forward cross between it and folders.
- Navigating forward after going back truncates the forward stack.

### 1.4 Tabs

- Each split panel has its own independent tab strip (up to four split panels per window). When only one panel is open, its tab strip integrates into the window titlebar; when split, a slim window titlebar sits at the top and each panel renders its own strip.
- New tab (`Ctrl+T` or `+`) opens the home page (§1.7) in the target panel and becomes active; `home.new_tab` (§10) makes it open the current folder or a chosen one instead. "Duplicate tab" always copies the location in the same panel. Middle-click on a folder or sidebar entry opens it in a new tab. `Ctrl+Enter` on a selected folder opens it in a new tab.
- `Ctrl+N` (`⌘N` on macOS) opens another explorer at the active location. The tab menu’s **Move Tab to New Window** sends the selected tab with its navigation history and selection. Dragging a tab outside every Cajonera window also opens it in a new window (placed near the drop point on Windows, macOS and X11; compositor-placed on Wayland), requiring at least two tabs unless `Ctrl`/`⌘` is held to copy. If opening fails, the tab stays in place.
- Dragging a tab into another open Cajonera window transfers it directly onto that window's tab strip, panel center, panel edge or outer split edge (holding `Ctrl`/`⌘` copies instead of moving). Moving the sole tab of an idle window into another window closes the emptied window; if file operations are still running there, it stays open on Home.
- Operations and undo history stay in the window where they began. Finish or cancel running operations before closing that window.
- Tab title = folder name of the tab (full path as tooltip); a running job in that tab shows a small progress dot.
- Close (`Ctrl+W` or close button, middle-click): closes the tab. Closing the last tab of a split panel collapses that panel; closing the last tab of the only panel opens Home. Closing a tab never cancels a running job: jobs continue in the queue and the window keeps showing progress.
- Reopen closed tab (`Ctrl+Alt+W` or tab context menu): restores the most recently closed tab at its former panel and position (falling back to the active panel when its former panel was closed). Keeps up to 20 closed tabs in memory for the session (covering single close, close others and close to the right). Missing folders fall back the same way as session restore; the context menu entry is disabled when the history is empty.
- Drag a tab along its strip to reorder it, onto another split panel's strip or center guide to move it there, or onto any panel edge (or outer workspace edge) to create a split with floating dock guides and a 50% shaded preview. Hold `Ctrl` while dropping to copy instead of moving. Pause at either strip edge to scroll, or drop in the empty strip after the new-tab button to append. Escape or release over the neutral middle cancels cleanly.
- Drop a tab on Favorites, or on any other section of pinned folders, to pin its folder there. The tab stays where it is, and the drag preview changes to "Add to “Favorites”". It works from one Cajonera window to the sidebar of another too. These sections only take folders, so a Home tab and a tab inside an archive have nothing to pin; pin the archive to Home instead (§1.7).
- The tab menu moves the chosen tab left or right within its panel, or splits it into a right/bottom panel. `Ctrl+Shift+PageUp` and `Ctrl+Shift+PageDown` move the active tab within the active panel. Reordering within a panel keeps the same tab active and leaves other split panels untouched.
- `Ctrl+Tab`/`Ctrl+Shift+Tab` cycle; `Ctrl+1..8` jump to tab N, `Ctrl+9` jumps to the last tab.

**States:** active, inactive, hovered, dragging, with-job indicator.

**Acceptance criteria**
- Opening a folder in a new tab does not change the old tab's location.
- Closing the active tab activates the nearest neighbor tab.
- Tab reorder persists within the session.
- Closing a tab with a running copy does not cancel the copy.

### 1.5 Split panes

- `F3` toggles split (vertical by default). `Shift+F3` toggles orientation while split.
- Up to four panels per window. Each pane has its own path bar, view, selection, and history.
- `Alt+1` focuses the first (left/top) pane, `Alt+2` the second. Clicking a pane also focuses it. The active pane has an accent focus ring; the inactive pane is slightly dimmed.
- Divider is draggable; each pane has a minimum width/height of 240 px; double-click the divider resets to 50/50. The ratio persists in the session.
- Closing the split (`F3` again) closes the **inactive** pane, and the active pane becomes full width.
- Copy/paste and drag & drop work between panes.
- A fifth panel cannot be created.

**Acceptance criteria**
- Each pane keeps independent navigation and selection.
- Alt+2 moves keyboard focus so arrow keys affect the second pane only.
- The divider cannot make a pane smaller than 240 px.
- Closing the split keeps the focused pane and discards the other's history without confirmation.

### 1.6 Open folder in new tab

Available from: folder context menu, `Ctrl+Enter` on a folder, middle-click on a folder, middle-click on sidebar places, middle-click on a path bar segment (§1.2), and drop target tabs. The new tab opens adjacent to the source tab and is activated. "Open in new window" is later.

### 1.7 Home page

The home page gathers what the user goes back to. It is a location of its own (`Location::Home`), not a folder: each pane can show it, with a folder in the pane beside it, and it has no path that a file operation could receive. It opens with a new tab, with `Alt+Shift+Home`, and with Back and Forward. `Alt+Home` still opens the home folder.

**Search field.** Always first, focused when the page opens. While it has text, results take the place of the blocks: a typed path, folder completions, known items by name, and a search of the home folder last. `↑`/`↓` choose, `Enter` opens, `→` at the end completes a folder and `Esc` clears the text. A typed path is looked up in a worker; one that does not exist shows an error under the field and stays there.

**Blocks**, in the default order. Empty ones are not drawn:

1. **Pinned:** files and folders the user pins, in their own order. Separate from Favorites, which only takes folders. Pin with "Pin to Home" in the context menu of files, folders and sidebar rows, or by dragging them onto the page. Drag a pin to move it.
2. **Favorites:** the sidebar's list.
3. **Continue:** saved layouts.
4. **Recent:** recent folders and the last 12 files opened from Cajonera.
5. **Disks and Network:** volumes with their free space, and network places.
6. **Tags and Bookmarks:** tags and web bookmarks.

Each block's menu moves it up or down or hides it. "Customize Home" at the end of the page, or a right-click on its background, lists every block to show it again. Before anything is pinned or opened, the page explains how to fill it.

**Rules**

- Dropping on the page only pins. It never moves or copies files.
- Paste, new file, new folder, terminal, sorting, view modes and search in folder need a folder: their buttons are disabled, and their shortcuts say so.
- The page is drawn from memory. A worker checks which items still exist, reads only the entry itself (so nothing kept in the cloud is downloaded) and skips network and automounted paths. A missing pin stays, dimmed and marked "Not available"; missing recent items are hidden.
- Recent files are kept only on this computer, in `recent-files.json` in the state directory. They can be cleared from the block's menu and from Settings, and removed one by one. Hiding the Recent block stops recording them, and the search across the PC then stops learning too (§6.1). What is cleared or removed from Recent is also forgotten there.

**Acceptance criteria**
- With a split, one pane shows the home page while the other lists a folder.
- A disconnected drive or a deleted file does not delay the page.
- The page is fully usable with the keyboard, and every item has a role and a name.

### 1.8 Command bar

The bar below the toolbar holds the actions the user chooses. By default: New, Cut, Copy, Paste, Rename, Share, Trash, Sort and Filter.

- **Customize:** right click the bar → **Customize Toolbar…**. The editor lists the available actions on one side and the bar on the other. Add, remove, reorder, insert separators and choose which buttons show their text. Every edit is saved at once and shows on the bar behind.
- **On a button:** right click → **Remove from Toolbar** or **Show Text**, also when the button is disabled. The Menu key and `Shift+F10` open the same menu for the focused button.
- **Without dragging:** each row of the editor has buttons to add, move, remove and show the text. Focus stays on a button that still works, and a status line announces each result.
- **Overflow:** what does not fit moves, in order, to the top of the **More** menu. More is always the last button and cannot be removed. Each split pane measures its own bar.
- **Text** is hidden in narrow or split panes, whatever the setting.
- **Reset Defaults** returns to the default bar and removes the keys from `config.toml`. Until the bar is customized nothing is stored, so later defaults still apply.
- **Trash and Bookmarks:** their own buttons (Reload, Empty Trash, New Collection, Add Bookmark) show only there, after the More menu, and cannot be customized yet. They are few, they act only there, and Empty Trash must not become a button that is one slip away everywhere. In the Trash, the Trash and Delete buttons delete permanently and Reload reloads the Trash. If the bar has no delete button, the Trash adds one.

**In `config.toml`** (see §10):

```toml
[toolbar]
items = ["command_bar.new", "separator", "ops.copy", "ops.copy_path", "ops.paste", "separator", "command_bar.sort"]
labels = ["command_bar.new", "ops.copy_path"]
```

| Ids | Actions |
|---|---|
| `command_bar.new`, `command_bar.sort`, `command_bar.filter` | New, Sort and Filter menus |
| `ops.new_folder`, `ops.new_file` | Create |
| `ops.cut`, `ops.copy`, `ops.paste`, `ops.copy_path`, `ops.duplicate`, `ops.rename` | Edit |
| `ops.share`, `ops.send_kde_connect` | Send |
| `ops.trash`, `ops.delete` | Delete |
| `drawer.add`, `ops.open_new_tab`, `ops.open_with`, `ops.open_terminal` | Open and gather |
| `ops.select_all`, `ops.deselect_all` | Selection |
| `view.show_hidden`, `nav.reload`, `ops.find_duplicates`, `ops.disk_usage_map`, `ops.properties` | Folder |

**Acceptance criteria**
- A user who never customizes the bar sees no change and gets no new keys.
- An unknown id stays in the file and in the editor, marked as unknown, and the bar skips it. A repeated id counts once and is reported.
- With every action in the bar, no button is cut at any width or in a split pane, and the missing ones are in More.
- The whole editor works with the keyboard alone.

### 1.9 Command palette

- `Ctrl+J` (`⌘J` on macOS, configurable in Settings → Shortcuts) opens a panel over the window that finds and runs **actions**: "new folder", "split right", "sort by size". It does not search files (§6.1) and does not go to a typed path (§1.2). It also opens from a text field, with the keyboard already in its own.
- **What it lists:** the actions of the command bar (§1.8), every action with a configurable shortcut and the custom actions that apply to the selection (§11.8). They come from the same catalog as the bar, so a name, a shortcut or an availability rule is never written twice.
- **Each row** shows the icon, the name, the shortcut as the user has it now and a check mark when the setting is on. An action that belongs to a menu carries its name: "Sort By › Size".
- **Matching** follows the context menu (§4.21): case and accents are ignored and every word has to appear, whole or in part, in any order. The best match comes first and `Enter` runs it. Recent use settles a draw.
- **With nothing typed**, up to five recently used actions come first and the rest follow in the groups of Settings → Shortcuts. Only what was run from the palette counts as recent. It is kept in `recent-actions.json` in the state folder, except by a file picker window (§11.7).
- **What it acts on:** the active pane and its selection as they were when the palette opened, even if a listing or an operation changed them meanwhile. Items that no longer exist are left out. If the pane now shows another folder, actions on files do not run.
- **Unavailable actions** are dimmed and cannot be run: the arrows skip them, a click does nothing and in a search they come last. They are not hidden, so a search for "paste" shows that the action exists and its shortcut instead of an empty list that looks like a missing feature. Only what can never apply here is left out, such as Share outside Windows or the Trash's own actions outside the Trash.
- **Destructive actions** open the same confirmation as from the menu or the keyboard. With nothing typed they are never selected first, however recent.
- `Esc`, the same shortcut and a click outside close it and return the focus to where it was.

**Acceptance criteria**
- Every configurable shortcut and every action of the command bar has exactly one entry, with a name in the ten languages.
- A shortcut changed in Settings shows on its row, and nothing changes for a user who had already given `Ctrl+J` to another action.
- Permanent delete from the palette deletes nothing until the dialog is confirmed.
- The whole panel works with the keyboard alone.

---

## 2. Views

### 2.1 View modes

Each pane shows one of:

| Mode | Layout | Columns/fields |
|---|---|---|
| **Details** (default) | Virtualized table | Name (+ icon), Size, Type, Modified |
| **List** | Virtualized single column | Icon, Name, right-aligned size |
| **Icons** | Virtualized grid | Icon/thumbnail above a 2-line label |
| **Columns** | Parent folders, the current folder and a preview side by side | Icon, Name, a chevron on folders |

- Switch from the toolbar, the view menu, or `Ctrl+Shift+1`/`Ctrl+Shift+2`/`Ctrl+Shift+3`/`Ctrl+Shift+4`/`Ctrl+Shift+5` (Details/List/Icons/Columns/Photos) — shortcuts configurable.
- View mode is per pane; the default for new panes comes from Settings. A folder can keep its own (§2.7).
- **Columns**: the current folder is a normal list, with the same selection, keyboard, menus and drag and drop as List. Its parent folders sit on its left. On its right, a selected folder shows its contents, and a selected file shows its picture or icon, type, size, date and the start of its text.
  - Columns are 232 px wide and the preview takes the rest. A narrow pane drops the farthest parents first, then the preview.
  - Clicking an entry in another column makes that column's folder current with the entry selected. Double-click opens it; right-click selects it and opens its menu.
  - `Left` goes to the parent folder, with the folder just left selected; `Right` enters the selected folder.
  - Side columns are read off the UI thread. They are not watched for changes: they are checked again when the current folder is listed again.
- **Folders open in place (Details)**: the arrow before a folder shows its contents below it, indented, without leaving the current folder. Folders inside it have their own arrow.
  - `Right` opens the folder under the cursor, then goes to its first entry. `Left` closes it, or goes from an entry to the folder that holds it. Closing a folder also closes the ones inside. The rows take their new places at once, without animation.
  - The rows work like any other: selection, menus, drag and drop, rename and preview. Each folder is sorted on its own, in the order of the pane. New items and a paste still go to the folder the pane shows.
  - With a folder and something inside it selected, operations act on the folder only, which already takes the rest along.
  - Open folders are read off the UI thread. They are not watched for changes: they are read again when the current folder is listed again, which includes a refresh and the end of an operation. One that cannot be read closes, with a message.
  - A filter shows the plain folder until it is cleared, and so do the other views. The open folders are forgotten when the pane shows another folder, and there are no arrows inside an archive.
- **Tags** show as color dots at the end of the name in Details, List and Columns and in the corner of the icon, four at most and the rest counted. With **Show tag names on files** (`appearance.tag_names`), rows show up to three pills with the color and the name. The file name goes first: in a narrow row the pills shorten down to their dot. Icons show the name of the first tag and the dots of the others, or only dots below 92 px wide. The list of a tag follows the same option. Photos shows no tags.
- Column widths (Details) are resizable by dragging the header edge and persist globally. Sorting by clicking a column header; the active column shows an arrow.
- Rows/cells truncate with an ellipsis; tooltips show the full name. Long names in Icons view wrap to two lines then ellipsize.
- Empty folder: centered "This folder is empty" with a "New folder" action.
- Loading: entries stream in; the status bar shows "Loading folder…". No blocking spinner over the list.
- Read error: inline error panel (path, OS message, Retry, Open parent). Partial entries remain visible.

**Acceptance criteria**
- Switching Details → Icons → List keeps the selection and the sorted order.
- In Columns, `Left` then `Right` returns to the same folder.
- A resized Details column keeps its width after restart.
- An empty folder shows the empty state with a working "New folder" action.
- A folder that cannot be read shows the error panel and Retry re-attempts the read.

### 2.2 Sorting

- Keys: name, size, type (MIME), date modified, extension, date created, date accessed, and on Unix permissions, owner and group (accepted in config on every platform and degrading cleanly to name order where unavailable). Directions: ascending/descending. Default: name ascending.
- The Details view keeps the four core columns (Name, Size, Type, Modified) without adding a column-chooser table clutter; sorting by a criterion without its own column clears the column header arrow while keeping the active criterion checked in the Sort menu.
- Name sorting is natural (numbers in names compare numerically: `file2` < `file10`), case-insensitive with a case-sensitive tiebreaker, and independent of UI locale.
- Folders first: setting, default on. When on, folders group before files in every mode; the chosen key orders within each group.
- Sort applies to search results as well (same keys, with the result path as the secondary key).
- Sorting is stable and runs off-thread for large directories; the list remains interactive and re-sorts as metadata arrives when sorting by size/date (a "sorting…" indicator appears in the status bar).

**Acceptance criteria**
- `file2.txt` sorts before `file10.txt`.
- Toggling direction reverses the order within groups and keeps folders first.
- Clicking the Size header sorts files by size and orders folders within their existing folder slots by their displayed totals. Partial totals (marked ≥) are sorted by their current lower bound, so their position is provisional. Folders with no total follow those with a value in name order. Rows may move as calculations progress.

**Folder sizes in Details and List**

- In the active folder view, click the size dash to total a directory. On demand performs no recursive work until requested. Smart is the default. Off disables the action.
- Results remain available for the active listing when folders leave the viewport; filesystem changes invalidate affected results. The Sort menu offers Calculate all folder sizes, and the same menu can cancel the calculation. It scans folders in the listing sequentially, including folders outside the viewport; inaccessible or incomplete totals remain provisional for sorting. The action is unavailable when folder sizes are Off.
- On local disks, recalculating skips the contents of folders whose modification time has not changed. A file that changed size in place inside a subfolder that is not open may go unnoticed for up to 10 minutes; `F5` discards the remembered sizes of the current folder and everything below it.
- Smart waits for 400 ms of stable visible rows in a completed listing. A first pass shares 4,096 traversal steps or 25 ms among the visible folders. Two further passes can run after another 800 ms and 2 s of rest, with limits of 16,384 steps / 100 ms and 65,536 steps / 200 ms. Each pass stops at the first limit reached between operations. A single filesystem call may take longer. Scrolling restarts the delay. A manual click bypasses the time budget.
- Folders take turns of up to 128 steps or 2 ms while siblings are waiting. Later passes can run two scans concurrently on a recognized NVMe device. On Linux, Smart skips recursive work while a battery is discharging at 20% or less. Manual requests remain available.
- Automatic scans are limited to recognized local filesystems. On Linux these are ext4, XFS, Btrfs and F2FS mounted at `/` or `/home`. Other locations fall back to manual calculation.
- Totals sum logical file lengths, including hidden files. Links and junctions are skipped. A dash means unknown or unavailable, `…` means pending and `≥` marks an incomplete sum (budget, unreadable subtree, nested Linux mount or depth limit of 64). Clicking a partial value requests a full traversal and can resume a retained traversal.
- Results are snapshots. Refresh with F5 after deep changes outside the watched directory. Once the three passes finish, no recurring scans run while idle.

### 2.3 Hidden files

- Hidden on Linux = name starts with `.`; on Windows = `FILE_ATTRIBUTE_HIDDEN` or a dot name.
- `Ctrl+H` toggles visibility for all panes; state persists in the session (and can be defaulted in Settings).
- Hidden entries are shown dimmed with the normal type icon.
- Search and trash respect the same rule for their own listings (trash items are always shown; search only includes hidden entries when hidden files are visible).

**Acceptance criteria**
- Ctrl+H toggles hidden entries in every open pane and the state survives a restart.
- A hidden file is dimmed and its type icon is unchanged.
- A recursive search does not list hidden entries while hidden files are hidden.

### 2.4 Icons and thumbnails

- Type icons come from the active freedesktop icon theme (KDE `kdeglobals`, then GTK): exact MIME name (`application-pdf`, `text-plain`, `application-json`), then archive/family names (`package-x-generic`, `video-x-generic`, …), then the extension map, rasterized at the row/grid size and cached (design §6.2). Names the theme lacks, and every file on Windows, use the bundled file-type icons: one sheet of paper per type, with a colored corner and drawing (document, spreadsheet, slides, text, PDF, book, code, archive, font, app, image, video, audio, 3D model, database, mail, subtitles, disk image, key, system file, shortcut, calendar, contact, partial download, design, unknown), with the extension as a tag from 64 px up. Folders use a dedicated Cajonera glyph at every size. The Type column shows localized labels for common formats and preserves unrecognized MIME names. Symlinks get a link badge; broken symlinks a warning badge.
- Settings → Appearance → Spacing and sizes controls file rows, grid and photo gaps, sidebar, toolbar, tabs and status bar. Icons and Photos share one size of 16–256 px, set with its slider or `Ctrl+wheel` / `Ctrl+=` / `Ctrl+-` / `Ctrl+0`, which move the slider too. Photos are about three times as wide as the icons; each zoom step changes how many fit side by side, and the photo at the top stays in place. The slider saves the size; the keys and the wheel change it until the app closes. Remember here also stores file spacing.
- **Thumbnails** (Icons view): images decodable by Rune (PNG, JPEG, WebP, GIF first frame, BMP, SVG) render as thumbnails when the entry is visible; images > 100 MiB or undecodable show the type icon. Videos show one frame with no size cap: the Explorer thumbnail on Windows, or a frame extracted by an optional `ffmpeg` on PATH elsewhere (without it, the type icon). From 64 px up the frame carries its extension, and where both fit a play mark. Folder hover highlights include them.
- **Online-only files** (Windows, sync clients that use the Cloud Files API attributes): thumbnails, type detection, the text preview and the Properties details never open a file whose content is only in the cloud, so browsing downloads nothing. They show the type icon, or a thumbnail cached while the file was local. Opening, copying or hashing the file still downloads it.
- **Document thumbnails** (from 48 px; smaller icons and rows show the type icon): the first page of a PDF, the cover embedded in an audio file, the cover of an EPUB, the first page of a comic (CBZ, CBR, CBT, CB7), the preview stored in a Photoshop file, an Illustrator file saved with PDF content, and an "Aa" sample drawn with the font itself (TTF, OTF, TTC). CBR, CBT and CB7 need `bsdtar`, which Windows 10 and later and Arch include. In the Icons grid, audio files appear as record sleeves. The record slides out slightly on hover. A purple musical sleeve stands in while the cover loads or if none is available. From 64 px up, PDF, Illustrator, Photoshop and font thumbnails carry their extension in a dark tag at the bottom right, as do audio thumbnails outside the Icons grid. Other files without a usable preview show the type icon. On Windows, HEIC, AVIF, JPEG XL, DDS and camera raw photos use the installed system codecs, programs show their own icon, shortcuts (`.lnk`, `.url`) show the icon of what they open with an arrow, and cloud files that are not downloaded are never fetched for any of these. Office thumbnails are later.
- **Extensions with two meanings** are told apart by size, without reading the file: `.ts`, `.mts` and `.cts` are TypeScript below 4 MiB and video from there up; `.key` is a key below 32 KiB and a Keynote presentation from there up. Properties checks the content.
- Thumbnails are deferred: only visible rows enqueue decode; scrolling cancels work for rows that left the viewport; the cache is a 256 MiB LRU shared by all panes; decode failures are remembered and fall back to icons.
- Icons view cell size derives from icon size; grid reflows on resize.

**Acceptance criteria**
- Scrolling a folder of images does not decode off-screen thumbnails.
- A corrupt image shows the generic image icon, not an error dialog.
- Changing icon size with Ctrl+wheel updates the grid without losing selection.
- Thumbnails never block scrolling; rows appear with icon placeholders first.

### 2.5 Status bar

One status bar per window, always reflecting the active pane:

- Left: `N items` (or `N of M` while search results are shown), or `N selected (size)` when a selection exists. Folder sizes are not computed recursively for the status bar.
- Center: current job indicator (spinner, operation name, "Cancel" button) when a job is running; queued count otherwise.
- Right: free space on the current filesystem (`X free`), a read-only badge when the filesystem is read-only, and the trash count in the Trash view.
- Selection size = sum of selected **file** sizes; selected folders count toward `N` but contribute 0 to the size.
- While the results of a search in subfolders cover the listing, its selection is not counted.
- **Tag button**, always at the right end: opens a panel above it to tag the selection, also with the sidebar hidden.
  - A press on a tag puts it on every selected item. When all of them have it, the press takes it off. A tag that only some have shows a dash, and its tooltip says how many.
  - The field filters the tags by any part of their name, without case or accents. When no tag has the name typed, the last entry creates it and puts it on the selection. The new tag gets the palette color that the fewest tags use, unless another one is chosen in the row of colors under that entry. Settings can change it later. Names that differ only in case are the same tag.
  - `Enter` runs the highlighted entry: the tag with that name or with a word that starts like it, and otherwise the new one.
  - The switch at the foot shows the names of the tags on the files (§2.1), the same as in Settings → Tags.
  - `Ctrl+Shift+T` and the command palette open it too, and the same shortcut closes it. Where it cannot open, the shortcut says why.
  - The panel stays open to change several tags. It works on the items that were selected when it opened, so one that leaves a view filtered by tag can get its tag back.
  - With nothing selected the button is dimmed and its tooltip asks for a selection. On Home, in Trash, in bookmarks, in a tag's own view and inside archives it is dimmed too, because nothing there takes tags. In the results of a search in subfolders it tags the highlighted one. Windows that choose a file or a folder do not have it.

**Acceptance criteria**
- Selecting two 1 KiB files shows `2 selected (2 KiB)`; adding a folder shows `3 selected (2 KiB)`.
- The free-space figure matches the filesystem's reported free space.
- A read-only mount shows the read-only badge.

### 2.6 Large directories and loading

- Directory listing streams from a worker in batches (target: first rows visible < 100 ms on a warm directory; batches of 200 entries or every 50 ms).
- Metadata (size, mtime, MIME) is resolved in a second, lower-priority pass; rows update in place.
- The view is virtualized: only visible rows plus overscan are mounted.
- Loading can be cancelled by navigating away; stale results for the previous location are discarded.
- Permission errors while listing are collected per entry and shown as a summary row ("3 items could not be read") with details.
- Watching: the current directory of every visible pane is watched (debounced 250 ms). External changes are applied incrementally (create/delete/rename/modify). Watcher overflow or unwatchable paths trigger a full rescan with a status notice. Events caused by Cajonera's own jobs are suppressed by path+time window.

**Acceptance criteria**
- Navigating into a 100,000-entry directory shows rows within the first second and stays scrollable.
- Navigating away while loading stops the load and never paints the old directory into the new pane.
- Creating a file in a terminal appears in the open folder within ~1 s without manual reload.
- A watcher overflow triggers exactly one rescan.

### 2.7 Views of each folder

A folder can keep its own view: view mode, sort order, icon size and grouping by kind.

- On entering a folder, the first of these that exists applies: its own view, the view of the nearest folder above that applies to the ones inside, the normal view.
- The **normal view** is the one the pane already had. It is not affected by the saved views the pane passes through.
- **Nothing is saved until the user asks.** Any other change of view, sort or size inside a folder with a saved view lasts until the pane leaves the folder. The status bar shows "not saved" meanwhile.
- The commands are in the folder view menu: `Ctrl+Shift+S`, the background context menu, the toolbar overflow menu and the status bar sign.
  - **Always Use This View Here** saves what is on screen. **Save Changes to This View** replaces what was saved.
  - **Apply to Folders Inside** also saves it for the folders inside, at any depth, that have nothing closer.
  - **Use Normal View** forgets the view of the folder. Inside a folder that applies its own, it keeps the normal view here.
  - **Use the View of "X"** drops what is saved here and follows the folder above again.
  - **Remember Here** in the options of each view button chooses that view and saves it in one step.
- The status bar shows a sign with text while the folder has a view of its own or follows another folder's.
- Settings → Files & Search shows how many folders have a saved view and clears them all, with a second press to confirm. It applies at once; Cancel does not bring them back.
- Saving updates every pane and tab that shows the folder. Temporary changes stay in the pane where they were made.
- Zoom inside a folder with a saved view does not change the normal icon size; `Ctrl+0` returns to the saved one.
- Hidden files are not part of it: `Ctrl+H` decides which files exist on screen for the whole window.
- Renaming or moving a folder from Cajonera, and undoing it, carries its view and those of the folders inside. Copies start without one. Changes made by other programs are not followed.
- Kept in `folder-views.json`, in the state folder; nothing is written inside the user's folders. At most 1,000 folders: past that, the one saved longest ago is dropped. Paths with characters that are not valid Unicode cannot be saved.
- A damaged file is set aside as `folder-views.json.bak`, the entries that can be read are kept, and a notice says so.
- The rows appear already in the saved order, up to 65,536 entries. Larger folders show rows while they load and are ordered at the end.

**Acceptance criteria**
- With Photos in large icons, Downloads in a list by newest and nothing saved for Documents, each one opens like that in any order, also with back and forward.
- With "Apply to Folders Inside" on Photos, `Photos/Summer` opens in large icons.
- Trying another view without saving it leaves nothing behind.
- A damaged `folder-views.json` does not prevent launch.

---

## 3. Selection

- Single selection by click; multi-selection with Ctrl+click (toggle), Shift+click (range from anchor), Shift+arrows (range), Ctrl+arrows (move focus without changing selection), Space (quick preview of one file), Ctrl+A (all), Ctrl+Shift+A (none), Ctrl+Space (toggle focused).
- The anchor is the last item focused without Shift. Keyboard focus may differ from selected items (dotted focus outline vs accent selection).
- Every view supports rubber-band selection by dragging on empty space (Ctrl+drag adds to the existing selection).
- In List and Details, the part of an unselected row outside its icon and name counts as empty space for a drag. Dragging the icon or name moves the entry, and dragging any part of a selected row moves the selection.
- Right-click on an unselected item selects it first; right-click on a selected item keeps the multi-selection.
- Right-click on empty space in the listing clears the selection and opens the folder menu.
- Selection clears on navigation; Back/Forward restore the stored selection when the location matches.
- When a selected entry disappears (external delete), it is removed from the selection and focus moves to the nearest surviving neighbor.
- Shift+click with no anchor selects from the first item.
- Status bar updates immediately with count and combined file size.

**Acceptance criteria**
- Ctrl+click toggles without clearing other selected items.
- Shift+click after Ctrl+click ranges from the last clicked item.
- Keyboard-only: Space toggles, Shift+Down extends, Ctrl+A selects all.
- Deleting selected items moves focus predictably and never leaves a phantom selection.
- Rubber-band replaces selection; Ctrl+rubber-band adds.

---

## 4. File operations

### 4.1 Operation model

- All mutating operations are **jobs** executed by a single worker queue: one job runs at a time; additional requests are queued (max shown 3 + "N more"). Jobs are visible in the status bar and in the progress panel.
- Every job has a stable id, an operation kind, a source list, a destination, a state (`queued → running → conflict → cancelling → done | failed | cancelled`), counters (items, bytes), and an error list.
- Operations target the active pane's directory unless stated (drop targets override).
- A job keeps running when its tab is closed, when navigation happens, or when the window loses focus. Quitting the app with a running job asks: **Wait for operations to finish** (default) or **Cancel operations and quit**. Keeping jobs running after quit is later.
- Operations are journaled per item to `~/.local/state/cajonera/journal/<job>.jsonl`. On next launch, an unfinished journal produces a notice: "The last operation was interrupted" with counts and the destination path, plus a review action; leftover files are cleaned only after explicit confirmation. No operation is repaired automatically.
- Symlinks are treated as leaf entries in every operation: copied as links, trashed/deleted as links, never traversed during recursive copy/move/delete (no loops).

### 4.2 Create file/folder

- **New folder** (`Ctrl+Shift+N`) and **New file** (`Ctrl+Alt+N`, 0 bytes): an inline editable row appears at the top of the view with the default name (`New folder` / `New file`) selected; Enter creates, Escape cancels.
- Invalid names are rejected inline without closing the editor: empty, `.`/`..`, names containing `/` or NUL (Windows also `\ : * ? " < > |`, reserved device names `CON`, `PRN`, `AUX`, `NUL`, `COM1..9`, `LPT1..9`, trailing dot/space).
- Name already exists: inline error; the editor stays open with the text intact.
- Permission denied / read-only filesystem: error dialog with the OS message; the editor closes and no partial entry is left.
- Created entries become selected and scrolled into view.
- Creating in the Trash view is disabled.

**Acceptance criteria**
- Creating `a/b` is rejected as invalid.
- Creating a folder that already exists keeps the editor open with an error.
- A created folder is selected and visible immediately (watcher or optimistic insert).
- Escape during creation leaves no entry behind.

### 4.3 Rename

- `F2`, context menu, or a slow second click on the already selected name (more than 500 ms after the click that selected it, and not a double click):
  - **Single selection:** Grid, List and Details edit the name in place, with the extension excluded from the initial selection. In the grid the field grows over the tiles below to show a long name, up to eight lines, then scrolls; the listing scrolls when the field would not fit in view. Other views and search use the rename dialog.
  - The second click does nothing extra while `navigation.click_mode` is `single`, while Ctrl, Cmd or Shift is held, or in the Trash, an archive, a picker, Bookmarks or search results.
  - **Multi-selection (`selection.len() > 1`):** opens the **Batch Rename** modal dialog with:
    - **Template** tokens: `{name}` (stem without extension), `{ext}` (extension; with none, the dot before it goes too), `{orig}` (full original name), `{n}` / `{n:W}` (counter with configurable start, step and zero-padding), `{date}` / `{time}` (modification date/time), and `{parent}` (parent folder name).
    - **Find & Replace** (literal text, case-sensitive or case-insensitive, stem-only or including extension).
    - **Case transformation** (unchanged, lowercase, UPPERCASE, Title Case).
    - **Live preview** ("Current → New") with the changed entries and the problem of each one: a name that is not valid (§4.2), a name used twice in the batch, a name taken on disk (hidden entries included), or an entry inside another selected folder, which can happen in search results. Swaps and chains are allowed. **Apply** stays disabled until every problem is solved.
    - **All or nothing:** swaps, chains (`a → b`, `b → c`) and changes of case go through journaled temporary names. If a rename fails or the operation is cancelled, the ones already made are taken back; an existing entry is never replaced.
    - **Undo and redo** treat the batch as one step. Every entry and destination is checked first, and if one of them changed nothing is renamed. Tags and folder views follow each entry, also in a swap.
- Enter commits, Escape cancels, clicking outside commits (single-item inline rename). Empty/unchanged name = no-op.
- Name validation as in §4.2.
- Target exists (single-item rename): conflict dialog with **Replace** (only if the target is not a non-empty directory), **Choose another name**, **Skip**. Never silent.
- Renaming a symlink renames the link itself.
- Case-only rename on case-insensitive filesystems is performed via a temporary name.
- While an item is renamed, the watcher event is suppressed; the view updates optimistically.
- Permission denied or read-only: error dialog; the editor closes and the old name remains, with the error shown.
- If the item vanished before commit: message and the editor closes.

**Acceptance criteria**
- F2 on a single item selects the stem up to the last dot (`report.tar` in `report.tar.gz`) and leaves the extension unselected.
- A slow second click on that selected name starts the same rename. A double click still opens the entry.
- F2 or context-menu Rename on multiple selected items opens the Batch Rename dialog with live preview and disables Apply on invalid names or collisions.
- A batch with swaps and chains is undone and redone in one step.
- A batch that fails or is cancelled leaves every name as it was, with no temporary files.
- Renaming to an existing name (single item) always shows the conflict dialog.
- Escape restores the original name with no filesystem change.
- Case-only rename works on a case-insensitive filesystem.

### 4.4 Copy, cut, paste

- **Copy** (`Ctrl+C`) puts the selected paths on the system clipboard as file URIs (Linux `text/uri-list`, Windows `CF_HDROP`) plus Cajonera-internal metadata (source pane, cut flag). **Cut** (`Ctrl+X`) additionally marks them cut: they render dimmed until paste or until the clipboard is replaced.
- **Paste** (`Ctrl+V`) into the active pane's directory:
  - If the clipboard is Cajonera cut data and still owns the clipboard → **move**, also when it was cut in another Cajonera window.
  - Otherwise → **copy**.
  - If the clipboard lost Cajonera's ownership (another app copied something), a cut degrades to copy with a one-line notice.
  - Pasting into the same directory with a cut source = no-op ("Already in this folder"); pasting a copy into the same directory auto-suffixes ` (copy)` without a dialog (same inode is never overwritten).
- Clipboard content from other file managers is accepted when it exposes file URIs.
- **Image paste**: when the clipboard holds no file URIs (`text/uri-list` / `CF_HDROP`) but carries image data (for example a screenshot or "Copy image" from a browser), pasting (`Ctrl+V` / Paste) saves it directly as a PNG in the active writable folder under a collision-free name (`clipboard-YYYYMMDD-HHMMSS.png`, adding `-2`, `-3`, … if the name already exists). Encoding runs on the clipboard worker and writing on the operations worker, so the UI thread never blocks. The newly created file is selected/focused once listed, a toast names it, and `Ctrl+Z` (Undo) moves it to Trash like creating a new file. Home, Trash and read-only folders follow the same rules and warnings as normal paste.
- Directories are copied recursively; symlinks as links; special files (socket, FIFO, device) are skipped with an error entry.
- Metadata: permissions and mtime are preserved (best effort), xattrs on Linux best effort, ownership only when permitted (silently otherwise).
- Empty clipboard: "There is nothing to paste" status message, no dialog.

**Acceptance criteria**
- Copy in one pane and paste in the split pane creates duplicates with conflict handling.
- Cut-paste moves (rename) entries on the same filesystem.
- After another app replaces the clipboard, pasting a cut selection copies instead of moving and says so.
- Copying a symlink produces a symlink, not a copy of the target.
- Pasting a 0-byte file works.

### 4.5 Move

- Move is triggered by cut+paste, drag & drop with a move decision, or the context menu "Move to…" (later; not v1).
- Same filesystem: `rename`, atomic per entry, preserves everything.
- Cross-device: copy to a temporary name, fsync, verify size and mtime, rename to the final name, then remove the source. On any failure the source is kept and the partial destination is removed.
- Moving a directory into itself or its descendant is rejected ("A folder cannot be moved into itself").
- Moving onto an existing name uses the conflict policy.

**Acceptance criteria**
- Moving across mounts never loses the source if the copy fails.
- Moving a folder into its own subfolder is rejected before any IO.
- Same-fs move is instant for a large file.

### 4.6 Duplicate

- `Ctrl+D` duplicates in place. Naming: `name (copy).ext`, then `name (copy 2).ext`, `name (copy 3).ext`… Directories: `name (copy)`; the copy is recursive with the same conflict-free naming.
- Duplicating into the same directory never shows a conflict dialog.
- Duplicate is a copy job (progress/cancel/error like copy) and is undoable by trashing the created copies.

### 4.7 Drag and drop

**Internal (Cajonera → Cajonera):**
- Drag the selection: source pane → folder row, sidebar favorite, or cascade panel (see below). Dragging out to the OS exports every selected source.
- Default action: **move** (the core copies, verifies and removes across mounts). `Ctrl`/`Cmd` = copy. `Shift` has no effect on internal drops yet.
- Hovering a folder row highlights it as drop target and, after ~75 ms, expands it in place (spring-loaded cascade, below).
- **Tabs:** holding a file drag, from a pane or from the drawer, over an inactive tab for 600 ms activates it. The tab is highlighted while it waits. The drag goes on, so the items can be dropped on a folder or on the background of the pane that is now active. Leaving the tab, releasing or pressing `Esc` cancels the wait.
- Releasing on a tab does nothing, active or not: the folder it would reach is not on screen, so no file is moved or copied.
- **Collapsed sidebar sections:** holding a drag for 600 ms over a collapsed section that takes it opens the section, so the item can go to one of its rows. This covers files, pinned folders, tabs and path segments over sections of pinned folders, and files over Tags. A folder dragged from another application opens sections of pinned folders in the same way. The section collapses again when the drag ends, unless a folder was pinned in it: then it stays open to show the new row.
- Drag preview is a pill with the lead item's name, or a localized count (`3 items`) for multi-item drags.
- Auto-scroll near view edges.
- Invalid targets show a "no drop" indicator and no drop occurs: dropping into a file, into the source directory, into itself/descendant, or onto a read-only location (rejected with a message).

**External (OS → Cajonera), pending:** only sidebar sections take outside files today, so waiting on a tab with them does nothing yet. Dropping files from another app copies by default; `Shift` moves when permitted. Dropping text is ignored (v1). Dropping onto a folder row targets that folder; dropping on the background targets the current directory.

**Cajonera → OS:** dragging out exports file URIs with Copy (and Move where the platform allows). The receiving app decides the final action.

**Acceptance criteria**
- Drag a file from pane A to pane B on the same disk → moved; with Ctrl → copied.
- Drag one or several files onto a file upload area in a browser → the page receives the files, also on Wayland.
- Drop onto a folder row places the items inside that folder.
- Hold a file over another tab until it opens, then drop it on the pane → moved into that tab's folder. Crossing the tab strip without stopping changes nothing.
- Dropping a folder into its own descendant is refused with a message, no job is created.
- External drop of a file from the desktop imports it into the current folder.
- Drop of an unsupported payload shows a rejection indicator.

**Spring-loaded folder expansion (implemented):**

Holding the pointer over a folder row for ~450 ms opens an anchored panel listing that folder (folders first, listed off the UI thread); hovering a subfolder inside a panel cascades another panel from that row, up to 8 levels. Dropping on a folder row, anywhere in a cascade panel's listing (the open folder itself), or on a sidebar favorite moves (or copies with `Ctrl`/`Cmd`) the dragged items into that directory in the same continuous drag, without navigating folder by folder. Panels fade and slide in from their anchor row over ~280 ms, with listing rows settling in staggered. While the drag hovers a panel's listing, an insertion gap opens between the entries at the pointer position — entries below it shift down and the panel grows by one row — showing exactly where the items will land. Dropping a folder into itself or a descendant, or into its current parent, is refused with a message and no job is created.

### 4.8 Trash (operation)

- `Delete` moves the selection to trash. If the selection mixes items on several mounts, each item goes to its mount's trash.
- Linux: freedesktop.org Trash specification (`$XDG_DATA_HOME/Trash` on the home filesystem, `.Trash/$uid` or `.Trash-$uid` per other mount). Windows: Recycle Bin.
- If no trash is available (read-only mount, no permission, network share without trash), the app shows a dialog: "Trash is not available here. Delete permanently instead?" with **Cancel** (default) and **Delete permanently** (which then shows the permanent-delete confirmation).
- Trashing a large directory is a job with progress.
- Items already in the Trash view are not trashed again.

### 4.9 Permanent delete

- `Shift+Delete` (and `Delete` inside the Trash view) opens the confirmation dialog: count, total size (when known), first names, "This cannot be undone", primary button **Delete permanently**, safe default focus **Cancel**.
- Confirmation is always required in v1; there is no "don't ask again".
- After confirmation, deletion is a job; each entry is deleted recursively. Read-only files are deleted (chmod on the parent/child as needed) unless the OS denies it; locked files produce per-item errors.
- If a job deletes some entries and fails on others, the summary lists successes and failures with retry.

### 4.10 Restore from trash

- In the Trash view, Enter restores the selection to the recorded original path.
- If the original parent folder no longer exists: dialog "The original folder no longer exists" with **Recreate folder** (default), **Restore to Home**, **Cancel**.
- If the original path is occupied: conflict dialog with **Replace**, **Skip**, **Keep both** (restores as `name (2).ext`).
- Restore is a job (multiple items), with per-item errors. A restored item disappears from the Trash view.
- Items with a missing/corrupt `.trashinfo` show "Unknown origin"; restore is disabled, permanent delete allowed.

### 4.11 Conflict resolution policy

A conflict exists when the destination path already exists for copy, move, restore, or rename. Duplicate never conflicts because it auto-names.

**Pre-scan (copy and move):** when the conflict policy is `Ask`, the engine scans destination paths off the UI thread before transferring any bytes (respecting cancellation, skipping same-inode pairs, and capping very large overlapping trees). When conflicts exist, a grouped conflict dialog lists the conflicting items with size, modified date, and whether the source is **newer**, **older**, or the **same date** as the destination. The user can apply one policy to all conflicts at once, switch to **Review one by one**, or **Cancel** before any file is touched.

**Default: ask.** The conflict dialog shows source and destination with name, type, size, modified time, and relative age, and the buttons:

| Choice | Semantics |
|---|---|
| **Replace** (default focus: **Skip**) | Overwrites the destination entry. Files: write to a temp file in the destination directory, fsync, rename over the target (atomic on both platforms). Directories: only allowed if the destination is an empty directory or via Merge. A file never replaces a directory and vice versa; in that case Replace is disabled with an explanation. Symlink destination: the link itself is replaced, never its target (warning shown). |
| **Newer only** | Overwrites only when the source has a strictly newer modification time than the destination; older or equal files are skipped. For directories, merges contents file by file; when moving a directory in Newer only mode, the source directory is preserved if older files remained unmoved. Type mismatches (file vs directory) are skipped. |
| **Skip** | Leaves the destination untouched, continues with the next item. |
| **Keep both** | Copies/moves under the next free name: `name (2).ext`, `name (3).ext`… |
| **Rename existing** | Moves/renames the existing destination to the next free numbered name (`name (2).ext`, `name (3).ext`…, or `folder (2)` for directories) so the incoming source takes the original destination path. |
| **Merge** (only when source and destination are both directories) | Recursively merges contents; inner conflicts go through the same dialog (or the apply-to-all decision). |
| **Apply to all remaining conflicts** (checkbox) | Repeats the chosen decision for the rest of this job. Replace, Merge, and Newer only are never applied to a type mismatch; those fall back to skipping or asking. |
| **Cancel** | Cancels the whole job after the current file; completed items stay. |

Rules:
- **Never silent overwrite.** Even a same-inode copy is detected and reported as "same file", skipped.
- The dialog is modal to the job only; browsing continues.
- Multiple conflicts in one job are pre-scanned into a grouped dialog for copy/move (with an option to review one by one); otherwise dialogs queue one at a time while the progress panel shows "waiting for decision".
- Rename conflicts use Replace / Choose another name / Skip (no merge/keep both).
- Restore conflicts use Replace / Skip / Keep both.

**Acceptance criteria**
- Copying a file over an identical name always shows the dialog first.
- Pre-scan detects destination conflicts before transferring bytes and can be cancelled cleanly.
- "Apply to all" repeats the decision and skips type mismatches without replacing a file with a directory or vice versa.
- Replacing a file is atomic: a crash leaves either the old or the new content, never a truncated file.
- Newer only overwrites strictly newer files, skips older/equal ones, merges directories file by file, and keeps the source folder on move when older files remain.
- Rename existing moves the existing destination to `name (2).ext` and places the source at the original name.
- Skip leaves the destination byte-identical.
- Keep both never overwrites and produces `(2)`, `(3)`, … suffixes.
- Merging two directories preserves files unique to each side.

### 4.12 Error model

Every per-entry error is recorded with: operation, source path, destination path, OS error code/message, and a user-facing category. The job continues other entries unless the error makes the whole job impossible (destination disk full → ask).

| Condition | Detection | Behavior | User choices | Default |
|---|---|---|---|---|
| **Permission denied** | `EACCES`/`EPERM` | Per-item error; continue | Retry, Retry as Administrator (Linux with `pkexec`), Skip, Cancel | Skip |
| **Locked / in use** (Windows sharing violation; Linux `EBUSY`/`ETXTBSY`) | OS error; on Windows also `ERROR_ACCESS_DENIED` when a program explains it | Per-item error that names the program (see below) | Retry, Skip, Cancel | Skip |
| **Disk full** | `ENOSPC` | Job pauses with a dialog; partial file removed | Retry, Cancel job | Cancel |
| **I/O error** | `EIO` and other OS errors | Per-item error; continue | Retry, Skip, Cancel | Skip |
| **Read-only destination** | `EROFS` | Whole job refused before starting | Cancel | Cancel |
| **Symlink** | `is_symlink` | Copied/moved/trashed as a link, never followed; broken links allowed | — | — |
| **Symlink loop** | `ELOOP` when opening | Item error; no traversal loop because links are not followed | Skip, Cancel | Skip |
| **Path too long** | `ENAMETOOLONG` | Per-item error: "The path is too long" | Skip, Cancel | Skip |
| **Source vanished mid-operation** | `ENOENT` after listing | Per-item warning ("The source no longer exists"); continue | OK | OK |
| **Special file** (socket, FIFO, device) | File type check | Skipped with an info entry | OK | OK |
| **Target inside source** | Path-prefix + canonical check | Job refused before starting | OK | OK |
| **Invalid name** | Pre-validation | Inline error, nothing created | Edit name | Edit name |
| **Trash unavailable** | Trash dir creation fails | Dialog before the operation | Delete permanently (then confirm), Cancel | Cancel |
| **Disconnected drive or share** | Device/network disconnect verified against volume identity | Copy/move pauses (`Waiting for "…" to return…`) and resumes automatically once the same volume returns; queued operations on other volumes continue | Skip and finish (reports pending items with Retry), Cancel | Wait |
| **Cancellation** | User action | Stops after the current item; partial file removed | View summary, Retry failed | — |

Error surfacing: a toast for single-item errors, a summary dialog for jobs with any failure (`X completed, Y failed, Z skipped`) with an expandable list and **Retry failed items**.

**Which program is in the way.** When an entry cannot be moved, renamed, deleted or replaced because it is in use, the summary opens at once and then says which program has it open ("Word is using it") and offers **Retry**, which goes on with what is left:

- The search starts only after a failure, runs off the UI thread for at most 6 seconds and stops when the summary closes. It covers the first 50 failures.
- Several programs are listed, up to four by name. A folder names the entry inside that is open; on Windows it looks at up to 20,000 entries and stops at the first one. A service or a program without a window is marked as such.
- When there is no answer it says why: nothing has it open any more, it belongs to the system or to another user, it is on a network drive, or there was too much to check. A permission error stays a permission error unless a program explains it.
- Cajonera never closes a program.
- When a move to another disk copied an entry but could not remove the original, Retry removes the original if it still matches the copy. What changed in the meantime is moved, with the usual conflict dialog.
- On Linux, a disk that cannot be unmounted or ejected because it is busy names the programs too.
- Windows and Linux only. macOS keeps the general message.

On Linux, when `pkexec` is available on `PATH` and one or more items failed with `EACCES` or `EPERM`, the error summary (and the Properties permission editor) also offers **Retry as Administrator**:

- Cajonera never elevates its UI process or stores credentials. It starts a minimal helper mode of its own binary (`pkexec <cajonera> --cajonera-admin-helper`) without a shell, sends it one validated JSON request over stdin and reads one result per item from stdout. Paths never appear in the command line.
- **Only the denied steps are repeated**, down to the entry inside a folder. Items that finished, or that failed for another reason, are left alone. A move across devices whose copy is already in place only removes its source, and only while that source still matches the copy. A batch rename is still all or nothing.
- An existing item is replaced or merged only if that was already accepted in the original operation; otherwise it is kept and reported as failed.
- Files and folders copied this way belong to root and lose `setuid`, `setgid` and security attributes. Moves keep the owner. The retry is not part of the undo history.
- When **Move to Trash** is denied for system files, where the user's Trash does not apply, the summary offers **Delete as Administrator…** instead, which asks to confirm the permanent deletion before `pkexec` starts.
- Dismissing the polkit prompt reports the cancellation and changes nothing.

System packages install `packaging/linux/org.cajonera.fileops.policy` under `/usr/share/polkit-1/actions/`; other installs use polkit's generic prompt.

### 4.13 Progress and cancellation

- The progress panel appears for jobs longer than 400 ms or with more than one item; the status bar always shows a compact indicator.
- Shows: operation, current file, items done/total, bytes done/total when known, speed, ETA (when stable), Cancel button. Copies, moves, extractions and compressions advance by bytes, so one large file moves the bar too; the rest, by items.
- **Speed and time left** appear in the status bar and the Task Center while something is copied, moved between drives, extracted or compressed: `120 MiB/s · 2 min left`. A move within one drive copies nothing and shows neither.
  - Permanent deletion, sending items to Trash and batch restoration show files per second and the same stable time estimate. Deletion counts nested entries. Trash and restore count selected items, including folders, once each. A single native restore has no intermediate progress to measure.
  - The time left waits a few seconds until the estimate holds still, is rounded (to 5 or 10 s, then to minutes) and is hidden while the speed is changing for good, when the total is unknown and when nothing is left.
  - It counts what each file costs besides its bytes, so thousands of small files do not distort it. Skipped and failed items are not waited for.
  - Reading back to verify is timed apart and is part of the time left. The speed is the copy's, and is hidden during a long verification.
  - While a conflict waits for an answer the clock stops and both figures are hidden.
- Cancellable phases: between items always; during a large file copy at 4 MiB chunk boundaries. A cancelled job:
  - removes the partially written destination file (never leaves a truncated file with the final name),
  - keeps fully completed items (no rollback),
  - keeps sources intact for moves (a file is removed from the source only after its copy is verified),
  - reports `Cancelled: X completed, Y failed` and offers **Retry failed items**.
- Cancel is cooperative: the dialog closes immediately, the job stops within one chunk, and the summary appears when it has stopped.
- Queued jobs can be cancelled before they start.
- **Verify after copy** (`operations.verify_after_copy`, toggleable in Settings → Files and directly in the Task Center): when enabled, each copied file is flushed (`sync_all`), re-read from disk, and checked against the source's SHA-256 digest before replacing or finalizing the destination. On any mismatch, the corrupt destination/temp file is removed, an error is reported, and a cross-device move never deletes the original source.
- **Wait for disconnected drive or share:** if a source or destination volume disconnects during a copy, move or duplicate, the job stops without failing item by item, shows `Waiting for "<device>" to return…` in the status bar and Task Center, and yields its queue turn so operations targeting other volumes continue. Before resuming, Cajonera checks that the returning volume has the same identity (serial/UUID/filesystem/share) rather than another drive at the same letter or mount point, re-checks source and destination state, restarts only the interrupted file from scratch via a temporary file, and never removes a move source without a verified copy. A pane that shows a folder of the missing volume says that it is not connected, keeps the entries it had, and lists the folder again by itself when the volume returns. While waiting, the user can **Cancel**, choose **Skip and finish** (leaving a summary of pending items with **Retry failed items**), or close the window via the confirmation dialog.
- Manual pause/resume is later.

**Acceptance criteria**
- Cancelling a 10 GB copy leaves no partial file with the destination name.
- Cancelling a cross-device move never removes a source whose copy did not complete.
- Completed items from a cancelled job remain.
- The UI stays interactive (scrolling, navigation) during a copy.
- The summary counts add up to the requested items.

### 4.14 Undo / redo

- Session-scoped history (20 entries, in memory only). `Ctrl+Z` / `Ctrl+Shift+Z`. A text field with focus keeps its own undo.
- Undoable: rename, move, trash (undo restores from trash), copy/duplicate (undo moves the created items to trash), new file/new folder (undo moves the item to trash, only while it is as it was created). Free Up Space is undoable when it moved items to the Trash.
- Not undoable: permanent delete, empty trash, restore from the Trash view, metadata changes. A new operation, undoable or not, clears what could be redone.
- One operation is one step, however many items it had. The step records what really happened: the names "Keep both" chose, and only the items that were not skipped, failed or cancelled.
- Undo is refused with an explanation if the target state changed (name occupied, item modified since the copy) rather than overwriting. Each item is checked on its own: the ones that can go back do, and the rest stay in the history to try again. A renamed or moved file may be edited and still goes back.
- A replaced item cannot be recovered. Undoing a move or rename that replaced something puts the moved item back and says what was lost. A copy that replaced something stays in place, because removing it would leave neither version.
- Redo repeats the same step; items that undo sent to the Trash come back from there, so emptying the Trash prevents it.
- A step with more than 50,000 changes is listed but cannot be undone.
- The undo action is also offered as a toast with an "Undo" button for 7 s after the operation, while that step is still the next one. An item thrown to the Trash shows no toast on success; `Ctrl+Z` still brings it back.
- **Undo History** (`Ctrl+Alt+Z` or the toolbar overflow menu) lists what redo and undo would do, newest first. Only the next step of each can run. `×` removes that step from the history without changing files, so one that can no longer be undone does not block older ones.
- Undo waits for its turn: while another operation runs it asks to wait instead of queueing.

**Acceptance criteria**
- Trashing a file and pressing Ctrl+Z restores it to its original path.
- Undoing a copy moves the copies to trash, never deletes permanently.
- Undo of a rename after the old name was occupied by another item refuses with a message.

### 4.15 Open with default / another app

- Enter or double-click: folders and archives (§4.22) navigate in-app; other files are handed to the OS default app (`xdg-open`/GIO on Linux, `open` on Windows). Cajonera itself never executes a file. What leads to a folder (a symbolic link, a Windows junction or a `.lnk` shortcut) opens in the same pane, never in the system's file manager. Shortcuts to places without a path, such as the Control Panel, and links to macOS applications go to the system.
- Context menu **Open with…** (single file): a submenu listing the installed applications that declare the file's MIME type (from `.desktop` files on Linux), default handler first. A trailing **Set as Default Application…** entry opens the same list; choosing there writes the user association (`mimeapps.list`, through the core `mimeapps` writer, which backs up the previous file) and then opens the file with that app. With more than eight applications the list has the search field of §4.21, without pinning. No per-app icons in this release.
- MIME detection: extension (`mime_guess`) then magic bytes (`infer`); unknown → `application/octet-stream` → "Unknown file type" with the Open With dialog.
- If no app is found: message with "Open with…" and "Open containing folder".
- Multi-selection: each file opens with its own default app; Open With applies only to a single file (multiple → "Select one file").

### 4.16 Properties

- Right-click → Properties or `Alt+Enter`. With no selection the active folder is inspected. A device menu opens the volume snapshot without scanning the drive. Escape, × and Close dismiss the panel. Copy Path copies the original targets, one absolute path per line.
- **General:** selected item icon, localized type, file format (extension), location, size, size on disk, available timestamps and link target. The pencil opens the existing rename dialog for a selected item. Folders support custom icons. On Linux, Change sets the default application for the file type without opening the file. On Windows the panel reads the per-user association if available and opens Default Apps in Settings.
- **Folders and selections:** cancellable worker, entry counts, file bytes and on-disk size (`st_blocks` on Linux, `GetCompressedFileSizeW` on Windows). This is a per-entry estimate, not the space recoverable on deletion. Hard links can share storage. Nested links and reparse points are skipped; unreadable entries mark the result as partial. No recursive permission changes.
- **Permissions:** Linux shows owner, group, the nine mode bits, symbolic and octal values. Apply changes only the inspected entry after checking its identity and original permissions. Windows files have a read-only toggle; Windows ACLs stay in Explorer. Multi-selection shows common permissions when available; links have no permission editor.
- **Details:** available technical fields, image dimensions and EXIF from the first 4 MiB. Optional `pdfinfo` (Poppler) and `ffprobe` (FFmpeg) on PATH provide PDF and media fields on either OS. Helpers run only on request, with a five-second timeout and 128 KiB output limit. A missing helper leaves basic details available.
- **Integrity:** SHA-256 for regular files, calculated on request. Progress and cancel, copy digest, and automatic comparison with a pasted 64-digit hexadecimal value. A match only confirms equality with the supplied digest.
- **Devices:** available capacity, usage bar, mount point, device, filesystem, UUID and read-only state when reported. On Linux when `udisks2` exposes SMART data, the Information tab also shows the disk model, SMART health status, temperature (°C), and power-on hours. Volume actions are separate from Properties.
- Trash-specific original location and deletion date remain outside this dialog.

### 4.17 Copy paths

- `Ctrl+Shift+C`: absolute paths of the selection, one per line; if nothing is selected, the current directory path. The command bar, the command palette and the context menu of the folder background do the same. Paths are copied as plain text, not URIs.
- **Copy Path As…**, next to Copy Path in the context menu, opens a list of other formats. It acts on the selection, or on the current folder when nothing is selected, one item per line. It is also in the menu of a Home item and of a breadcrumb. Each row shows what it copies for the first item, and how many more follow. The same rows are found by the search of the context menu (§4.21) and by the command palette (§1.9), as "Copy Path As › File URI".

| Format | Result |
|---|---|
| Name Only | `my notes.txt` |
| Name Without Extension | `my notes`. Only the last extension goes, and folders keep their dots. |
| Quoted for the Terminal | One argument for the shell. Linux and macOS: single quotes (`'it'\''s'`). Windows: double quotes, which PowerShell and the Command Prompt both take; a path with `$`, a backtick or typographic double quotes gets single quotes, which only PowerShell takes. |
| Relative to "folder" | `../Projects/plan.md`, with `\` on Windows. The row names the folder. |
| File URI | `file:///home/ana/my%20notes.txt`, percent-encoded. A share is `file://server/share/…`. |
| Network Path (UNC) | Windows, on a drive letter mapped to a share: `\\server\share\…`. |
| WSL Path | Windows: `C:\Users` is `/mnt/c/Users`, and `\\wsl.localhost\Distro\home` is `/home`. |

- **What a relative path starts from:** the folder of another pane on screen, the next one after the active pane first. With no other pane, or when that would only repeat the name or it is on another drive, it starts from the home folder, for what is in a folder inside it. Otherwise the format is not offered. The path is worked out from the text: symbolic links are not followed.
- **Only the formats that apply to every item are listed.** Inside an archive those are the names. A name that is not valid text (Linux) only has a URI. The WSL path of a drive needs a distribution installed and a fixed local disk, because WSL does not mount the others by itself; it assumes the default `/mnt`.
- Nothing is read from disk or asked to a server: the share behind a drive letter is the one the volume list already found in its own worker.
- The Command Prompt has no way to protect `%NAME%` in a path when that variable exists.

### 4.18 Throw to Trash (desktop overlay)

- The file and folder context menu offers **Throw to Trash** alongside **Move to Trash** when the selection is non-empty. The menu item is localized (Spanish: "Lanzar a la papelera").
- Choosing it opens a transparent, full-screen, non-activating desktop overlay (Wayland layer-shell on KDE Plasma) instead of a normal application window: the desktop stays visible behind it and no taskbar or Alt+Tab entry appears. The overlay is created with the app and shown only for the attempt.
- In Details, List and Grid, the clicked entry folds in its own slot using the same thumbnail, theme icon, custom folder art or fallback glyph. The name fades out. A paper ball forms there and travels to a launch position in the lower part of the screen. As soon as the fold finishes and the ball leaves the slot, the captured selection is removed from the listing so the remaining tiles or rows close the gap immediately, instead of leaving an empty slot until the Trash operation completes. The wire-mesh basket sits on the right. Each new round varies both positions, with four basket columns, four rim heights, four horizontal separations and four launch heights. Neither object repeats its previous starting height. A miss keeps the same basket for the retry. Cancellation puts the entries back in place (keeping the selection), and a failed Trash operation restores any survivors. For multiple selections the clicked entry represents the group.
- The bin is never drawn empty: eight crumpled paper balls in different colors (coral, mint, butter, lavender, sky, rose, lime and cream) and sizes are piled along its curved base between the steel basket's rear rim interior and front wire mesh, using two alternating crumpled paper textures recolored with cool shadows and white highlights. They share the basket's wobble when a thrown ball lands among them.
- The layer uses the difference between the menu activation point and the first overlay pointer event to translate window coordinates to desktop points. Motion during mapping can shift the handoff. Without a pointer pair (e.g. keyboard activation) it uses window-local coordinates; if the icon is offscreen it falls back to the screen centre.
- The overlay chrome is minimal: only a circular **X** button centered at the top and a compact hint directly below it reading “Pulsa Esc para salir” (English: “Press Esc to exit”). There is no title card, target label, trajectory text, retry count, score card or other alert.
- Dragging upward and releasing throws the ball; while aiming, a dotted trajectory preview follows the drag, including predicted bounces.
- The ball follows a 2D trajectory with gravity, linear air resistance, damped screen-edge bounces, and solid collisions with the bin's rim bars, body walls and bottom. It loses energy and settles where it stops; a throw that settles without scoring keeps the overlay open and lets the player drag the resting ball to throw it again. Earlier misses do not touch the selection.
- The ball enters the bin only while descending through the open mouth and fitting inside the opening width. It then keeps falling inside the bin, drawn behind the wire mesh, until it reaches the bottom. Scoring is final once the ball passes the rim (cancelling can no longer stop it and no further throw is possible). After the ball rests on the bin bottom briefly, the overlay hides and queues a **silent Trash** operation for the selection captured when the menu item was chosen: it updates the listing without a status-bar progress entry, tab busy mark, task count, or completion/cancellation toast. Real failures still report an error.
- Bundled WAV sound effects accompany the crumple intro, the throw whoosh, bounces on the floor or screen edges, rim and bin-wall contacts, the drop through the bin mouth and the landing on the bin bottom. Bounce volume follows impact speed. Cancelling stops in-progress throw sounds; unavailable audio hardware is ignored and never blocks the overlay.
- Cancelling (`Esc`, right-click, or the visible **X** button) hides the overlay without touching any file; since misses keep the overlay open, simply stopping after a miss leaves every source untouched too. A failed overlay surface reports that the desktop overlay is unavailable and leaves the selection intact.
- No shortcut is bound; the feature is mouse/touch driven.

**Acceptance criteria**
- **Throw to Trash** appears only with a non-empty selection and applies to the right-clicked selection (single item or multi-selection).
- The clicked entry folds into the ball in place, the remaining entries close the vacated gap as soon as the ball is formed, and the bin is rendered on the right side of the screen.
- A scored throw moves exactly the captured selection to the Trash only after the ball has fallen to the bottom of the bin; a missed (settled or never thrown) or cancelled attempt leaves every source untouched.
- The ball bounces off the screen edges and off the bin rim/body edges, stays where it stops after a miss, and can be thrown again.
- Throw and bounce cues are audible when audio output is available, and the quiet Trash operation still completes without an alert when audio output is unavailable.
- The overlay shows only the playfield plus the centered top **X** button and its Esc hint; no alerts, score messages, retry text or counts are drawn.
- Cancelling with `Esc`, right-click or the **X** button always closes the overlay without starting an operation.
- No normal window is opened; only the transparent full-screen overlay is shown for the attempt.

### 4.19 Drawer

The drawer ("Cajón" in Spanish) gathers files and folders from different folders, tabs and panes, to copy or move them all together. It only remembers paths: putting something in or taking it out never touches a file. It lives in memory, shared by every tab, and is empty after closing the app.

**Where it is:** at the bottom, between the panes and the status bar and beside the sidebar. It slides in when an internal file drag starts, stays open while it holds something, and closes when it is empty. It looks like an open drawer: a front with a handle, and behind it the inside between two side walls. An empty drawer shows the inside and the handle, where a drag drops its files. With items, they stand behind the front as the same cards the drag preview uses, the thumbnail of the files that have one, such as pictures, videos and PDFs, and an icon for the rest, each under its name and with a `×` on its corner. It always looks like this: there is nothing to open or close. When they do not all fit, the wheel moves the row from anywhere on the drawer, front included, and adding something moves it to the new items. A long name is cut in the middle, so its extension stays, and the tooltip gives the full path. It takes its own space instead of floating, so it covers no row, the sidebar does not move, and the zone where a drag scrolls a view ends above it. With the system's reduced motion setting it fades in place.

**Add:** drop a file drag on it, choose **Add to Drawer** in the context menu, or press `Ctrl+Alt+B`. During a search, the shortcut adds the result under the cursor. Items already there are not repeated, and items in the Trash are refused with a message.

**Use:**
- **Copy Here** and **Move Here** act on the active pane's folder.
- Dragging the front takes the whole set to any drop target: a folder row, a cascade panel, a favorite, another pane, the background of the active pane, or another app. Dropping moves; `Ctrl` copies.
- The `×` on the corner of a card takes that item out, and the `×` on the front clears the drawer, which closes it. Neither deletes files. Toasts appear above the drawer, so they never cover its buttons.

**Rules:**
- All items go in one operation, with the usual conflict dialog, progress and cancellation (4.11, 4.13).
- Copied items stay. After a move only the items that are really gone from their folder leave; the skipped, failed and cancelled ones stay.
- An item that no longer exists is marked "No longer there" and skipped, without stopping the others.
- Items already in the destination folder are skipped. If they all are, a message says so. A folder never goes inside itself.
- When a folder and something inside it are both in the drawer, a move takes the folder with its contents.

**Keyboard:** with nothing selected, `Ctrl+Alt+B` moves the keyboard to the `×` of the first item. `Tab` goes to the next ones and to the buttons, `Enter` or `Delete` on a `×` takes that item out of the drawer, and `Escape` returns to the files.

**Acceptance criteria**
- Gather files from two folders, open a third and choose Move Here: all arrive in one operation and the drawer closes.
- Skip one conflict during that move: only the skipped item stays in the drawer.
- Delete a gathered file elsewhere, then choose Copy Here: the others are copied and a message counts the missing one.

### 4.20 Find duplicates (Free Up Space)

- **Duplicates** is the third tab of Free Up Space. **Find Duplicates Here…**, in the context menu of a single folder and of a folder's empty space, opens the same tab on that folder and starts the search. Opened from the sidebar, the tab proposes Downloads (the home folder if there is none) and waits for **Search**. The folder is always visible and can be changed; a whole drive is searched only if the user picks it.
- Only identical content counts: files are grouped by size, then by SHA-256 of their first 64 KiB, then by SHA-256 of the whole content. Names and dates never decide. Sets are listed with the ones that free the most space first.
- Skipped: empty files, symbolic links and junctions, other mounted drives, hidden entries, and system folders directly under a drive root. Files kept only in the cloud (OneDrive placeholders) are never opened, so nothing is downloaded; the result says how many were left out, and how many items could not be read.
- Several names of one file (hard links) count as one copy. A copy that still has other names says that removing it frees nothing, and the helpers below never choose it. On Windows only the names inside the searched folder are recognised.
- Nothing is pre-selected. Copies are chosen one by one, with **Keep Only This** in a set, or in every set at once: keep the oldest, the newest, or those in a folder. Each copy shows its full path and date, and **Show in Folder** reveals it. Images have a thumbnail.
- **Move to Trash** first reads the chosen copies and one remaining copy of each set again, in full. A set whose files changed, disappeared or could not be read is left alone and reported. The rest goes to the Trash as one ordinary operation (§4.8); there is no permanent delete here.
- The core enforces that one copy of every set stays: the request for the Trash can only come from that check, whatever the UI asks.
- Search and check run off the UI thread, show progress and can be cancelled; a cancelled search keeps what it had found, marked as incomplete. One search covers up to 500,000 files and lists up to 500 sets, and says so when it reaches either limit.

**Acceptance criteria**
- Files of equal size, or with an equal first block, but different content never share a set.
- The last copy of a set cannot be chosen, and a request that includes every copy is refused by the core.
- A copy edited between the search and Move to Trash leaves its whole set untouched.

### 4.21 Context menu search and pinned entries

- The file and folder-background menus open with a search field that already has the keyboard: typing filters, with no click. Sidebar, tab and toolbar menus are short and have no field.
- **Matching:** case and accents are ignored ("anadir" finds "Añadir"). Every word has to appear, in any order. A whole label comes before its start, then the start of a word, then any other place. Matches are marked in the text.
- The best match is selected and `Enter` runs it. Disabled matches are listed after the ones that can run and are never selected. **Delete Permanently** is always the last match, is selected only when nothing else can run, and still asks for confirmation.
- With no match the menu says so. `Escape` clears the text; with no text it closes the menu.
- **Open With applications** (Linux) are searched too and shown as "Open With › Application", after an entry of the menu that matches as well. They never take the selection when they arrive. The list starts loading with the first letter typed, so opening the menu never waits for it. On Windows the system shows its own dialog, so there is no list to search. KDE Connect devices are not searched.
- **Copy Path As…** formats (§4.17) are searched too, as "Copy Path As › Format". What one copies is in its tooltip: next to the name there is no room for it.
- **Pinned entries:** the star at the end of a row, or `Ctrl+P` on the selected one, pins it to the top of the menu or unpins it. `Alt+↑/↓` moves it among the pinned ones. An entry is pinned only where it applies: when the selection does not allow it, it stays in its usual place, disabled. No entry appears twice. The order is saved in `context-menu.pinned` (§10).
- The menu keeps its place and width while the list changes. When it opens above the pointer, short lists leave the space next to the pointer empty.
- A menu opened with the pointer selects nothing until a key moves; one opened with the keyboard selects its first entry.

**Acceptance criteria**
- Typing right after a right-click filters the menu, dead keys included.
- Pinning an entry and restarting keeps it first; an unknown id in `config.toml` survives saving.
- No query puts permanent delete before another entry that can run.

### 4.22 Disk usage map (Free Up Space)

- **Disk Usage** is the fourth tab of Free Up Space. **Disk Usage Map…** opens it from the context menu of a single folder, of a folder's empty space and of a mounted drive in the sidebar, from the command bar (`ops.disk_usage_map`) and with `Ctrl+Shift+U` (`⌘⇧U` on macOS), which can be changed. The scan starts at once on that folder; it only reads names and sizes, and can be stopped.
- The scan stays on one filesystem or volume and never follows symbolic links or junctions. Files kept only in the cloud (OneDrive placeholders) are left out and never opened, so nothing is downloaded; the result says how many, and how many items could not be read. On Linux and macOS, holes in sparse files take no space.
- Several names of one file (hard links) count once. On Windows this is checked from 64 KiB up, because it means opening each file; smaller ones count once per name.
- The map is a squarified **Treemap** or a **Sunburst** of three rings, with the list of the largest items of the open folder beside it. Items under 1% of the folder are grouped as small items, also in the list. Each folder keeps its 256 largest files; the rest are part of that group. Colors come from the theme.
- Hovering shows name, size and share of the open folder. A click selects; a double click or `Enter` opens a folder; `Backspace`, **Up**, the path or the center of the Sunburst go up; `↑/↓` walk the list.
- The selected item can be moved to the Trash (also with `Delete`), shown in its folder, or inspected in Properties. **Move to Trash** is an ordinary operation (§4.8) and asks first if `operations.confirm_trash` is on. There is no permanent delete here.
- An item that reached the Trash leaves the map and every total without a new scan. If the operation fails, nothing changes.

**Acceptance criteria**
- Scanning a folder that contains a junction or a link to another folder does not count what is behind it.
- After moving a folder to the Trash, the sizes of the folders above it and the totals match a new scan.
- `Enter`, `Delete` and `Backspace` with nothing selected do nothing, in the map or in the panes behind it.

### 4.23 Archives

- **Browsing:** `Enter` or a double-click on an archive opens it in the pane as a read-only folder: subfolders, back, forward, up, tabs, breadcrumbs, sorting and the name filter work as on disk. A path that goes inside an archive can also be typed in the path bar. **Open with…** still hands the whole archive to another application.
- **Formats:** `.zip`, `.tar`, `.tar.gz`/`.tgz`, `.tar.xz`/`.txz`, `.tar.zst`/`.tzst`, `.7z` and `.rar` (all versions, and sets of volumes from any of their files) are built in. `.iso` needs `bsdtar` (libarchive) in `PATH`, or the `tar.exe` that Windows includes; without it, it opens with its default application. The extension decides the format. On Windows, that `tar.exe` cannot read names with characters outside the system code page (Japanese names on a Spanish system): they are not listed, and extracting reports them. A password-protected ZIP, 7z or RAR asks for the password when it is opened, extracted or a file inside it is opened. A wrong password asks again. Cancelling the prompt stops that listing, extraction or opening. The password is kept in memory until Cajonera closes and is never written to disk. A file opened from inside is decrypted to the cache folder like any other.
- **Read-only:** a bar above the files says so and offers **Extract To…** for the whole archive. Everything that writes, or that needs the file on disk (copy, cut, paste, rename, Trash, new, properties, drag, preview, drawer, terminal), does nothing except say that the files have to be extracted first. The Columns and Photos views read the disk, so an archive opens in Details or Icons instead; the pane gets its view back on leaving.
- **Opening a file** inside an archive extracts that file to the cache folder and opens the copy with its default application. The copy is read-only, so that changes are not lost in the cache by mistake. Copies not used for seven days are removed.
- **Extracting:** **Extract Here** puts the files next to the archive, **Extract To…** opens a Cajonera window to choose the folder, with its sidebar, tabs and search. The bar at its bottom shows the folder that will be used (the one selected, or the one on screen) and has **New Folder**, **Cancel** (`Escape`) and **Extract**. That window is not part of the saved session. Inside an archive, both take the selection from the menu, or everything when nothing is selected. Conflicts, progress, cancellation and partial failures work as in any other operation (§4.11–§4.13). Undo does not cover extracting or compressing.
- **Safety:** entries with an absolute path or `..`, and links that point outside the destination, are rejected and reported; the rest is extracted. Nothing is written through a link. A file only gets its name once its contents are complete and verified: large files, and those that replace another, are written to a temporary name first. On Windows, symbolic links are reported instead of created.
- **Compressing:** **Compress to…** opens a menu in the same place with ZIP, tar.gz, tar.xz, tar.zst, 7z, RAR and **Custom…**. The formats start at once, next to the selected items, with the last level used; if the name is taken the new archive gets a number. **Custom…** asks for the name, the format and the level (Fast, Normal, Maximum), remembers format and level (`operations.archive_*`, §10), and asks before replacing a file. RAR archives are written in the RAR 5 format, by an implementation independent of WinRAR. 7z does not store links.
- **Speed:** compressing uses all the cores but one, in every format; the LZMA formats (tar.xz and 7z) take up to about 2 GB of memory to do so. Extracting writes several files at once, and also decodes in parallel what the archive allows: ZIP always, and tar.xz, tar.zst and 7z when they were compressed in blocks, as Cajonera and most multithreaded tools do. gzip can only be decoded in order. `cargo run --release -p cajonera-core --example archive_bench` measures it (`docs/performance.md`).

**Acceptance criteria**
- An archive with an entry named `../../evil` extracts its other files and creates nothing outside the destination.
- Compressing a folder and extracting the result gives back the same tree, in every format and level.
- Cancelling either operation leaves no partial file and no temporary one.
- No command changes an archive that is open.
- Extracting a password-protected ZIP, 7z or RAR asks for the password and writes the files once it is correct. A wrong password asks again. Cancelling the prompt extracts nothing more.

### 4.24 Secret Folders

- **Setup:** Settings → Security opens with a **Secret Folders** introduction (what encryption does, and the private-key warning) and a **Set Up Secret Folders** action. That leads to a confirmation screen explaining what will happen; only **Continue Setup** shows the passphrase form (labelled passphrase and confirm fields with show/hide toggles, validation before submission is enabled, progress while generating). Nothing is generated before confirmation, and cancelling returns to the introduction. Setup creates an RSA-4096 keypair in Cajonera's private data directory (`$XDG_DATA_HOME/cajonera/secret/` — `~/.local/share/cajonera/secret/` on Unix, `%LOCALAPPDATA%\cajonera\secret\` on Windows): `cajonera_rsa_key`, its `.pub`, the SQLCipher metadata database `cajonera_rsa_key.db` and the wrapped master-key envelope `cajonera_rsa_key.vmk`. The private key is always stored encrypted with the passphrase chosen during setup (PBKDF2-HMAC-SHA256, 600,000 iterations) and key wrapping uses RSA-OAEP-SHA256 exclusively (never PKCS#1 v1.5); there is no separate vault password and no recovery mechanism. Keep a secure backup of your RSA private key: if you lose it, encrypted files cannot be decrypted and Cajonera cannot recover them. Once configured, the same screen shows the configured status, how to encrypt/open/lock from the context menu, and the idle/absolute session timeouts in minutes.
- **Backup and recovery** — Close Cajonera before copying the entire `cajonera/secret/` directory and the encrypted folders together. Keep the backup private and refresh it after changes. To restore, close Cajonera, preserve the current files separately, restore the matching key, envelope, database and folders at their original paths, then unlock and verify the files before removing any backup. The private key alone does not restore the name database. A forgotten passphrase cannot be reset. After an interrupted operation, preserve a copy of the partial folder and its metadata before retrying.
- **Encrypt:** the folder context menu offers **Encrypt as Secret Folder** for an ordinary folder. Encryption is in place: file and folder names on disk become hashes, contents become AES-256-GCM chunks under per-file keys wrapped with the RSA key, and original names live only in the encrypted metadata database. A cancelled or partially failed encryption never reports success; the folder can be finished by running Encrypt or Decrypt again, and its menu offers both, next to **Open Now**. The same goes for a folder that got ordinary files from another program. An ordinary file never replaces an encrypted one with the same name: it is reported and left as it is.
- **What encryption does not hide:** the originals are deleted, not overwritten, so their contents may be recoverable from the disk until the space is reused (on an SSD, overwriting would not guarantee it either). With the folder locked, the shape of the tree, the number of files and their approximate sizes stay visible, and since a stored name depends only on the original one, someone can check whether a name they guess is there.
- **Locked folders** stay visible and navigate normally (double-click shows the hashed names, never originals, and never prompts). Their menu offers **Open Now** and **Decrypt** instead of Encrypt. **Decrypt** permanently restores plaintext files and original names; every tab currently browsing that folder is locked first.
- **Nothing is written into a locked folder.** Copying, moving, dropping, creating or extracting into it is refused, as are renaming, moving and deleting its encrypted entries: an ordinary file there would stay in plain text, and the records find the encrypted ones by name. The folder as a whole can be renamed, moved or deleted. After a rename or a move, the next **Open Now** or **Decrypt** recognizes it by its contents. Relocation requires matching encrypted header records for every encrypted file and an absent original path. Mixed folders and copies with the original still present are refused. Older records without header identities require the original path.
- **Open Now** opens a new tab in the same window with an in-tab unlock screen asking for the RSA private-key passphrase. On success the tab shows the original names and directory structure as a read-only virtual location: navigation, nested folders, hidden-file toggling, sorting, the name filter and recursive search all work on original names. Each unlocked tab holds its own session; closing the tab, pressing **Lock**, or idle/absolute timeout (Settings → Security) ends only that tab's session. Unlocked tabs are never restored after a restart.
- **Opening files** inside an unlocked Secret Folder decrypts the file into a protected cache of that tab's session (hashed cache name, owner-only, read-only), verifies its recorded SHA-256, and then opens it through the normal pipeline (default application, Quick Look, in-app media). Changes made to the cache copy in another application are never written back. Cache files are deleted on lock, tab close and application exit, and any leftovers from a crash are removed at the next start. Secret files never enter thumbnails, recents, usage learning or the PC-wide search index, and locked folders expose no original filenames anywhere.
- **Open With:** the context menu of a file inside an unlocked Secret Folder offers **Open With…**, using the same application chooser as normal files (compatible installed applications for the file's MIME type, default first). Choosing an application decrypts the file to the protected cache, verifies it, and launches only the cache copy with that application — never the encrypted storage path. The chooser's **Set as Default Application…** variant records the choice in `mimeapps.list` (the existing association mechanism) before opening, so later opens of that type — inside the vault or out — use it; the menu can be used again any time to change the default. Edits made in the external application stay in the read-only cache copy and are not written back into the vault.
- **Search:** inside an unlocked Secret Folder, recursive search matches original names within that vault only. The PC-wide search (Ctrl+P) never sees original secret names.

**Acceptance criteria**
- Encrypting a folder and opening it with **Open Now** shows the original tree; locking returns the tab to the hashed names with no plaintext cache left.
- A wrong passphrase leaves the unlock screen up with the field cleared and no listing shown.
- Cancelling encryption mid-way reports failure, keeps the vault retryable, and never shows a success message.
- Restarting Cajonera restores no unlocked Secret Folder tab and leaves no plaintext cache behind.

---

## 5. Trash (view)

- Sidebar **Trash** opens a special view of all trash entries across mounted filesystems (`~/.local/share/Trash` + per-mount trashes on Linux; Recycle Bin on Windows).
- Columns: Name, Original location, Deleted at, Size. Sorted by deletion date descending by default. Search/filter works within the trash (name only).
- **Restore** (Enter) uses §4.10. **Delete permanently** (Delete) uses §4.9. **Empty Trash** (`Ctrl+Shift+Delete`) confirms with count and size and permanently deletes everything shown, clearing all per-mount trashes; default focus Cancel.
- Empty state: "The Trash is empty". Unavailable trash: "The Trash is not available" with the OS path.
- Trashed items cannot be opened, renamed, copied into, or dragged out in v1 (drag out is later). Restore is the only way back.
- While emptying, the view updates incrementally; errors per item are summarized.

**Acceptance criteria**
- A file trashed on a second mounted disk appears in the Trash view.
- Restoring to a missing parent offers to recreate it.
- Empty Trash requires confirmation and empties every mounted trash shown.
- Corrupt trash entries are listed as "Unknown origin" and can only be deleted.

---

## 6. Search

**Purpose:** fast, on-demand filename search in a folder, optionally recursive, with no index service.

- `Ctrl+F` opens the search bar in the active pane (replaces the path bar area); `Esc` closes it and restores the previous view and selection. The search operates on the pane's current directory.
- **Scope:** searching never reshapes the toolbar: the search field keeps its slot and width and the breadcrumb and navigation actions stay visible, with the field border in the accent color while the query is non-empty; the clear button and Escape end the search and restore the normal listing on the current folder, and opening a result folder ends it too. "Include subfolders" is an icon-only toggle button inside the search field (folder glyph; pressed state shown with the accent-muted fill and accent glyph, name shown as the hover tooltip; accessible name from the same string). Default off (= current directory only), seeded at launch and on Settings save from `search.recursive_default` (§10). The toggle is session-only: turning it on with a typed query starts the recursive search immediately, typing with it already on relaunches it per change (latest wins in the core worker), Enter also starts it, and turning it off cancels any running recursive search and returns to filtering the current listing; it is not persisted by itself — the persisted default is the Settings checkbox. `Ctrl+Shift+F` focuses the search field with recursion on.
- **Matching:** case-insensitive substring on the entry name. Chinese/Cyrillic/etc. compare by Unicode scalar values after simple case folding. Hidden entries are included only when hidden files are visible. Symlinked directories are never followed.
- **Filter menu** (Ctrl+Shift+L): choose folders and file categories, extensions with occurrence counts, modified date, file size, attributes and color tags in the active pane. Choices in one group match any selected value. Different groups must all match. The name query still applies. Hidden entries must be visible (Ctrl+H) to be included. Recursive results filter within the existing result limit, including incoming batches. Clear a chip or all criteria to restore matches without another search.
- The filter menu is a tree: resting the pointer on a group opens its choices beside the menu, on the other side when the monitor has no room. Crossing other groups on the way does not change it. A press, `Enter` or `→` opens a group at once, and `←` or `Escape` goes back. Categories, extensions, attributes and tags leave the menu open to choose several. A long list scrolls.
- **Active filters** show as pills after the command bar buttons, tags with their color. Pressing one removes it, and with two or more a last button removes all of them. The ones without room are counted by a `+N` pill that opens the menu. Tagging a file, or editing or deleting a tag, updates the listing at once.
- **Custom ranges** accept a single value or inclusive bounds separated by `..`, with either end optional. Dates use local calendar days (`2026-01-01..2026-01-31`). Sizes accept whole bytes or KiB, MiB and GiB (`1 MiB..100 MiB`). Save named criteria in `filters.json` in the user configuration directory. Saving under an existing name replaces it. Manage filters to apply or delete a preset.
- **Filtering:** results update as you type (debounced 150 ms). Clearing the field returns to the normal view. Query is trimmed; empty = no search.
- **Results:** recursive hits replace the pane's file view at full pane width (no floating panel): a virtualized list with the same typed entry icon as the main view and the name; a hit below the search root also shows its parent folder (relative to that root) on a second small line under the name, omitted for hits directly in the root; sortable by the same keys, with path as tiebreaker. While streaming, a slim status line with Stop shows in the same area; the empty/loading and capped/error states render there too.
- **Streaming:** scanning runs in a worker (`ignore`/`walkdir` without following links); results stream in; the UI stays navigable; the status bar shows `Searching… N results` and a Stop button.
- **Cancellation:** Stop cancels scanning and keeps the results visible; Esc closes the search (cancelling any running scan) and restores the previous view. Navigating away cancels the search.
- **Result cap:** 10,000 results. At the cap, scanning stops and the banner reads "Showing the first 10,000 results. Refine your search to see more." No silent truncation.
- **Errors:** unreadable folders are skipped and counted ("Some folders could not be read during the search" with details); they never abort the search.
- **Jump to result:** Enter/double-click on a result navigates the pane to the containing folder and selects the entry (adding a history entry, so Back returns to the origin folder, not to the search). Ctrl+Enter opens the result's folder in a new tab.
- **No index for folder search.** It always reads the folder. Only the search across the PC (§6.1) keeps an index.
- Content search, regex, glob syntax, and search across tabs are later.

**Acceptance criteria**
- Searching a 50,000-entry tree returns the first results in under a second and remains cancellable.
- Searching keeps the breadcrumb and toolbars in place; the clear button, Escape and opening a result folder end the search on the current folder.
- Toggling the "Include subfolders" button on with a typed query starts the recursive search at once; typing with it on relaunches the search per change without accumulating results; turning it off cancels any running recursive search and returns to filtering the current listing; Enter with it on also starts the recursive search.
- Hidden files appear only when hidden files are visible.
- The cap stops at exactly 10,000 displayed results with a visible notice.
- Esc restores the pre-search view and selection.
- Jump to result selects the file in its folder.

### 6.1 Search across the PC

- `Ctrl+P` (`⌘+P` on macOS, configurable) opens a large search panel over the window for files and folders anywhere on the PC. Space separates words that must all match; a `/` matches against the path. The pills filter by category.
- **Index:** Quick Open indexes file and folder names only. It searches files in the `global-index.v2` cache folder through read-only memory maps. On network or removable drives it reads the files into memory. The first successful save removes the older `global-index.v1.bin` cache.
- **Memory:** After the panel closes and any update finishes, Cajonera keeps the index ready for ten seconds in case you reopen it. It then releases the mappings and saved copies from memory. Unsaved changes and indexes that could not be saved stay in memory. Clearing the search text leaves the panel open and the index ready.
- **When it is built:** the first time you open Quick Open on Linux, Windows or macOS. Idle startup never loads or builds the PC index. `Ctrl+R` in the panel scans the whole PC again.
- **How it stays up to date:** opening Quick Open shows the saved index at once and updates it in the background. First come the changes Cajonera made or saw in open folders, then a check of the personal folders (at most every 10 seconds), and then a check of everything else (at most every 15 minutes). While results are on screen, Cajonera's own changes and those in open folders appear within about a second. A change made elsewhere by another program shows after the next check. A full scan only runs on request, when the saved index is missing or damaged, or after 30 days. The selected result stays selected when the list is updated.
- **What a check can miss:** it compares the date of each folder, which the system updates when a name in it changes. Hiding a file through its attributes on Windows does not change that date, so it shows after a full scan. Drives with a format that keeps no such dates, such as exFAT on Windows, are read completely.
- **Order:** personal folders first, then the rest of the home folder and other local drives, then system, hidden and dependency folders. Results appear while indexing.
- **What is opened most goes first.** Each file and folder has a weight: every use adds 1 and the whole weight halves every 14 days, so frequent and recent count together.
  - Between matches of the same kind (start of the name, start of a word, inside a word, scattered letters), used ones come first, by weight. More than two recent uses also pass the next better kind.
  - An exact name always wins, with or without spaces, and so does a path typed to its end. Scattered letters never pass a name that contains the text.
- **What counts:** files opened from Cajonera, the same ones as in Recent (§1.7), and folders the user stays in for 5 seconds, opens something from or picks in this search. Folders crossed on the way, restored by the session or seen again by changing tabs do not count.
- **With nothing typed** it proposes the 12 most used, without the folder on screen. The pills filter them. With none, it explains what can be typed.
- **What is gone** leaves the list: used items are checked when the panel opens. Renaming or moving from Cajonera, and undoing it, keeps the history of the item and of what is inside. Only what the index has is shown.
- **Privacy:** it is kept only on this computer, in `usage.json` in the state folder, at most 1,000 entries. Something opened once is forgotten after about 12 weeks. Settings → Files & Search turns it off (`search.learn_order`) and clears it. Turned off, it neither records nor changes the order. Hiding the Recent block of the home page (§1.7) turns it off as well, and Settings says so. A file picker window (§11.7) neither reads nor records it.
- **Left out:** browser, GPU and crash caches, the trash, virtual file systems, removable and network drives on Windows, and `/Volumes` on macOS. Symbolic links are not followed.
- Hidden files appear only when hidden files are visible. It shows the best 100 matches and the total.

---

## 7. Preview panel and Quick Look

- Toggle the docked preview panel with `F11` or the toolbar button (right of the window, width 220–600 px, resizable, persisted), or open the modal **Quick Look** dialog on a selected file with `Space`. Both follow the active pane's selection.
- Quick Look supports keyboard navigation (`←`/`→` and `↑`/`↓` step between files in the active folder, `Space`/`Esc` closes and restores focus to the file view, `Enter` opens the file with its default application).
- `Ctrl+=` / `Ctrl+-` / `Ctrl+0` and `Ctrl+wheel` (`⌘` on macOS) zoom the content of Quick Look from 50% to 300%: text, Markdown, archive lists, font samples and pictures. The dialog of a picture grows up to the window; from there, drag the picture or use the wheel to move around it. `Ctrl+wheel` zooms around the pointer, the keys around the middle. Pictures are enlarged from their 512 px thumbnail, so they lose sharpness. Quick Look opens at 100% each time.
- Text in Quick Look can be selected: drag across it, double-click a word, triple-click a line, `Ctrl+A` for all of it, and `Ctrl+C` or the right-click menu to copy. The selection is marked in the accent color, as strongly as the text stays legible on it. This covers text, Markdown and the names in an archive. Plain text is copied as it is in the file, with its tabs and without the breaks of the wrapping; Markdown is copied as it reads, with its list marks.
- All preview reads, parsing, archive listing, and font rasterization run off the UI thread; changing selection immediately cancels and discards in-flight work for the previous file. Online-only cloud files are never downloaded for preview.
- Content by selection:
  - **Image** (decodable by Rune, ≤ 100 MiB): scaled preview preserving aspect ratio, EXIF orientation applied, plus dimensions and size.
  - **Markdown** (`.md`, `.markdown`, UTF-8, ≤ 1 MiB): formatted view with headings, paragraphs, bold/italic/strikethrough, inline code, fenced/indented code blocks, lists (including GFM `- [x]` / `- [ ]` task checkboxes), blockquotes, thematic breaks, and basic pipe tables, styled with Cajonera's Dark/Light tokens. The first 64 KiB are shown, with a "Preview truncated" notice beyond that. A header toggle switches between the formatted view and its plain-text source.
  - **Archives** (`.zip`, `.tar`, `.tar.gz`/`.tgz`, `.tar.xz`/`.txz`, `.tar.zst`/`.tzst`, `.7z`): summary header (file count, folder count, total uncompressed size) and a virtualized scrollable directory tree with per-entry sizes, bounded to 5,000 displayed entries out of the first 20,000. Compressed TARs are decoded for up to 8 s, then show what was found. Names stay in Unicode and no external program is needed. Comic archives (`.cbz`, `.cbr`, `.cbt`, `.cb7`) and `.epub` books keep their cover-art preview (§2.4).
  - **Fonts** (`.ttf`, `.otf`, `.ttc`, `.woff`, `.woff2`): family/subfamily name, format and glyph count, plus off-thread rasterized typographic specimens at 64 pt, 32 pt, and 16 pt with script-appropriate sample phrases (Latin, Cyrillic, Greek, Chinese, Japanese, Korean, Hebrew, Arabic, Devanagari) shaped as text and drawn at the display scale, and digits/symbols.
  - **Tables** (`.csv`, `.tsv`, `.tab`, UTF-8, ≤ 4 MiB): virtualized grid with a sticky header row, row numbers, horizontal and vertical scrolling, detected delimiter badge (`CSV`/`TSV`), and row/column counts (up to 400,000 cells and 100 displayed columns). A header toggle switches between the table and plain text; files that cannot be parsed as a table fall back to plain text.
  - **JSON** (`.json`, `.geojson`, `.har`, `.ipynb`, `.webmanifest`, UTF-8, ≤ 4 MiB): collapsible, keyboard-navigable tree (`↑`/`↓`, `←`/`→`, `Enter`/`Space`) with theme-derived value colors, bounded to 100,000 nodes and nesting depth 1,024. A header toggle switches between the tree and the colored source text. Invalid JSON falls back to colored source text with a banner reporting the failing line and column and jumping to that line.
  - **Code, configuration, logs, and text** (UTF-8, ≤ 1 MiB, first 64 KiB shown with a "Preview truncated" notice): recognized code, configuration files, and `.log` files render with line numbers and theme-derived syntax colors (evaluated off the UI thread with step budgets); plain prose stays unnumbered. Binary content shows the metadata card.
  - **Video/audio:** in Quick Look (`Space`), playable audio and video files start playing on their own, with sound, and have inline play/pause, seek bar, elapsed/total time, and mute controls (`K`/`P` play/pause, `J`/`L` seek ±5 s, `M` mute, kept for the next files until Quick Look closes; `←`/`→` still step between files and `Space`/`Esc` closes and stops playback immediately). Powered by Rune's native `Player` with no extra dependencies (Media Foundation + WASAPI on Windows, runtime-loaded GStreamer 1.0 on Linux, AVFoundation + CoreMedia on macOS); formats depend on the system codecs and unsupported files or online-only cloud files fall back to the thumbnail and metadata card. On Linux, a file that fails because GStreamer or its plugins are not installed says so and names the plugins to install ([install.md](install.md#audio-and-video-playback-on-linux)). In the docked preview panel (`F11`), video/audio stay as the thumbnail of §2.4 plus the metadata card.
  - **PDF, comics, books:** the thumbnail of §2.4 scaled to the panel, plus the metadata card.
  - **Office:** metadata card + type icon (rich office previews are later).
  - **Folder:** type icon, item count (async), modified time.
  - **Symlink:** target path plus the target's metadata when readable; broken target warning.
  - **Multi-selection:** `N items selected` summary with total size.
  - **None:** "No preview available".
- Errors (permission denied, unsupported encoding) show the message plus the metadata card.
- Closing the panel restores the full view width. The panel never changes selection or focus.

**Acceptance criteria**
- Selecting a 5 MB JPEG shows a scaled preview; selecting a binary file shows metadata.
- Rapidly arrowing through files never shows a stale preview for the previous file.
- A 2 GB text file is not read; it shows a metadata card ("too large").
- The panel width persists across restarts.

---

## 8. Tabs and panes (interaction summary)

- Each panel has its own strip. In a single-panel window it sits in the title bar.
- Drag a tab to reorder; middle-click closes; `+` button opens the home page (§1.4).
- Keyboard: Ctrl+T/W/Tab/Shift+Tab/1..9; F3 split; Alt+1/2 pane focus; F6 cycles focus regions (path bar → sidebar → view → other pane → status).
- Clicking a pane focuses it; the split divider and pane borders are keyboard-focusable (F6) and resizable with arrows.
- Tab context menu (right-click a tab): Close tab, Close other tabs, Close tabs to the right, Duplicate tab, Reopen, Move left/right, Split right/down and Move Tab to New Window.
- The tab strip scrolls when overflowing; the active tab is always scrolled into view.

---

## 9. Session

- Saved to `~/.local/state/cajonera/session.toml` (debounced 2 s after changes and on quit; atomic write).
- Each open explorer restores its sidebar width and visibility, split tree, ratios, active panel, ordered tabs, active tabs, locations, views and sort settings. Each window also returns to its size, position and maximized state. A window that no longer fits the connected displays is resized and moved inside them. On Wayland the compositor chooses the position.
- Closing a window removes it from the saved set while others remain. Closing the last window preserves its tabs. Quitting the whole application preserves all open explorers.
- The view and sort stored for a pane are its normal ones. If its folder has a saved view (§2.7), that view wins on restore.
- Not restored: selection, history stacks, scroll offsets (best effort), search state, clipboard, jobs.
- Setting `general.session_restore`:
  - `last` (default): restore the previous session.
  - `home_page`: always open a single tab at the home page (§1.7).
  - `home`: always open a single tab at the home folder.
  - `devices`: always open a single tab at the home page with Disks and Network first in that tab, even when the block is hidden. The saved order of the blocks does not change.
  - `folder`: always open a single tab at `general.startup_folder`. Without one, the home folder opens. A missing folder and one on the network follow the rules of a restored path.
- Settings → General → "On startup, open" chooses it. A folder in the command line wins over every mode except `last`, where it opens in a new tab of the restored session. New windows are not affected.
- In every mode the window returns to its last size and position.
- A pane on the home page is saved with a `home` flag next to its path, which is empty. Sessions saved before the page existed have no flag and open as before.
- A pane inside an archive is saved as the folder that holds the archive.
- Missing restored path → nearest existing ancestor, with a toast naming the original path. Corrupt session file → Home with a notice.
- Only the last focused window is restored; extra windows are later.
- A crashed session with an unfinished operation journal shows the interruption notice (§4.1).

**Acceptance criteria**
- Quit with two tabs and a split → relaunch restores them.
- Move and resize the window, quit → relaunch opens it there, also with `general.session_restore = home`.
- With `general.session_restore = home`, relaunch opens the home folder.
- With `general.session_restore = folder` and a folder that no longer exists, relaunch opens its nearest existing ancestor and says so.
- Deleting a restored folder before relaunch falls back to its nearest existing ancestor.
- A corrupt session file does not prevent launch.

---

## 10. Settings

Modal settings dialog (window-level), sections in a sidebar. The TOML config file is authoritative and editable by hand; the dialog reads and writes it. Unknown keys are preserved.

Config path: `~/.config/cajonera/config.toml` (Linux) / `%APPDATA%\cajonera\config.toml` (Windows).

| Key | Type | Default | Meaning |
|---|---|---|---|
| `general.language` | `en` \| `es` \| `fr` \| `de` \| `it` \| `pt-BR` \| `zh-CN` \| `zh-TW` \| `ja` \| `ko` | `en` | UI language (docs/i18n.md). |
| `general.session_restore` | `last` \| `home_page` \| `home` \| `devices` \| `folder` | `last` | What a launch opens (§9). |
| `general.startup_folder` | string | unset | Folder for `general.session_restore = "folder"`; without one the home folder opens. |
| `appearance.theme` | `dark` \| `light` \| `system` | `light` | Color scheme. |
| `appearance.opacity` | integer 40–100 | 100 | Window background opacity setting, eased so that small steps stay subtle (see design §10.4). Below 100 the desktop shows through the backgrounds; text, icons, thumbnails, menus and dialogs stay solid. A slider in Settings → Appearance previews it at once. Out-of-range numbers are clamped; other types fall back to 100. |
| `appearance.icon_size` | integer 16–256 | 48 | Icons view size (16–256 px). |
| `appearance.sizes` | table | empty | Per-region logical sizes and overall spacing percentage. |
| `appearance.show_hidden` | bool | false | Default hidden-file visibility. |
| `appearance.folder_sizes` | `off` \| `manual` \| `smart` | `smart` | Folder size calculation in Details and List. |
| `appearance.folders_first` | bool | true | Group folders before files. |
| `appearance.tag_names` | bool | false | Show the names of the tags on the files, not only their colors. |
| `views.default_mode` | `details` \| `list` \| `icons` \| `columns` | `details` | View for new panes. |
| `views.default_sort` | `name` \| `size` \| `type` \| `modified` \| `extension` \| `created` \| `accessed` \| `permissions` \| `owner` \| `group` | `name` | Sort key for new panes (`permissions`, `owner`, `group` shown on Unix). |
| `views.default_sort_direction` | `asc` \| `desc` | `asc` | Sort direction. |
| `search.recursive_default` | bool | false | Start searches recursively. |
| `search.learn_order` | bool | true | The search across the PC learns what is opened most and shows it first (§6.1). No effect while the home page's Recent block is hidden. |
| `navigation.terminal` | string \| `auto` | `auto` | Terminal command (see §11). |
| `navigation.click_mode` | `double` \| `single` | `double` | Whether a single click or double click opens files and folders. |
| `navigation.click_area` | `row` \| `name` | `row` | The part of a List or Details row that selects, opens and drags its entry. With `name` it is the icon and name, and the rest of the row is empty space. Columns always use whole rows. |
| `navigation.background_double_click` | `none` \| `open_terminal` | `none` | What a double click on the empty space of a file view does. Home and global search results ignore it. |
| `operations.confirm_trash` | bool | false | Ask for confirmation before moving items to the Trash. |
| `operations.verify_after_copy` | bool | false | Flush, re-read from disk, and verify SHA-256 integrity after copying each file. |
| `operations.archive_format` | `zip` \| `tar.gz` \| `tar.xz` \| `tar.zst` \| `7z` \| `rar` | `zip` | Format selected in the compression dialog; the last one used. |
| `operations.archive_level` | `fast` \| `normal` \| `maximum` | `normal` | Compression level; the last one picked in the dialog. |
| `favorites.paths` | array of strings | `[]` | Pinned sidebar folders: absolute paths in insertion order (see §1.1). Hand-editable; relative paths and non-folders are ignored on load. |
| `home.new_tab` | `home` \| `current` \| `folder` | `home` | What a new tab opens. |
| `home.new_tab_folder` | string | unset | Folder for `home.new_tab = "folder"`; without one the home page opens. |
| `home.blocks` | array of `pinned` \| `favorites` \| `continue` \| `recent` \| `disks` \| `tags` | in that order | Order of the home page's blocks. Missing ones are appended. |
| `home.hidden` | array of the same names | `[]` | Hidden blocks. |
| `home.pins` | array of `{ path, folder }` | `[]` | Items pinned to the home page, in order: an absolute path and whether it is a folder. |
| `toolbar.items` | array of action ids | the default bar | Command bar buttons in order; `"separator"` draws a divider and may repeat (see §1.8). Absent while the bar is the default one. `[]` leaves only the More menu. |
| `toolbar.labels` | array of action ids | `["command_bar.new", "command_bar.sort", "command_bar.filter"]` | Buttons that show their text. Order does not matter. |
| `icon-overrides.*` | string map | `{}` | Custom sidebar icons: target key -> file name inside `<state_dir>/icons/`. Keys are `path:<normalized absolute folder>`, `uuid:<filesystem UUID>` or `mount:<mount point>`; values must be plain file names. Hand-editable; path-like values are ignored on load (see §1.1). |
| `context-menu.pinned` | array of strings | `[]` | Context menu entries shown first (§4.21), by id, in order. Ids that no menu offers are kept and ignored; anything that is not a string is dropped with a warning. |
| `keymap.override` | table | `{}` | Action → chord overrides (docs/shortcuts.md). |

- Changes apply immediately where safe; language changes apply after the dialog closes (no restart).
- **Updates** shows the updater state, a button to check now (or to restart into a downloaded version, disabled while file operations run), and two options: download updates automatically and install when closing. They apply at once and are kept by the updater next to the executable, not in `config.toml`. A copy that does not update itself (system package, AppImage, portable executable or source build) says so instead.
- "Reset to defaults" per section with confirmation.
- "Set as default file manager" is a button, not a toggle, with a confirmation (§11).
- Config parse errors are shown with file/line and the app falls back to defaults for the broken keys.

**Acceptance criteria**
- Changing the language in Settings switches the UI without a restart.
- Saving settings preserves unknown hand-written keys in the TOML file.
- A malformed config shows an error with file/line and the app still launches.
- "Reset to defaults" for a section restores exactly the documented defaults.

---

## 11. Integrations

### 11.1 Default apps, MIME

- Open files with the OS default: `xdg-open`/GIO on Linux, `open`/ShellExecute on Windows. Cajonera never executes a file itself.
- MIME: extension first, magic bytes second; Unknown → `application/octet-stream`.
- "Open with…" reads `.desktop` entries on Linux (via `freedesktop-desktop-entry`); writes associations only on explicit user action (§4.15).

### 11.2 Trash

- Linux: freedesktop.org Trash specification, per mount. Windows: Recycle Bin. See §4.8/§5.

### 11.3 Mounted units and external devices

- Enumerated as in §1.1; capacity via `statvfs`; removable devices via `udisks2` when present.
- Mount/unmount/eject delegate to udisks2 (polkit may prompt). Cajonera never edits `/etc/fstab` or mounts by itself.
- Device disappears while browsing → pane shows an error panel and offers Home.

### 11.4 KDE Plasma and Wayland

- Native Wayland window; no Qt/KDE runtime dependency.
- Follows the system color scheme when theme = `system` (via portal settings). Folders and images are chosen in a window of Cajonera (§11.9), not in a system dialog.
- Drag and drop and clipboard interoperate with Dolphin/Konqueror through standard formats (`text/uri-list` for copy; a cut from Cajonera into another app is pasted as a copy).

### 11.5 Open terminal

- `F4` opens a terminal in the active pane's directory; the context menu opens it in the clicked folder (a file's parent folder for files), and from a sidebar row in that row's folder.
- Terminal resolution order: `navigation.terminal` setting → `$TERMINAL` → `xdg-terminal-exec` → `konsole` → `gnome-terminal` → `kitty` → `alacritty` → `xterm`. The first found on `PATH` wins. Each terminal uses its documented exec form (`konsole --workdir <dir>`, `gnome-terminal --working-directory=<dir>`); for generic terminals, `sh -c 'cd <dir> && exec $SHELL'`.
- On Windows the list after `$TERMINAL` is `alacritty` → `wt` (`wt -d <dir>`) → `pwsh` → `powershell` → `cmd`; the shells open a console of their own in the directory. On macOS, Terminal opens when neither the setting nor `$TERMINAL` is set.
- None found → error message "No terminal application was found. Set one in Settings." with a Settings button.
- **Settings → Files → Behavior → Terminal Command** sets the command, where `%d` is the directory; empty means automatic. A "Detect" button fills in the first found. On Windows, backslashes in the command are literal.

### 11.6 Desktop entry, icon, default file manager

- Ships `cajonera.desktop` (`MimeType=inode/directory;`, `Exec=cajonera %f`), an application icon, and hicolor icons at standard sizes. An explicit local folder becomes active while preserving restored tabs.
- **Settings → General → System integration** shows the current default and offers a confirmed action to set Cajonera or restore the previous association. The operation runs in the background and reports success or failure. On Linux it writes the user XDG `inode/directory` association, keeps an association-specific backup and refreshes the KDE cache when available; if no backup exists, restoration clears Cajonera’s user association. Other associations and later changes are preserved.
- The app does not change any other system default, except those below that the user turns on.
- Windows: Settings and the optional installer action register a per-user verb for directories and drives, with a shared backup of the previous defaults. Restoration only replaces a default that still points to Cajonera; virtual shell folders are not changed.
- **`Win+E` (Windows):** Settings and an optional installer task, off by default, make the shortcut open Cajonera. It is separate from the default file manager. It writes the per-user `opennewwindow` command that Windows asks for, and turning it off, or uninstalling, restores what was there unless another program took the shortcut later.
  - Recent versions of Windows 11 open File Explorer without asking the registry. Only there, a listener starts with the session (`cajonera.exe --win-e listen`): it has no window, only looks for this shortcut, and stores or sends no key. Settings says so before it is turned on.
  - Windows does not show the listener the keys pressed while a program that runs as administrator has the focus: `Win+E` opens File Explorer there.
  - The listener closes while an update or the installer replaces the program, and starts again afterwards.
- **Show a file in its folder:** `cajonera --select <path>` opens the folder that holds the file, with the file selected and in view, on the three platforms. The option can be repeated; files of one folder are selected together and at most 16 folders open. The path can be relative or a local `file://` URI, and the file itself is never opened or run.
  - An open Cajonera takes the request: it goes to the tab that already shows the folder, in whichever window has it, or opens a tab in the window used last, and comes to the front. On Wayland it only takes the focus when the program that asks passes an activation token; otherwise the desktop decides.
  - Filters and the search of that tab are cleared. A hidden file turns hidden files on. A file that no longer exists shows its folder and a message.
  - Any other launch still opens a window of its own.
- **"Show in folder" from other programs (Linux):** Cajonera answers `org.freedesktop.FileManager1` (`ShowItems`, `ShowFolders` and `ShowItemProperties`) on the session bus, only after the user chooses it. Setting Cajonera as the default file manager in Settings says so in its confirmation and turns it on; restoring the previous one turns it off, and a separate switch changes it alone. It never takes the service from a file manager that is running: Settings then says that Cajonera will answer once that program closes. Details are in [platform-linux.md](platform-linux.md).

### 11.7 File picker mode (`--pick`) and optional Linux portal integration

- CLI: `cajonera --pick file|files|dir|save --out <path> [initial_dir_or_file]`.
- Opens a dedicated picker window that uses the settings in `config.toml` but never writes them, and neither reads nor writes the saved session, recents or per-folder views. Settings and extra windows are not available from it. A bottom confirmation bar shows **Open / Save / Choose** and **Cancel**, plus a file name input in `save` mode.
- `--out` is emptied before the window opens; wrong arguments or an unwritable `--out` exit with code 2.
- Confirming writes the selected absolute path(s) one per line to `--out` and exits with code 0. Cancelling (`Esc`, Cancel button, or closing the window) leaves `--out` empty and exits with code 0. A name that is not a valid line (it contains a line break) is reported instead of returned.
- An initial file opens its folder with that file selected. Folders and links to folders are entered, never returned as files.
- In `save` mode, the file name field is focused on open; navigating or searching (`Ctrl+L`, `Ctrl+F`, `Alt+Left/Right/Up`, `Ctrl+H` / `⌘⇧.`) keeps the typed name intact, clicking an existing file fills the name field, a name that belongs to a folder enters it, and saving over an existing file asks for confirmation.
- **Last folder per extension:** `<state_dir>/picker-dirs.json` records the last directory used to save each lowercase file extension. When `--pick save` receives a suggested file name without an explicit directory, it opens in the last directory remembered for that extension (if it still exists).
- **Linux `xdg-desktop-portal-termfilechooser` (optional):** when `xdg-desktop-portal-termfilechooser` is detected on Linux, **Settings → General → System integration** offers a confirmed action to generate the `cajonera-wrapper.sh` script and configure `~/.config/xdg-desktop-portal-termfilechooser/config` and `~/.config/xdg-desktop-portal/<desktop>-portals.conf` with a reversible backup. xdg-desktop-portal reads only the first configuration file it finds, so a new `<desktop>-portals.conf` starts from the one in effect and keeps its other preferences. Restart `xdg-desktop-portal` or log in again to apply the change. Nothing is modified automatically on install, and restoration preserves unrelated keys and later external changes.

**Acceptance criteria**
- Opening a `.png` launches the OS default viewer.
- "Set as default" changes `mimeapps.list` only after confirmation.
- F4 opens a terminal in the active pane's folder; from an entry's context menu it opens in that entry's folder (or parent folder for a file).
- With no terminal installed, F4 shows the error with a Settings link.
- Unplugging a browsed USB drive shows an error panel and Home is one click away.

### 11.8 Custom actions (`.action` / `.nemo_action`)

- **Storage:** `*.action` and `*.nemo_action` INI files in the user data directory (`~/.local/share/cajonera/actions/` on Linux, `%APPDATA%\cajonera\actions\` on Windows, `~/Library/Application Support/cajonera/actions/` on macOS), with display order stored in `order.txt`.
- **Keys:** `Name`, `Exec`, `Selection` (`s`/`single`, `m`/`multiple`, exact integer count, `any`/`notnone`, `none` for background menu), `Extensions` (`dir`, `nodirs`, `none`, `any`, or semicolon-separated extensions), `Mimetypes` (exact and wildcards such as `image/*`), `Dependencies` (binaries on `PATH` or paths, plus `!prog` negated checks), `Terminal` (`true`/`false`), `Group` (submenu), `Icon`, and `Active` (`true`/`false`).
- **Placeholders** in `Exec` and `Name`: `%F` (selected paths), `%U` (percent-encoded `file://` URIs), `%f` (first item name), `%e` (first item name without extension), `%P` (current folder path), `%p` (current folder name), `%%` (literal `%`).
- **Matching:** extensions compare by suffix without case, so `tar.gz` works. MIME types and extensions must match every selected item. An action with an error in its file or a missing dependency is not offered.
- **Safe execution:** `Exec` is tokenized and spawned directly via `Command` without a shell, expanding `%F` / `%U` to one argument per selected item. On Windows backslashes in `Exec` are literal and programs are also found as `.cmd` and `.bat`.
- **Explicit shells:** in `sh -c` (also `bash`, `zsh`, `dash`, `ksh`, `fish`) and PowerShell `-Command`, each value is assigned to a variable before the script and the placeholder becomes a reference to it, so a name is never read as code. In `cmd /C` values go inside double quotes. A name with `%` is only refused there when the script uses `%` too. Shells used without their command option or behind another program (`start cmd /C ...`, `wsl` without `--exec`) are refused with an explanation.
- **Other interpreters:** a placeholder inside the code of `python -c`, `perl -e`, `ruby -e`, `node -e`, `php -r`, `lua -e` or `osascript -e` is refused. After the code, as an argument, it works: `python -c "import sys; print(sys.argv[1])" %F`.
- **Scripts next to the action:** `Exec=<script.sh %F>` runs a program from the folder of the action file, as in Nemo.
- **Terminal:** `Terminal=true` uses the terminal of the settings. macOS falls back to Terminal.app. On Windows it works with Windows Terminal and Alacritty; other terminals, shell scripts and batch files open in a new console, which Windows shows in the default terminal. The window closes when the command ends.
- **Live filtering and errors:** dependencies are checked every time a menu opens. Actions are never shown in Trash, Home, Bookmarks, tag views or virtual locations without a backing local folder. An error toast reports the exit code and the first line of stderr, or why the command did not start.
- **Files:** changing an action in Settings only rewrites the keys that changed; comments, translated names and unknown keys stay. Files edited by hand are read again when the Actions section opens or with **Reload**. In portable mode the folder is `data/actions`.
- **Icons:** `Icon` accepts freedesktop names and shows the closest of the app's own icons (terminal, image, archive, code, folder...); a name with nothing alike shows none.
- **KDE/KIO Service Menus (Linux):** discovers `*.desktop` files with `Type=Service` from `$XDG_DATA_HOME/kio/servicemenus`, `$XDG_DATA_DIRS/kio/servicemenus`, and the legacy KDE 5 `kservices5/ServiceMenus` directories (higher-priority directories shadow lower-priority files of the same name, including `Hidden=true` / `NoDisplay=true`). Supports `MimeType`, `X-KDE-ServiceTypes` / `ServiceTypes`, `ExcludeMimeTypes`, KDE pseudo-MIME types (`all/all`, `all/allfiles`), `Actions`, `[Desktop Action ...]` blocks, localized `Name` and `X-KDE-Submenu`, `Icon`, `Terminal`, `TryExec`, URL count rules (`X-KDE-RequiredNumberOfUrls`, `X-KDE-MinNumberOfUrls`, `X-KDE-MaxNumberOfUrls`), and freedesktop/KDE `Exec` placeholders (`%f`, `%F`, `%u`, `%U`, `%d`, `%D`, `%n`, `%N`, `%i`, `%c`, `%k`, `%%`) under the same shell-free and explicit-shell safety guarantees. In **Settings → Actions**, KDE Service Menus appear with a `KDE` badge and can be enabled, disabled (persisted in `disabled-kde.txt` without modifying system `.desktop` files) and reordered alongside user actions.
- **Context menu & Settings:** Applicable actions (and `Group` / `X-KDE-Submenu` submenus) appear in file and empty-folder context menus directly above **Properties**. **Settings → Actions** lists, toggles, reorders, creates (blank or from template), edits and deletes user actions with a live command preview and syntax/dependency warnings.

### 11.9 Choosing folders and images inside Cajonera

- Cajonera never opens the system's file dialog. **Extract To…**, the folders of **Settings → General** (startup and new tabs), **Disk Usage**, **Duplicates**, **Change icon…** and the background image all open a Cajonera window with its sidebar, tabs and search, and a bar at the bottom with what would be chosen.
- For a folder it is the only one selected, or the one on screen, and the bar has **New Folder**. For an image, only folders, links and images that can be used are listed; it is the only one selected, and double-click or `Enter` chooses it. Nothing is launched from that window.
- The window stays above the one that asked, Settings included, and closes with it. `Escape` or **Cancel** changes nothing. It is not part of the saved session.

---

## 12. Accessibility

- **Keyboard-only:** every v1 feature is reachable from the keyboard; no action requires a mouse.
- **Focus:** always visible (2 px accent ring + label), never trapped except in modal dialogs (Escape always exits), and returned to the invoking item when a dialog closes. `F6` cycles regions; `Tab` follows logical order.
- **Semantics:** file views expose list/grid roles with item names and counts; path bar segments are buttons; tabs, panes, dialogs, checkboxes, and menu items have roles and names; icons have text alternatives (`<type> <name>`); progress and status have live-region roles.
- **Announcements:** navigation ("Files in /home/user/Documents"), selection count, operation start/finish/failure, search result counts.
- **Visual:** WCAG AA contrast in both themes; no meaning conveyed by color alone (icons + text for cut, hidden, error); focus ring distinct from selection; reduced-motion preference respected; system scale factor respected.
- **Dialogs:** destructive dialogs focus the safe action (Cancel) by default; the destructive button is labeled with the verb ("Delete permanently", not "OK").
- **Errors:** announced and readable, not only toasts.

**Acceptance criteria**
- Create, rename, copy, move, trash, restore, search, change view, and split a pane using only the keyboard.
- Screen-reader snapshot of the file list exposes the folder path, item count, and selected item names.
- Every dialog can be dismissed with Escape and returns focus.
- Contrast checks pass AA for text and icons in dark and light themes.

---

## 13. Out of scope for v1

Explicitly **not** in v1:

- Additional remote connections: FTP, MTP phones and cloud drives. Existing system mounts are listed in Network (§1.1).
- Changing an existing archive. Reading, extracting and creating archives is §4.23.
- Content search (grep) and indexed search services.
- Tags, labels, ratings, comments, color labels.
- Batch rename.
- Custom actions, plugins, scripting.
- Built-in text editor or document viewer beyond the preview panel.
- Privileged/admin mode and permission editing.
- Creating symlinks or hardlinks from the UI.
- Pause/resume of jobs and resuming interrupted copies.
- In-app keymap editor (config-file overrides only) and Vim keymap preset.
- Rich previews (paged PDF, office, archives).
- Drag out of the Trash.
- Mobile and web targets.
- Following the system UI language automatically (English is the default; the other languages are selectable).

**Later list (ordered by expected value):** Vim keymap preset + in-app shortcut editor, batch rename, content search, tags, resume of interrupted copies, creation of links, PDF/office previews, MTP devices.

---

## Pending tasks

User-requested follow-ups, outside the normative specification above:

- [ ] Review the Properties dialog on Plasma. Rune runtime tests cover the context menu, keyboard shortcut, metadata viewport, Copy Path and dismissal at two window sizes.
- [x] Validate Cajonera on native Windows.
- [x] Additional remote connections: establish SFTP connections on Linux and Windows. macOS is pending, and the Windows side still needs a check against a real server with SSHFS-Win installed. Existing system mounts are listed in Network (§1.1).
- [ ] Custom themes: support user-defined color palettes/theme files and a developer/terminal-style theme preset alongside Dark, Light and System.
- [x] KDE Connect integration: optional integration with KDE Connect (e.g. a "Send via KDE Connect" context-menu action via `kdeconnect-cli` / D-Bus, and paired-device file access over SFTP) without adding mandatory Qt/KDE runtime dependencies.

---

## Parked branches

Prototypes implemented and kept on local branches/worktrees for possible future reuse, not merged into `main`:

- **`feat/workspaces`** (virtual project collections): reference-only named collections (`[[workspaces]]` in `config.toml`) grouping arbitrary folders and files from any local path or mounted drive, with a sidebar section, context-menu/drag-and-drop pinning, unified pane view with off-thread metadata probing, missing-target handling, Dark/Light theme support, EN/ES localization, and headless `workspaces` / `workspaces-light` scenes. Discarded for now; worktree preserved locally.
