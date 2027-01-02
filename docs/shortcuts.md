# Cajonera v1 — Default Keymap

**Scope:** the complete default keyboard and mouse bindings for Cajonera v1, by context.
**Platform:** Linux/KDE first, Windows second. `mod` = **Ctrl** on both (no Cmd handling in v1).
**Chord syntax:** `mod+shift+t`, `alt+left`, `f2` (used in `[keymap.override]`, see §1).

Related: `docs/features.md` (behavior), `docs/i18n.md` (action names are catalog keys such as `ops.new_folder`).

---

## 0. Implementation status (2026-12-29)

The tables below are the **v1 target keymap**. What is actually wired in the app today:

**Implemented**

- `Ctrl+N` (`⌘N` on macOS) opens the active location in a new window. To move a tab, focus it, press `Menu` or `Shift+F10` and choose **Move Tab to New Window**.
- Drag a tab to reorder it or move the active tab with `Ctrl+Shift+PageUp` / `Ctrl+Shift+PageDown`. With a tab focused, `Menu` or `Shift+F10` opens its menu. Settings → Shortcuts lets you reassign both moves.
- Global: `Ctrl+B` sidebar, `Ctrl+T` new tab, `Ctrl+W` close tab, `Ctrl+Alt+W` reopen closed tab, `Ctrl+L` edit location, `Ctrl+F` focus search, `Ctrl+Shift+F` recursive search scope, `Ctrl+P` PC-wide quick search, `Ctrl+J` command palette, `Ctrl+H` hidden files, `F4` terminal, `Ctrl+Tab` / `Ctrl+Shift+Tab` next/previous tab, `Ctrl+1`…`Ctrl+8` tab N, `Ctrl+9` last tab, `Alt+Left` / `Alt+Right` / `Alt+Up` back/forward/up, `F5` / `Ctrl+R` reload, `Alt+Home` home folder, `Alt+Shift+Home` home page, `F1` shortcuts, `Ctrl+,` settings, `F3` split, `Shift+F3` orientation, `F11` preview, `Alt+1`…`Alt+4` focus pane, `Alt+Shift+Right` / `Alt+Shift+Down` split right/down, `Alt+Shift+W` close pane, `Alt+Shift+U` / `V` / `H` / `T` / `C` single, dual vertical, dual horizontal, three-pane and quad layouts.
- `Escape`: closes the topmost transient UI in this order: task center, context menu, dialog, toolbar overflow, breadcrumb overflow, path edit, search query; otherwise it releases focus.
- Path field: `Enter` navigates, `Escape` cancels, `Backspace` edits.
- **Ctrl+Shift+L** opens the Filter menu for the active file pane. Use **Ctrl+H** to include hidden entries in the listing before filtering by the hidden attribute.
- Search field: typing filters the current listing (with subfolders enabled it also relaunches the recursive search per change, latest wins, and activating the toggle with a typed query starts it at once), `Backspace` erases, `Enter` focuses filtered files or starts recursive search if subfolders are enabled, `Escape` clears and closes it.
- With the file view focused, type the beginning of a name to select and reveal the first match in display order. Matching ignores case and leaves the listing unchanged. After one second without typing, the next character starts a new prefix.
- File view: `↑/↓/←/→` move and select, `Ctrl+↑/↓/←/→` move focus only, `Shift+↑/↓` extend, `PageUp/PageDown`, `Home/End`, `Enter` open, `Space` quick preview, `Ctrl+Space` toggle, `Ctrl+A` select all, `Ctrl+Shift+A` deselect all, `Ctrl+C` / `Ctrl+X` / `Ctrl+V` copy/cut/paste, `F2` rename, `Delete` trash, `Shift+Delete` permanent delete, `Ctrl+Shift+N` new folder, `Ctrl+Alt+N` new file. A slow second click on the already selected name also starts rename.
- `Ctrl+Z` / `Ctrl+Shift+Z` undo/redo file operations, `Ctrl+Alt+Z` Undo History (`Escape` closes it; the undo and redo keys also work inside).
- `Ctrl+D` duplicate, `Ctrl+Shift+C` copy path, `Ctrl+Alt+B` add to the drawer (with nothing selected, focus the drawer), `Ctrl+Shift+1..5` views, `Ctrl+Shift+S` folder view menu, `Ctrl+=/-/0` icon size, `Ctrl+Shift+Delete` opens Trash for review on Windows and Linux, `Ctrl+Shift+U` opens the Disk Usage Map for the active folder.
- Mouse: click / `Ctrl`+click / `Shift`+click selection, double-click open, a slow second click on the selected name to rename, wheel scroll, rubber-band selection, mouse buttons 8/9 (Back/Forward) navigate the pane under the pointer, or the active pane outside any pane.
- Context menu (`Menu` key / `Shift+F10`): open, open in new tab, copy, cut, paste, rename, trash, delete, new folder, new file, select/deselect all, hidden files, terminal, refresh. On a focused command bar button they open its own menu instead: remove, show text, customize.
- Context menu search: typing filters the file and folder-background menus, `Ctrl+P` pins the selected entry and `Alt+↑/↓` moves a pinned one (§4.1).
- Tag panel: `Ctrl+Shift+T` (`⌘⇧T` on macOS) opens it on the selection and closes it. Typing filters, `↑/↓` move, `Enter` puts or takes off the highlighted tag or creates the one typed, `Escape` closes it and returns to the files. `Tab` goes from the field to the colors of a new tag, where the arrows, `Home` and `End` choose and `Enter` creates, and then to the switch for the names.
- Toolbar overflow menu: switch Details/List/Icons, toggle hidden files, and open/close the split.

