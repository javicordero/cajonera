# Cajonera Design System & UX Specification

**Version:** 1.0 (v1) · **Status:** normative for implementation
**Applies to:** Cajonera desktop app, Rust + Rune (Anomaly), Linux/KDE Plasma + Wayland first, Windows development builds.
**Design owner:** visual/UX design swarm · **Implementers:** Rune view agents.

This document is the single source of truth for Cajonera's visual language, layout metrics, design tokens and component states in v1. Every number here is a contract: if a value is missing, implementers should use the nearest token in the scale rather than inventing one, and flag it back to design.

Units are **logical pixels at 96 DPI, scale factor 1x**, unless stated otherwise. Hex colors are sRGB. `#RRGGBBAA` means alpha in the last byte. Token names are written as `category.name` (for example `color.surface.hover`); in Rust they become constants (for example `COLOR_SURFACE_HOVER`).

---

## Desktop layout refinements

- Hovering a view button opens its spacing slider. Icons and Photos also have a 16–256 px size slider, which the zoom keys and `Ctrl+wheel` move too. Changing a value activates that view. List and Columns share row height.
- Hovering the toolbar Layouts button opens the layouts popover to pick any split, preset or saved layout; selecting Split right, Split down or a preset both applies it and marks it as the button's persisted default action (updating the button icon). Clicking the button directly applies that marked default. Split panes show a dedicated close button (`×`) at the trailing edge of each pane's toolbar instead of inside the layouts popover.
- Only tabs with repeated names show a second line. Use the shortest distinguishing parent suffix and number identical paths.
- Single-panel windows integrate their tab strip into the titlebar; split layouts show a slim window titlebar and give each panel its own independent tab strip. Dragging a tab shows a preview with a move/copy hint, a 2px accent line in tab strips, and floating dock guides with a 50% accent shade over panel edges and outer workspace edges (plus a center target on other panels to move or Ctrl-copy the tab there). Keep tabs in place until release.
- In the standard grid, the folder and file headers toggle their groups. Folded groups retain their counts. A header stays pinned while its group scrolls; the tiles that pass under it are masked, not covered with a fill, so it also reads well on translucent windows. Properties offers independent color and badge choices for folders.
- The location bar keeps the clickable path and free space on one surface. Click the free space or press Ctrl+L to edit. Hovering keeps keyboard focus unchanged.
- Light uses the white surface palette shared with Light Rose, paired with the purple (`#5542BA`) accent by default or the user's custom accent. Light Rose preserves the raspberry (`#D70082`) accent preset. Light Rose and Dark Legacy each store an independent accent override. Dark Legacy shares the Dark base colors.

These values supersede the corresponding v1 examples below.

- Section icons inherit the sidebar accent, then the theme accent, unless a section has its own color. Use the same rule in both editors.
- Leave a 2px visual gap between selected rows while preserving the full hit area. View buttons show a temporary hover tint.
- Folder properties use the settings layout, cards and footer. Empty bookmarks center the first action in the content pane.
- Favorites offers both outline and filled stars. Menu checks and action icons share a 15px column. Selected files use a soft tint and an inset outline. The grid leaves 6px between the icon and its label.
- Dark is the default theme. The active tab shares its background with the navigation and command bars, which are 46px and 42px high. Keep the grouping button in place and disable it outside Icons view.
- Normal sidebar rows are 32px tall with 12px between groups. Compact rows remain 22px. Section titles preserve their original case and use 12/16 medium secondary text. The current location uses an outlined accent icon and a slim marker on the normal sidebar surface.
- Context menus and overflow menus retain 28px rows independently of the sidebar. The status bar is 30px tall.
- Body emphasis uses 13/18 semibold (600). Selected grid labels use 12/16 medium (500). The active tab has 7px curved feet on both sides.
- Sidebar selection and grid navigation update immediately. Drag the sidebar divider to set a width between 176 and 480 logical pixels. The icons-only rail stays fixed. Keep the label weight stable. Show the search scope and view mode through icon color alone. The search field owns a single outer focus ring. Toolbar controls use color feedback without scaling.

## Contents

1. Identity: the Cajonera metaphor, personality, principles
2. Window anatomy: wireframes for every v1 surface
3. Layout metrics: exact sizes for every region and view
4. Design tokens: color, type, spacing, radii, elevation, motion
5. Component inventory: states and specs
6. Iconography
7. Interaction and motion
8. App icon
9. Accessibility
10. KDE Plasma / Wayland notes
11. Do / avoid
12. Rune implementation map
13. v1 scope and open decisions

---

# 1. Identity

## 1.1 The name

**Cajonera** is Spanish for *chest of drawers*. The metaphor is the identity, but it must stay quiet:

- A chest is **many small containers organized as one piece of furniture**. Cajonera is many locations, tabs and panes organized as one calm window.
- A drawer is **pulled out to reveal exactly what is inside**. Content opens *in place* (preview panel, task popover, quick look) instead of forcing a navigation away.
- Every drawer has **one handle**. Every region of the UI has one primary affordance; competing controls are avoided.
- A well-made chest is **quiet hardware**: neutral body, one beautiful accent, no ornament. The files are the content; the app is the furniture.
- A drawer that is **open** is visibly open. Active tabs, panes and panels get one clear cue (a 2px accent line), never a 3D bevel.

**What the metaphor does not mean:** no wood textures, no brass gradients, no fake handles, no skeuomorphism. Cajonera is furniture-grade software, not a furniture replica.

**One exception: the drawer** (features 4.19). It is drawn as an open drawer, with side walls, a shaded back and a front with a handle, because it is where things are put in and taken out. It stays flat and uses only theme colors, and its handle is real: a drag takes everything out. No other region copies this look.

## 1.2 Personality

Cajonera is **calm, precise and quietly warm**: the tool of someone who keeps their desk in order without making a display of it.

- **Confident, not loud.** Generous alignment, restrained color, no decoration that does not carry meaning.
- **Native, not generic.** It feels at home on KDE and still has its own look.
- **Fast and honest.** Progress is visible, errors are specific, nothing pretends to have happened.
- **Warm through language, not costume.** The Spanish name and careful microcopy carry the personality; the pixels stay disciplined.

**Tone of voice:** sentence case, plain verbs, specific nouns. No exclamation marks, no cuteness, no jargon in user-facing errors. English is the default language; Spanish uses the same tone (`tú`, neutral, no regionalisms).

Examples:
- Empty folder: "This folder is empty." / "Esta carpeta está vacía."
- Error: "Can't open this folder. Permission denied." + path in monospace.
- Delete: "Move 3 items to Trash?" — not "Are you sure you want to do this?"

## 1.3 Design principles

1. **Content first, chrome quiet.** The file area owns the window. Chrome is 1px lines, muted labels and small icons; the only saturated color is the accent.
2. **Compact, never cramped.** Dense rows, but every row has a 28px rhythm and 10px of breathing room at the edges. Density is a deliberate token scale, not an accident.
3. **One accent, earned.** Lavender (dark) or violet (light) is for focus, selection, active state, progress and links. Danger red, warning amber, success green and info blue are only for status. Never decorate with accent.
4. **Motion explains, never entertains.** 90–240ms, no bounce in chrome, no staggered file rows. Reduced motion removes all non-essential animation.
5. **Familiar bones, own face.** The structure is recognizable as an explorer (sidebar, breadcrumb, tabs, details table, status bar). The identity is in the palette, typography, metrics, icon and the drawer cue.
6. **Fast feels calm.** No blocking spinners, no jumping selection, no layout that shifts when a directory finishes loading. Skeletons and inline progress only.
7. **Native where it matters, ours where it shows.** Native window decorations where the platform provides them, system fonts, portals and clipboard on KDE; our own layout, colors, icon and interaction model.

## 1.4 What makes Cajonera recognizable

- **Ink and white.** Lavender `#B9A5FF` on ink `#141724` in dark mode and violet `#5542BA` on white `#FFFFFF` in light mode. Settings previews changes immediately. Cancel restores the saved mode; System follows the OS.
- **1px discipline.** One hairline everywhere; no double borders, no heavy dividers, no card-on-card shadows.
- **The drawer cue.** Active tab / active pane / open drawer marked by a 2px accent line and nothing else.
- **The chrome rhythm.** 36px tab strip, 44px toolbar, 26px status bar. Compact and repeatable.
- **Typographic restraint.** One UI family, one mono family, four sizes doing most of the work.
- **The icon.** A ink-blue tile with a lavender drawer front and a dark handle notch (section 8).

---

# 2. Window anatomy

## 2.1 Main window (default 1180x760, single pane, preview shown)

Legend: `☰` sidebar toggle · `← → ↑ ⟳` back / forward / up / reload · `⌂` home segment · `🔍` search · `[≡] [▤] [▦]` list / details / icons · `⋮` view & app menu · `⌁` task center.

```text
┌──────────────────────────────────────────────────────────────────────────────────────────────┐
│ Cajonera                                                                      ─   □   ✕     │  titlebar: SSD when available, CSD bar otherwise
├──────────────────────────────────────────────────────────────────────────────────────────────┤
│ [ Home ]  [ Documents ]  [ proyecto × ]                                            +         │  tab strip, 36
├──────────────────────────────────────────────────────────────────────────────────────────────┤
│ ☰   ←  →  ↑  ⟳    ⌂ › Usuario › Documents › proyecto          🔍   [≡] [▤] [▦]   ⋮          │  toolbar, 44
├───────────────────────┬───────────────────────────────────────────────────────────┬──────────┤
│ FAVORITES             │ Name                     Size       Modified            │ PREVIEW  │
│ ★ Home                │ ────────────────────────────────────────────────────────  │ ┌──────┐ │
│ ▤ Documents           │ ▸ src/                   –          Today 10:24         │ │ IMG  │ │
│ ▤ Downloads           │ ▤ assets/                –          Yesterday           │ └──────┘ │
│ ▤ Pictures            │ ▤ main.rs                4.2 KiB    10:24               │ main.rs  │
│ ▤ Videos              │                                                           │ Rust     │
│                       │                                                           │ source   │
│ BOOKMARKS             │                                                           │          │
│ ☆ Proyectos           │                                                           │ Open     │
│                       │                                                           │          │
│ DEVICES               │                                                           │          │
│ ▣ 512 GB SSD          │                                                           │          │
│ ▣ 2 TB HDD            │                                                           │          │
│                       │                                                           │          │
│                       │                                                           │          │
│ ♲ Trash               │                                                           │          │
├───────────────────────┴───────────────────────────────────────────────────────────┴──────────┤
│ 12 items · 3 selected · 1.2 MiB       Copying 2 of 5 · 48% ▮▮▮▮▯▯▯▯   Clip 2   ▦ 100%   ⌁ 3 │  status bar, 26
└──────────────────────────────────────────────────────────────────────────────────────────────┘
```

Behavior notes:
- The titlebar is the compositor's when server-side decorations are available. At the pinned Rune rev, Wayland uses client-side decorations, so a 32px CSD bar must be supported (see §10.1).
- The tab strip is always visible in v1, even with one tab (stable layout; auto-hide is P2).
- The preview panel is shown only when enabled (default off, remembered per window). When off, the file area takes its width.
- The status bar is split into left (selection / counts), center (active operation; click opens the task center) and right (free space, read-only badge, clipboard, view mode, zoom, task center). In narrow windows the center and clipboard are hidden.

## 2.2 Split view (two panes, each with its own toolbar)

The main area can hold up to four panels. Each panel has a tab strip and a toolbar. Each tab keeps its own location, history, view mode, sort, scroll and selection. The sidebar belongs to the window. The tab menu can move a tab to an independent explorer window. The divider is 8px of hit area around a 1px line.

```text
┌──────────────────────────────────────────────────────────────────────────────────────────────┐
│ Cajonera                                                                      ─   □   ✕     │
├──────────────────────────────────────────────────────────────────────────────────────────────┤
│ [ Documents ]  [ proyecto ]  +                                       ┃ [ mnt/backup ] +         │
├──────────────────────────────────────────────────────────────────────────────────────────────┤
│ ☰ ← → ↑ ⟳  ⌂ › Usuario › Documents › proyecto  🔍 [≡][▤][▦] ⋮ ┃ ← → ↑ ⟳  ⌂ › mnt › backup  🔍 ⋮ │
│                                                                      ┃                        │
│ Name                   Size      Modified                            ┃  Name          Size    │
│ ▸ src/                 –         Today 10:24                          ┃  ▸ photos/     –      │
│ ▤ main.rs              4.2 KiB   10:24                                ┃  ▤ notes.md    12 KiB │
│ ▤ README.md            1.1 KiB   09:12                                ┃  …                    │
│ …                                                                     ┃                       │
├─────────────────────────────────────────────────────────────────────┴────────────────────────┤
│ 12 items · 0 selected                        3 tasks          8 items · 1 selected · 24 KiB │
└──────────────────────────────────────────────────────────────────────────────────────────────┘
```

