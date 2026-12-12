# Rune feasibility review for Cajonera

Date: 2026-12-11 · Reviewer: feasibility QA auditor (subagent) · Status: complete

Audited against Rune at revision `45c195d24a0bd86f388a9f17d3a4446b45262c8f`
(`git log -1`: "feat(rune-kit): support runtime markdown diagram/math renderers and non-generic GPU effect entry (#6398)").
Method: shallow clone of https://github.com/anomalyco/rune into a temp directory, then source inspection with
`git grep` and direct file reads. No Rune build was run; claims are read from the pinned source.

Claim sources: `docs/architecture.md` §5.3-5.4, `docs/design.md` §12, `docs/research/rune.md`.

Status legend: **CONFIRMED** = exists at this rev with the claimed shape; **DIFFERENT** = capability exists
under another name/shape; **MISSING** = not at this rev; **UNVERIFIABLE** = could not be settled from source.

## Result table

| # | Claim | Status | Evidence (path:line at the pinned rev) | Impact / recommendation |
|---|---|---|---|---|
| 1 | `rune_kit::shell::SplitView` with `Sidebar`, `Toolbar`, `Page`, inspector | CONFIRMED | `crates/rune-kit-core/src/shell/split.rs:170`; re-export `shell/mod.rs:39` | Use as the outer shell; sidebar, toolbar, inspector and main pane are all first-class. |
| 2 | `Sidebar::virtual_rows` | CONFIRMED | `crates/rune-kit-core/src/shell/sidebar.rs:112` | Virtualized places/devices/favorites; keys must be scoped by the app. |
| 3 | `SidebarSection`, `SidebarRow`, `SidebarToggle`, `SidebarPeek` | CONFIRMED | `crates/rune-kit-core/src/shell/mod.rs:36-39` | All shell pieces exported at `rune_kit::shell`. |
| 4 | `rune_kit::Table` + `TableState` | CONFIRMED | `crates/rune-kit-core/src/containers/table/view.rs:435`, `table/state.rs:27` | Details view is covered by the kit (virtual rows, header, resize, reorder). |
| 5 | `TableState::multi_select` (+ `selected`, `selected_len`) | CONFIRMED | `crates/rune-kit-core/src/containers/table/state.rs:98,170-171` | Shift range, Ctrl toggle and Ctrl-A available; app still owns entry ids. |
| 6 | `TableColumn`, `Cell`, `SortDir`, `Table::on_sort` | CONFIRMED | `containers/table.rs:110,265`; `SortDir` re-export `table.rs:53`; `view/builder.rs:82` | Matches the design: `on_sort(Fn(&mut S, &str, SortDir, &mut Tx))`. |
| 7 | `Tree` + `TreeModel`, `FileTree`, `FileNode`, lazy branches | CONFIRMED | `crates/rune-kit-core/src/tree.rs:131,166,222,225`; `tree/file_tree.rs:77,82`; exports `lib.rs:398-407` | Folder-tree mode is feasible; `insert_branch`/`set_branch`/`reveal` exist. |
| 8 | `TabStrip` with drag reorder, tear-out, overflow, `title_floor` | CONFIRMED | `shell/tab_strip.rs:610`; `TabGroup*`/`TearOut` `shell/mod.rs:41`; `title_floor` `tab_strip.rs:677` | Tabs as designed; tear-out types exist though Cajonera defers tear-out. |
| 9 | `SplitPane` (H/V, min sizes, keyboard, `overlay_below`) | CONFIRMED | `shell/split_pane.rs:175,203-347` | Recursive splits and ratios persist in app state via `on_change`. |
| 10 | `context_menu(key, trigger, point)` + `Menu`/`MenuItem` + `on_secondary_press` | CONFIRMED | `overlays/menu/mod.rs:44`; `el/handlers/press_drag.rs:135` | Signature is `context_menu(key, trigger: El, point: Option<PointerPress>) -> Menu`; store the press point as planned. |
| 11 | `El::virtual_rows` | CONFIRMED | `crates/rune/src/el/virtual_rows/builders.rs:101` | Core virtualization works for list rows and the sidebar. |
| 12 | `El::virtual_rows` with grid sections (`GridSection`) | **DIFFERENT** | `El::virtual_grid_sections` `el/virtual_rows/sections.rs:181`; `GridSection` `sections.rs:16` | Grid sections are not a `virtual_rows` mode: call `El::virtual_grid_sections` with `GridSection [{count, header_height, sticky}]`. Same module, different method. |
| 13 | `virtual_row_heights`, `virtual_row_estimates`, `El::virtual_items` | CONFIRMED | `builders.rs:317`; `estimates.rs:69`; `items.rs:110` | Variable heights and app-supplied virtual sources available if the table is not enough. |
| 14 | `on_drag` + `Drag` fields | CONFIRMED | `el/handlers/press_drag.rs:171`; `Drag` `el/handlers.rs:93` | `phase, x/y/w/h, start_x/y, dx/dy, clicks, cancelled(), escaped()` all present. |
| 15 | `accepts_drag`, `on_drop_files`, `on_drop_file_handles`, `on_drop_text`, `on_drop_hover`, `on_drop_move` | CONFIRMED | `el/drop.rs:470,372,405,432,485,497` | OS file drop in is fully covered, including accept/reject predicates. |
| 16 | `drag_out` + `DragItem`, `DragImage`, `DragOutcome` | CONFIRMED | `press_drag.rs:198`; `rune-transfer/src/drag_out/mod.rs:123,477`, `drag_image.rs:10` | Drag out to other apps is feasible; `DragItem::data` and `DragImage::hotspot` exist. |
| 17 | `DragPayloadHandler`, `AcceptsDragHandler`, `AcceptsPayloadHandler`, `PayloadDropHandler`, `PayloadHoverHandler`, `DragPreviewHandler` | CONFIRMED | `el/handlers/drag_drop.rs:57-88`; exported `el.rs:94-100` | Internal pane-to-pane payload DnD has the typed handlers the design assumes. |
| 18 | `Tx::copy_rich` + `ClipboardContent::with_files` | CONFIRMED | `crates/rune/src/clipboard/tx.rs:171`; `rune-transfer/src/clipboard/content.rs:152` | File clipboard is supported; still test `text/uri-list` interop with Dolphin/Explorer (open question in research). |
| 19 | `Tx::paste`, `Tx::offer_primary_selection` | CONFIRMED | `runtime/input/api.rs:310`; `clipboard/tx.rs:111` | Paste and Linux primary selection available; primary is a no-op off Linux. |
| 20 | `Keybind` | CONFIRMED | `crates/rune/src/input/chord.rs:316`; exported `lib.rs:190` | `Keybind::new("mod+t")`, `matches`, `matches_tx`, per-platform chords all exist. |
| 21 | `App::shortcuts` | **DIFFERENT** | No such API. Actual: `AppSpec::on_key` `tooling.rs:50`; `App::on_key_capture` `app/options.rs:136`; `El::on_key`/`on_key_preview` (handles macros, `el/handlers/handles.rs`) | Build the central keymap yourself: `App::on_key_capture` for globals, `AppSpec::on_key` as fallback, `El::on_key_preview` for focused views, `Keybind` for chord matching. No shortcut registry to port. |
| 22 | `App::on_key`, `on_key_capture`, `El::on_key`, `on_key_preview` | CONFIRMED | `tooling.rs:50`; `app/options.rs:136`; `el/handlers/handles.rs` | Routing order is documented in `crates/rune/README.md` ("Key routing"). |
| 23 | `ImageCache::load`, `load_keyed`, `load_scaled` | CONFIRMED | `rune-image/src/cache/load.rs:30,111,173` | Thumbnail pipeline is feasible; keyed cache dedupes. |
| 24 | `themed_icon` | CONFIRMED | `rune-image/src/freedesktop.rs:94` (ImageCache method); `ImageCache` exported `crates/rune/src/lib.rs:181` | Signature needs theme, size and scale: `themed_icon(names, theme, size_pt, scale)`. Freedesktop lookup works on Linux; on Windows fall back to your own icons. |
| 25 | `El::pixels_fit` + `SurfaceFit` | CONFIRMED | `crates/rune/src/el/visuals/image.rs:27`; `rune-image/src/place.rs:16` | Draw decoded thumbnails with fit modes. |
| 26 | `region`, `memo` | CONFIRMED | `crates/rune/src/memo/region.rs:30`; `crates/rune/src/memo.rs:661`; exported `lib.rs:213-215` | `memo(id, version, build)` and `region(id, build)` both exist for per-pane isolation. |
| 27 | `Tracked`, `Selector`, `Live` | CONFIRMED | `rune-core/src/tracked.rs:89`; `rune-core/src/selector.rs:125`; `rune-core/src/live.rs:190` | Fine-grained invalidation as designed. |
| 28 | `El::live_opacity` + `Tx::live_only` | CONFIRMED | `crates/rune/src/el.rs:639` (macro); `el/tx.rs:475` | 60-120 Hz progress/meters without view commits. |
| 29 | `task::spawn`, `serve`, `spawn_after`, `queue`, `spawn_reply`, `rune::machine` | CONFIRMED | `rune-core/src/task.rs:161,176,192`; `task/queue.rs:9`; `task/reply.rs:169`; `rune-core/src/lib.rs:21` | File workers fit `spawn`/`serve`; `serve` is exactly the "receiver + each" pattern for a watcher thread. |
| 30 | `Latest<T>`, `Waker` | CONFIRMED | `rune-core/src/latest.rs:105`; `rune-core/src/lib.rs:89` | Latest-wins debounced background work, waker type `Arc<dyn Fn() + Send + Sync>`. |
| 31 | `AppSpec::poll` (+ `setup: fn(&mut S, Waker)`) | CONFIRMED | `crates/rune/src/tooling.rs:46` and `tooling.rs:36` | Exactly the design's "wake from workers, drain in poll" model. |
| 32 | `App::on_ready` | CONFIRMED | `crates/rune/src/app/hooks.rs:703` | Defer indexing/metadata scans to keep the first frame fast. |
| 33 | `Kit::from_palette(PaletteSeed)`, `Kit::neutral` | CONFIRMED | `rune-kit-core/src/tokens/palette.rs:97` (`PaletteSeed` at :11 with `bg, fg, accent`); `tokens/neutral.rs:17` | Single palette source for dark/light as designed. |
| 34 | `tok::theme(dark)`, `tok::accent` | CONFIRMED | `rune-core/src/tok.rs:171,215` | Built-in tokens available; `rune::Theme::from_json` (`rune-core/src/theme.rs:119`) for custom themes. |
| 35 | `ColorScheme`, `Tx::set_color_scheme`, `Cx::system_dark` | CONFIRMED | `crates/rune/src/window/color_scheme.rs:25` (`System/Light/Dark`); `el/tx/window.rs:193`; `runtime/cx.rs:594` | Follow the KDE dark/light setting at runtime. |
| 36 | `El::role`, `El::label`, `El::focusable`, `El::on_a11y_action` | CONFIRMED | `el/a11y/properties.rs:14-20`; `el/focus.rs:713`; `el/a11y/actions.rs:40` | Accessibility map in design §12 is grounded. |
| 37 | `App::window` | **DIFFERENT** | No `App::window`. Actual: `WindowSpec`/`SharedWindowSpec`; `App::shared_window` `app.rs:483`; `AppHandle::open_shared_window` `app/handle.rs:220`; free `rune::run_windows` `tooling.rs:333` | Multi-window/dialog support exists but not as `App::window`. Use `SharedWindowSpec` + `App::shared_window`; keep OS-level modals on `WindowSpec`. |
| 38 | `Tx::popup_menu` | CONFIRMED | `crates/rune/src/popup_menu/mod.rs:162` | Native OS context menus available as an alternative to kit menus. |
| 39 | `Menubar`, `MenubarMenu`, `native_menu_bar`, `Shortcut` | CONFIRMED | `overlays/menu/menubar.rs:314,189`; `menubar/native.rs:397`; `shortcuts/parse.rs:27` | Menu bar and global shortcuts are possible. |
| 40 | `SegmentedControl::as_tabs` | CONFIRMED | `rune-kit-core/src/controls/segmented.rs:432` | Lighter tab alternative exists. |
| 41 | `Combobox`, `PopupList` | CONFIRMED | `overlays/combobox.rs:553`; `PopupList` exported `lib.rs:266` | Search/filter overlays available. |
| 42 | `rune::grid` helper | CONFIRMED | `crates/rune/src/el/grid.rs:207` | Low-level character grid; not an icon-grid widget (as the research already says). |
| 43 | Headless `Runtime` + `frame`, `find`, `presented`, `accessibility_json`, `accessibility_action`, `pointer_down/up` | CONFIRMED | `crates/rune/src/runtime.rs:489`; `runtime/api/frame.rs:11`; `api/elements.rs:25,217`; `api/a11y.rs:18,69`; `runtime/input/api.rs:98-99` | UI tests without a window are viable; `Env` is required at construction. |
| 44 | `rune-i18n` exists and is a workspace member | CONFIRMED (nuance) | `crates/rune-i18n/Cargo.toml`; root `Cargo.toml:22` (member) vs `Cargo.toml:89-120` (`default-members` excludes it) | It is in `members` but NOT in `default-members`; `cargo check` on the workspace skips it unless `--workspace` or an explicit `-p rune-i18n`. Cajonera must add it as an explicit dependency. |
| 45 | `rune-i18n` API: `Key::named`, `PluralKey::named`, `I18n::text`, `negotiate`, `system_languages` | CONFIRMED | `crates/rune-i18n/src/catalog.rs:458,479`; `i18n.rs:126,119`; `system.rs:20` | English + Spanish catalogs are feasible; uses ICU4X on native, `Intl.*` on web; needs the `codegen` feature for build-script catalog generation. |
| 46 | `rune-media`: `Player`, `Thumbnails`, `Recorder`, `AudioOutput`, `probe_media` | CONFIRMED | `rune-media/src/video/player.rs:65`; `video/thumbnails.rs:216`; `recorder/mod.rs:155`; `audio/mod.rs:144`; `video/probe.rs:102` | Preview panel media support exists. |
| 47 | `AppSpec` fields `init`, `scenes`, `fonts`, `families`, `setup`, `poll`, `on_key` | CONFIRMED | `crates/rune/src/tooling.rs:17-50` | Matches the research summary of `AppSpec::new(...)`. |
| 48 | `pdf-preview` feature | CONFIRMED (nuance) | `crates/rune/Cargo.toml` default features include `pdf-preview`; `crates/rune-image/Cargo.toml:9` | The feature exists, but at this rev it is ON by default, not opt-in as the research implies. Can be disabled with `default-features = false` if the binary size matters. |
| 49 | `native-file-dialog` feature | CONFIRMED | `crates/rune/Cargo.toml` `[features]` (non-default) | Opt in for Open/Save/folder dialogs; on Linux it uses the XDG portal over zbus, so KDE Wayland should work if the portal is installed. |
| 50 | `tooling` feature for release headless modes | CONFIRMED | `crates/rune/Cargo.toml` `[features]` | Release builds need `tooling` for `--snap/--tree/--script`; debug builds always have them. CI snapshots should build debug or enable `tooling`. |
| 51 | Wayland support, `x11` default feature, `wl-clipboard-rs` fallback | CONFIRMED | `crates/rune/Cargo.toml` default features (`x11`, wayland-csd-frame/title); `crates/rune-transfer/Cargo.toml:9-17` | Wayland-only builds: `default-features = false` then re-enable what you need; clipboard falls back to `wl-clipboard-rs` without X11. |
| 52 | Rune version `0.0.1`, pre-release, pinned dev rev | CONFIRMED | `crates/rune/Cargo.toml:3`; clone at `45c195d...` | No semver; keep one pin across `rune`, `rune-kit`, patches and `.rune-pin.json`, and run `rune check` in CI. |