**Not wired yet**

- `F6` region cycling, `Ctrl+Q`, `Alt+1`/`Alt+2`.
- File operations: `Ctrl+O` open with, `Alt+Enter` properties.

## 1. Configuration and policy

- The shortcut editor stores configurable bindings in `[keymap.override]` in `~/.config/cajonera/config.toml`.

  ```toml
  [keymap.override]
  "tabs.new" = "mod+t"
  "tabs.move_left" = "ctrl+shift+pageup"
  "tabs.move_right" = "ctrl+shift+pagedown"
  "ops.open_terminal" = "f4"
  "search.recursive" = "mod+shift+f"
  ```

  Action ids are the catalog keys from `docs/i18n.md`. The command bar already uses them in `[toolbar]` (`docs/features.md` §1.7).

  Values are chord strings (`mod`, `shift`, `alt`, `ctrl`, `super`, function keys `f1..f12`, `left/right/up/down`, `home/end/pageup/pagedown`, `delete`, `backspace`, `enter`, `escape`, `tab`, `space`, letters, digits, and `+`-joined modifiers). An invalid or conflicting override is ignored with a warning in the log and in Settings.
- **fixed**: not rebindable (text editing, dialog semantics, OS conventions).
- **later**: binding depends on a feature or preset that is not in v1 (Vim preset).
- The in-app shortcut editor, keymap presets, and per-context profiles are **later**.
- A shortcut never fires while a text field has focus except `Ctrl+L`, `Ctrl+F`, `Ctrl+Shift+F`, `Ctrl+J`, `Ctrl+Q` and `Escape`; typing always wins.
- A chord the user assigned wins over the default of any other action, so a default added in a later version never takes it.
- If two actions are bound to the same chord, the more specific context wins (dialog > search > file view > global), and a conflict warning is logged.

---

## 2. Global / window