- `┃` is the 8px divider (1px visible line). Hover/drag turns the line accent. Double-click resets 50/50. Keyboard: focusable separator, arrows move 16px, Home/End go to min/max.
- The **active pane** is indicated by: its breadcrumb current segment underlined with 2px accent; its toolbar text at `text.primary`; inactive pane at `text.secondary`; inactive selection uses `color.selection.inactive`. The active pane owns the global shortcuts (Ctrl+L, Ctrl+F, F2, Delete…).
- Each pane minimum: 320px wide. Split is offered only when the main area is at least 660px wide; otherwise F3 shows a toast: "Split view needs a wider window."
- v1 supports side-by-side splits (default) and stacked splits; `Shift+F3` toggles the orientation. "Vertical" and "horizontal" are avoided as labels because they are ambiguous: say **side-by-side** (divider vertical) or **stacked** (divider horizontal).

## 2.3 Narrow window (680–859px wide)

At `< 860px`: the sidebar auto-collapses into a peek overlay (280px wide, opened by `☰`, closed by Esc or clicking outside), the preview becomes an overlay sheet, the view switcher folds into the `⋮` menu, and the status bar drops the center and clipboard. Tabs scroll horizontally with 24px fade masks. Breadcrumbs collapse from the left into a `…` menu; the current segment always stays visible.

```text
┌────────────────────────────────────────────────────────────┐
│ Cajonera                                       ─   □   ✕   │
├────────────────────────────────────────────────────────────┤
│ [ Home × ] [ proyecto × ]                            +    │
├────────────────────────────────────────────────────────────┤
│ ☰   ←  →  ↑   ⌂ › … › proyecto             🔍   ▤   ⋮    │
├────────────────────────────────────────────────────────────┤
│ Name                                  Size        Modified │
│ ▸ src/                                –           Today    │
│ ▤ main.rs                             4.2 KiB     10:24    │
│ ▤ README.md                           1.1 KiB     09:12    │
│ …                                                          │
│                                                            │
├────────────────────────────────────────────────────────────┤
│ 12 items · 3 selected                                  ▦   │
└────────────────────────────────────────────────────────────┘
```

Below 680px is not supported (window minimum). At 200% text scaling the layout behaves as if it were one breakpoint narrower.

## 2.4 Context menu

```text
      ┌────────────────────────────────┐
      │  ↗  Open                  Enter │
      │  ⧉  Open in New Tab     Ctrl+⏎ │
      │  ◌  Open With…                  │
      │  ────────────────────────────   │
      │  ✂  Cut                  Ctrl+X │
      │  ⧉  Copy                 Ctrl+C │
      │  ⌫  Paste                Ctrl+V │
      │  ────────────────────────────   │
      │  ✎  Rename                  F2  │
      │  ♲  Move to Trash          Del  │
      │  ────────────────────────────   │
      │  ⓘ  Properties        Alt+Enter │
      └────────────────────────────────┘
```

- Width: 240–320px (content-based, min 240, max 320). Item height 28px, padding 0 8px, radius 4px, icon 16px, label 13/18, shortcut right-aligned 12/16 `text.muted`.
- One separator style: 1px `color.border.subtle`, margin 4px 0.
- Empty-area menu: New Folder (Ctrl+Shift+N), New Tab, Paste, Select All, Sort by ▸, View ▸, Show Hidden (Ctrl+H), Open Terminal, Properties.
- `Move to Trash` uses `color.danger` text and icon. Disabled items use `text.disabled` for both icon and label.

## 2.5 Search mode

Search uses the field already in the active pane's toolbar: the field stays in its slot and the breadcrumb and navigation actions stay visible. Results replace the file view. Esc exits and restores the previous location and selection.

```text
┌──────────────────────────────────────────────────────────────────────────────────────────────┐
│ Cajonera                                                                      ─   □   ✕     │
├──────────────────────────────────────────────────────────────────────────────────────────────┤
│ [ Home ]  [ Documents ]  [ proyecto ]                                             +         │
├──────────────────────────────────────────────────────────────────────────────────────────────┤
│ ← → ↑ ⟳   🔍 report-final                                    ✕    [≡] [▤] [▦]   ⋮          │
│           [ This folder ] [ Include subfolders ]  Type: [ All ▾ ]  Modified: [ Any ▾ ]  │  chips row, 32
├───────────────────────┬──────────────────────────────────────────────────────────────────────┤
│ FAVORITES             │ Results for "report-final" · 6 found                                 │
│ …                     │ Name                          Path                 Size      Modified │
│                       │ ▤ report-final.pdf            .                     2.4 MiB   Nov 12   │
│                       │ ▤ report-final-v2.pdf         drafts/               2.6 MiB   Dec 2    │
│                       │ ▤ report-final-notes.md       notes/                4 KiB     Dec 9    │
├───────────────────────┴──────────────────────────────────────────────────────────────────────┤
│ 6 results · 38 ms                                                              Partial ▮▮▯  │
└──────────────────────────────────────────────────────────────────────────────────────────────┘
```

- Field: 320px wide (grows to fill when the toolbar is narrow, shrinks to a 96px minimum when the inspector narrows the pane), height 28px, search icon left, icon-only "Include subfolders" toggle button (folder glyph, `color.accent.muted` fill when pressed, name as hover tooltip) after the icon, clear `×` right.
- Active search cue: while the query is non-empty the field keeps its place and size in the toolbar, its border takes the accent color, and `×` stays inside it. The clear button, Escape and opening a result folder end the search and restore the normal listing; the toolbar never reshapes.
- Debounce: 150 ms (features §6). The search runs on demand in a worker over the current folder (optionally recursive); there is no background indexer in v1.
- Chips row (32px): the `Include subfolders` toggle lives inside the search field as an icon-only button (see Field above); `Type` and `Modified` filters (multi-choice popovers), plus a `Clear` text button when any filter is active, are later.
- Match highlight: matched substring on `color.accent.muted` with `color.accent` text; never bold-only.
- Result rows occupy the pane's main area in place of the file view (no floating card) and are two-line when a hit is below the search root: name on the main line and its parent folder (relative to the search root, small and muted, truncated if needed, full path as hover tooltip) below it, with the same typed entry icon as the main view. Hits directly in the root have no second line. Folder grouping is P1.

## 2.6 Trash view

```text
├───────────────────────┬──────────────────────────────────────────────────────────────────────┤
│ FAVORITES             │ ♲ Trash                                                       ⟳     │
│ …                     │                                                  [ Restore ] [ Empty Trash ] │
│ ♲ Trash               │ ─────────────────────────────────────────────────────────────────── │
│                       │ Name                 Original location        Deleted       Size    │
│                       │ ▤ old-notes.md       ~/Documents/notes         Dec 2         12 KiB  │
│                       │ ▤ screenshot.png     ~/Pictures                Nov 28        2.1 MiB │
├───────────────────────┴──────────────────────────────────────────────────────────────────────┤
│ 2 items · 2.1 MiB                                                                     ♲       │
└──────────────────────────────────────────────────────────────────────────────────────────────┘
```

- Banner: 40px, `color.surface`, 1px bottom border, info icon, 13/18 `text.secondary`, actions right-aligned as secondary buttons.
- Columns: Name, Original location, Deleted, Size. Sorting works; restore and permanent delete are available from the context menu and toolbar.
- Empty Trash always asks for confirmation ("Permanently delete 2 items? This can't be undone.") with Cancel focused by default.
- Empty state: trash icon 48, "The Trash is empty".

## 2.7 Home page

One centered column that scrolls under the pane's toolbar: the search field, then the blocks, then "Customize Home". Cells share the width of the column, so the page reflows with its pane.

- **Pinned:** tiles of at least 92pt with a 44pt icon and a name of up to two lines.
- **Tags:** pills with their color dot.
- **Everything else:** 48pt cards with a 24pt icon, a name and one line of detail. Disks add their usage bar, in the danger color above 90%.
- **Results:** full-width rows in place of the blocks. The highlighted one is what `Enter` opens.
- **Dragging:** an accent line marks where a pin lands, and a note says that dropping pins.

## 2.8 Settings dialog

720x540 (min 560x400), centered over a scrim, radius 10.

```text
┌──────────────────────────────────────────────────────────────┐
│ Settings                                                ✕    │
├────────────────┬─────────────────────────────────────────────┤
│ General        │ Appearance                                  │
│ Appearance     │                                             │
│ Views          │ Theme       [ Dark ] [ Light ] [ System ]   │
│ Search         │ Icon size   ────────●──────  64 px           │
│ Shortcuts      │ [✓] Show hidden files                       │
│ Advanced       │ [✓] Folders first                           │
│                │                                             │
│                │                                             │
├────────────────┴─────────────────────────────────────────────┤
│                                                [ Close ]     │
└──────────────────────────────────────────────────────────────┘
```

Sections (the dialog edits `config.toml`; features §10 is the single schema):
- **General:** Language (English / Español; English is the default and v1 does not follow the OS language), Restore session (Last session / Home), New tabs open (Home / Current folder / Another folder), Recent files on Home (Clear), Terminal command (Auto-detect or an explicit command), default file manager (its state with a button next to it, and a confirmation), and on Linux a switch for “Show in folder” from other programs. The buttons inside the sections are Soft: the only Primary is the one that closes the window.
- **Appearance:** Theme (Dark / Light / System; Dark is the first-run default), Spacing and sizes (grid icons 16–256, default 48), Folder sizes (Off / On demand / Smart; Smart is the default), Show hidden files, Folders first.
- **Views:** Default view (Details / List / Icons), Default sort (Name / Size / Type / Modified), Sort direction (Ascending / Descending).
- **Search:** Include subfolders by default.
- **Folders with a saved view** (Files & Search): how many there are and Clear All, which asks for a second press on the same button.
- **Shortcuts:** Read-only list in v1 with a note that bindings are overridden through `[keymap.override]` in `config.toml`; the in-app editor is later.
- **Updates:** Updater state with one action (Check for updates, or Restart and update once a version is ready), Download updates automatically, Install when closing. A copy that does not update itself shows a single explanatory line.
- **Advanced:** Configuration file path, Reset to defaults (per section, with confirmation). Hand-written unknown keys are preserved.

Layout: nav column 168px, content padding 20px, rows 36px with 12px gaps, labels 13/18 `text.primary`, control column right or below depending on width. Footer 56px with a 1px top border.

## 2.9 Properties dialog

A centered modal up to 760 logical pixels wide and 84% of the window height.
A 180-point sidebar follows Capturador's Settings layout: icon and title,
contextual sections with a tinted selection, and Copy Path at the bottom.
Up and Down move between available sections when navigation has focus.
The right pane keeps the file header, rename action and Close visible while
the body scrolls. A definite fractional height lets the scroll viewport grow
even when the content changes asynchronously.