Totals: **52 claims checked - 49 CONFIRMED, 3 DIFFERENT, 0 MISSING, 0 UNVERIFIABLE.**

## Blockers and workarounds

No hard blocker: every capability Cajonera v1 needs exists at the pinned rev. The three mismatches are naming/shape
issues, each with a direct replacement:

1. **Icon grid (DIFFERENT).** The design assumes `El::virtual_rows` supports grid sections. Use
   `El::virtual_grid_sections(cols, cell, sections, key, build)` with `GridSection::new(count)`
   (`.header_height(..)`, `.sticky()`) instead, or `El::virtual_items` with a custom `VirtualItems` source.
   Selection/marquee stays app-owned either way.
2. **Shortcut registry (DIFFERENT).** There is no `App::shortcuts`. Implement the central keymap with
   `App::on_key_capture` (globals, runs before focused controls), `AppSpec::on_key` (fallback), `El::on_key` /
   `El::on_key_preview` (focused pane), and `Keybind` for chord parsing/matching. The documented routing order is
   in `crates/rune/README.md` ("Key routing").
3. **Window API (DIFFERENT).** Use `WindowSpec`/`SharedWindowSpec` with `App::shared_window` or
   `AppHandle::open_shared_window`; `rune::run_windows` is a free function, not `App::run_windows`.