| Action | Default | Alternative | Vim-style (later preset) | Rebindable | Notes |
|---|---|---|---|---|---|
| New window | `Ctrl+N` | — | — | v1 | Opens at the active pane's location. |
| Quit Cajonera | `Ctrl+Q` | — | `:q` | v1 | Asks before quitting with running jobs. `Alt+F4` is the OS window close. |
| Settings | `Ctrl+,` | — | — | v1 | Opens the Settings dialog. |
| Keyboard shortcuts help | `F1` | — | — | v1 | Overlay listing all bindings; `/` filters. |
| Focus location bar | `Ctrl+L` | — | `:` | v1 | Selects the full path. Up/Down highlight a suggestion. Right at the end completes it and Enter navigates. |
| Back | `Alt+Left` | mouse button 8 | `h` | v1 | Per pane. |
| Forward | `Alt+Right` | mouse button 9 | `l` | v1 | Per pane. |
| Up | `Alt+Up` | `Backspace` (outside text fields) | `-` | v1 | `Backspace` is an alternative only in the file view. |
| Home folder | `Alt+Home` | — | `~` | v1 | |
| Home page | `Alt+Shift+Home` | — | — | v1 | In the active pane. |
| Reload | `F5` | `Ctrl+R` | — | v1 | Rescans the pane. |
| Search in folder | `Ctrl+F` | — | `/` | v1 | Opens the search bar. |
| Search incl. subfolders | `Ctrl+Shift+F` | — | — | v1 | Opens search with recursion on; toggles scope when the search bar is open. |
| Search across PC | `Ctrl+P` | — | — | v1 | Opens the PC-wide indexed quick-search overlay (`↑/↓`, `Tab` filter, `Enter` open, `Ctrl+Enter` new tab, `Shift+Enter` reveal folder, `Ctrl+R` re-index). |
| Command palette | `Ctrl+J` | — | — | v1 | Finds and runs any action by its name (§2.1). |
| Toggle hidden files | `Ctrl+H` | — | — | v1 | All panes. |
| Toggle sidebar | `Ctrl+B` | — | — | v1 | |
| Toggle split view | `F3` | — | — | v1 | Closes the inactive pane when split is active. |
| Toggle split orientation | `Shift+F3` | — | — | v1 | Only while split. |
| Focus first pane | `Alt+1` | click pane | `Ctrl+W h` | v1 | |
| Focus second pane | `Alt+2` | click pane | `Ctrl+W l` | v1 | |
| Toggle preview panel | `F11` | — | — | v1 | |
| Open terminal here | `F4` | — | — | v1 | Uses the configured terminal (§11.5 of features). |
| Cycle focus regions | `F6` | `Shift+F6` (reverse) | — | v1 | Path bar → sidebar → view → second pane → status. |
| Dismiss / close transient UI | `Escape` | — | — | fixed | Closes the topmost transient UI (menu, then search, then clears selection). |

### 2.1 Command palette

| Action | Default | Alternative | Vim-style (later preset) | Rebindable | Notes |
|---|---|---|---|---|---|
| Filter | typing | — | — | fixed | |
| Previous / next action | `↑` / `↓` | `Shift+Tab` / `Tab` | — | fixed | Wraps around and skips unavailable actions. |
| First / last action | `Home` / `End` | — | — | fixed | `PageUp` / `PageDown` move eight actions. |
| Run the selected action | `Enter` | click | — | fixed | Destructive actions still ask. |
| Close | `Esc` | `Ctrl+J`, click outside | — | fixed | The focus returns to where it was. |

## 3. Tabs

| Action | Default | Alternative | Vim-style (later preset) | Rebindable | Notes |
|---|---|---|---|---|---|
| New tab | `Ctrl+T` | `+` button | `t` | v1 | Opens the home page, or what Settings → General says. |
| Close tab | `Ctrl+W` | middle-click tab | `q` | v1 | The last tab closes its split panel. In the only panel it opens the home folder. |
| Next tab | `Ctrl+Tab` | `Ctrl+PageDown` | `J` | v1 | Wheel over the tab bar scrolls the strip, it does not switch tabs. |
| Previous tab | `Ctrl+Shift+Tab` | `Ctrl+PageUp` | `K` | v1 | |
| Go to tab 1–8 | `Ctrl+1` … `Ctrl+8` | clicking | `1`…`8` | v1 | |
| Go to last tab | `Ctrl+9` | clicking | `9` | v1 | |
| Move tab left | `Ctrl+Shift+PageUp` | drag or tab menu | — | v1 | Moves the active tab one position toward the start. |
| Move tab right | `Ctrl+Shift+PageDown` | drag or tab menu | — | v1 | Moves the active tab one position toward the end. |
| Reopen closed tab | `Ctrl+Alt+W` | context menu | `u` | v1 | Restores the tab in its original panel when available (up to 20 per window). |

## 4. File view (Details / List / Icons)