General groups metadata and dates in separate cards with small uppercase
headings, 34-point rows, leading icons, thin separators and right-aligned
values. Permissions uses a matrix of checkboxes on Linux and the read-only
attribute for Windows files. Show Apply and Reset for pending changes. Details and Integrity load
on demand. A device has General and Information sections. A multi-selection
shows totals and read-only permission information. See [the behavior and
platform limits](features.md#416-properties).

## 2.10 Z-order and overlays

From bottom to top: window content → sidebar peek overlay → menus and popovers → dialogs (with scrim) → toasts → tooltips → drag preview. Only one modal dialog at a time; menus close on outside press or Esc.

---

# 3. Layout metrics

## 3.1 Window and regions

| Region | Default | Min | Max | Notes |
|---|---:|---:|---:|---|
| Window width | 1180 | 680 | work area | Restored per window; clamped to the screen. |
| Window height | 760 | 420 | work area | |
| Sidebar width | 232 | 176 | 480 | Resizable; collapsible to 0; peek overlay 280. |
| Sidebar row height | 28 | 24 | 36 | Density-dependent (3.6). |
| Sidebar section header | 24 | 22 | 26 | 11/14, 600, uppercase. |
| Tab strip height | 36 | 32 | 40 | Density-dependent. |
| Tab height | 30 | 28 | 34 | Min width 120, max 220. |
| Toolbar height | 44 | 40 | 48 | Per pane. |
| Toolbar button | 28x28 | 24x24 | 28x28 | Icon 16. |
| Breadcrumb row | 28 | 26 | 30 | Segment height 24. |
| Status bar height | 26 | 24 | 28 | |
| Table header height | 30 | 26 | 34 | Sticky. |
| File area width | 360 | 320 | — | Per pane in split view; 320 is the minimum enforced by the divider. |
| Preview panel width | 320 | 240 | 520 | Overlay below 1024px window width. |
| Split divider hit area | 8 | 8 | 8 | 1px visible line. |
| Sidebar / preview divider hit area | 8 | 8 | 8 | 1px visible line. |
| Scrollbar width | 10 | 10 | 10 | 6px thumb, 2px inset. |

## 3.2 Sidebar

- Container: width from the table, padding 8px, background `color.surface`, right border 1px `color.border.subtle`.
- Section header: 24px, padding 0 8px, margin-top 8px, uppercase 11/14 600, letter-spacing 0.4px, `text.muted`; chevron 10px on hover; sections collapsible (state persisted).
- Row: height 28px (density), padding 0 8px, radius 6px, gap 8px, icon 16px, label 13/18.
- Row trailing slot: 16px eject button in the right padding of the row, so it never moves the capacity bar or the size. Sizes are right-aligned in a column as wide as the widest one in the section.
- Row gap: 1px; section gap: 8px.
- Bookmark drag-over: row shows `color.accent.muted` background + 1px `color.accent` inner border.
- Favorites is the first section and is always present, even when empty (a muted hint row keeps it discoverable as a drop target; its highlight on file-drag hover is the same accent-muted fill). Favorite rows show the full path as a tooltip and a context menu (Open, Change/Reset icon, Remove from Favorites, Properties). Network rows appear in a separate section when available, offer visibility and icon overrides, and never offer block-device actions. Device rows carry the same icon entries plus Unmount/Eject (with confirmation) and Properties; the eject glyph asks for the same confirmation. A custom icon replaces the row's 16px glyph with its raster image (fitted, same slot); the tinted glyph remains the fallback. There is no fixed Places section: Home/Desktop/etc. appear only when pinned.
- Sidebar toggle `☰` lives at the left of the first pane's toolbar (28x28). When the sidebar is collapsed, the same button expands it.

## 3.3 Tab strip and toolbar

Tab strip:
- Height 36; padding 0 8; gap 2; bottom border 1px `border.subtle`; background `color.surface`.
- Tab: height 30, padding 0 8, gap 6, radius 6, icon 14, title 12/16 500, close 16 (visible on hover/active). Right-click opens the tab menu (Close, Close others, Close to the right, Duplicate). Context menus group related entries with 1px separators (9px row, hairline inset 8px).
- `+` button 28x28 at the right end, margin-left 4.
- Overflow: horizontal scroll with 24px fade masks; a dropdown chevron lists all tabs (P1).

Toolbar (one per pane):
- Height 44; padding 0 8; gap 4 between icon buttons; 8px between clusters; bottom border 1px `border.subtle`; background `color.surface`.
- Order: `☰` (first pane only) · back · forward · up · reload · 8px gap · breadcrumb (flex 1) · 8px gap · search · view switcher · overflow `⋮`.
- View switcher: segmented control 3 x 26px (icon buttons 26x24 inside a 26px-high container with 2px padding).

## 3.4 File views

View modes: **List**, **Details** (default), **Icons**, **Columns**.

| Metric | List | Details | Icons |
|---|---:|---:|---:|
| Row height (compact / default / cozy) | 22 / 26 / 30 | 24 / 28 / 32 | cell-based (below) |
| Horizontal padding | 10 | 10 per cell | 12 container |
| Icon size | 20 | 20 | 16–256 (default 48) |
| Gap icon-text | 8 | 8 | 2 vertical |
| Text | 13/18 name, 12/16 meta right | 13/18 name; 12/16 other cells | 12/16 centered, 2 lines max |
| Header | none | 30px sticky | none |
| Selection radius | 4 | 0 (full row) | 6 |

Details columns (default widths, resizable):
- Name: flex, min 240, frozen when scrolling horizontally.
- Size: 96, right-aligned, mono.
- Type: 140 (hidden below 900px file-area width).
- Modified: 160 (hidden below 760px).
- Column header: 12/16 500 `text.secondary`; hover `text.primary`; sorted column `text.primary` + 12px arrow `color.accent`.
- Row separators: none. Hover and selection only.

Columns uses the List row metrics in 232px columns separated by 1px `border.subtle` lines. Folder rows end in a chevron. The folder that leads to the next column keeps a neutral fill; the accent selection appears only in the current column. The preview column takes the remaining width.

Icon grid cell size = `icon + 44` in both dimensions (two-line label included):

| Icon size | Cell | Label width | Typical use |
|---:|---:|---:|---|
| 48 | 92x92 | 80 | Compact |
| 64 | 108x108 | 96 | Default |
| 96 | 140x140 | 124 | Cozy |
| 128 | 172x172 | 156 | Media folders |

Grid container padding 12, gap 4, cell padding 5. Grid names use two 12/16 lines with a 2px gap below the icon.

## 3.5 Panels, dialogs and overlays

| Surface | Size | Notes |
|---|---|---|
| Preview panel | 320 wide (240–520) | Header 36, body padding 12, metadata rows 24. |
| Settings dialog | 720x540 (min 560x400) | Nav 168, content padding 20, footer 56. |
| Properties dialog | 760 wide, max 84% height | Sidebar 180, body padding 20, metadata rows 34. |
| Confirm dialog | 420 wide | Padding 20, buttons right. |
| Conflict dialog | 560 wide | Side-by-side file comparison. |
| Batch rename dialog | 760 wide, max 680 high | Preview rows 28; in a small window it keeps 24 to each edge and the part between the title and the buttons scrolls. |
| Context menu | 240–320 wide | Padding 4, item 28. |
| Search across the PC, command palette | 760x580, less in a small window | Centered horizontally near the top, over a scrim. Search field on top, key hints at the foot. Palette rows 34. |
| Task center popover | 360 wide, max 420 high | Anchored above the status bar, right. |
| Tag panel | 260 wide, list max 238 high | Anchored above its status bar button, aligned to its right edge. Field 30, rows 28 with the tag icon 16 in its color and `✓` or `–` at the end. The highlighted row uses `selection` and a focus outline. While a tag can be created, a row 24 high under the list has the 12 palette colors, circles of 12 in cells of 18, the chosen one with a 1.5 ring in `text.primary`. At the foot, under a hairline, the switch for the names, 28 high. |
| Toast | Fits its text, max 360 wide | Bottom-right, 16 margin, gap 8, max 3. |
| Tooltip | max 320 wide | 12/16, padding 6 8. |
| Sidebar peek | 280 wide | Overlay with scrim at 40%. |

## 3.6 Density

Settings → Appearance → Spacing and sizes provides one overall slider and expandable controls for each region. Moving the overall slider sets all spacing and heights again, leaving icon sizes alone. The midpoint restores standard spacing. The sidebar retains its independent icons-only switch. Right-clicking the toolbar, empty tab strip or status bar opens the corresponding group. Sidebar properties also expose the three sidebar sliders.

| Logical pixels | Minimum | Default | Maximum |
|---|---:|---:|---:|
| Details row | 6 | 34 | 70 |
| List and Columns row | 6 | 26 | 64 |
| Grid gap | 0 | 6 | 64 |
| Photo gap | 0 | 8 | 64 |
| Sidebar row | 6 | 32 | 64 |
| Sidebar section gap | 0 | 15 | 64 |
| Toolbar height | 32 | 46 | 76 |
| Toolbar button gap | 0 | 4 | 16 |
| Tab height | 32 | 36 | 64 |
| Tab gap | 0 | 2 | 20 |
| Status bar height | 20 | 30 | 64 |

Row labels and icons shrink to fit very small heights. These extremes reduce readability. Values change by one unit with arrows or the wheel. Click a value to edit it and press Enter to commit. Double-click a slider to restore its default. Settings previews follow the dialog's Save and Cancel actions. Quick slider changes in an ordinary folder become the defaults for other ordinary folders. Remember here saves the current spacing and zoom for this folder and restores the previous defaults elsewhere. Further slider changes in a folder with its own view update its saved sizes on release. An inherited view never writes back to its parent. Legacy density names supply defaults for missing entries in `appearance.sizes`.

## 3.7 Borders, radii and hit areas

- All separators and component outlines are **1px**. The only 2px strokes are the accent active cue, focus rings and progress bars.
- Details rows are full-bleed (no horizontal inset, square selection corners); List rows use a 4px radius and grid cells a 6px radius.
- Minimum hit target: **24x24** (desktop pointer), preferred **28x28** for icon buttons; rows are full-width and at least 22px tall.
- Spacing between adjacent icon buttons: at least 4px.
- Resize handles: 8px hit area, 1px visible line, cursor changes (`col-resize` / `row-resize`).

---

# 4. Design tokens

## 4.1 Color model

Semantic tokens only. Views must never hardcode a hex value; every color comes from the theme table below. `color.surface` is chrome; `color.bg` is content; `color.surface.overlay` is anything floating above content.

Rules:
- Accent = interaction (focus, selection, active, progress, links). Status colors = state (danger, warning, success, info). Never mix the two roles.
- Selection uses `color.selection` with `text.primary`; the selected icon keeps its own colors.
- Inactive selection (window or pane not focused) uses `color.selection.inactive`.
- Hover only changes background/foreground tokens, never position, size or shadow.
- Borders are always visible enough to define a region; shadows are never the only separation.

## 4.2 Dark theme — "Cajonera Dark"

| Token | Hex | Role |
|---|---|---|
| `color.bg` | `#141724` | Window and file view background |
| `color.surface` | `#1B1F30` | Toolbar, tab strip, sidebar, status bar, banners |
| `color.surface.hover` | `#2B314C` | Hovered rows, buttons, menu items |
| `color.surface.active` | `#353D5A` | Pressed / active control background |
| `color.surface.overlay` | `#2A3049` | Menus, dialogs, popovers, toasts |
| `color.surface.inset` | `#111420` | Text fields, path field, search field |
| `color.border.subtle` | `#333A56` | Internal separators |
| `color.border` | `#454E6E` | Component outlines |
| `color.border.strong` | `#606B8F` | Input outlines, hover on outlined controls |
| `color.text.primary` | `#F0F1FB` | Primary text |
| `color.text.secondary` | `#C4C8DF` | Secondary text, inactive pane |
| `color.text.muted` | `#AAB0CB` | Metadata, placeholders, section labels |
| `color.text.disabled` | `#8D93AB` | Disabled text and icons |
| `color.text.on-accent` | `#211740` | Text/icons on accent fill |
| `color.accent` | `#B9A5FF` | Focus, selection accents, active, progress, links |
| `color.accent.hover` | `#CBB9FF` | Accent hover |
| `color.accent.active` | `#A590F2` | Accent pressed |
| `color.accent.muted` | `#352D55` | Accent-tinted backgrounds, chips, drop targets |
| `color.selection` | `#38315F` | Selected rows/cells (focused) |
| `color.selection.inactive` | `#353A4E` | Selection in an unfocused pane/window |
| `color.focus-ring` | `#CCB9FF` | Keyboard focus ring |
| `color.danger` | `#FF878F` | Destructive text and icons, errors |
| `color.danger.solid` | `#CF4058` | Fill of the button that confirms something irreversible; white text on it is 4.64:1 |
| `color.danger.muted` | `#482632` | Error backgrounds |
| `color.warning` | `#F1BE74` | Warnings |
| `color.warning.muted` | `#423221` | Warning backgrounds |
| `color.success` | `#76D5AB` | Success |
| `color.success.muted` | `#203C38` | Success backgrounds |
| `color.info` | `#83B8FF` | Informational accents |
| `color.info.muted` | `#213453` | Info backgrounds |
| `color.shadow` | `#060814` | Shadow base (alpha applied per elevation) |
| `color.scrim` | `#090B16` | Modal scrim, used at 55% |
| `color.tooltip.bg` | `#363B56` | Tooltip surface |
| `color.tooltip.text` | `#F5F4FF` | Tooltip text |
| `color.scrollbar.thumb` | `#FFFFFF66` | Scrollbar thumb |
| `color.scrollbar.thumb.hover` | `#FFFFFF80` | Scrollbar thumb hover |
| `color.skeleton.base` | `#222739` | Skeleton block |
| `color.skeleton.shine` | `#30354F` | Skeleton shimmer highlight |

## 4.3 Light theme — "Cajonera Light"

| Token | Hex | Role |
|---|---|---|
| `color.bg` | `#FFFFFF` | Window and file view background |
| `color.surface` | `#F6F5F4` | Chrome and panels |
| `color.surface.hover` | `#F1EBEF` | Hovered rows, buttons |
| `color.surface.active` | `#ECE0E7` | Pressed background |
| `color.surface.overlay` | `#FFFFFF` | Menus, dialogs, popovers |
| `color.surface.inset` | `#FFFFFF` | Text fields |
| `color.border.subtle` | `#E6E3E2` | Internal separators |
| `color.border` | `#D7D3D3` | Component outlines |
| `color.border.strong` | `#B9B4B6` | Input outlines |
| `color.text.primary` | `#29272B` | Primary text |
| `color.text.secondary` | `#554F55` | Secondary text |
| `color.text.muted` | `#696369` | Metadata, placeholders |
| `color.text.disabled` | `#A39EAA` | Disabled |
| `color.text.on-accent` | `#FFFFFF` | On accent fill |
| `color.accent` | `#5542BA` | Interaction accent |
| `color.accent.hover` | `#46339F` | Accent hover |
| `color.accent.active` | `#3C2A8D` | Accent pressed |
| `color.accent.muted` | `#E9E4FF` | Accent-tinted backgrounds |
| `color.selection` | `#E5DFFF` | Selected rows/cells (focused) |
| `color.selection.inactive` | `#ECE9EA` | Selection when unfocused |
| `color.focus-ring` | `#5E48C8` | Keyboard focus ring |
| `color.danger` | `#B53249` | Destructive text and icons, errors |
| `color.danger.solid` | `#B53249` | Fill of the button that confirms something irreversible; white text on it is 5.97:1 |
| `color.danger.muted` | `#FBE3E6` | Error backgrounds |
| `color.warning` | `#885414` | Warnings |
| `color.warning.muted` | `#F9EDD8` | Warning backgrounds |
| `color.success` | `#216C50` | Success |
| `color.success.muted` | `#DCF2E8` | Success backgrounds |
| `color.info` | `#265DA5` | Info |
| `color.info.muted` | `#DFEDFF` | Info backgrounds |
| `color.shadow` | `#211D36` | Shadow base |
| `color.scrim` | `#242134` | Modal scrim, used at 40% |
| `color.tooltip.bg` | `#302B46` | Tooltip surface |
| `color.tooltip.text` | `#FFFDF9` | Tooltip text |
| `color.scrollbar.thumb` | `#332F338C` | Scrollbar thumb |
| `color.scrollbar.thumb.hover` | `#332F33A6` | Scrollbar thumb hover |
| `color.skeleton.base` | `#EBE8E3` | Skeleton block |
| `color.skeleton.shine` | `#F7F4EF` | Skeleton shimmer |

## 4.4 Contrast targets (WCAG AA)

| Pair | Dark (approx.) | Light (approx.) | Requirement |
|---|---:|---:|---|
| `text.primary` on `bg` | 15.9:1 | 14.7:1 | >= 4.5 |
| `text.secondary` on `bg` | 10.8:1 | 7.3:1 | >= 4.5 |
| `text.muted` on `bg` | 8.3:1 | 5.6:1 | >= 4.5 for text; decorative otherwise |
| `accent` on `bg` | 8.4:1 | 7.2:1 | >= 4.5 for links; >= 3 for graphics |
| `danger` on `bg` | 7.7:1 | 5.9:1 | >= 4.5 |
| `text.primary` on `selection` | 10.5:1 | 11.6:1 | >= 4.5 |
| `focus-ring` vs adjacent bg | >= 3:1 | >= 3:1 | >= 3 |

Numbers are rounded WCAG contrast ratios; CI should measure every token pair with a contrast test and fail below AA. `text.muted` is never used for critical information (errors, destructive labels, file names).

## 4.5 Typography

**Family strategy**

| Token | Stack | Notes |
|---|---|---|
| `font.ui` | System UI font: `Inter`, `Noto Sans`, `Cantarell`, `Ubuntu`, `Segoe UI Variable Text`, `Segoe UI`, `SF Pro Text`, `Roboto`, sans-serif | On KDE, fontconfig resolves the user's configured font first; do not override it. Rune receives the family list through `AppSpec` fonts/families. |
| `font.mono` | `JetBrains Mono`, `Cascadia Code`, `Noto Sans Mono`, `DejaVu Sans Mono`, `Consolas`, monospace | Sizes, paths, permissions, MIME, checksums. |

No display font in v1. The identity comes from layout, color and the icon, not from a novelty typeface.

**Scale**

| Token | Size / line | Weight | Use |
|---|---|---|---|
| `type.micro` | 11/14 | 500 | Badges, counts, kbd hints |
| `type.caption` | 11/14 | 400 | Thumbnail meta, fine print |
| `type.small` | 12/16 | 400 | Status bar, secondary metadata, tab subtitle |
| `type.small.medium` | 12/16 | 500 | Table headers, active tab title |
| `type.body` | 13/18 | 400 | Rows, labels, menus |
| `type.body.medium` | 13/18 | 500 | Buttons, breadcrumb current, selected labels |
| `type.body.strong` | 13/18 | 600 | Emphasized values, dialog section titles |
| `type.heading` | 16/22 | 600 | Dialog titles, empty-state headline |
| `type.title` | 20/26 | 600 | Settings titles |
| `type.display` | 28/34 | 600 | Reserved: welcome/empty hero |
| `type.mono` | 12/16 | 400 | Sizes, path field, permissions, dates in tables |
| `type.mono.small` | 11/14 | 400 | Dense metadata, status details |

Rules: weights only 400/500/600; sentence case everywhere except 11px uppercase sidebar section labels; letter-spacing 0 by default, -0.1px for `title`/`display`, +0.4px for uppercase section labels; tabular numerals for sizes, dates and counts; no italics in UI.

## 4.6 Spacing

Base unit 4px.

| Token | Value | Typical use |
|---|---:|---|
| `space.0` | 0 | Flush |
| `space.1` | 2 | Icon-label micro gap, tab gap |
| `space.2` | 4 | Button gaps, menu item padding, grid gap |
| `space.3` | 6 | Tab padding, compact inner gaps |
| `space.4` | 8 | Toolbar padding, sidebar row padding, cluster gaps |
| `space.5` | 12 | Panel padding, grid container, dialog control gaps |
| `space.6` | 16 | Section gaps, toast padding |
| `space.7` | 20 | Dialog padding, list section gaps |
| `space.8` | 24 | Major sections |
| `space.9` | 32 | Empty-state spacing |
| `space.10` | 40 | Large separations |

## 4.7 Radii

| Token | Value | Use |
|---|---:|---|
| `radius.xs` | 3 | Badges, checkbox, thumbnail corners |
| `radius.sm` | 4 | Buttons, menu items, inputs, list row hover |
| `radius.md` | 6 | Tabs, sidebar rows, chips, grid cells |
| `radius.lg` | 8 | Menus, popovers, toasts, tooltip |
| `radius.xl` | 10 | Dialogs, settings, command surfaces |
| `radius.pill` | 999 | Chips, switches, badges |

Window corners are the compositor's job (KWin); the app never draws its own window rounding under KDE.

## 4.8 Elevation

| Token | Dark | Light | Use |
|---|---|---|---|
| `shadow.1` | `0 1px 2px #0000003D, 0 6px 16px #00000047` | `0 1px 2px #10182014, 0 6px 16px #1018201A` | Menus, popovers, tooltips |
| `shadow.2` | `0 2px 6px #0000004D, 0 16px 40px #00000061` | `0 2px 6px #1018201A, 0 16px 40px #10182024` | Dialogs, task center |
| `shadow.3` | `0 8px 32px #0000007A` | `0 8px 32px #1018202E` | Toasts, drag preview |

Every overlay also has a 1px `color.border` outline. Shadows never appear on inline chrome. If the pinned Rune revision cannot render a shadow for a given surface, the fallback is: 1px `border`, `surface.overlay` (one step lighter than the content behind), and the scrim for modals. Layout and contrast must never depend on the shadow.

## 4.9 Motion

| Token | Value | Use |
|---|---|---|
| `motion.instant` | 0ms | Reduced motion, resize, scroll |
| `motion.fast` | 90ms | Hover color, tooltip fade-in |
| `motion.base` | 140ms | Press, selection, focus ring, toast enter |
| `motion.moderate` | 180ms | Chips, expand/collapse, menu fade |
| `motion.slow` | 240ms | Dialog enter/exit, drawer |
| `easing.standard` | `cubic-bezier(0.2, 0, 0, 1)` | Default |
| `easing.emphasized` | `cubic-bezier(0.2, 0.8, 0.2, 1)` | Dialog/drawer enter |
| `easing.exit` | `cubic-bezier(0.4, 0, 1, 1)` | Dismissals |
| `spring.panel` | stiffness 320, damping 34, mass 1 | Preview panel, task popover |
| `spring.tab` | stiffness 420, damping 32, mass 1 | Tab open/close |
| `spring.press` | stiffness 600, damping 28, mass 1 | Button press scale (0.98, optional) |

Spring values are starting points; tune with Rune's headless spring tests. Reduced motion replaces every spring/easing with `motion.instant` except progress indicators, which become a static 40% bar instead of animating.

## 4.10 Token implementation notes

- Tokens live in one Rust module per category (`theme/color.rs`, `theme/type.rs`, `theme/metrics.rs`, `theme/motion.rs`) and are consumed by views; no view may declare a raw color or size.
- `rune::tok::theme(dark)` and `rune-kit`'s `Kit`/`PaletteSeed` can seed defaults, but Cajonera's tables above are authoritative and should be mapped explicitly.
- Theme switching (`System` / `Dark` / `Light`) must re-render without restart; icons and thumbnails follow (freedesktop themed icons are re-resolved).
- Every token in this section has exactly one name; aliases are forbidden.

---

# 5. Component inventory

Each component lists its anatomy and a state table. "Global recipes" apply unless a component overrides them.

## 5.1 Global state recipes

| State | Recipe |
|---|---|
| Default | Transparent background; `text.primary` for content, `text.secondary` for metadata. |
| Hover | Background `color.surface.hover`; icon and label stay or go to `text.primary`; 90ms. No movement, no shadow. |
| Pressed / active | Background `color.surface.active`; 140ms spring press optional (scale 0.98 for icon buttons only). |
| Selected | Background `color.selection` (or `selection.inactive` when unfocused); text `text.primary`; 140ms. |
| Focus (keyboard) | 2px `color.focus-ring` outline, 1px offset, radius follows the element. Rows and cells use a 1px inset ring instead so virtual rows don't clip. Focus is only shown for keyboard navigation (focus-visible). |
| Disabled | Text and icon `text.disabled`; no hover; 45% opacity only for icons that carry color. |
| Drag-over | Background `color.accent.muted`; 1px `color.accent` inner border (rows may use a 2px accent left bar instead); label `text.primary`. |
| Loading | Skeleton tokens; never a spinner inside content areas (spinners only in the search field and dialog inline actions). |

## 5.2 Sidebar

**Section header**

| State | Spec |
|---|---|
| Default | 24px, uppercase 11/14 600, +0.4px, `text.muted`, chevron 10 hidden. |
| Hover | `text.secondary`; chevron appears at `text.muted`. |
| Focus | 2px ring around the full header row. |
| Collapsed | Chevron points right; children hidden; height unchanged. |

**Row**

| State | Spec |
|---|---|
| Default | 28px, radius 6, icon 16 `text.secondary`, label 13/18 `text.primary`. |
| Hover | `surface.hover`; icon `text.primary`; trailing eject/count slot appears. |
| Pressed | `surface.active`. |
| Selected | `selection`; 2px accent left bar (height 16, radius 1, vertically centered) and icon `accent`; label `text.primary`. |
| Focus | Inset 1px `focus-ring` ring. |
| Disabled (unmounted device) | `text.disabled`; eject hidden. |
| Drag-over | `accent.muted` + 1px accent inner border. |
| Drop accepted | Flash `accent.muted` for 140ms after drop. |

**Bookmark row** uses the same states; the trailing slot is a remove `×` on hover. **Device row** trailing slot is eject on hover. **Trash row** is pinned at the bottom.

## 5.3 Breadcrumb

Anatomy: segments 24px high, padding 0 6, radius 4, gap 2, chevron 12 `text.muted`; current segment 13/18 500.

| State | Spec |
|---|---|
| Default (ancestor) | `text.secondary`. |
| Current | `text.primary`; 2px accent underline in the active pane (underline sits at the bottom of the toolbar, not under the text). |
| Hover | `surface.hover`; text `text.primary`. |
| Pressed | `surface.active`. |
| Focus | 2px ring. |
| Drag-over | `accent.muted` + 1px accent border; accepts drops into that folder. |
| Overflow | Leading `…` segment opens a menu of hidden ancestors; the current segment stays visible. As a pane narrows, the search field shrinks first, then the view switcher folds into `⋮` (below 800px), then settings, layouts and every ancestor fold too (below 560px). |
| Editable | Clicking empty space after the last segment, or Ctrl+L, swaps the breadcrumb for the path field (5.4) in place. |

## 5.4 Path field

- Height 32, radius 10, background `surface`, 1px accent border, horizontal padding 8, body text.
- The 300px completion menu shows up to seven matching folders. Up and Down move the highlight. Click or press Right at the end of the field to complete a folder.
- Enter navigates. Escape and focus loss restore the breadcrumb trail. Tab moves focus.

| State | Spec |
|---|---|
| Default | Border `border`, text `text.primary`, selection `accent.muted`. |
| Hover | Border `border.strong`. |
| Focus | Border `accent` + 2px outer ring `accent` at 24% (or 2px focus-ring per accessibility mode). |
| Invalid path | Border `danger`; error message appears in the status bar and as a tooltip; text stays editable. |
| Disabled | `text.disabled`, `surface.inset` at 50%. |

## 5.5 Toolbar controls

**Icon button** (28x28, radius 4, icon 16)

| State | Spec |
|---|---|
| Default | Icon `text.secondary`, transparent. |
| Hover | `surface.hover`; icon `text.primary`. |
| Pressed | `surface.active`. |
| Toggled on | `selection`; icon `accent`. |
| Focus | 2px ring. |
| Disabled | Icon `text.disabled`; no hover. |
| Drag-over (tab strip / breadcrumb targets) | `accent.muted` + 1px accent border. |

**Command bar button** (35x35, icon 18; 34x34 and icon 16 in narrow or split panes)

- With text: 8px side padding and 6px between icon and text. Menus add an 11px chevron.
- Groups are split by a 1x20 line in `border.subtle`. A separator with nothing on one side is not drawn.
- Buttons that do not fit move to the More menu, never cut. The view controls at the end keep their place.
- Two actions that can go in the bar never share an icon.
- While what a button switches is on, its icon, text and chevron use `accent`.

**Segmented view switcher** (container 26 high, 2px padding, radius 6, background `surface.inset`, border 1px `border`; segments 26x22, radius 4, icon 16)

| State | Spec |
|---|---|
| Default | Icon `text.secondary`. |
| Hover | Segment `surface.hover`; icon `text.primary`. |
| Active | Segment `surface` + 1px `border` + shadow.1; icon `accent`. |
| Focus | 2px ring around the container; inner segment gets a 1px ring. |
| Disabled | Icons `text.disabled`. |

## 5.6 Tab

- Height 30 (density), min width 120, max 220, radius 6, padding 0 8, gap 6; icon 14, title 12/16 500 truncated with ellipsis, close 16.
- Active tab: `surface` background, 1px `border`, bottom border covered by a 2px `accent` line; title `text.primary`.
- Inactive: transparent, title `text.secondary`.
- Close button: hidden until hover/active; 16x16 hit expanded to 20x20.

| State | Spec |
|---|---|
| Hover (inactive) | `surface.hover`; title `text.primary`. |
| Active | As above. |
| Focus | 2px ring inset. |
| Dragging | Opacity 0.9; the gap left behind shows a 2px accent insertion line. |
| Drag-over (file drop) | `accent.muted` + 1px accent border. |
| Overflow | Scrolls horizontally; fade masks 24px. |

## 5.7 File rows

**List row** (single line): 22/26/30 high, padding 0 10, icon 20, gap 8, name 13/18 flex, meta 12/16 `text.muted` right (size · modified), separators none.
**Details row**: 24/28/32 high, cell padding 0 10, icon 20, name 13/18, other cells 12/16 mono for size/date, `text.secondary`. Before the icon, a slot of 16 holds the arrow of a folder (chevron 10, `text.muted`, hover `surface.active`), and each level of folders open in place moves it 16 to the right. Files keep the slot empty, so icons stay aligned.
**Tags** at the end of the name: dots of 8 in the tag color. With names on, pills up to 18 high and 120 wide, the tag color at 14% with a 1px border at 40%, dot 8 and name 11/14 500 `text.primary`. They shrink before the file name does, down to 18 wide, which is the dot. In Icons, the corner badge (`surface.overlay` at 85%) gets the name of the first tag.

| State | Spec |
|---|---|
| Default | Transparent; name `text.primary`; meta `text.secondary`. |
| Hover | `surface.hover`. |
| Selected | `selection`; name `text.primary`; meta `text.secondary`. |
| Selected + focused | Selection + 1px inset `focus-ring` ring around the row. |
| Selected (pane unfocused) | `selection.inactive`. |
| Cut | Icon and name at 55% opacity. |
| Drag-over (folder target) | `accent.muted` + 1px accent inset border; folder name `text.primary`. |
| Dragging (source) | Row at 90% opacity with a 2px accent left bar; drag preview follows the pointer. |
| Disabled | n/a (rows are never disabled); permission errors show a lock badge. |
| Loading | Skeleton row (5.18). |
| Symlink | Name + 10px arrow badge; broken symlink gets a danger dot. |
| Hidden (when shown) | Name `text.secondary`, icon 70% opacity. |

## 5.8 Table header

- 30px sticky, background `surface` (opaque), bottom border 1px `border.subtle`, cells padding 0 10, label 12/16 500 `text.secondary`.
- Sort arrow 12 `accent`; Name column frozen horizontally.
- Resize handle: 8px hit, 1px line on hover/active.

| State | Spec |
|---|---|
| Default | `text.secondary`. |
| Hover (sortable) | `text.primary`; arrow hint at 40% opacity. |
| Sorted | `text.primary` + accent arrow (up/down). |
| Resizing | 1px accent line. |
| Focus | 1px inset ring on the header cell. |

## 5.9 Icon grid cell

- Cell `icon + 44` square, padding 6, radius 6, icon centered, label 12/16 centered, 2 lines max with ellipsis, gap 4.

| State | Spec |
|---|---|
| Default | Transparent; label `text.primary`. |
| Hover | `surface.hover`. |
| Selected | `selection` + 1px inset `accent` border; label `text.primary`. |
| Selected + focused | Add 1px inset `focus-ring` ring (replaces the accent border). |
| Cut | 55% opacity. |
| Drag-over (folder) | `accent.muted` + 1px accent border. |
| Loading thumbnail | Skeleton square with the icon underneath at 30% opacity. |

## 5.10 Status bar

- 26px, padding 0 10, background `surface`, top border 1px `border.subtle`, 12/16 `text.secondary`; items separated by 12px gaps and `·` separators.
- Left: `12 items` or `3 of 12 selected · 1.2 MiB`.
- Center: active operation with a 48px mini progress bar (4px, accent) and `Copying 2 of 5 · 48%`, then `12 MiB/s · 2 min left` in 12/16 `text.secondary` once known; clicking opens the task center.
- Right: free space, read-only badge (when the mount is read-only), clipboard count, view icon, zoom `100%`, task center button with count badge.
- Folder view sign, first on the right side: folder icon 12 in `text.muted` and `Own view`, `View of "Photos"` or `Normal view kept here`, plus `· not saved` while the view on screen is another one. Only shown when a saved view applies. It is a button: it opens the folder view menu. Narrow windows keep the icon; its name says the rest.
- Tag button, last on the right side: 24x20, tag icon 14 in `text.secondary`, `accent` over `surface.active` while its panel is open, `text.disabled` when it can do nothing. It keeps its place in every state, also in narrow windows.
- In split view the bar is divided into two halves aligned with the panes; the task center and the tag button stay at the far right.

| State | Spec |
|---|---|
| Static | `text.secondary`. |
| Interactive item hover | `text.primary`; underline none. |
| Popover open | Item background `surface.hover`. |
| Busy | Mini progress animates; label `text.primary`. |
| Error | Danger icon + `text.danger` for the failed operation. |
| Narrow window | Center, clipboard and zoom hidden; task center remains. |

## 5.11 Scrollbar

- Overlay, 10px wide track (transparent), 6px thumb inset 2, radius 3, min length 24.
- Always visible while the content overflows (no fade); hidden only when it fits.
- Thumb `scrollbar.thumb`; hover `scrollbar.thumb.hover`; dragging keeps the hover color.
- Horizontal bar identical, 10px tall, appears only when content overflows.
- No arrow buttons, no track fill.

## 5.12 Context menu

- Surface `surface.overlay`, 1px `border`, radius 8, padding 4, shadow.1, width 240–320.
- Floats in its own native popup, so it may extend past the window; it is drawn inside the window only when the platform offers no popup.
- Item 28px, padding 0 12 0 8 (the end side clears the scrollbar), radius 4, gap 8, icon 16, label 13/18, shortcut 12/16 `text.muted` right.
- Search field (file and folder-background menus): 30px row on top with the search glyph and no box of its own, then a 1px `border` line. The menu is at least 296px wide and keeps the width and height it opened with; a short list ends the surface earlier.
- Match: `accent` at 28% behind the letters and an `accent` underline; never bold, which would change the width.
- Pin: 13px star in a 20px slot at the row's end, on hover and on the selected row; filled `accent` and always visible when pinned. Pinned entries sit above a separator.
- Separator 1px `border.subtle`, margin 4 0.
- Submenu arrow 12 right; submenu opens after 120ms hover, offset 2px, clamped to viewport.

| State | Spec |
|---|---|
| Default | Transparent; label `text.primary`; icon `text.secondary`. |
| Hover / keyboard focus | `surface.hover`; icon `text.primary`. |
| Selected by the search field | `selection` fill and focus ring. |
| Pressed | `surface.active`. |
| Checked | Check icon `accent` in the leading slot; label unchanged. |
| Disabled | Label and icon `text.disabled`; no hover. |
| Danger | Label and icon `danger`; hover `danger.muted`. |
| Scrolling | Clamped to the monitor work area (to the window when it falls back) with a 6px scrollbar when taller. |

## 5.13 Buttons and form controls

**Buttons.** Every text button of a dialog, a panel or a page comes from `vendor/rune-settings` (`Look::toned`, `toned_icon` and `small`), so a tone looks the same everywhere. Height 32, radius 8, 13px text; inside rows, cards and the task panel, height 26, radius 6 and 12px text.

| Tone | Look | Use |
|---|---|---|
| Primary | `accent` fill, `text.on-accent`, semibold | What the surface is for |
| Soft | Tinted fill without a border, `text.primary` | Any other action |
| Quiet | No fill until hovered, `text.secondary` | Cancel, Close and other ways out |
| Destroy | `color.danger.solid` fill, white, semibold | The last confirmation of something irreversible |

- One Primary at most on each surface, and always the last button of its row. None when the choices weigh the same, as in the conflict of several items.
- Cancel and Close go first and are Quiet. They are Soft next to a Destroy button, because Enter presses them there, and when they are the only button.
- Destroy never opens a question, it only answers one: `Delete as Administrator` is Soft, and the red button is in the dialog that follows. Moving to the Trash can be undone, so it is Primary.
- What is on or off is a switch, never a button whose text changes between two sentences.
- Actions that repeat on each row (edit, rename, move, delete) are 28x28 icon buttons with their name as tooltip and accessible label.
- Options that exclude each other mark the chosen one with `accent` and leave the rest Soft; the main action keeps the only solid accent.
- The label is a verb that says what happens. When both answers could be read as "cancel", the way out names what it keeps: `Keep Open` next to `Close and cancel`.

**Checkbox / radio** 16x16 (radius 3 / circle), 1px `border.strong`; checked fills `accent` with `text.on-accent` check/dot; hover border `accent`; focus 2px ring; disabled 45%. Hit target is the whole 28px row.

**Switch** 32x18 track, 14px knob, pill; off track `border.strong`, on track `accent`; knob `surface`; 140ms; focus ring; disabled 45%.

**Select** height 28, radius 4, `surface.inset`, 1px border, chevron 12; hover `border.strong`; focus accent ring; menu uses 5.12.

**Slider** track 4px `border`, filled portion `accent`, knob 12px `surface` with 1px `accent` border; hover knob grows to 14; focus ring; disabled 45%.

**Text input** height 28, radius 4, `surface.inset`, 1px `border`, padding 0 8, 13/18; placeholder `text.muted`; hover `border.strong`; focus accent border + ring; error `danger` border + message 12/16 below.

## 5.14 Dialog shell

- Scrim `color.scrim` at 55% (dark) / 40% (light), no blur required.
- Surface `surface.overlay`, radius 10, 1px `border`, shadow.2, padding 20.
- Title `type.heading` (16/22 600) left, close button 28 right; optional icon 32 before the title.
- Body `type.body`, 16px gap between groups; scrolls with the overlay scrollbar.
- Footer: 56px, top border 1px `border.subtle`, buttons right with 8px gap, the way out first and the main action last (§5.13); Enter triggers the primary action, Esc cancels.
- Enter animation: opacity 0→1 + translateY 4→0, 240ms emphasized; exit 140ms. Reduced motion: instant.
- Focus is trapped; on close it returns to the trigger.

| State | Spec |
|---|---|
| Default | As above. |
| Busy | Primary button shows a 16px spinner and is disabled; body controls disabled at 45%. |
| Error | Inline banner `danger.muted` at the top of the body with danger icon and 13/18 text. |
| Destructive | The last button is Destroy, next to a Soft way out; icon `warning` in the title row. |

## 5.15 Toast

- As wide as its text, up to 360px; longer messages wrap. Padding 8 12, radius 8, `surface.overlay`, 1px border, soft shadow (0 8px 24px `color.shadow`, 15% in light and 60% in dark).
- Bottom-right, 16px margin, right-aligned stack, gap 8, max 3 visible. With the drawer open the stack sits above it, so it never covers its buttons.
- One row, centered, gap 10: status icon 16, message 13/18, optional Undo as 13/18 500 text in `accent`, close 14 in `text.muted`.
- Status icon: info (circle, i), success (circle, check), warning (circle, exclamation mark) and error (triangle), in the info/success/warning/danger tokens.
- Duration, each toast on its own: info and success 3.5s; warnings, errors and toasts with Undo 7s. The close button ends it sooner.

## 5.16 Task center and progress

Status-bar button: activity icon 12 + count badge (16px pill, `accent.muted` bg, `text.primary` text, 11/14 600). Popover 360px wide anchored above the status bar.

```text
┌──────────────────────────────────────────┐
│ Tasks                            Clear   │
│ Copying 24 items                 48%  ✕  │
│ Documents → Backup                       │
│ ▮▮▮▮▮▮▮▮▮▮▯▯▯▯▯▯▯▯▯▯                    │
│ 1.2 GiB of 2.5 GiB                       │
│ 12 MiB/s · 2 min left                    │
│ ──────────────────────────────────────── │
│ ✓ Moved 3 items to Trash                 │
│ ! Couldn't delete report.pdf    Retry    │
└──────────────────────────────────────────┘
```

- Row padding 10 12, title 13/18 500, subtitle 12/16 `text.secondary`, progress 4px track `border.subtle` fill `accent`, meta 11/14 mono.
- Cancel `×` 16 on hover; completed rows show a success check and fade to `text.secondary`; errors use `danger` with Retry.
- Indeterminate: a 30% segment sliding over 1.4s; reduced motion: static 40% bar.
- Operations: copy, move, delete/trash, restore, extract (P2), download (P2).
- Conflict resolution opens the conflict dialog; queued jobs show "Waiting" instead of a bar.

## 5.17 Search field and filter chips

**Search field**: 320px wide (flex-grow in narrow), height 28, radius 4, `surface.inset`, 1px border (accent when a query is active), search icon 14 left, clear `×` right, 13/18. Focus: accent border + ring. `Enter` opens the first result; `Esc` clears then exits.

**Filter chip**: height 24, radius pill, padding 0 8, gap 4, 12/16 500, 1px border.
| State | Spec |
|---|---|
| Default | `surface`, border `border`, text `text.secondary`. |
| Hover | border `border.strong`, text `text.primary`. |
| Selected | `accent.muted`, border `accent`, text `text.primary`; check or `×` 12. |
| Focus | 2px ring. |
| Disabled | `text.disabled`, border `border.subtle`. |

**Command palette**: same card, field and footer as the search across the PC, so both read as one family. Row: icon 16, name 13/18, shortcut at the right end in the monospaced face, a check in `accent` when the setting is on. The menu an action belongs to goes before its name in `text.secondary` ("Sort By › Size"). Group headings show only while nothing is typed.
| State | Spec |
|---|---|
| Selected | `selection`, 1.5px inset focus ring. |
| Match | Highlighted and underlined, never by color alone. |
| Unavailable | `text.disabled`, no hover and no press; a tooltip says why. Dimmed instead of hidden, so an action never looks missing. |

## 5.18 Empty, error and loading states

- Empty state: centered, icon 48 `text.muted`, headline 16/22 600, body 13/18 `text.secondary` max width 360, optional primary action 8px below.
  - Empty folder: "This folder is empty." / "Drop files here or paste to add them." + `Paste` when the clipboard has files.
  - No results: "No matches for “report”." + `Clear filters`.
  - Trash empty: "The Trash is empty."
- Error state: warning icon 48 `danger`, headline "Can't open this folder", reason 13/18 `text.secondary` ("Permission denied"), path in mono 12/16 `text.muted`, actions `Open parent` (Soft) and `Retry` (Primary).
- While entries stream in, expose loading progress to assistive technology without inserting a visible line or shifting rows. An empty loading pane can show skeleton rows.

## 5.19 Preview panel

- Width 320 (240–520), background `surface`, left border 1px `border.subtle`.
- Header 36: file name 13/18 500 truncated, actions open/reveal/close (icon buttons 24).
- Body padding 12: preview area (image fit, text mono 12 scrollable, metadata card for PDF/video/office), then metadata rows 24 (key 12 `text.secondary`, value 12 `text.primary` right, mono for size/date).
- Footer: Soft `Open` button, full width. It is always on screen, so it does not take the accent.
- States: image (checkerboard 8px for transparency using `skeleton.base`), loading skeleton, "Preview unavailable" with icon and reason, large-file notice with `Open` action, multi-selection summary ("3 items selected · 1.2 MiB").
- Text previews read at most 1 MiB and display the first 64 KiB (or 2,000 lines, whichever comes first) with a truncation notice; images downscale to panel size; no autoplay.

## 5.20 Tooltip

`surface.tooltip.bg`, text `tooltip.text`, 12/16, padding 6 8, radius 4, max width 320, no arrow, shadow.1 + 1px border (10% white). Delay 600ms; dismissed on press; never contains interactive elements.

## 5.21 Split divider and resize handles

- 8px hit area; 1px line `border.subtle` centered; hover/drag line `accent`.
- Focusable: 2px ring on the hit area; arrows move 16px; Home/End jump to min/max; Enter resets 50/50; a11y separator with value.
- Double-click resets to 50/50.
- Cursor: `col-resize` / `row-resize`; while dragging, the pointer is shielded and the text selection is disabled.

## 5.22 Drag feedback

- **Drag preview**: stacked card 240px max width, `surface.overlay`, 1px border, radius 8, shadow.3, icon 20 + "3 items" 13/18 500; opacity 0.95; offset 12px from the pointer; hotspot at the pointer.
- **Folder target**: row/cell/sidebar/tab highlight per 5.1.
- **Pane drop target**: the whole pane gets a 1px accent dashed border inset 8 + `accent` at 5% background when hovering empty space; the message chip reads "Copy to Documents".
- **Invalid target**: `danger.muted` background, 1px danger border, chip "Can't drop here".
- **OS inbound drop**: full-window overlay with 1px dashed accent border inset 8, radius 8, center chip with icon 32 and 13/18 text.
- Modifier badge in the chip: `Copy` (Ctrl), `Move` (Shift), default per filesystem/setting.

## 5.23 Inline rename

- Input replaces the name cell: height 22, 13/18, `surface.inset`, 1px `accent` border, radius 3, padding 0 4; basename selected, extension untouched.
- Enter commits, Esc cancels, blur commits; invalid name shows a `danger` border and a 12/16 error line under the row (row grows by 16px while editing).
- IME composition is supported; arrow keys move within the text, not the list.

## 5.24 Trash banner

40px, `surface`, bottom border, info icon 16, text 13/18 `text.secondary` ("Deleted items stay here until you empty the Trash."), actions right: `Restore` (secondary), `Empty Trash` (danger ghost). When nothing is selected, `Restore` is disabled; `Empty Trash` is disabled when empty.

## 5.25 Conflict dialog

Title `An item named “main.rs” already exists`, then where each one comes from, with its date and size, and a badge with the newer one.

- The answers are tiles in two columns, each with its name and one line that says what it does. In windows under 660px high the line moves to the tooltip, so the footer stays in view.
- One conflict: `Skip`, `Keep Both`, `Rename`, `Rename Existing`, `Newer Only` and, between folders, `Merge`. Footer: checkbox `Apply to all remaining conflicts` at the left, `Cancel Job` (Quiet) and `Replace` (Primary).
- Several conflicts: the list of items and the same answers for all of them. None is Primary. Footer: `Cancel Job` (Quiet) and `Review One by One` (Soft).

## 5.26 Archive bar, compression dialog and folder window

- Bar above the files while a pane shows an archive: same metrics as the Trash banner (§5.24). Text `Viewing archive “name” (read-only)`, one line, truncated; action right: `Extract To…` (secondary).
- Compression dialog, 420px wide: name field with the resulting file name below it in 12/16 `text.muted` (an error replaces it in `danger`), then two rows of exclusive 28px choices that share the width, Format and Compression level. The chosen one has `accent.muted` fill and `accent` border. Actions: `Cancel`, `Compress`.
- Folder window (**Extract To…** and every other place that asks for a folder or an image): an explorer window of 920x600 centered on the window that asked and always above it. Bar of 48px above the status bar, `surface` fill and top `border.subtle`: folder icon in `accent`, what it is for in body medium, the folder in `text.secondary`, truncated, and at the right `New Folder`, `Cancel` (secondary) and the action (`accent`). For an image the icon is an image and there is no `New Folder`. With no folder on screen (Home, Trash, inside an archive) a note replaces the path and the action is disabled.

---

# 6. Iconography

## 6.1 UI icon style

- **Grid:** 16x16 with a 1px keyline padding (drawing area 14x14).
- **Stroke:** 1.5px, round caps, round joins, 1.5px minimum corner radius. No mixed stroke weights inside one icon.
- **Fill:** outline icons only, using `currentColor`. Fills are reserved for status dots (4px), the selected sort arrow, and the check mark.
- **Geometry:** straight horizontals/verticals on the pixel grid; 45° diagonals only for chevrons, arrows and the link badge. No perspective, no shadows, no gradients.
- **Optical size:** UI icons render at 16px; tabs at 14px (same drawing, 1px reduced padding); status bar at 12px (simplified variants for dots only).
- **Color:** inherits the text token of the parent (`text.secondary` by default, `text.primary` on hover, `accent` when active). Never multicolor.

Required UI set:
`back`, `forward`, `up`, `reload`, `home`, `search`, `close`, `plus`, `minus`, `chevron-down`, `chevron-right`, `chevron-left`, `ellipsis`, `sidebar`, `split`, `preview`, `list`, `details`, `grid`, `sort-asc`, `sort-desc`, `filter`, `folder`, `folder-open`, `file`, `star`, `bookmark`, `drive`, `usb`, `optical`, `network`, `phone`, `trash`, `trash-full`, `eject`, `mount`, `lock`, `eye`, `eye-off`, `check`, `warning`, `info`, `error`, `copy`, `cut`, `paste`, `rename`, `delete`, `restore`, `open-external`, `terminal`, `tag`, `recent`, `settings`, `shortcut`, `arrow-up-right`, `link`.

## 6.2 File-type icons

Strategy: **theme first, bundled fallback, always normalized**.

1. Resolve the exact MIME name in the active icon theme (freedesktop naming): `application/pdf`, `image-x-generic`, `video-x-generic`, `audio-x-generic`, `text-x-generic`, `x-office-document`, `x-office-spreadsheet`, `x-office-presentation`, `application-x-executable`, `package-x-generic`, `font-x-generic`, `text-html`, `application-json`, `inode-directory`.
2. If missing, try the MIME family icon (`image-*` → `image-x-generic`, `video-*` → `video-x-generic`, `text-*` → `text-x-generic`).
3. If missing, use the extension map (for example `.rs` → `text-x-generic`, `.pdf` → `application-pdf`, `.zip`/`.tar`/`.7z` → `package-x-generic`).
4. Final fallback: a bundled file-type icon (`assets/file-types`). All share one silhouette, a portrait sheet with a folded corner, so files never read as folders; color and drawing identify the type. From 64 px up a tag in the bottom-right corner shows the extension (up to 5 characters, 6 from 96 px). Windows always uses this set.

Thumbnails replace the icon for pictures and videos at any size, and for documents from 48 px up. Document thumbnails keep their own aspect ratio, with a 1 px `border.strong` hairline at 50% so white pages stand out on a light background. Video frames get the same hairline and a centered play mark (28% of the icon size) from 48 px up, except from 64 to 95 px, where it would collide with the tag. PDF, Illustrator, Photoshop, audio, font and video thumbnails show the extension in a dark tag at the bottom right from 64 px up; book covers and photos have no tag. Program icons are drawn as they are; shortcuts add a white arrow mark at the bottom right (30% of the icon size, from 32 px).

Rules:
- Icons are rendered into a 20x20 box at 90% fit for list/details, and into the configured grid size (16–256) with the same optical fit.
- Never recolor theme icons. They adapt through the theme's own dark/light variants.
- Overlay badges (10px, bottom-right, 2px `surface` cutout): symlink arrow, lock (no permission), danger dot (broken link), and a hidden-file dot when hidden files are shown.
- Unknown types always get the blank sheet with a gray corner, never a broken-image placeholder.
- Executable files use the theme's executable icon; scripts fall back to `text-x-script` when available.

## 6.3 Folder and special icons

- File views use the bundled folder SVG with an accent front, a paper edge and a short drawer pull. Active tabs and favorites repeat this glyph; inactive ones use an outline. Custom sidebar icons take precedence.
- Special places (Home, Desktop, Documents, Downloads, Pictures, Videos) use the matching theme icon when it exists (`folder-home`, `folder-documents`, …); otherwise the folder icon plus a 10px glyph badge.
- Trash uses `user-trash` / `user-trash-full`; the sidebar shows the full variant when the trash has items.
- Network and remote mounts use `network-workgroup` / `folder-remote` equivalents when available.
- The folder front follows the active palette in both themes.

## 6.4 Device icons

Custom 16px icons in the UI style (theme drive icons vary too much across desktops):

- `drive-ssd`: rounded rectangle with a small square indicator.
- `drive-hdd`: rounded rectangle with two stacked platters (two lines).
- `drive-usb`: rectangle with a connector stem.
- `drive-optical`: disc (circle with center hole).
- `drive-network`: globe/cloud outline.
- `phone`: rounded rectangle with a bottom dot.
- `trash`, `eject`, `mount`, `lock` as in the UI set.

Devices use `text.secondary`; the mounted volume's label uses `text.primary`; unmounted volumes are `text.disabled` with a lock icon when encrypted.

## 6.5 Sizes and DPI

| Context | Size |
|---|---|
| Sidebar, toolbar, menus | 16 |
| Tabs | 14 |
| Status bar | 12 (indicator glyphs) |
| File rows | 20 |
| Grid | 16–256 (setting) |
| Preview header | 16 |
| Dialogs | 32 (header), 16 (inline) |
| Empty states | 48 |
| App icon | 16 / 24 / 32 / 48 / 64 / 128 / 256 / 512 |

At fractional scale factors (1.25, 1.5, 1.75, 2) SVGs are rasterized at the physical pixel size and snapped to the pixel grid; 1px borders remain 1 logical px. Icons never scale below 16px or above 256px except the app icon.

## 6.6 Coherence with the desktop

- Follow the icon theme (Breeze by default on Plasma) for file types and special places; use only our UI and device glyphs where the theme is inconsistent.
- Do not mix icon packs: if the theme is missing, use the bundled fallback set consistently for that file type.
- The app icon is independent of the theme (it is the brand), but it should sit well next to Breeze icons: simple silhouette, no photorealism, no text.

---

# 7. Interaction and motion

## 7.1 Pointer and selection

- **Click** on a row selects it (replacing the selection) and focuses the file area.
- **Ctrl+Click** toggles; **Shift+Click** extends from the anchor; **Ctrl+Shift+Click** adds a range.
- **Empty ends of rows**: while the empty-space double click does something, a press before the icon or on the last 60 px of a List or Details row counts as empty space, so a listing that fills the pane still has some. Rows look the same but do not light up under the pointer there, and the icon and name always stand for the entry. Columns keep whole rows.
- **Click area** is a setting: by default a whole List or Details row stands for its entry. With "Icon or name only", hover, selection and clicks hug the icon and name, and the rest of the row behaves as empty space; a folder row is still a drop target from edge to edge.
- **Click on empty space** clears the selection; **drag on empty space** starts a marquee selection (1px accent border, 8% accent fill, additive with Ctrl).
- **Double-click** opens (folder navigates, file opens with the default app). Single-click-to-open is a setting; when enabled, hover shows a 24px chevron affordance and selection follows the pointer.
- **Middle-click** opens a folder in a new tab; on a file it opens the default app.
- **Enter** opens; **Ctrl+Enter** opens in a new tab; **Shift+Enter** opens in a new window (planned folder shortcut).
- **Right-click** selects the item under the pointer if it is not already selected, then opens the context menu.
- The selection anchor is preserved across sorting and directory updates; selected paths that disappear are dropped silently.
- Selection is never lost because a watcher refreshed the directory: entries are matched by path, not index.

## 7.2 Keyboard

`Ctrl` on Linux/Windows.

| Action | Shortcut |
|---|---|
| New tab / close tab | Ctrl+T / Ctrl+W |
| Next / previous tab | Ctrl+Tab / Ctrl+Shift+Tab |
| Tab 1–8 / last tab | Ctrl+1 … Ctrl+8 / Ctrl+9 |
| New folder | Ctrl+Shift+N |
| Edit location | Ctrl+L |
| Search | Ctrl+F |
| Command palette | Ctrl+J |
| Back / forward / up | Alt+Left / Alt+Right / Alt+Up (also Backspace for up when not editing) |
| Reload | F5 |
| Open / open in new tab | Enter / Ctrl+Enter |
| Rename | F2 |
| Move to Trash | Delete |
| Permanent delete | Shift+Delete (confirm) |
| Cut / copy / paste | Ctrl+X / Ctrl+C / Ctrl+V |
| Undo / redo file operation | Ctrl+Z / Ctrl+Shift+Z |
| Undo History | Ctrl+Alt+Z |
| Select all / deselect all | Ctrl+A / Ctrl+Shift+A |
| Toggle hidden files | Ctrl+H |
| Toggle preview | F11 |
| Toggle selection (focused) | Ctrl+Space |
| Quick preview of one file | Space |
| Toggle split view | F3 |
| Views: details / list / icons / columns / photos | Ctrl+Shift+1 / 2 / 3 / 4 / 5 |
| Focus first / second pane | Alt+1 / Alt+2 |
| Icon size | Ctrl+= / Ctrl+- / Ctrl+0 |
| Cycle regions | F6 / Shift+F6 |
| Context menu | Shift+F10 or the Menu key |
| Settings | Ctrl+, |
| Close overlay / clear | Esc |

Type-ahead: typing letters selects the next entry starting with the prefix (1 s buffer); repeating the same letter cycles its matches, unless a name starts with that letter repeated ("11" finds `11.txt`). A plain letter also finds its accented forms; an accented letter finds only itself. Type-ahead never opens files.

## 7.3 Focus

- Focus order in the window: path bar → sidebar → file view → second pane → status bar. F6 moves to the next region, Shift+F6 to the previous; within a region Tab moves between controls. (The tab strip and preview panel are reached with Tab, not F6.)
- A region shows its focus ring only for keyboard input. The file area keeps a "focused row" (1px inset ring) even when the window loses focus, drawn in `selection.inactive` tones.
- Dialogs trap focus and return it to the trigger on close.
- Hover never steals focus.
- Clicking a folder in the sidebar or the path bar moves focus to its listing, so typing and the arrows act there. Opening it with the keyboard leaves focus where it was.

## 7.4 Opening and renaming

- Inline rename via F2 or a slow second click on an already-selected name (after 500ms). The basename is selected; the extension is preserved.
- Enter commits, Esc cancels, blur commits. Invalid names keep the editor open with a danger border and an inline error.
- Opening a file with no associated app shows the "Open With" dialog (a menu of known apps + `Choose application…` via the portal).
- Executables are never executed by Cajonera: they open with the OS default app like any other file (features §4.15).

## 7.5 Drag and drop

- **Start:** press a selected row and move 4px. The drag preview appears after the threshold.
- **Modifiers:** Ctrl/Cmd = copy; otherwise move (the core copy-verifies-removes across filesystems). Shift has no effect on internal drops yet. Alt = link (P2).
- **Targets:** folder rows/cells, breadcrumb segments, sidebar places/devices, the other split pane, Trash, and the OS (drag-out).
- **Hover:** target highlight per 5.1; hovering an inactive tab for 600ms activates it, with the drag-over state of 5.6 while it waits, and the drag goes on (a tab itself takes no drop); hovering a breadcrumb segment for 600ms navigates into it (cancel on leave); resting on a collapsed sidebar section for 600ms opens it until the drag ends. Holding a folder row for ~75ms opens an anchored cascade panel of its contents (spring-loaded expansion, features §4.7); hovering a subfolder cascades further, up to 8 levels.
- **Auto-scroll:** within 24px of the top/bottom edge, speed ramps from 4 to 16px per frame.
- **Drop:** the operation is queued in the task center; the source selection stays until the operation commits.
- **Inbound OS drop:** files dropped anywhere in the window go to the current folder; dropped on a folder row they go into that folder.
- **Drag-out:** files and folders can be dragged to other apps (Wayland/Windows), with the OS-provided image and the current selection as payload.

## 7.6 Scrolling and zoom

- Wheel: 3 lines per notch (pixel deltas respected on trackpads).
- Shift+Wheel: horizontal scroll. Ctrl+Wheel: size of the icons or photos in the Icons and Photos views. Ctrl+= / Ctrl+- / Ctrl+0 equivalents.
- Scroll anchoring keeps the focused row visible when the directory updates.
- Smooth scrolling follows the platform; no custom inertia on KDE (winit/Wayland handles it).

## 7.7 Motion catalog

**Animates**

| Element | Spec |
|---|---|
| Hover / press / selection colors | 90 / 140 / 140ms ease-out |
| Focus ring | 90ms fade |
| Tab open/close | spring.tab (scale + width) |
| Preview panel / task popover | spring.panel (translate + fade) |
| Dialog enter/exit | 240ms emphasized (opacity + 4px translate), exit 140ms |
| Menus | 120ms fade + 2px translate |
| Toasts | 140ms slide + fade |
| Chips / expandable sections | 180ms |
| Progress | Indeterminate 1.4s loop; determinate width 180ms |
| Skeleton shimmer | 1.2s linear, loading only |
| Scrollbar | 150ms fade in/out |
| Drop target | 140ms background flash after drop |

**Does not animate**

- File rows appearing during a directory load (no stagger, no fade-in per row).
- Sorting reorder.
- Scrolling and pane resizing (direct manipulation).
- Window resize and split layout changes.
- Breadcrumb navigation (content swaps instantly; the new path paints in the same frame).
- Thumbnails decoding (they appear when ready; a 90ms opacity fade is allowed).
- Search result publication.

Reduced motion (`motion.instant`): tab/panel/dialog animations become instant, shimmer becomes a static 40% block, progress becomes a static bar; only the OS cursor and scrolling move.

---

# 8. App icon

## 8.1 Concept: "The Pulled Drawer"

A ink-blue rounded-square tile holds a small chest of drawers reduced to two shapes: a muted back drawer and a lavender front drawer with a single dark handle notch. It is a drawer, a stack and a file card at the same time. No wood, no brass gradient, no text.

## 8.2 Construction

- **Canvas:** 256x256, 8px grid. Tile inset 0, corner radius 58 (22.6%).
- **Glyph:** 128px wide (x 64–192), vertically centered (y 72–184).
- **Back drawer:** 128x44, radius 10, `#584891` (muted lavender), y 72.
- **Front drawer:** 128x64, radius 12, vertical gradient `#CDBBFF` → `#8A72DA`, y 120; 4px gap above.
- **Handle:** 48x12 capsule, radius 6, `#231841` at 72%, centered (x 104–152, y 146–158); 2px top highlight `#FFFFFF` at 18%.
- **Tile:** vertical gradient `#2A2D48` → `#121523`; 1px inner top highlight `#FFFFFF` at 6%.
- **Top edge of the front drawer:** 1.5px `#EBE2FF` at 40%.

## 8.3 Size ladder

| Size | Adjustments |
|---|---|
| 256 / 128 | Full construction with gradients and highlights. |
| 48 | Highlights removed; handle 12x3; tile radius 11. |
| 32 | Two drawers; handle 8x2.5; no highlight; tile radius 7. |
| 16 | Back drawer removed; front drawer 9x7 at (3.5, 5.5); handle 3x1.5; tile radius 4; flat lavender `#B9A5FF`. |

The silhouette (tile + drawer + handle notch) must remain readable at 16px in both light and dark panels; test on `#FFFFFF`, `#141724`, `#F5F6F5` and a photo wallpaper.

## 8.4 Symbolic variant

For menus, window icon fallbacks and small contexts: no tile; two stacked rounded bars with a handle notch, drawn in `currentColor`, 16px grid, 1.5px stroke. It must remain legible as a monochrome glyph.

## 8.5 Usage

- Clear space: 8% of the icon size on all sides (20px at 256).
- Never rotate, skew, add text, add a second accent, or place the tile on a circle.
- Export a `.desktop` icon set: 16, 24, 32, 48, 64, 128, 256, 512 into the hicolor theme, plus one 256 PNG for the window icon.
- The wordmark "Cajonera" is separate: `type.heading` weight 600, letter-spacing -0.2, `text.primary`; never baked into the icon.

## 8.6 SVG sketch

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">
  <defs>
    <linearGradient id="tile" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#2A2D48"/>
      <stop offset="1" stop-color="#121523"/>
    </linearGradient>
    <linearGradient id="front" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="#CDBBFF"/>
      <stop offset="1" stop-color="#8A72DA"/>
    </linearGradient>
  </defs>
  <rect width="256" height="256" rx="58" fill="url(#tile)"/>
  <rect x="1" y="1" width="254" height="254" rx="57" fill="none"
        stroke="#FFFFFF" stroke-opacity="0.06"/>
  <rect x="64" y="72" width="128" height="44" rx="10" fill="#584891"/>
  <rect x="64" y="120" width="128" height="64" rx="12" fill="url(#front)"/>
  <rect x="66" y="122" width="124" height="1.5" rx="0.75"
        fill="#EBE2FF" fill-opacity="0.4"/>
  <rect x="104" y="146" width="48" height="12" rx="6"
        fill="#231841" fill-opacity="0.72"/>
  <rect x="104" y="146" width="48" height="2" rx="1"
        fill="#FFFFFF" fill-opacity="0.18"/>
</svg>
```

This sketch is a construction reference, not final art; the 16/32 variants must be drawn and tested separately.

---

# 9. Accessibility

## 9.1 Targets

- WCAG 2.2 AA for all text and essential UI graphics; AAA for primary text where the palette already allows it.
- Keyboard-only operation of every feature (no pointer-only action).
- Screen-reader semantics for all interactive regions.
- No content lost at 200% text scale or 100–200% display scale.

## 9.2 Focus order and keyboard

- Regions in order: path bar → sidebar → file view → second pane → status bar; F6 / Shift+F6 cycles. The tab strip and preview panel are reached with Tab.
- Within the file area: Up/Down move the focused row, Left/Right collapse/expand or move between split panes, Home/End jump, PageUp/PageDown page, Enter opens.
- Dialogs trap focus, set initial focus to the first meaningful control (not the close button), and restore focus on close.
- Esc precedence: closes the topmost menu/overlay, then exits search, then clears selection (matches shortcuts §2).
- Every icon-only button has a label and a tooltip including its shortcut.

## 9.3 Semantics and announcements

- File area: `listbox` (multi-select) for List/Icons; `grid` + `row` + `columnheader` for Details; each row exposes name, type, size, modified.
- Tabs: `tablist` / `tab` / `tabpanel`; sidebar: navigation list with sections; split divider: `separator` with value; menus: `menu` / `menuitem` with roving focus.
- Live announcements (polite): selection count, search result count, operation progress milestones (every 25%), operation completion; errors (assertive).
- Status bar text is available as a description of the file area; toasts are announced but never steal focus.
- Progress bars expose value/min/max; indeterminate state is announced as "in progress".

## 9.4 Contrast and color

- Text >= 4.5:1, large text >= 3:1, focus indicators and essential boundaries >= 3:1 (see 4.4).
- Selection, error and drop states never rely on color alone: they add an underline, icon, border pattern or text.
- The accent is not used as the only carrier of meaning (active tab also has a border and bold title; sorted column also has an arrow).
- Test both themes with a color-blind simulation; the violet accent and the amber warning differ in luminance, not only hue.

## 9.5 Motion

Follow the OS "reduce motion" setting. Reduced motion removes tab/panel/dialog springs, shimmer and progress animation (static 40% bar), keeping only opacity changes <= 90ms. No flashing above 3 Hz; no parallax; no auto-playing media.

## 9.6 Scaling and text

- All row heights are **min-heights**, not fixed heights, so text scaling cannot clip labels; at >= 125% text scale the effective density drops one step (3.6).
- Toolbar clusters reflow into the overflow menu rather than truncating labels.
- Truncated text always has a tooltip with the full value.
- Icons scale with the display factor, not with the text scale; hit targets grow with text.
- Test at 100%, 125%, 150%, 200% display scale and 200% text scale.

## 9.7 Hit targets

Minimum 24x24 logical px, 28x28 preferred for icon buttons, 4px minimum gap between adjacent targets. Rows and menu items are full-width targets. Resize handles are 8px but visually 1px.

## 9.8 Language and localization

- English default; the other nine languages are complete catalogs. Strings live in `rust-i18n` catalogs; no concatenation, no hardcoded plurals (CLDR categories).
- Layout tolerates 30% text expansion; buttons size to content with a minimum, never a fixed width.
- Dates, numbers and sizes follow the active UI locale; sizes use binary units (KiB/MiB/GiB).
- LTR only in v1; layouts use logical start/end so RTL can be added later without redesign.

## 9.9 Acceptance checklist

- Tab through the whole app: every stop visible, logical, and operable with Enter/Space.
- Operate the file manager without a mouse: navigate, select, copy, rename, delete, search, split, preview.
- Screen reader smoke test on the file area, menus, dialogs and toasts.
- Contrast test every token pair in CI.
- Reduced-motion run: no springs, no shimmer.
- 200% text scale: no clipped labels, no overlapping controls.

---

# 10. KDE Plasma / Wayland notes

## 10.1 Window decorations

- Prefer **server-side decorations** (KWin titlebar) when the platform provides them. Never draw a second titlebar.
- At the pinned Rune rev, Wayland uses client-side decorations (`sctk-adwaita`), so v1 must ship the CSD fallback: a 32px bar with KWin's button order and side (read from the platform settings), a drag region on the tab strip's empty space, and no custom shadow or corner rounding. Whether Plasma/Wayland ends up SSD or CSD is an open question until tested on the real machine.
- The app never draws its own window shadow or rounded window corners under KWin; the compositor owns them.

## 10.2 Fonts

- Use the system UI font through fontconfig (KDE's configured font), not a bundled replacement. The `font.ui` stack is a fallback chain, not an override.
- Respect KDE's font DPI and text scaling; sizes in this document are px at 96 DPI and must be converted from the system's scale factor.
- Mono font for sizes, paths, permissions and MIME; if the system mono is missing, fall back to the next in `font.mono`.

## 10.3 Dark / light and accent

- Dark is the first-run theme. The setting offers System, Dark, Light, Dark Gray, Dark Legacy and Light Rose. System follows the freedesktop color-scheme preference and flips live without restart.
- Cajonera keeps its own purple accent in v1 (identity). Following the KDE accent color is P2 and must never break contrast.
- A custom accent also rebuilds `color.surface.hover` and `color.surface.active`: `color.surface` mixed with the accent, 12% and 18% in the dark themes, 5% and 10% in light. Without a custom accent the values of §4.2 and §4.3 apply.
- Theme switches re-resolve themed icons and thumbnails; no restart.

## 10.4 Blur and transparency

- Optional blur only behind transient overlays (menus, dialogs) when KWin blur is available and enabled; fallback is an opaque `surface.overlay`.
- Never blur the main window content and never rely on blur for contrast.
- Window transparency is opt-in (`appearance.opacity`, 40–100, default 100). At 100 the native window stays opaque. The setting is eased before it reaches the backgrounds (`alpha = 1 - 0.5·((100 - opacity) / 60)^1.5`), because anything bright behind a window stands out: the first steps barely show and the minimum lets half through. The window switches between opaque and transparent when the slider is released, never during a drag. Where that rebuilds the native window (Windows, X11), Settings is raised back in front of it.
- Below 100 the root has no fill: each window region (tab strip, sidebar, toolbar, command bar, pane content, drawer, dividers, inspector, status bar) paints exactly one translucent fill, so the result is even. In the drawer that is one fill for each part: floor, walls, corners and front; its cards and buttons stay solid. A background image and the fill over it add up to the same opacity.
- Text, icons, thumbnails, controls, menus, dialogs, popovers, sheets and the Settings window stay solid. The contrast targets of §4.4 assume an opaque window: at low opacity, legibility depends on what is behind it.
- No acrylic/vibrancy effects on the file area.

## 10.5 Scaling

- Test 100%, 125%, 150%, 175%, 200%. Snap 1px lines to the physical pixel grid; never let a border disappear at 125%.
- Icons rasterize at the physical size; thumbnails request the nearest larger bucket of 128/256/512.
- Window size and split positions restore per display configuration; clamp to the current work area.

## 10.6 Integration

- Clipboard via Rune's Wayland clipboard path (`wl-data-control` / X11 fallback); file copy/paste uses `text/uri-list`-compatible payloads (`ClipboardContent::with_files`), tested against Dolphin and Nautilus.
- Drag and drop in/out via Wayland; mount and device integration through udisks2; trash via the freedesktop trash spec.
- "Open with" through `xdg-desktop-portal`; notifications through the desktop's notification service for long operations when the window is unfocused (rune-notify).
- Register as a handler for `inode/directory`, ship a `.desktop` file. Single-instance and "open in existing window" are P2.
- Session restore: tabs, split state, paths, view mode, sort, window geometry.

## 10.7 What to avoid

- GNOME-style header bars or a global menu in v1; the CSD fallback is a single 32px bar, not a stacked header.
- Custom titlebar buttons on the wrong side, or duplicating KWin's controls.
- Hardcoded fonts, ignoring text scaling, or fixed row heights that clip.
- Polling watchers on local mounts, or blocking network mounts on the UI thread.
- Any decoration that fights the compositor: fake shadows, square corners over rounded ones, transparent backgrounds.
- Tray icons and background daemons in v1.

---

# 11. Do / avoid

**Do:** compact rhythm, one accent, 1px discipline, clear active pane, keyboard parity, honest progress, calm empty states.

**Avoid:** glassmorphism, card-on-card layouts, gradients in chrome, neon or multiple accents, zebra stripes, hover movement, staggered file animations, modal dialogs for routine actions, hidden scrollbars that never appear, text below 11px.

---

# 12. Rune implementation map

This table grounds each design area in the capabilities of the pinned Rune revision.

| Design area | Rune building blocks |
|---|---|
| App shell, window, state | `AppSpec`, `WindowSpec`/`SharedWindowSpec` (`App::shared_window`, `rune::run_windows`), app state struct, `view()` |
| Sidebar + main + optional inspector | `rune-kit` shell `SplitView` (`Sidebar`, `SidebarSection`, `SidebarRow`, `SidebarToggle`, `SidebarPeek`, `Toolbar`, `Page`) |
| Tabs | `shell::TabStrip` (keyed tabs, open/close springs, drag reorder, tear-out, overflow) |
| Split panes | `SplitPane` (horizontal/vertical, min sizes, keyboard separator, `overlay_below`) |
| Details table | `Table` + `TableState` (virtualized rows, sticky/resizable header, sortable, multi-select, frozen columns) |
| List view | `El::virtual_rows` with a custom row builder |
| Icon grid | `El::virtual_grid_sections` with `GridSection` (or a custom virtual source); no ready-made icon grid widget |
| Sidebar tree (P2) | `rune-kit` `Tree` + `TreeModel`, `FileTree` |
| Context menus | `context_menu(key, trigger, point)` + `Menu`/`MenuItem`; `on_secondary_press` for the point |
| Dialogs / overlays | Rune overlay primitives on the window layer; `WindowSpec` for OS-level modals if needed |
| Drag and drop | `on_drag`/`Drag`, `accepts_drag`, `on_drop_hover`, `on_drop_files`, `drag_out`/`DragItem` |
| Clipboard | `Tx::copy_rich(ClipboardContent::with_files)`, `Tx::paste`, primary selection offer |
| Thumbnails and icons | `ImageCache::load_scaled`, `themed_icon(names)`, `pixels_fit` |
| Background listing, metadata, thumbnails, search | `task::spawn`, `task::serve`, `Latest<T>`, `notify` watcher feeding `AppSpec::poll` |
| Progress and task center | app state + `Live<T>`/`Tracked` values, `Tx::live_only` for high-frequency progress |
| Theme and tokens | `Kit`/`Theme` tokens or a custom theme module; `Tx::set_color_scheme`, `ColorScheme::System`, `Cx::system_dark()` |
| Motion | Rune springs, `El::live_*` for opacity/translate, `Tx::instant()` for reduced motion |
| Fonts | `AppSpec` fonts/families; system family list from `font.ui` |
| i18n | `rust-i18n` catalogs (ten languages), CLDR plural categories |
| Accessibility | `El::role`, `label`, `focusable`, `on_a11y_action`, focus routing |

Known implementation risks: the icon grid is app-assembled, not a kit widget; file-manager-grade DnD between panes is app plumbing on top of Rune's primitives; Rune is pre-release and pinned to a `dev` revision.

---

# 13. v1 scope and open decisions

**In v1:** List / Details / Icons views with configurable icon size; tabs; split view (side-by-side default, stacked allowed); sidebar with places, bookmarks, devices, trash; breadcrumbs + editable path; on-demand search (this folder, optionally subfolders); context menus; preview/info panel; status bar + task center + toasts; trash; settings; properties; English and Spanish; dark and light themes.

**Out of v1 (P1/P2):** gallery view, tags, quick-look overlay, column reordering, in-app shortcut remapping (config overrides are v1), global search index, theme following the KDE accent, tray icon, background daemon, cross-window tab dragging.

**Open decisions to validate with prototypes:**
1. Preview panel on by default for the first run, or off? (Current spec: off, remembered.)
2. Split view threshold at 660px main-area width: confirm against real 680px windows.
3. 64px default grid icon vs 96px: validate on 1080p and 1440p.


---