4. **i18n setup.** `rune-i18n` is a workspace member but not a default member and is not re-exported by `rune`.
   Add it explicitly to Cajonera's `Cargo.toml` (same git rev, or path during development), enable its `codegen`
   feature in the build script, and verify the ICU4X dependency set compiles under the same `[patch.crates-io]`
   block as Rune.

## Feature-gated / unstable notes

- Rune is pre-release (`rune` 0.0.1, no releases; consumption is a pinned `dev` rev). Treat every API as unstable.
- `tooling` gates release headless/snapshot CLI flags; `keys-overlay` extends it.
- `pdf-preview` is a default feature at this rev (can be turned off); AVIF and JPEG XL image decoding are
  opt-in `rune-image` features; `native-file-dialog`, `hot` and `macos-background-cursor` are non-default.
- Wayland-only builds can disable the default `x11` feature; clipboard then uses the Wayland data-control path.
- No `#[unstable]` markers were found; the instability is the whole pre-release pin, not individual APIs.

## Environment

Dev host: Windows 11, x86_64-pc-windows-msvc. Target: Arch Linux + KDE Plasma 6 + Wayland.
KDE-specific Wayland behavior (decorations, blur, fractional scale) remains untested hands-on and is still the
main open question from `docs/research/rune.md` §8.