| Action | Default | Alternative | Vim-style (later preset) | Rebindable | Notes |
|---|---|---|---|---|---|
| Open | `Enter` | double-click | `Enter` / `o` | fixed | Folders navigate; files open with the default app. |
| Show or hide the contents of a folder | `→` / `←` | arrow before the folder | — | fixed | Details only. `→` on an open folder goes to its first entry; `←` inside one goes back to it. |
| Open in new tab | `Ctrl+Enter` | middle-click folder | `O` | v1 | Folders only. |
| Open with… | `Ctrl+O` | context menu | — | v1 | Single file. |
| Properties | `Alt+Enter` | context menu | `gp` | v1 | |
| Rename | `F2` | context menu, slow second click on the selected name | `r` | v1 | Several items open Batch Rename. The second click waits more than 500 ms and is ignored in single-click mode. |
| Move to Trash | `Delete` | context menu | `dd` | v1 | |
| Delete permanently | `Shift+Delete` | context menu | `D` | v1 | Always confirms. |
| Copy | `Ctrl+C` | context menu | `yy` | v1 | |
| Cut | `Ctrl+X` | context menu | `x` | v1 | |
| Paste | `Ctrl+V` | context menu | `p` | v1 | Into the current directory. |
| Duplicate | `Ctrl+D` | context menu | — | v1 | |
| Add to drawer | `Ctrl+Alt+B` | context menu, drag to the bottom | — | v1 | With nothing selected, focuses the drawer. |
| Tag the selection | `Ctrl+Shift+T` | status bar, command palette | — | v1 | Opens the tag panel. With nothing selected, or where nothing takes tags, it says so. |
| New folder | `Ctrl+Shift+N` | context menu | `:mkdir` | v1 | Inline editor. |
| New file | `Ctrl+Alt+N` | context menu | `:touch` | v1 | Inline editor, 0 bytes. |
| Select all | `Ctrl+A` | — | `V` | fixed | In a text field it selects text instead. |
| Deselect all | `Ctrl+Shift+A` | `Escape` (when nothing else to dismiss) | `Esc` | v1 | |
| Toggle selection (focused) | `Ctrl+Space` | — | `v` | v1 | |
| Quick preview | `Space` | — | — | v1 | A single selected file. Space or Escape closes the preview. |
| Extend selection | `Shift+↑/↓/←/→` | `Shift+click` | `V` + motions | fixed | Range from anchor. |
| Move focus (and select) | `↑/↓/←/→` | — | `h/j/k/l` | fixed | Grid: arrows move in 2D. |
| Move focus without selecting | `Ctrl+↑/↓/←/→` | — | — | fixed | Focus outline moves; selection is unchanged. |
| Page up / down | `PageUp` / `PageDown` | — | `Ctrl+U` / `Ctrl+D` | fixed | The Vim preset will resolve conflicts with v1 globals when it is specified. |
| First / last item | `Home` / `End` | `Ctrl+Home` / `Ctrl+End` | `gg` / `G` | fixed | |
| Type-ahead jump | any printable key | — | — | fixed | Selects the next item starting with the typed prefix (1 s window). Repeating a letter goes through its matches; a plain letter also finds accented names. |
| Larger icons or photos | `Ctrl+=` | `Ctrl++`, `Ctrl+wheel ↑` | `+` | v1 | Icons and Photos views. |
| Smaller icons or photos | `Ctrl+-` | `Ctrl+wheel ↓` | `-` | v1 | Icons and Photos views. |
| Zoom Quick Look | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | `Ctrl+wheel` | — | v1 | While Quick Look is open, instead of the icons. |
| Reset icon size | `Ctrl+0` | — | — | v1 | Back to the Settings default, or to the saved size in a folder with its own view. |
| Undo | `Ctrl+Z` | toast "Undo" | `u` | v1 | 20-entry session history. In a text field it undoes typing. |
| Redo | `Ctrl+Shift+Z` | — | `Ctrl+R` | v1 | |
| Undo History | `Ctrl+Alt+Z` | toolbar overflow menu | — | v1 | Lists what undo and redo would do. |
| Copy paths | `Ctrl+Shift+C` | context menu | `Y` | v1 | Newline-separated absolute paths; current folder when empty. |
| Copy path as… | — | context menu, command palette | — | v1 | Name, quoted, relative, URI, network or WSL path (`docs/features.md` §4.17). |
| View: Details | `Ctrl+Shift+1` | toolbar | — | v1 | |
| View: List | `Ctrl+Shift+2` | toolbar | — | v1 | |
| View: Icons | `Ctrl+Shift+3` | toolbar | — | v1 | |
| View: Columns | `Ctrl+Shift+4` | toolbar | — | v1 | `←` goes to the parent folder and `→` enters the selected folder. |
| View: Photos | `Ctrl+Shift+5` | toolbar | — | v1 | |
| Filter menu | `Ctrl+Shift+L` | command bar | — | v1 | Type, date, size, extension, attributes, tags and saved filters. |
| Folder view menu | `Ctrl+Shift+S` | context menu, overflow menu, status bar | — | v1 | Save the view for this folder, apply it to the ones inside or go back to the normal one. |
| Disk Usage Map | `Ctrl+Shift+U` | folder and drive context menus, Free Up Space | — | v1 | Maps the active folder. Inside: `↑/↓` select, `Enter` opens, `Backspace` goes up, `Delete` moves to the Trash. |
| Sort by column | not bound | header click | — | later | Clicking a column header sorts in v1; a keyboard sort menu is later. |

> Notes for the Vim preset column: it is a **proposal for a later preset**, not part of v1. The final preset will be specified when it is scheduled.

### 4.1 Context menu

| Action | Default | Alternative | Vim-style (later preset) | Rebindable | Notes |
|---|---|---|---|---|---|
| Filter | any printable key | — | — | fixed | File and folder-background menus, which have a search field. Other menus jump to the next entry starting with the letter. |
| Previous / next entry | `↑` / `↓` | `Shift+Tab` / `Tab` | — | fixed | Wraps around and skips disabled entries. |
| First / last entry | `Home` / `End` | — | — | fixed | `PageUp` / `PageDown` move eight entries. |
| Run the selected entry | `Enter` | click | — | fixed | |
| Clear the text, then close | `Esc` | click outside | — | fixed | |
| Pin / unpin | `Ctrl+P` | star at the end of the row | — | fixed | |
| Move a pinned entry | `Alt+↑` / `Alt+↓` | — | — | fixed | With no text typed. |

## 5. Split panes

| Action | Default | Alternative | Vim-style (later preset) | Rebindable | Notes |
|---|---|---|---|---|---|
| Toggle split | `F3` | toolbar | `Ctrl+W v` | v1 | Vertical split by default. |
| Toggle orientation | `Shift+F3` | view menu | `Ctrl+W s` | v1 | Horizontal ↔ vertical. |
| Focus first pane | `Alt+1` | click | `Ctrl+W h` | v1 | |
| Focus second pane | `Alt+2` | click | `Ctrl+W l` | v1 | |
| Split right / down | `Alt+Shift+Right` / `Alt+Shift+Down` | Layouts popover | — | v1 | Up to four panes. |
| Close pane | `Alt+Shift+W` | Layouts popover | — | v1 | |
| Layout presets | `Alt+Shift+U` / `V` / `H` / `T` / `C` | Layouts popover | — | v1 | Single, dual vertical, dual horizontal, three panes, quad. |
| Resize divider | `←/→` (or `↑/↓`) when divider focused | drag | `Ctrl+W =` | fixed | F6 reaches the divider; arrows resize, double-click resets 50/50. |

## 6. Search bar and results

| Action | Default | Alternative | Vim-style (later preset) | Rebindable | Notes |
|---|---|---|---|---|---|
| Open search | `Ctrl+F` | toolbar | `/` | v1 | |
| Toggle subfolders | `Ctrl+Shift+F` | scope checkbox | — | v1 | |
| Move results ↔ field | `↑` / `↓` | `Tab` | `j`/`k` | fixed | Down from the field enters results. |
| Open result | `Enter` | double-click | `Enter` | fixed | Navigates to the containing folder and selects it. |
| Open result folder in new tab | `Ctrl+Enter` | middle-click | `O` | v1 | |
| Stop scanning | Stop button | — | — | fixed | Keeps the results visible. `Esc` closes the search instead. |
| Close search | `Esc` | clear button | `Esc` | fixed | Cancels a running scan and restores the previous view and selection. |
| Select all results | `Ctrl+A` | — | `V` | fixed | Only when the results list has focus. |

## 7. Dialogs

| Action | Default | Alternative | Vim-style (later preset) | Rebindable | Notes |
|---|---|---|---|---|---|
| Activate default button | `Enter` | — | — | fixed | |
| Cancel / close | `Esc` | close button | `q` | fixed | |
| Move focus | `Tab` / `Shift+Tab` | arrows in button groups | — | fixed | |
| Toggle checkbox | `Space` | click | — | fixed | |
| Conflict: Replace | `Alt+R` | click | — | fixed | Dialog only. |
| Conflict: Skip | `Alt+S` | click | — | fixed | Default focus. |
| Conflict: Keep both | `Alt+K` | click | — | fixed | |
| Conflict: Merge | `Alt+M` | click | — | fixed | Both sides are folders. |
| Conflict: Apply to all | `Alt+A` | click checkbox | — | fixed | |
| Conflict: Cancel job | `Alt+C` | `Esc` | — | fixed | |
| Permanent delete: confirm | `Alt+D` | click | — | fixed | Default focus is Cancel. |
| Permanent delete: cancel | `Alt+C` / `Esc` | click | — | fixed | |
| Empty trash: confirm | `Alt+E` | click | — | fixed | Default focus is Cancel. |
| Properties: move between sections | `↑` / `↓` | sidebar | — | fixed | With focus in the Properties sidebar. |
| Properties: copy value | `Ctrl+C` | context menu | — | fixed | Copies the selected field text. |
| Rename: commit | `Enter` | click outside | — | fixed | |
| Rename: cancel | `Esc` | — | — | fixed | |
| Path bar: navigate | `Enter` | — | — | fixed | |
| Path bar: cancel | `Esc` | — | — | fixed | Returns to breadcrumbs. |
| Path bar: completion | `Tab` / `↓` | — | — | fixed | |

## 8. Home page

| Action | Default | Alternative | Vim-style (later preset) | Rebindable | Notes |
|---|---|---|---|---|---|
| Focus the search field | `Ctrl+F` | `Ctrl+Shift+F` | `/` | v1 | |
| Choose a result | `↑` / `↓` | — | — | fixed | While the field has text. |
| Open the result | `Enter` | click | — | fixed | |
| Complete a folder | `→` | — | — | fixed | At the end of the text. |
| Clear the text | `Esc` | clear button | — | fixed | |
| Move between items | arrows | `Tab` | — | fixed | |
| Open an item | `Enter` / `Space` | click | — | fixed | |
| Open in a new tab | `Ctrl`+click | middle click | — | fixed | Also in the context menu. |
| Move a pin | `Ctrl+←` / `Ctrl+→` | drag | — | fixed | |
| Unpin | `Delete` | context menu | — | fixed | Never deletes the file. |

Paste, new file, new folder and terminal need a folder: on the home page their shortcuts only say so.

## 9. Trash view

| Action | Default | Alternative | Vim-style (later preset) | Rebindable | Notes |
|---|---|---|---|---|---|
| Restore selected | `Enter` | context menu | `r` | v1 | To the original location (§4.10). |
| Delete permanently | `Delete` | context menu | `D` | v1 | Confirmation required. |
| Empty Trash | `Ctrl+Shift+Delete` | toolbar button | `:empty` | v1 | Confirmation required. |
| Select all | `Ctrl+A` | — | `V` | fixed | Copy and cut are disabled in the Trash view. |

## 10. Mouse gestures

| Gesture | Where | Action |
|---|---|---|
| Single click | entry | Select it and set the anchor. |
| `Ctrl`+click | entry | Toggle selection. |
| `Shift`+click | entry | Extend selection from the anchor. |
| Slow second click | selected name | Rename, when the click is more than 500 ms after the one that selected it. |
| Double click | entry | Open (folder) / open with default app (file). |
| Middle click | folder | Open in a new tab. |
| Middle click | file | Open with the default app. |
| Middle click | tab | Close the tab. |
| Middle click | sidebar place / favorite / device | Open in a new tab. |
| Middle click | path bar segment, also in its `…` menu | Open in a new tab of the same panel. |
| `Ctrl`+click | sidebar place / favorite / device | Open in a new tab. |
| Right click | entry | Context menu (selects the item first if not selected). |
| Right click | empty area | Background context menu (New folder/file, Paste, Select all, Open terminal…, Properties of folder, Set default view). |
| Right click | command bar | **Customize Toolbar…**; on a button, also **Remove from Toolbar** and **Show Text**. |
| Right click | column header | Column menu (sort, show/hide columns — later). |
| Click column header | header | Sort by that column; click again toggles direction. |
| Drag column edge | header | Resize column. |
| Drag divider | split / sidebar / preview | Resize; double-click resets. |
| Drag selection | entry → folder/sidebar favorite/cascade panel | Move by default (copy-verify-remove across mounts); `Ctrl`/`Cmd` = copy. |
| Drag on empty space | Any view; in List and Details also an unselected row outside its icon and name | Rubber-band selection; `Ctrl` adds. |
| Wheel | view | Scroll vertically. |
| `Shift`+wheel | view | Scroll horizontally. |
| `Ctrl`+wheel | Icons and Photos views | Zoom the icons or photos of the pane under the pointer. |
| `Ctrl`+wheel | Quick Look | Zoom the text or picture; the picture, around the pointer. |
| Drag | zoomed picture in Quick Look | Moves around the picture. |
| Drag, double click, triple click | text in Quick Look | Selects text, a word or a line; `Ctrl+A` selects all and `Ctrl+C` copies. |
| Mouse buttons 8 / 9 | anywhere | Back / Forward. |
| Hover | truncated name | Tooltip with the full name. |
| Hover on folder during drag | folder row / cascade panel | Opens a cascade panel of its subfolders after ~75 ms (spring-loaded); dropping there moves (`Ctrl`/`Cmd` copies) into it. |
| Drag tab | strip / panel edge / sidebar section / another window / desktop | Reorder, split-dock with guides, pin its folder, transfer across windows, or release outside to open a new window (`Ctrl`/`⌘` copies). |
| Drag path segment | path bar or its `…` menu → sidebar section / Home page | Pins its folder there. It never moves or copies it. |
| Hover on tab during a file drag | inactive tab | Activates the tab after 600 ms and the drag goes on. Leaving, releasing or `Esc` before that cancels it; releasing on a tab moves nothing. |
| Hover on collapsed sidebar section during a drag | pinned folders / Tags | Opens the section after 600 ms. It collapses again when the drag ends, unless a folder was pinned in it. |

## 11. Reserved and unbound

- Reserved for later features: `F7`–`F10`, `F12`, `Alt+3`–`Alt+9`.
- `F11` is the preview panel (not fullscreen); fullscreen is later.
- `Alt+F4` closes the window (OS convention, not app-defined).
- Text editing keys (`Home`, `End`, `Ctrl+←`, `Ctrl+Backspace`, select-all in fields, etc.) are fixed platform conventions and are never overridden by file-view bindings while a text field has focus.

## 12. Proposed Vim-style preset (later, not v1)

For planning only: `j/k` move, `h/l` back/forward, `Enter` open, `gg/G` first/last, `v` toggle selection, `V` select all, `y` copy, `x` cut, `p` paste, `dd` trash, `D` permanent delete, `r` rename, `/` search, `n/N` next/prev result (once result stepping exists), `t` new tab, `q` close tab, `J/K` next/prev tab, `1..9` tabs, `Ctrl+W h/l` pane focus, `u` undo, `Y` copy paths, `:` command palette. The preset will be reviewed against the default map before implementation.

## Experimental macOS shortcuts

Rune uses Command for the primary modifier on macOS. With the file list
focused, Command-Up opens the parent, Command-Down or Command-O opens the
selection, Command-I opens properties and Command-R reveals the cursor item
in Finder. Command-Delete (backspace) moves the selection to Trash.
Shift-Command-Period toggles hidden files. Command-H is reserved for macOS.
Command-P opens the search across the PC and Command-J the command palette.
F4 uses Terminal when no terminal override is configured. The Trash sidebar
entry opens the system Trash in Finder, where items can be put back.
