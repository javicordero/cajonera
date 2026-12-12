# Strata deep dive: code-level patterns for Cajonera

**Subject:** Strata 1.3.1, a Linux file manager built on Rune, MIT (`Copyright (c) 2026 LGSE Ltd.`).
**Repository:** <https://github.com/lgse/strata>
**Commit read:** `ec418e0ddc66f4c340c1471a5f7f1651f3b7e3a0` (2026-12-11). A shallow clone in a temporary directory; nothing in this repo was modified.
**Author:** research subagent for Cajonera (project #003).
**Date:** 2026-12-11.
**Companion documents:** `docs/research/file-managers.md` (landscape summary), `docs/architecture.md` (Cajonera's plan), `docs/research/rune.md` (Rune APIs).

All Strata paths below are relative to the Strata repository root at that commit. Code excerpts are short quotations for study, not ready-to-paste code; see §7 for attribution.

---

## 0. Executive summary

1. **Scale.** Strata is 11 crates plus a test peer, about **582,000 lines of Rust** in `crates/` at this commit (counted over `*.rs`, including tests), version 1.3.1, edition 2024, `rust-version = 1.99.1`, Linux only (Wayland and X11), MIT.
2. **Rune is the edge, not the core.** Rune appears only in `strata-platform`, `strata-kit`, `strata-components`, `strata-gallery` and `strata-app`. `strata-fs`, `strata-core`, `strata-preview` and `strata-desktop` are Rune-free but **not GLib-free**: GIO/GLib is the filesystem and desktop substrate.
3. **A real app is a part registry.** `strata-app` registers 53 UI parts into nine slots (`Tabs`, `Location`, `Sidebar`, `View`, `Drawer`, `Footer`, `Ambient`, `Overlays`, `Dialogs`), each part with per-tab or per-window scope, lifecycle hooks, commands and a poll.
4. **The file views are custom.** Strata builds its own virtualized `Collection` on top of Rune's `virtual_rows`, then `ListTable`, `IconsGrid` and Miller `Columns` on top of it. `rune-kit` is used for controls and theme, not for the file table or split views.
5. **Listing is bounded and staged.** A load is cancellable, capped (250,000 entries, 10 s), stamp-first, batch-streamed, metadata-filled in a parallel second pass, then published in 128-row first paint and adaptive chunks with an 8 ms slice budget.
6. **Watching is coalesced, not raw.** GIO monitors feed a merge state machine (`Upsert`/`Remove`/`Move`/`Rescan`, 4,096-change cap, 100 ms flush), identity-checked departure detection, silly-rename deferral and a separate freshness scheduler for mounts that stop answering. At this commit there is **no `watch.rs` or `watchpoll.rs`** (see §4.3).
7. **Search is an in-memory shared index.** 200,000 entries / 64 depth / 10 s by default, a fair bounded walk, top-100 binary heap ranking, parallel scoring above 50,000 items, publication every 50 ms, coverage reasons and index refresh on directory changes.
8. **Operations are descriptor-relative and paranoid.** `O_PATH` pins, `renameat2(RENAME_NOREPLACE)` ladders, per-mount name profiles and capabilities, a source manifest that gates deletion after moves, staged replace/merge with put-back, leftovers recovery and replayable undo.
9. **Previews are hostile-input code.** Every native decoder runs in a bubblewrap sandbox with Landlock ABI 3 and a seccomp filter; failure is closed and never retried unsandboxed.
10. **Measured Rune reality.** Strata publishes Rune baselines: empty folder ≈ 145-147 MiB PSS and ≈ 560-600 ms to settle; 99,998 images ≈ 253 MiB peak process-tree PSS and ≈ 0.88-0.95 s settled after optimization (`docs/performance-baseline.md`, `docs/performance/large-directory-open.md`).
11. **No split panes.** The mature Rune file manager ships Miller columns, tabs and multiple windows, but not recursive split panes. The only "split" is the preview drawer (`strata-app/src/shell/chrome.rs:460`).

---

## 1. What Strata is

From `README.md`: "A fast, keyboard-first file manager for modern Linux desktops", designed for Omarchy and Wayland, also running on X11. It has three browser modes (Columns, Icons, List), tabs, filtering and recursive fuzzy search, rich previews, a devices rail, properties, custom actions, themes, 10xer (zen) mode, an in-app updater and a `--portal` file-chooser service.

Scale at this commit:

| Crate | `*.rs` files | Rust lines |
| --- | ---: | ---: |
| `strata-app` | 726 | 206,887 |
| `strata-components` | 452 | 111,673 |
| `strata-fs` | 477 | 131,862 |
| `strata-desktop` | 108 | 20,396 |
| `strata-gallery` | 69 | 29,176 |
| `strata-platform` | 120 | 28,626 |
| `strata-preview` | 114 | 27,026 |
| `strata-qa` | 43 | 9,780 |
| `strata-kit` | 59 | 8,335 |
| `strata-core` | 37 | 7,548 |
| `strata-test-support` | 4 | 504 |
| **Total** | **2,209** | **581,813** |

Counted with PowerShell over `crates/**/*.rs` (`Get-Content | Measure-Object -Line`); tests are included, so treat the number as scale, not as production code.

---

## 2. Workspace and crate split

### 2.1 The crates

`docs/workspace.md` is the authoritative layering map. Summarized:

| Crate | Role | Links Rune? | Notable external deps |
| --- | --- | --- | --- |
| `strata-core` | Model, localization catalogs, storage, I/O error text, logging, trusted commands, UI-thread guard, file-activity registry | No | `gio`, `glib` |
| `strata-preview` | Sandbox launcher, preview helper, document parsers, preview types | No | `gio`, `glib`, `poppler`, `gdk-pixbuf`, `calamine`, `docx-rs`, `quick-xml`, `resvg` |
| `strata-fs` | Listing, operations, trash, volumes, search, jobs, actions, **browser state** | No | `gio`, `glib`, `pango`, `ignore`, `image`, `rustix`, `ring`, `frizbee`, archive crates (`zip`, `tar`, `sevenz-rust2`, `zstd`, `bzip2`, `lzma-rust2`) |
| `strata-desktop` | Portal/D-Bus setup, updater, integrations, settings, tab sessions, key catalog and xkbcommon | No | `gio`, `glib`, `xkbcommon` |
| `strata-qa` | The `--qa` protocol and session engine | No | none (toolkit- and GLib-free) |
| `strata-test-support` | Test helpers that need no UI toolkit | No | `glib`, `rustix`, `tempfile` |
| `strata-platform` | Linux shims for what Rune does not ship: DnD, clipboard, foreign parenting, single instance, GLib bridge/loop | **Yes, `rune` only** | `zbus`, `tokio`, `wayland-*`, `x11rb`, `glib` |
| `strata-kit` | Strata's look on `rune-kit`: theme mapping, icon catalogs, density, text size, transparency, `overrides.toml`, bundled font | Yes | `rune`, `rune-kit`, `syntect` |
| `strata-components` | Pure, accessor-driven file-manager UI components: collections, views, chrome, previews, dialogs, controls | Yes | `rune`, `rune-kit`, `syntect` |
| `strata-gallery` | Component showcase scenes | Yes | `rune`, `rune-kit` |
| `strata-app` | Shell, slots, parts, startup, settings UI, chooser portal, sandboxed thumbnail worker, hosts, QA backend | Yes | `rune`, `rune-kit`, `rune-fx`, `wgpu`, `gio`, `glib`, `xkbcommon` |
| `strata` (root) | The `strata` binary (`src/main.rs`) and integration tests | Via `strata-app` | - |

### 2.2 Dependency choices that reveal the design

- **UI:** Rune + `rune-kit` + `rune-fx`, `wgpu 30.0.1`. Rune is pinned once in the root `Cargo.toml` and every Rune line and patch shares one URL and revision.
- **Linux substrate:** `gio`/`glib`/`gio-unix`, `pango`, `xkbcommon`, `wayland-client`/protocols, `x11rb`, `zbus`, `rustix`, `libc`.
- **Filesystem:** `ignore` (walking with gitignore-style overrides), `image`, `png`, `ring` (content digests), the archive crates above, `poppler-rs`, `gdk-pixbuf`, `resvg`, `syntect`, `pulldown-cmark`, `html5gum`, `quick-xml`, `calamine`, `docx-rs`, `rquickjs`.
- **State and text:** `serde`, `serde_json`, `toml`, `rust-i18n`.
- **Network for updates only:** `ureq` with `rustls`/`ring`.
- **No tokio in the UI path.** `tokio` is a workspace dependency of the single-instance/platform shim (zbus); the rest of the app uses `futures-lite`/`futures-channel` and GLib's main context.

`deny.toml` enforces the layering: shared crates never depend on Rune or Rune-side crates; `strata-platform` depends on `rune` alone; `strata-components` never depends on `strata-platform` or a shared crate; `strata-app` is the only crate joining both sides. It also bans `gtk4`, `gdk4`, `gdk4-wayland`, `gdk4-x11`, `sourceview5`, `gstreamer` and `gstreamer-app` workspace-wide, and restricts `gdk-pixbuf` to `strata-preview` (`docs/workspace.md`).

### 2.3 Pinning Rune

Root `Cargo.toml`:

```toml
rune = { version = "0.0.1", git = "https://github.com/anomalyco/rune", rev = "6d488408af517569e0aaabf7e122e61d09cba4ec", default-features = false, features = ["accessibility", "dbus", "svg", "x11"] }
rune-kit = { version = "0.0.1", git = "https://github.com/anomalyco/rune", rev = "6d488408af517569e0aaabf7e122e61d09cba4ec" }
rune-fx  = { version = "0.0.1", git = "https://github.com/anomalyco/rune", rev = "6d488408af517569e0aaabf7e122e61d09cba4ec" }
```

The comment above it records why the feature set is trimmed: Rune's defaults minus `embedded-fonts`, `wayland-csd-frame`/`wayland-csd-title` (Strata windows are borderless with custom chrome), the macOS-only `metal-backend`, web-only `jspi`/`web-video`, `hunspell`, `png`, and the MPL-2.0 audio decoders. `[patch.crates-io]` pins `winit`, `parley_engine`, `wgpu-hal`, `naga` and the `accesskit_*` crates to the same revision. This is exactly the "every Rune line and patch shares one URL and one rev" rule Cajonera's architecture already states.

**Takeaway for Cajonera:** our two-crate split matches the *direction* of Strata's layering (Rune at the edge, shared logic below), but Strata shows that "shared logic" in a Linux file manager naturally grows into several crates: a preview/sandbox crate, a platform-shim crate and a component/kit layer. Our plan to stay at two crates is defensible for v1; the module boundaries should mirror Strata's crate boundaries so extraction is cheap later.

---

## 3. How Strata consumes Rune

### 3.1 App entry and hosts

`src/main.rs` is one call: `strata_app::run(std::env::args_os())`. The window is created in `strata-app/src/host/windowed.rs`:

```rust
let app = rune::App::new(AppSpec {
    poll: Some(poll),
    on_key: Some(commands::on_key),
    fonts: FONTS,
    families: FAMILIES,
    ..AppSpec::new("Strata", SIZE, unused, shell::view)
})
.compositor(crate::fx::FxCompositor::with_look(|app: &App| &app.look))
.on_close_request(on_close_request)
.on_close(close_window)
.on_quit(quit_window)
.on_field_menu(menus::open_field_menu)
.on_modifiers(shell::modifiers)
.on_focus(focused)
.on_visibility(shell::window_shown)
.on_rest(on_rest)
.args(rune_args)
.window_options(WindowOptions {
    borderless: true,
    transparent: true,
    ..WindowOptions::default()
});
```

Then `app.init(...)` supplies the state and `on_window(...)` binds native handles (clipboard, DnD, window handle) once the window exists. The process sets `rune::set_app_id(APPLICATION_ID)`, registers `rune::fast_exit(strata_core::storage::writer::flush_at_exit)`, and runs `app.try_run()`.

The app is not `Runtime::new` directly in production; `runtime` exists for tests/QA (`strata-app/src/host/offscreen.rs` builds `rune::App::new(AppSpec { ... })` for headless runs, and `strata-app/src/qa` drives it through the `strata-qa` backend).

### 3.2 Slots and parts: the view structure

`strata-app/src/slots.rs` defines nine slots (`Tabs`, `Location`, `Sidebar`, `View`, `Drawer`, `Footer`, `Ambient`, `Overlays`, `Dialogs`; `docs/workspace.md` names the original eight, and `Ambient` is the code's ninth for non-modal overlays) and a `Part` trait:

```rust
pub(crate) trait Part: Sized + 'static {
    const PLACE: Place<App>;
    const SCOPE: Scope = Scope::Tab;      // or Scope::Window

    fn new(setup: &Setup<'_>) -> Self;
    fn listen(_setup: &Setup<'_>) -> Option<Listener<App>> { None }
    fn publish(_app: &mut App) {}
    fn caught_up(_app: &mut App) {}
    fn customized(_app: &mut App) {}
    fn switched(_app: &mut App, _tx: &mut Tx) {}
    fn tab_hidden(_app: &mut App, _tx: &mut Tx) {}
    fn tab_shown(_app: &mut App, _tx: &mut Tx) {}
    fn poll(_app: &mut App, _clock: f64, _tx: &mut Tx) -> bool { false }

    const COMMANDS: &'static [Action<App>] = &[];
    fn keyboard(_app: &App) -> Option<Holds> { None }
}
```

The `parts!` macro in `strata-app/src/lib.rs` registers **53 parts** and generates: the `App` struct fields, a `Built` state, `TabParts` (only per-tab parts), `swap_parts` for tab switching, and the ordered `PARTS` list. Registration order is z-order within overlay slots and the order in which parts receive queued browser events. A slot with no part adds no element, accessibility node or focus stop.

This is directly applicable to Cajonera's `views/` plan: instead of hand-wiring every view into one `view()` function, register parts with a `Place` and let the shell compose them. It also gives a clean answer to "what state belongs to a tab vs the window" (`Scope`).

### 3.3 Views

A file view is a `Part` whose `PLACE` is `Place::View(View { ... })`:

```rust
pub(crate) struct View<S: 'static> {
    pub(crate) build: Build<S>,
    pub(crate) shows: fn(&str) -> bool,
    pub(crate) focus: &'static str,
    pub(crate) supports_type_grouping: bool,
    pub(crate) rechecks: VisibleDepths,
    pub(crate) apply: fn(&mut S, Change, &mut Tx) -> bool,
    pub(crate) returns: Option<fn(&S) -> bool>,
    pub(crate) pointer_at: Option<PointerAt<S>>,
    pub(crate) end_gestures: fn(&mut S),
    pub(crate) rows: Rows<S>,
    pub(crate) editing: Editing<S>,
    #[cfg(feature = "qa")]
    pub(crate) probe: Probe<S>,
}
```

`strata-app/src/list/part.rs` shows the pattern: `SinglePane` supplies the behavior shared by List and Icons (rename, fills, autoscroll, clicks, layout key, loading skeleton), and `Part` glues it to the slot. Columns, Icons and List consume the same queued `BrowserEvent` stream; none owns independent filesystem or navigation state (`docs/architecture.md` in Strata says this explicitly).

### 3.3.1 Event inbox

Because `Browser` observers fire inside GLib dispatch while Rune owns app state, observers only queue updates:

- `strata-app/src/slots/inbox.rs`: `Update<S> = Box<dyn FnOnce(&mut S, &mut Tx) -> bool>`, `Queued<S> { tab, source, update }`, `Source::{Event { rows }, Outcome, Service}`.
- Outcome events (transfer started/finished, operation failed, rename completed, leftover review, ...) are kept even for hidden tabs; progress and listing events can be dropped because a rebuild replaces them.
- `strata-app/src/host/queues.rs` registers each window's queue and `wake_pending()` wakes every live window with pending updates via `AppHandle::update_if(shell::settle)`.

**Takeaway:** our `poll.rs` "drain events with a time budget" plan should adopt the *queue of closures* shape and the outcome/listing distinction; it is what keeps Rune's retained state coherent when events arrive from GLib or other windows.

### 3.4 Virtualization

The core of the UI is a custom `Collection<S>` in `strata-components/src/collection/element/mod.rs`, built on Rune primitives:

```rust
let rows = col()
    .key(ROWS)
    .w_full()
    .pt(top_pad)
    .growth(GrowthSpec::default())
    .instant_changes()
    .virtual_rows(
        lines,
        row_height,
        move |s: &S, line| Cow::Owned(key_map.line_key(src, line)),
        move |s: &S, line| row::build_line(&build_cfg, &frame, &build_map, s, line),
    )
    .virtual_rows_version(((cfg.version)(s), per, len, map.fingerprint()))
    .on_visible_rows(move |s: &mut S, r| route::on_visible(&visible_cfg, s, r, &visible_map, shown));
```

and a scroll viewport:

```rust
let viewport = col()
    .key(VIEWPORT)
    .w_full()
    .grow(1.0)
    .min_h(0.0)
    .scroll(ScrollSpec { stick_bottom: false })
    .on_scroll_offset(move |p: ScrollPos| { /* live scroll, stuck header, feed, followers */ })
    .on_layout_tx(move |s: &mut S, r, tx| route::on_layout(&layout_cfg, s, r, tx));
```

`Lines` (`strata-components/src/collection/element/lines.rs`) turns a count, row height, viewport width and height into uniform rows or grid lines, so the same collection serves the List table (one entry per line), the Icons grid (`per_line` from width) and Columns. `col()` also provides the stuck group header, the marquee overlay, the empty state and edge scrollbars.

`ListTable` (`strata-components/src/list_table/mod.rs`) composes this with a heading strip, column layout/resizing, a columns menu, sort intents and per-row cells. `IconsGrid` composes it with tile metrics and captions.

**Takeaway:** `virtual_rows` + `virtual_rows_version` + `on_visible_rows` is the actual virtualization contract a Rune file manager uses. Design Cajonera's table/grid around it from the start (with a `Lines`-style abstraction), rather than around `rune_kit::Table` alone.

### 3.5 Tabs

Tabs are a window-scoped part (`strata-app/src/tab_strip.rs`) built on `strata_components::tabs::{BrowserTabsState, Tab, TabOpen, TabsIntent}` and, for drag/tear-out types, `rune_kit::shell::{TabDragState, TabTearMove, TabTearOut, TabWords, TearOutSpec}`. `shell::tabs::Tabs` in `strata-app/src/shell/tabs.rs` owns the window's tab list and what each hidden tab keeps; `TabParts` parks per-tab parts, and `swap_parts` swaps them in on a tab switch. Tab restore lives in `strata-desktop/src/tabs_session`.

### 3.6 Split panes: Strata doesn't have them

A grep over `crates/` finds no use of `rune_kit::SplitPane` or `rune_kit::shell::SplitView`; the only split is the preview drawer (`strata-app/src/shell/chrome.rs:460`, "The shown view, inside the drawer's split when there is a drawer"). Multi-pane browsing is done with Miller `Columns` (each column is its own collection), tabs and multiple windows.

**This matters for Cajonera:** our v1 plan includes recursive split panes (`PaneNode::Split`) plus a `rune_kit::SplitPane` shell. The closest peer, mature enough to be at 1.3.1, chose not to ship split panes. That does not make them impossible (rune-kit has a `SplitPane` primitive per our Rune research), but it is a strong signal that the surrounding state (per-pane browser, focus, DnD targets, session restore, tab parking) is a large multiplier. Consider a simple two-pane split first, or defer splits to v1.1.

### 3.7 Sidebar

`strata-app/src/sidebar.rs` is a `Part` in the `Sidebar` slot. It renders standard places, pinned folders and device rows as separate sections; folder pinning, reordering and external drops have dedicated policies (`sidebar/drops`, `pin`, `reorder`, `devices/*`). Pinned places are stored in the GTK bookmarks file (§4.12), so GTK dialogs and Strata agree. The chooser reuses the sidebar with a local-only filter.

### 3.8 Footer / status bar

`strata-app/src/footer.rs` places `strata_components::footer::Footer`, fed by a `count` module that computes a cheap `PollKey` (active depth, request id, selection count, filter counts, date format and a 30 s bucket for relative dates) and skips work when nothing changed. The footer shows: shortcut reference hint, clipboard status, 10xer prompt/chord/range, filter/search text, running jobs, item counts and selection details (kind breakdown, known sizes, "size includes selected files only"), plus a live-region announcement for multi-selection. `count.rs` asks the browser for metadata only for selected entries that still lack it.

**Takeaway:** treat the status bar as a *derived, poll-diffed* part with its own cheap key, and keep user-visible strings in the locale catalog (`CountWords` is a struct of closures, not hard-coded text).

### 3.9 Threading, GLib and the waker

The production app runs a GLib `MainContext` on Rune's UI thread. `strata-platform/src/glib_loop/mod.rs` documents the bridge:

> GLib callbacks wake Rune via `AppHandle::update_if` because under a covered Wayland window `Waker` only requests a withheld redraw and overdue `wake_after` timers run at Rune's 250 ms `TimerFrame` stall interval, whereas `update_if` runs immediately during drain.

A helper thread queries the context's file descriptors/timeout and wakes the UI thread; the UI thread pumps GLib with a budget in `poll` (`GlibLoop::pump_until`). This is an important Rune-specific pitfall for Cajonera's wake adapter: `Waker` alone is not enough in all window states.

---

## 4. Pattern catalog

### 4.1 Directory listing and cancellation

**Where:** `strata-fs/src/adapters/local_files/native.rs`, `strata-fs/src/app/browser.rs`, `strata-fs/src/app/browser/loading.rs`.

Load parameters (`strata-fs/src/app/browser.rs`):

```rust
const MAX_DIRECTORY_ENTRIES: usize = 250_000;
const DIRECTORY_LOAD_TIME_BUDGET: Duration = Duration::from_secs(10);
const NATIVE_DIRECTORY_BATCH_SIZE: usize = 512;
const REMOTE_DIRECTORY_BATCH_SIZE: usize = 128;
const PEEK_MAX_ENTRIES: usize = 64;
const PEEK_TIME_BUDGET: Duration = Duration::from_secs(3);
const METADATA_FILL_TIME_BUDGET: Duration = Duration::from_secs(5);
const MAX_PENDING_FILL_LOCATIONS: usize = 1024;
const COALESCE_ENTRIES: usize = 2048;
const REMOTE_FLUSH_CAP: usize = 512;
const CAMERA_FLUSH_CAP: usize = 32;
const REMOTE_FLUSH_DELAY: Duration = Duration::from_millis(50);
```

A native scan (`NativeScan::scan` in `native.rs`):

1. Reads a **directory stamp** (identity/change stamp) and sends it on a oneshot *before* listing, so the browser gets `DirectoryEvent::Stamp` first.
2. Reads names through `local_operations::list_folder(path, &mut |chunk| ...)`, checking cancellation, deadline and `max_entries` for every name; hidden names come from the mount's hidden-name table, mounted children from the mount table.
3. Follows symlinks/mounts only when needed, probing folder stamps through the mount lane.
4. Probes `access::can-trash`/`access::can-delete` on one real entry (not on the directory itself, because `$HOME` can't be trashed while its children can).
5. Fills metadata for the rest in parallel with `std::thread::scope`, width `min(available_parallelism, 8)` (`local_files/fill.rs`).
6. Emits `Batch`, optional `MetadataIncomplete`, `ListingDigest` (a names digest) and `Finished { truncated, can_trash, can_delete }`.

Every step runs inside a **mount lane** (`mount_lanes::run_joined_in`) with `Class::Interactive` or `Class::Background`, so a mount that stops answering cannot block every other load forever. The returned `LoadHandle` is a cancel closure that aborts the GLib task:

```rust
let task = glib::MainContext::default().spawn_local(async move { /* scan */ });
LoadHandle::new(move || { task.abort(); })
```

`strata-fs/src/app/browser/loading.rs` routes events: native batches are staged for sorting/publication; remote batches keep the first batch and coalesce the tail; a request outside the open-load gate is a peek. A failed/short background reload can **keep the previous listing** (`keep_listing`), and a truncated result is checked against the complete listing before being accepted.

**Cajonera decision: ADOPT.** This maps almost one-to-one onto our `ListDir`/`ListingBatch`/`ListingDone` events; add the stamp event and the "keep the old listing on a failed background reload" rule. Our `CancelToken` + generation should stay; Strata's `LoadHandle` is the same idea expressed as a closure.

### 4.2 Staged publication and adaptive chunking

**Where:** `strata-fs/src/app/browser/publication.rs`.

```rust
const FIRST_PUBLISH_COUNT: usize = 128;
const STAGE_INLINE_LIMIT: usize = 512;
const INITIAL_PUBLISH_CHUNK: usize = 512;
const MIN_PUBLISH_CHUNK: usize = 128;
const MAX_PUBLISH_CHUNK: usize = 2048;
const PUBLISH_CHUNK_BUDGET: Duration = Duration::from_millis(12);
const PUBLISH_SLICE_BUDGET: Duration = Duration::from_millis(8);
```

- A `PublicationPlan` captures request id, total, focused row, selection positions, `take_focus` and the terminal payload (`LoadFinished` or `SortingFinished`). Progress is a separate cursor, so a tail can advance while the terminal event waits.
- Up to 512 rows publish inline; larger loads paint the first 128 rows immediately, then continue from a GLib idle source at priority 130 (after GDK redraw at 120, before default idle at 200), with an 8 ms slice and a chunk size that halves when a chunk takes > 12 ms and doubles when it takes < 6 ms.
- Each chunk re-checks the request id; a stale publication is dropped. Selection is applied only against the final rows.
- `strata-app/src/shell.rs` raises the tail chunk to **131,072** rows:

```rust
/// Tail chunk size for Rune's staged publication: first paint still lands 128 rows
/// immediately, and larger tails avoid repeated O(k) virtual-list key scans (Rune #203).
const RUNE_TAIL_PUBLISH_CHUNK: usize = 131_072;
```

**Cajonera decision: ADOPT the staging and adaptive budget; ADAPT the chunk sizes after measuring.** Rune #203 (O(k) key scan per length change) is a real constraint we must design around: prefer few, large publications over 128-row dribbles for huge directories, and never re-publish a whole directory per metadata update.

### 4.3 Watching directory changes

**Important discrepancy:** at commit `ec418e0` there is **no `watch.rs` and no `watchpoll.rs`** in Strata (the only `watch.rs` is `strata-app/src/theme/watch.rs`, a theme watcher; there is also `strata-fs/src/adapters/volume/mount_watch.rs`). The earlier landscape summary in `docs/research/file-managers.md` mentions them, presumably from a different checkout. The current watcher stack is:

| Concern | File |
| --- | --- |
| Create/release GIO monitors off the UI thread | `strata-fs/src/adapters/local_files/monitors.rs` |
| Coalesce monitor events into `DirectoryChange` | `strata-fs/src/adapters/local_files/monitor_changes.rs` |
| Apply changes to the browser, defer during operations, batch bursts | `strata-fs/src/app/browser/directory_changes.rs`, `live_changes.rs` |
| Re-list folders when a monitor cannot be trusted (network, blind mounts, power saver) | `strata-fs/src/app/browser/freshness.rs` |
| Mount-table changes | `strata-fs/src/adapters/volume/mount_watch.rs` |

Key mechanics in `monitor_changes.rs`:

```rust
pub(super) const MAX_PENDING_MONITOR_CHANGES: usize = 4_096;

pub(super) enum PendingMonitorChange {
    Upsert(Location),
    Remove(Location),
    Move { from: Location, to: Location },
    Rescan,
}
```

- Events are keyed and merged (`merge_pending_change`), e.g. `Move` then `Remove` becomes `Rescan`; a `Rescan` absorbs everything. Above 4,096 pending changes the map is cleared and replaced by one `Rescan`.
- A 100 ms GLib timeout flushes the map. Before flushing, it checks whether the watched folder itself departed; after, an identity-checked departure probe (`ItemIdentity`, `departed_from`) runs off the UI thread through a mount lane.
- `AwaitedHints` drops a `Created`/`Changed` event when its `ChangesDoneHint` arrives; `NumberedNames` defers events on KDE/GTK "silly rename" leftovers (`#12345`) until a folder read knows whether the name is ours.
- Hidden entries are filtered unless `include_hidden`, except the watched folder's own departure.
- `Drop for ConnectedMonitor` sets `cancelled`, removes the timeout, aborts the departure task, disconnects the handler, and the monitor itself is released on the monitors worker.

`live_changes.rs` adds burst control: changes less than 100 ms apart share a burst; once a burst's columns exceed 100,000 entries of cost, further changes queue and flush every 100 ms until an interval is quiet, so a huge copy into an open folder does not cause O(n²) row splices.

**Cajonera decision: ADOPT the coalescing state machine, overflow-to-Rescan, hidden filtering and departure probe; ADAPT the transport.** We plan `notify` + `notify-debouncer-full`, which already pairs renames and coalesces, but we still need our own merge rules for moves/removes and a rescan fallback for overflow. Strata's GIO monitor source is worth keeping in mind for remote locations later (GVfs), where inotify does not exist. The silly-rename logic is KDE-relevant: on Plasma, hidden `#NNNN` names appear during deletes, so filter them.

### 4.4 Freshness for slow or blind mounts

**Where:** `strata-fs/src/app/browser/freshness.rs`.

```rust
const FOCUSED_INTERVAL: Duration = Duration::from_secs(3);
const VISIBLE_INTERVAL: Duration = Duration::from_secs(15);
const RELIST_DUTY: u32 = 10;
const UNCHANGED_BEFORE_SLOWING: u32 = 20;
const MOST_SLOWING: u32 = 4;
const POWER_SAVER_SLOWING: u32 = 4;
const UNREACHABLE_RETRY: Duration = Duration::from_secs(30);
const RELIST_AFTER_AWAY: Duration = Duration::from_secs(30);
```

The scheduler re-lists visible folders that other writers can change, or that have no live monitor, using `FileSource::check_stamps` (one background job per mount), with backoff when nothing changes, a power-saver multiplier, "blind mount" tracking when monitors cannot be trusted, and a `ColumnNotResponding` notice. Inputs come from window presence (`Focused`/`Visible`/`Hidden`), the visible scope, power saver and the "Watch network folders" preference.

**Cajonera decision: ADOPT a simplified version.** Our plan already has polling as a fallback for network filesystems; this is the missing policy (when to poll, how to back off, how to notice a dead mount). It is particularly relevant on KDE with SMB/NFS mounts and on laptops on battery.

### 4.5 Search engine

**Where:** `strata-fs/src/services/search.rs` and `search/{walk,scoring,session,refresh,pattern,exclusions,directory,mount_lane}.rs`.

Defaults:

```rust
pub const RESULT_LIMIT: usize = 100;
const PUBLISH_INTERVAL: Duration = Duration::from_millis(50);
const MIN_REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const MAX_INDEX_ENTRIES: usize = 200_000;
const MAX_INDEX_DEPTH: usize = 64;
const INDEX_TIME_BUDGET: Duration = Duration::from_secs(10);
const INITIAL_DIRECTORY_BATCH: usize = 1;
const MAX_PENDING_DIRECTORIES: usize = 4_096;
```

- **Index:** an in-memory `SharedIndex` (RwLock over `{ revision, items, indexing, coverage }`) shared by every search session that walks the same roots with the same limits (a weak registry). Sessions subscribe to `IndexChanged` broadcasts. The index is **not persistent**.
- **Walk:** `ignore::WalkBuilder` with standard filters, hidden filtering, generated-tree override globs (`node_modules`, `target`, `.cargo/registry`, ...), a fair `BinaryHeap` of directory tasks with per-directory batch sizes that adapt to entries seen, nested-mount boundaries, a per-mount lane for remote slices, and budgets for time/entries/depth/pending dirs. `SearchCoverage` records which limits were hit.
- **Publish:** pending items flush every 50 ms (or at 256 items), then broadcast.
- **Ranking:** a bounded `BinaryHeap` keeps only the best `limit` matches. Score is a tier packed into the high bits: exact/substring in name (5), substring in path (4), word matches in name (3) or path (2), fuzzy subsequence (1); within a tier, position, length, directory bonus and depth penalty. Above 50,000 indexed items it splits the index across up to 4 threads (`std::thread::scope`).
- **Session:** each `SearchHandle` owns a query worker that drains queued commands, keeps the newest query, rescores when the query or index revision changed, and otherwise scores only appended items. Results describe a consistent snapshot (`indexing`, coverage, has_more, candidates).
- **Refresh:** directory changes request a coalesced rescan (minimum 1 s between starts); renames rebase index roots; a replacement index is walked and adopted atomically with a bumped revision.

Unicode care is real: `fold_for_search` lowercases, folds `İ`/`ı` to `i`, NFC-normalizes, and keeps a fast ASCII path.

**Cajonera decision: ADAPT.** Our v1 has no index and a 10,000-result cap; Strata demonstrates that (a) a persistent database is not needed for whole-home instant search, (b) the right bound is a top-N heap, not "walk everything and keep hits", and (c) coverage reporting ("partial search - raise limits") is essential UX. Keep our v1 walker, adopt the bounded ranking and coverage vocabulary now, and keep the UI contract index-friendly for v2. Do not copy the index in v1 - it is a shared, refresh-maintained subsystem with its own failure modes.

### 4.6 Local operations and the copy engine

**Where:** `strata-fs/src/adapters/local_operations/` (dozens of modules), with the engine under `copy_engine/`.

Foundations:

- **`FsOps` seam** (`fs_ops.rs`): every syscall goes through a seam so tests can inject failures and so a mount's quirks are handled in one place. `OffMain` marks values that must stay off the UI thread.
- **Descriptor-relative operations:** parents are opened as `OwnedFd`s, children addressed by `(dirfd, name)`, so a rename/copy cannot escape the opened folder if the path changes underneath.
- **`Pinned`**: an `O_PATH` hold on an item that nothing else proves, compared through the mount's identity rule (`compare`, `Proof::{Same, Different, Unproven}`).
- **Mount profiles** (`mount_profile.rs`, `volume/mounts.rs`, `volume/names.rs`): each mount has a filesystem family (`Fat`, `Ntfs3`, `Fuse`, `Smb`, `Other`, ...), identity traits (inode numbers real/renewed/made up, birth times), coarse timestamp window, and a `NameProfile` (POSIX or Windows rules, trailing dots, reserved device names, encoding, byte/UTF-16 limits, case folding). Capabilities are learned once and cached per `MountKey`.

Placement (`placement.rs`) is a no-clobber ladder with verification:

```rust
pub(super) enum PlaceError {
    Exists, CrossDevice, Unsupported, InvalidName, IntoItself,
    Changed,
    /// The outcome could not be proven, so both names were kept.
    Unconfirmed,
    Io(Errno),
}
```

- First rung: `renameat2(RENAME_NOREPLACE)`. Then fallbacks for filesystems that do not support it: exchange, link+unlink, set-aside hidden name, numbered names (`name (2)`), with `ENOTSUP`/`EOPNOTSUPP` (and NFS's `ENOTSUPP` 524) detected.
- After placing, the target's identity/attributes/link target are verified against what was recorded; a mismatch is `Unconfirmed`, never a silent success.
- `NUMBERED_NAME_ATTEMPTS = 10_000` bounds numbering so a filesystem lying with `Exists` cannot loop forever.

Copy engine API (`copy_engine/entry_points.rs`):

```rust
pub(in crate::adapters::local_operations) struct Options {
    pub names: NamePolicy,
    pub workers: Option<usize>,
    pub manifest: bool,
    pub durable: bool,
    pub unlinks: Option<Arc<Unlinks>>,
}

pub(in crate::adapters::local_operations) async fn copy_local(
    source: PathBuf, destination: Destination, options: Options,
    progress: Option<Rc<TransferProgressTracker>>, cancellable: &gio::Cancellable,
) -> Result<Copied, glib::Error>
```

`Destination` is `New(target, taken)` or `Merge(folder, placing)`; copies can go to a stage (`copy_to_stage`) or in place (`copy_in_place`). The engine is descriptor-based, uses a bounded worker queue shared with deletions (`work_queue.rs`), records a **manifest** of the source tree (identity, link count, size, mtime, ctime, content digest via `ring`) and deletes a moved source only if it is unchanged since it was read (`manifest/deletion.rs`). Hard links are tracked through an `Unlinks` registry so deleting one name does not invalidate the others. `SourceSnapshot::holds` compares identity, times and link counts, with special cases for coarse FAT timestamps and filesystems with made-up birth times.

Durability (`barrier.rs`) is per mount family: FAT/ntfs3 need `syncfs` plus a directory fsync; FUSE daemons differ; SMB needs a per-file fsync (server FLUSH); on kernels before 5.8 `syncfs` reports no writeback errors, so each file is synced. This is the most advanced part of the engine and is driven by real bug reports, not speculation.

Progress (`progress.rs`):

```rust
pub(super) const TRANSFER_PROGRESS_INTERVAL: Duration = Duration::from_millis(33);
pub(super) const BYTE_PROGRESS_MIN_FILE_SIZE: u64 = 8 * 1024 * 1024;
```

- Shared atomics (`bytes`, `files`) are folded into the UI tracker by a 33 ms GLib timer; progress is emitted at most every 33 ms, immediately when the last file completes.
- Byte-level callbacks are only used for files ≥ 8 MiB; smaller copies stay on GIO's cheaper path.
- Totals reconcile estimates with what the filesystem actually reported: over-estimates are added as "excess" instead of making the bar jump backwards.

**Cajonera decision: ADOPT the manifest-before-delete rule (our plan's "copy-verify-then-delete" needs exactly this), the no-clobber ladder idea, the mount name profile concept, and the 33 ms progress throttle. ADAPT the scope:** a full per-mount durability and identity engine is a multi-person-year subsystem. For v1, implement: descriptor-relative copy with `O_NOFOLLOW` where appropriate, temp file + fsync + rename, `RENAME_NOREPLACE` with a simple fallback, a manifest of `(identity, size, mtime, digest)` before deleting a moved source, and clear partial-failure reporting. Then grow the mount quirks guided by tests on NTFS/exFAT/SMB, not all at once.

### 4.7 Conflict, replace and merge

**Where:** `strata-fs/src/adapters/local_operations/replacement/{plan,merge,replace,stage,staged}.rs`, `strata-app/src/conflict_dialog.rs`.

`ReplacePlan` decides how to put the source at the target name:

```rust
pub(in crate::adapters::local_operations) enum ReplaceStrategy {
    PlaceSource,
    Staged(Removal),
}
pub(in crate::adapters::local_operations) enum Removal {
    Trash,
    Trashed(Option<ItemIdentity>),
    Without(Displacement),
}
```

- If the source is a move within one mount and the target is a directory on the same device, a plain rename is enough (`PlaceSource`).
- Else if the target can be trashed, trash it first (`Removal::Trash`), then place the source; if placement fails afterwards, the app must be able to put the original back.
- Else set the original aside under a hidden name (`Without`), place, and put it back if placing fails; if put-back fails the error names where the original was kept.
- File vs folder replacement is refused up front (`A file and a folder cannot safely replace one another`).
- The target is pinned and re-checked (`ensure_unchanged`) before any destructive step.
- Merge (folder into folder) is a separate path with its own classification and per-item records for undo.

The conflict UI (`strata-app/src/conflict_dialog.rs`) uses:

```rust
pub(crate) enum ConflictChoice { Replace, Merge, Skip, KeepBoth, Discard }
```

with `ConflictActions` deciding which buttons show, an `apply_to_all` toggle, a queue of prompts, and `covered_by_answer` partitioning remaining collisions by whether the chosen answer applies to their kind. Prompts are queued per tab.

**Cajonera decision: ADOPT the safety semantics (trash/set-aside before replace, put back on failure, refuse file↔folder), ADAPT the UI vocabulary.** Our `ConflictDecision` already has `Overwrite, Skip, Rename, KeepBoth, Merge, Cancel`; Strata's `Discard` and the "apply to all only for compatible collisions" rule are worth adding. Our v1 plan's atomic replace should be preceded by an explicit decision, which we have.

### 4.8 Leftovers after a crash or unplug

**Where:** `strata-fs/src/adapters/local_operations/leftovers.rs` (865 lines), `strata-core/src/model/hidden_names.rs`, `strata-fs/src/app/browser/leftovers.rs`, `strata-app/src/leftovers/`.

Every hidden name Strata creates (and every one earlier builds created) lives in one pure table, `HiddenName`, which classifies a listed name by its whole form. After a crash, an unplugged drive or a killed operation, files with those names can remain. Strata:

- classifies settled columns' names in memory and hides them while `file_activity` shows an operation in that folder;
- emits `LeftoversChanged` so the pane and a once-per-session dock card can offer a review;
- probes entries with a 1-hour staleness budget (`PROBES_STALE_AFTER`), caps a review at 1,000 entries, and restores the original under the same `ActiveOperation` guard as any operation;
- holds a `Deadline` shared across the operation so cleanup cannot run forever.

**Cajonera decision: ADOPT a small version.** Our plan has a journal for crash cleanup; Strata shows the concrete shape: a single source of truth for hidden temporary names, a bounded probe, and a user-facing review instead of silently leaving junk. Even v1 should recognize its own `.cajonera-*` leftovers on startup and offer cleanup.

### 4.9 Thumbnails and the shared cache

**Where:** `strata-fs/src/adapters/thumbnail_cache.rs`, `strata-app/src/thumbnails/{mod,persist,viewer,kind}.rs`.

The disk cache follows the freedesktop **Thumbnail Managing Standard**: `$XDG_CACHE_HOME/thumbnails/large/<md5(uri)>.png`, with `Thumb::URI` and `Thumb::MTime` text chunks. Details that matter:

```rust
pub const CANONICAL_MAX_EDGE: i32 = 256;
const MAX_DISK_THUMBNAIL_BYTES: u64 = 2 * 1024 * 1024;
const MAX_CACHED_DIMENSION: u32 = 512;
const MAX_CACHED_PIXELS: u64 = 512 * 512;
const MAX_RENDER_BYTES: usize = 32 * 1024 * 1024;
const MAX_RENDER_DIMENSION: u32 = 4096;
const MAX_RENDER_PIXELS: u64 = 8 * 1024 * 1024;
const MAX_RENDER_DECODE_ALLOC: u64 = 64 * 1024 * 1024;
```

- Reads use `O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK`, then `fstat` to require a regular file, then a hard byte cap. A shared cache is world-writable data: symlinks, FIFOs, sparse and oversized PNGs are misses, and PNG tags are parsed without panics.
- The cache directory is forced to `0700`; writes are atomic (`storage::atomic_write`); the `thumbnails` tree itself is excluded from thumbnailing (lexical and canonical paths) so it never converges on itself.
- Output is normalized to a 256 px canonical PNG with the URI/mtime tags, so a tiny view cannot poison the shared bucket.
- The in-memory key (`strata-app/src/thumbnails/mod.rs`) is a 64-bit hash of location bytes + mtime + size + a per-process random seed; the `ThumbnailStore` owns viewers and cancels stale ones.

**Cajonera decision: ADAPT.** Our plan's private cache (`$XDG_CACHE_HOME/cajonera/thumbnails/...`) is safer and simpler, but it loses interoperability. A good middle ground: keep the private cache authoritative, and optionally *write* standard `large` thumbnails (never read foreign ones without the bounded-read checks above). Whatever we do, copy the bounded-read/bounded-decode discipline - it is exactly the "treat the cache as hostile" rule our architecture needs.

### 4.10 Sandboxed preview helper

**Where:** `strata-preview/src/sandbox/` (launcher and command lines), `strata-preview/src/sandbox/browser/worker.rs` (inside-helper restrictions), `docs/preview-sandbox.md` (911 lines of policy).

The launcher (`sandbox/command.rs`):

```rust
command.args([
    "--info-fd", "2",
    "--unshare-all",
    "--die-with-parent",
    "--new-session",
    "--clearenv",
    "--setenv", "PATH", runtime.path.as_str(),
    "--setenv", "HOME", "/nonexistent",
    "--setenv", "XDG_CACHE_HOME", "/tmp/cache",
    "--proc", "/proc",
    "--dev", "/dev",
    "--size", &TEMPORARY_STORAGE_LIMIT_BYTES.to_string(),
    "--tmpfs", "/tmp",
    "--dir", "/app",
    "--dir", "/etc",
    "--ro-bind", runtime.root.as_str(), runtime.root.as_str(),
]);
```

Then read-only system binds (`/lib`, `/lib64`, fonts, `ld.so.cache`, ImageMagick config), optional media libraries and GPU render nodes only for media operations, `--bind <output> /output`, and the helper launched under `prlimit` with address-space, CPU (10 s) and file-size limits:

```rust
command.arg(&runtime::current().prlimit)
    .arg(format!("--as={ADDRESS_SPACE_LIMIT_BYTES}"))
    .arg("--cpu=10")
    .arg(format!("--fsize={}", self.file_size_limit()))
```

The helper is the **same `strata` binary** with `--preview-helper <operation> <input> <output> <value>`, so there is no second executable to package. Input is mounted read-only at `/input.<ext>`; output goes to a private bound directory.

Inside the helper (`sandbox/browser/worker.rs`), before decoding:

- **Landlock** with `CompatLevel::HardRequirement`, ABI 3 write+truncate rights, `no_new_privs` required; failure is fatal (`Browser input protection is unavailable`).
- **seccomp** denies `fchmod`, `fchmodat`, `fchmodat2` (452), `fchown*`, `utimensat`, xattr changes, `io_uring_*`, and all `ioctl`s except five descriptor-control requests (`FIOCLEX`, `FIONCLEX`, `FIONBIO`, `FIONREAD`, `SIOCGIFINDEX`); unknown syscall numbers ≥ 453 are denied with `ENOSYS`.
- Fresh namespaces, `setsid`, private tmpfs on `/tmp` and `/dev/shm` (size-limited), rlimits (address space, CPU, file size, core), and a per-job fork so one decoder's state cannot leak into the next.

Trust is explicit: bubblewrap is resolved from trusted absolute system directories (never `PATH` or the user's home), its canonical target must be under FHS/NixOS/Guix trust roots, and a setuid `bwrap` is skipped. Failures are closed ("Preview unavailable"), never retried unsandboxed.

**Cajonera decision: ADOPT the policy, ADAPT the timeline.** Our architecture says thumbnails are decoded in a worker thread of the core process with `image::Limits`. That is a direct contradiction of our own "treat every decoder as hostile" principle: a decoder bug in-process compromises the whole file manager. There are three defensible positions: (a) v1 only uses memory-safe pure-Rust decoders with strict limits and no native libraries, and schedules the sandbox for the first native/external decoder; (b) implement the bwrap helper in v1 for thumbnails too; (c) make previews off by default until sandboxed. Strata's evidence favors (b) or (c) for anything untrusted. At minimum, do not add `gdk-pixbuf`, Poppler or FFmpeg in-process.

### 4.11 Devices, volumes and mounts

**Where:** `strata-fs/src/adapters/volume/{mounts,mount_watch,mount_lanes,names}.rs`, `strata-app/src/sidebar/devices/`, `strata-app/src/drive_ops.rs`, `removable.rs`.

- `mount_watch.rs` polls `/proc/self/mountinfo` with `poll(PRI)`, uses an `eventfd` to answer "give me a fresh table now", waits a 50 ms settle after changes, parses once into a `MountTable`, and publishes it under a mutex. Readers (`latest`, `fresh`) do no I/O of their own. Mount capabilities are forgotten when the table changes.
- `mounts.rs` parses mountinfo; `names.rs` derives how a mount stores names (POSIX vs Windows rules, UTF-16 limits, reserved names, encoding, private-use mapping) from mountinfo, udev and `statfs`, and caches it with capabilities.
- `mount_lanes.rs` bounds the number of outstanding folder loads, probes and monitors per mount, so a dead NFS/SMB mount cannot pile up work forever. Requests are `Interactive` or `Background`.
- The Devices rail groups volumes by drive (fixed disks before removable, network shares last), shows capacity, and supports unlock/lock/release (mount, unmount, eject), implemented in `strata-app/src/sidebar/devices/{lock,unlock,release}.rs` and dialogs in `drive_dialogs.rs`.

**Cajonera decision: ADOPT mount_watch's design (cheap, no D-Bus dependency for the basic table) and the per-mount lane idea; ADAPT the device UI to our v1 scope.** Our plan uses `sysinfo` + mountinfo + udisks2 signals. A hybrid is best: parse mountinfo ourselves (the source of truth), use udisks only for actions and hotplug hints. `mount_lanes` is directly relevant to "unmount while a listing is in flight" - Strata's ActiveOperation fences paths and stops registered readers during unmount (§4.6); our plan has no equivalent yet.

### 4.12 Bookmarks / pinned places

**Where:** `strata-fs/src/adapters/bookmarks.rs`.

- Store: `glib::user_config_dir().join("gtk-3.0/bookmarks")` - the GTK bookmarks file, so the rest of the desktop agrees.
- Format: one `URI label` per line; dedupe by `Location`; labels fall back to the display name; URIs have credentials sanitized before writing.
- Writes go through the background settings writer, read-modify-write with a file stamp, retry twice if another program changed the file in the meantime, and atomic replace.
- Watchers are weak callbacks; deletes remove pins under deleted roots (prefix match), and every open sidebar adopts updated pins.

**Cajonera decision: ADAPT.** Our favorites live in `config.toml`. Keeping that as the source of truth is fine, but importing/exporting GTK bookmarks is cheap interoperability, and the read-modify-write + stamp + retry pattern is worth copying for any user-editable config file we merge with external edits.

### 4.13 Trash and restore

**Where:** `strata-fs/src/adapters/trash.rs`, `trash_support.rs`, `trash_restore.rs`, `strata-app/src/trash/`.

- Deleting to trash uses GIO's trash (`gio::File`), which implements the FreeDesktop spec per filesystem.
- Emptying trash enumerates every trash root (`~/.local/share/Trash/files`, plus `.Trash-$uid` and `.Trash/$uid` on each non-virtual mount), deletes in batches of 64 children, reports progress, caps the error list at 8 messages, and treats "already removed" (GVfs's generic failure after expunge, upstream #1854) as success. It holds an `ActiveOperation` so registered readers are stopped while trash is emptied.
- Restore is the interesting part: it parses `.trashinfo`'s percent-encoded `Path`, bounds the path at 4,096 bytes, validates the destination against the allowed root and the current mount table, refuses restoring across an unrelated volume, and only then moves the item back. `RestorePlan { source_path, destination, allowed_root, trash_info }` makes the decision inspectable and testable.

**Cajonera decision: ADAPT.** We use the `trash` crate for delete/restore; Strata's restore validation (destination root, mount relation, byte limits, inspectable plan) is the part worth reimplementing around it. Our trash view's "restore" must never write outside the recorded original path's volume.

### 4.14 Single instance and desktop activation

**Where:** `strata-platform/src/single_instance/`, `strata-app/src/single/`.

Rune now ships `rune::single_instance` with `org.freedesktop.Application` (`Activate`/`Open`), but Strata still carries a shim because it needs:

- `org.freedesktop.FileManager1` (`ShowFolders`, `ShowItems`, `ShowItemProperties`) for "open containing folder" from browsers and other apps;
- arbitrary `OsString` (byte-string) arguments with the forwarded working directory;
- forwarded activation tokens;
- `org.gtk.Application` `CommandLine` wire interop with a remote exit status.

The design (`single_instance/mod.rs`, `primary.rs`, `event.rs`): `AppId` validation, a `claim()` that requests the D-Bus name with retries, forwards the launch to the running primary if taken, and otherwise becomes the primary on a dedicated bus thread (`single-instance-bus`). `Event` is `CommandLine`, `Activate`, `Open`, `Action` or `Reveal`; `CommandLine` carries the reply channel so a forwarded launcher gets stdout/stderr and an exit code back. Timeouts: 5 s to the bus, 30 s to forward. If there is no bus, Strata runs standalone.

**Cajonera decision: ADOPT the shape.** Our plan already lists single-instance; expect to write a small platform shim even with Rune's built-in support, and design it around `FileManager1` + activation tokens + byte-safe args. The `Claim::{Primary, Forwarded, Standalone}` result is a good API.

### 4.15 Internationalization

**Where:** `strata-core/src/i18n.rs`, `data/locales/*.json`, `docs/internationalization.md`.

- `rust-i18n` with a custom backend over catalogs compiled at build time from `data/locales`. Every crate's `i18n!` names `strata_core::i18n::Catalogs::compiled()`, so all crates share one set of tables. There are 15 UI locales plus `counts.json`, `dates.json` and `installer.json`.
- Locale resolution is explicit and POSIX-correct: `LANGUAGE` (colon list) is tried first unless `LC_ALL`/`LC_MESSAGES` is `C`/`POSIX`, then `LC_ALL`, `LC_MESSAGES`, `LANG`; `en`, `C`, `POSIX` map to English; region variants map to the closest supported locale (`pt` → `pt-BR`, `zh-Hant`/`tw`/`hk`/`mo` → `zh-TW`, else `zh-CN`).
- Plural categories are hand-coded per locale (`ja/ko/vi/zh` = other; `fr/pt-BR` one at ≤ 1; Russian and Polish one/few/many rules), not just English's one/other.
- Number grouping, decimal separators (Spanish leaves 4-digit numbers ungrouped), percent, decimal and SI file sizes (`kB`, `MB`, ...) are locale-aware. Turkish upper/lowercase dotted-I is handled. Sentence joining respects CJK punctuation.
- Language changes are saved separately from the process locale and apply on restart (the saved choice is `Language`, with `Auto`).

**Cajonera decision: ADOPT the resolution rules, plural categories and number/size helpers** (even with only English and Spanish, so the catalog format scales), and ADAPT the restart-on-language-change policy if we can re-render live.

### 4.16 Theme tokens

**Where:** `strata-kit/src/{tokens,look}.rs`, `theme/`, `strata-desktop/src/settings/`.

`Look` wraps `rune_kit::Kit` (colors, type, radius, motion) plus Strata's own region tokens (space, frame, row heights, icon sizes, fills, syntax extras). `tokens.rs` registers every token as a typed descriptor:

```rust
pub enum Kind { Color, Length, Number, Flag }
enum Access {
    Color(fn(&Look) -> Color, fn(&mut Look, Color)),
    Number(fn(&Look) -> f32, fn(&mut Look, f32)),
    Flag(fn(&Look) -> bool, fn(&mut Look, bool)),
}
```

`Token::get`/`Token::set` validate kind and range (`Length` must be finite and ≥ 0; `Number` has an explicit min/max) and report `TokenError::{Unknown, Kind, Range}` while leaving the look unchanged on failure. Tokens are grouped (`COLORS`, `STATES`, `RADII`, `TYPE`, `SPACE`, `FRAME`, `CONTENT`, `ROW`, `ICON_SIZE`, `GLOW`, `FILL`, `SYNTAX`) plus per-slot tokens in `slots::TOKENS`. Theme sources (Omarchy, system appearance, custom files, `overrides.toml`) feed one validated theme model; `docs/themes.md` documents the user-facing format.

**Cajonera decision: ADOPT.** This is nearly identical to our plan's "palette + Kit tokens", and the typed registry with range validation is better than ad-hoc string keys: it lets `overrides.toml` be validated and gives tests something to assert. Our `theme.rs` should expose `(name, kind, range, get, set)` for every token.

---

## 5. Rune API usage examples worth reusing

These are real call shapes from Strata at the commit above.

### 5.1 Element builders

From `strata-components/src/list_table/rows.rs`:

```rust
let mut cell = row()
    .key(key)
    .role("none")                       // no extra a11y node: the item is named already
    .label(rcx.entry.name)
    .w(p.w)
    .h_full()
    .center_y()
    .gap(fonts.gap)
    .pl(tokens::NAME_PAD)
    .child(icon)
    .child(label);
if let Some(tip) = tooltip {
    cell = cell.help(tip).help_delay(crate::tooltip::ENTRY_DELAY_SECS);
}
```

Common methods seen across components: `.w/.h/.grow/.min_w/.min_h`, `.pt/.pb/.pl`, `.gap`, `.fill(Color)`, `.radius`, `.border_sides`, `.clip_soft(0.0)`, `.pin(...)`, `.absolute`, `.scroll(ScrollSpec)`, `.scroll_x()`, `.center_y()`, `.justify_center()`, `.truncate()`, `.font(TextStyle)`, `.color(Color)`, `.align(Align)`, `.inert()`, `.a11y_hidden()`, `.role("...")`, `.label(...)`, `.help(...)`.

### 5.2 Virtual rows and versioning

From `strata-components/src/collection/element/mod.rs` (§3.4 has the full excerpt):

```rust
.virtual_rows(lines, row_height, key_fn, build_fn)
.virtual_rows_version(((cfg.version)(s), per, len, map.fingerprint()))
.on_visible_rows(move |s: &mut S, r| route::on_visible(&visible_cfg, s, r, &visible_map, shown))
```

`virtual_rows_version` is the hook that tells Rune the row identities changed; `on_visible_rows` is how the host learns which entries are on screen (used to request thumbnails/metadata only for visible rows).

### 5.3 Scroll viewport and layout feedback

```rust
col()
    .key(VIEWPORT)
    .grow(1.0)
    .min_h(0.0)
    .scroll(ScrollSpec { stick_bottom: false })
    .on_scroll_offset(move |p: ScrollPos| { /* live_offset, feed, followers */ })
    .on_layout_tx(move |s: &mut S, r, tx| {
        let st = (layout_shared.table_mut)(s);
        st.viewport = Rect::from(r);
        if !changed { tx.live_only(); }
    })
    .child(rows)
```

`on_layout_tx` is the only way to learn the viewport's rect; `tx.live_only()` says "redraw live values, do not rebuild the view".

### 5.4 Drag and drop

Starting a drag (`strata-app/src/dnd/mod.rs`):

```rust
let payload = DragPayload::new(ids.clone(), uris).actions(actions);
let launch = drag::Launch::new(payload, |app, _, tx| on_drag_ended(app, tx)).icon(icon);
wiring.start(app, launch, tx)
```

Platform encodings (`strata-app/src/dnd/adapter.rs`):

```rust
let mut item = DragItem::new()
    .lazy(URI_LIST, move || encode_uri_list(&a))                    // text/uri-list
    .lazy(GNOME_COPIED_FILES, move || encode_gnome_copied_files(&b)) // x-special/gnome-copied-files
    .data(KDE_CUT_SELECTION, b"0".to_vec())                          // application/x-kde-cutselection
    .actions(actions_to_p1(payload.actions))
    .local(payload.clone());                                         // in-app fast path
```

Inbound drops are adapted into the app's `Dropped` model (offer MIME types, actions, URIs, failed reads, point, modifiers); a content zone can read MIME types incrementally (`read_next`) instead of pulling everything (`read_all`).

### 5.5 Clipboard

`strata-app/src/clipboard/paths.rs` builds the platform file offer and keeps a text fallback:

```rust
pub(crate) fn files_for_locations(locations: &[Location], cut: bool) -> Option<(Files, String)> {
    let uris: Vec<String> = locations.iter().map(|loc| gio_file_for_location(loc).uri().into()).collect();
    let text = locations.iter().map(Location::display_path).collect::<Vec<_>>().join("\n");
    Some((Files::new(uris, cut), text))
}
```

Cross-window state (`clipboard/peers.rs`) is a thread-local `Shared { copy: Option<CopyId>, copied, cut, fallback_files }` plus a weak list of windows, so every window shows the same cut/copy marks and reconciles them after a transfer. Trash roots are special-cased: GVfs can move/delete whole trashed items but not modify their children (`can_remove`).

### 5.6 Image cache

`strata-app/src/shell.rs`:

```rust
/// Uploads straight-alpha RGBA8 pixels into `pixels`, generating mipmaps via `cache` when available.
pub(crate) fn upload_rgba(
    cache: Option<&rune::ImageCache>, pixels: &mut rune::Pixels,
    width: u32, height: u32, rgba: &[u8],
) {
    match cache {
        Some(cache) => cache.rgba_into(pixels, width, height, rgba),
        None => { /* fallback upload without mips */ }
    }
}
```

The `ImageCache` is created per window with a wake callback: `rune::ImageCache::new(Arc::new(move || wake.wake()))` (`host/windowed.rs`). `open_with/icons.rs` shows a fallback cache for headless/no-window contexts. Use one cache per window and upload only decoded, bounded bytes.

### 5.7 Tasks, timers and wakers

- Poll timers: `tx.wake_after(Duration::from_secs_f64(left))` in a part's `poll` when work is not ready; `tx.wake_after(Duration::ZERO)` to yield to the next turn.
- Live-only redraw: `tx.live_only()` in layout/scroll handlers (151 uses in Strata).
- Focus: `tx.focus(key)` (202 uses).
- Scroll: `tx.scroll_to_instant(key, x, y)`, `tx.scroll_to_y`, `tx.scroll_to_bottom_instant`.
- GLib → Rune wake: `AppHandle::update_if(shell::settle)` (from the queue registry), or `handle.update(|app, tx| ...)`.
- Do not rely on `Waker` alone for timers under a covered window: overdue `wake_after` timers run only at Rune's 250 ms `TimerFrame` stall interval (`host/windowed.rs` module docs). Use `update_if` for promptness.

---

## 6. Comparison with Cajonera's plan

### 6.1 Pattern decision table

| Area | Pattern | Strata source | Decision | Rationale |
| --- | --- | --- | --- | --- |
| Listing | Streaming `Stamp → Batch → Finished` directory events | `strata-fs/src/app/browser/loading.rs` | **ADOPT** | Matches our `UiEvent` streaming; the stamp gives cheap freshness checks. |
| Listing | Hard caps and time budgets per load | `strata-fs/src/app/browser.rs` | **ADOPT** | 250k entries / 10 s / 512-entry native batches; our plan has no explicit caps yet. |
| Listing | Peek loads with small budgets | same | **ADOPT** | 64 entries / 3 s is a good hover-preview budget. |
| Listing | Cancel handle that aborts the load | `adapters/local_files/native.rs` | **ADOPT** | Equivalent to our `CancelToken` + generation, but returns an owned handle. |
| Listing | Keep the old listing when a background reload fails | `loading.rs::keep_listing` | **ADOPT** | Our plan already says never blank the window; this is the mechanism. |
| Listing | Parallel metadata second pass, capped at 8 threads | `adapters/local_files/fill.rs` | **ADOPT** | Matches our rayon fill plan. |
| Listing | `MetadataIncomplete` signal when the fill budget runs out | `loading.rs` | **ADOPT** | Distinguishes "no metadata" from "not filled yet". |
| Publication | 128-row first paint, adaptive 128-2048 chunks, 8 ms slice, idle priority 130 | `app/browser/publication.rs` | **ADOPT** | Directly applicable; ours plans batches but not adaptive pacing. |
| Publication | Tail chunk raised to 131,072 for Rune #203 key scans | `strata-app/src/shell.rs` | **ADOPT** | Rune-specific perf trap; measure with our 100k fixture. |
| Publication | Plan captures selection + terminal payload; stale plans dropped by request id | `publication.rs` | **ADOPT** | Prevents selection flicker and applying a tail to the wrong folder. |
| Watch | Merge state machine `Upsert/Remove/Move/Rescan`, 4096 cap → rescan, 100 ms flush | `adapters/local_files/monitor_changes.rs` | **ADOPT** | We need our own merge rules even with `notify-debouncer-full`. |
| Watch | Defer silly-rename `#NNNN` names until a folder read | same | **ADOPT** | KDE/GTK create these on delete; they would flicker rows. |
| Watch | Identity-checked departure probe | same | **ADOPT** | Distinguishes "folder renamed/moved" from "entries changed". |
| Watch | Filter hidden names in the monitor | same | **ADAPT** | Respect our live `show_hidden` preference. |
| Watch | GIO `FileMonitor` on a dedicated worker | `monitors.rs` | **ADAPT** | We use `notify` locally; keep GIO for remote/trash if we add them. |
| Watch | Burst batching above 100k entries of column cost | `live_changes.rs` | **ADOPT** | Prevents O(n²) on a big copy into an open folder. |
| Watch | Freshness scheduler with backoff, power saver and blind mounts | `app/browser/freshness.rs` | **ADOPT (simplified)** | Our polling fallback needs this policy; full version later. |
| Search | In-memory shared index with weak registry | `services/search.rs` | **ADAPT** | v2; keep the UI contract index-friendly. |
| Search | Top-N `BinaryHeap` ranking with tiers | `search/scoring.rs` | **ADOPT** | Bounded memory; our 10k cap should still stream top-N, not collect all. |
| Search | Parallel scoring above 50k items, max 4 threads | `scoring.rs` | **ADOPT** | Cheap and effective. |
| Search | Publish every 50 ms or 256 items | `search/walk.rs::publish_pending` | **ADOPT** | Matches our progress coalescing instincts. |
| Search | Coverage struct with human-readable partial reasons | `services/search.rs` | **ADOPT** | Better UX than a silent truncation. |
| Search | 200k entries / 64 depth / 10 s / 4096 dirs | same | **ADOPT** | Sensible defaults, all configurable. |
| Search | Generated-tree prune globs | same | **ADOPT** | `node_modules`, `target`, caches. |
| Search | Index refresh on directory changes, min 1 s; rename rebase | `search/refresh.rs` | **ADAPT** | Only if/when we add the index. |
| Operations | Descriptor-relative ops with `O_PATH` pins | `local_operations/{native_fs,placement}.rs` | **ADOPT** | Race-safe operations; matches our "never overwrite without decision". |
| Operations | No-clobber placement ladder + post-place verification | `placement.rs` | **ADAPT** | v1: `NOREPLACE` + verify + numbered fallback; grow quirks later. |
| Operations | Per-mount name profile and capability cache | `volume/names.rs`, `mount_profile.rs` | **ADAPT** | NTFS/exFAT/SMB name rules are real; start with mount type + limit. |
| Operations | Source manifest gates deletion after a move | `copy_engine/manifest.rs` | **ADOPT** | This is the concrete form of our copy-verify-then-delete rule. |
| Operations | Per-mount durability barrier plan | `copy_engine/barrier.rs` | **ADAPT** | Start with fsync file + dir; add `syncfs`/SMB rules from tests. |
| Operations | Staged replace: trash/set-aside target, place source, put back on failure | `replacement/plan.rs` | **ADOPT** | Core data-safety semantics. |
| Operations | Merge folder-into-folder with record of originals | `replacement/merge.rs` | **ADAPT** | Our conflict policy already has Merge; keep undo records. |
| Operations | 33 ms progress throttle, byte progress only > 8 MiB, estimate reconciliation | `progress.rs` | **ADOPT** | Direct fit for our `OpProgress`. |
| Operations | Pending undo/redo per kind, replayed through conflict prompts | `strata-app/src/undo.rs`, `app/browser/undo` | **ADAPT** | Full undo is large; v1 can do rename/move/trash/copy. |
| Operations | Leftovers table, bounded probes, user review, restore | `local_operations/leftovers.rs`, `strata-core/src/model/hidden_names.rs` | **ADOPT (small)** | Crash/unplug recovery is real; our journal should classify our own temp names. |
| Conflict | `Replace/Merge/Skip/KeepBoth/Discard`, apply-to-all only to compatible collisions | `strata-app/src/conflict_dialog.rs` | **ADAPT** | Add `Discard`/compatibility partitioning to our dialog. |
| Thumbnails | Freedesktop thumbnail cache with bounded, hostile-safe reads and atomic writes | `adapters/thumbnail_cache.rs` | **ADAPT** | Keep a private cache; optionally write standard thumbnails; copy the checks. |
| Thumbnails | In-memory key = location + mtime + size + random seed; cancel stale viewers | `strata-app/src/thumbnails/mod.rs` | **ADOPT** | Matches our `ThumbKey` plan; add the seed. |
| Preview | Sandbox every native decoder (bwrap + Landlock + seccomp) | `strata-preview/src/sandbox/` | **ADAPT (must decide)** | Our in-process decode contradicts "treat decoders as hostile"; see §6.2. |
| Preview | Failure closed, no unsandboxed retry | `docs/preview-sandbox.md` | **ADOPT** | Policy, not code. |
| Preview | Same binary as helper (`--preview-helper`) | `sandbox/command.rs` | **ADOPT** | No second executable to package. |
| Devices | Poll `/proc/self/mountinfo`, eventfd, 50 ms settle, publish table | `volume/mount_watch.rs` | **ADOPT** | Cheap and reliable; complement with udisks signals for actions. |
| Devices | Per-mount request lanes | `volume/mount_lanes.rs` | **ADOPT** | Bounds work on a dead mount; our plan lacks this. |
| Devices | Name profiles from mountinfo/udev/statfs | `volume/names.rs` | **ADAPT** | Later; v1 needs label/fs type/free space. |
| Devices | Devices grouped by drive, unlock/lock/release | `strata-app/src/sidebar/devices/`, `drive_ops.rs` | **ADAPT** | v1: udisks mount/unmount/eject with confirmation. |
| Bookmarks | GTK bookmarks file as shared pin store, RMW + stamp + retry | `adapters/bookmarks.rs` | **ADAPT** | Keep config.toml authoritative; add import/export and the retry pattern. |
| Trash | GIO trash delete, cross-mount empty, capped errors | `adapters/trash.rs` | **ADAPT** | We use `trash`; copy cross-mount enumeration and 8-error cap. |
| Trash | Restore plan validated against allowed root and mount table | `trash_restore.rs` | **ADOPT** | Never restore outside the original volume/root. |
| Single instance | D-Bus primary/forwarder with FileManager1, OsString args, cwd, tokens | `strata-platform/src/single_instance/` | **ADOPT** | Rune's built-in support does not cover all of it. |
| i18n | POSIX locale resolution, per-locale plurals, number/size formatting | `strata-core/src/i18n.rs` | **ADOPT** | Works with en+es and scales. |
| Theme | Typed token registry with kind/range validation | `strata-kit/src/tokens.rs` | **ADOPT** | Direct fit for our `theme.rs` + `overrides.toml`. |
| UI | Part/slot registry with tab vs window scope and lifecycle hooks | `strata-app/src/{slots,lib}.rs` | **ADOPT** | Gives structure to our `views/` and per-tab state. |
| UI | Queue of updates applied in `poll`; outcome events survive hidden tabs | `strata-app/src/slots/inbox.rs` | **ADOPT** | Matches our event-drain plan. |
| UI | Per-tab part parking and swap | `slots.rs` (`TabParts`) | **ADOPT** | Needed for tabs with independent views. |
| UI | Custom virtualized collection over `virtual_rows` | `strata-components/src/collection/` | **ADOPT** | The proven core; budget the effort. |
| UI | Own ListTable/IconsGrid/Columns components | `strata-components/src/` | **ADAPT** | Start simpler; expect to outgrow `rune-kit::Table` for file rows. |
| UI | `rune_kit::Table`/`SplitPane`/`SplitView` as the file views | not used by Strata | **AVOID assuming** | Verify early on a 100k fixture; Strata chose custom components. |
| UI | Recursive split panes | not present in Strata | **ADAPT (defer?)** | Large state multiplier; consider two panes or v1.1. |
| UI | Embedded GLib loop with `update_if` | `strata-platform/src/glib_loop/` | **AVOID (if GLib-free)** | Our core is aimed at no GLib; if we ever add GIO, this is the bridge. |
| Platform | GVfs for remote shares | `local_files/{remote,gio_location}`, `gio_close` | **AVOID (v1)** | Explicit non-goal; native local paths only. |
| Perf | MIME cache keyed by full filename | `docs/performance/large-directory-open.md` bottleneck #2 | **AVOID** | Key by extension; cap by size. |
| Perf | Re-group/re-index the whole column per publication chunk | same, bottleneck #1 | **AVOID** | Incremental grouping or publish grouped rows once. |
| Perf | `HashSet<&Location>` uniqueness scan on the UI thread | same, bottleneck #3 | **AVOID** | Native listings are unique by construction. |
| Perf | Per-row allocation in `Row::of` | same, bottleneck #5 | **AVOID** | Precompute keys/icons; reuse buffers. |
| Memory | Keeping every `Location` in `Ids` forever | same, bottleneck #8 | **AVOID** | Prune by tab/folder; Strata prunes above 131,072. |

### 6.2 Where Cajonera's plan meets reality

1. **In-process decoding of untrusted files.** `docs/architecture.md` §9.3 says "treat every decoder as hostile" and falls back to a MIME icon on failure, but the pipeline decodes in a `rayon` worker of the core process with `image::Limits`. Strata's whole preview stack exists because that is not considered safe enough for native parsers. Decide explicitly: pure-Rust decoders only in v1 with strict limits, or a bwrap helper for thumbnails too, or previews off by default. Do not add native libraries in-process.

2. **High-level Rune widgets may not survive contact with a 100k-row file view.** Our plan §5.3 maps Details to `rune_kit::Table`, the shell to `SplitView` and splits to `SplitPane`, and the grid to `El::virtual_rows`. Strata uses `virtual_rows` directly, builds its own table and grid, uses `rune-kit` only for controls/theme, and does not use `SplitView`/`SplitPane` at all. This does not mean rune-kit's widgets are unusable - but we should build a 100k-entry spike before betting the architecture on them.

3. **Recursive split panes in v1.** Strata's `Browser` is a single pane tree of Miller columns per tab; splits are absent. Our `PaneNode::Split` touches session serialization, focus, DnD targets, per-pane browser state and undo scoping. A two-pane split (one axis, one divider) delivers most of the value at a fraction of the cost; recursive splits can wait.

4. **"Rune-free core" is not "GLib-free core" for free.** Strata gets remote shares, trash, mounts and portals from GIO. Cajonera deliberately avoids GLib so core tests run on this Windows host - a good goal - but it means every Linux integration is our own crate: `notify` instead of GIO monitors, `trash` instead of GIO trash, mountinfo parsing instead of `GVolumeMonitor`, zbus instead of portal GIO helpers. That is more platform code than the architecture's "small `cfg` modules" wording suggests. Keep platform code behind narrow free functions and test it on Linux (WSL2/CI), not just Windows.

5. **Memory and frame budgets must start from Rune's baseline.** Rune + wgpu costs ~145 MiB PSS with an empty folder and ~560-600 ms to map a window on Strata's reference machine. A 100k-image folder peaks at ~253 MiB after heavy optimization. Cajonera's performance targets should be expressed as deltas over a measured Rune baseline, not absolute "lightweight" claims.

6. **`Waker` is not a universal wake mechanism.** Our plan says core workers wake the UI through Rune's `Waker`. Strata found that under a covered Wayland window `Waker` only requests a withheld redraw, and overdue `wake_after` timers run at a 250 ms stall interval; `AppHandle::update_if` runs immediately. Design the wake adapter so it can switch to `update_if` (or `tx.wake_after`) without touching core.

7. **Search: no index is a v1 choice, not an architecture.** Strata's shared in-memory index proves whole-home instant search without a database, but it also costs a refresh subsystem, mount lanes and exclusion policy. Our v1 on-demand search is fine; keep `SearchId` + generation + bounded results so an index can slot in later without changing the UI contract.

8. **Single instance is more than "claim a name".** Plan for `FileManager1`, activation tokens, byte-safe arguments and cwd forwarding; Strata needed a 50 KB shim even with Rune's built-in support.

9. **Virtualization has a Rune-specific cost cliff.** `virtual_rows_version` triggers O(k) key scans when the length changes (Rune #203). Strata's response is huge tail publication chunks (131,072). We must benchmark 100k-entry publication early and avoid per-batch version bumps where possible.

10. **Directory caps.** Strata caps a load at 250,000 entries and 10 s. Our plan does not state caps; without them a pathological directory (or a FUSE mount) can grow memory without bound. Add explicit caps and a truncated state.

11. **Selection and IDs.** Strata's `Ids` map grew without bound until it was pruned above 131,072 mappings. Our per-pane `EntryId` allocation needs a pruning policy tied to tab/folder lifetime.

12. **Sort pipeline.** Strata sorts in the fs layer and publishes rows in final order; our plan emits `Sorted { order }` and reorders in the UI, which is a second full pass over every entry. For 100k rows, prefer having core deliver already-sorted batches/order and the UI apply it once, or make the order vector cheap (indices, no clones).

### 6.3 What Strata does not give us

- **No split panes**, no dual-pane mode.
- **No persistent search index** (in-memory only).
- **No Windows support**, by design.
- **No generic plugin ABI**; custom actions are declarative TOML + child processes.
- **No `watch.rs`/`watchpoll.rs`** at this commit, contrary to the earlier summary.
- **No reuse-friendly licensing surprises:** MIT, but fonts/icons/themes bundled in Strata may have their own licenses (`THIRD_PARTY_LICENSES.md`); this deep dive only reuses ideas and short excerpts.

### 6.4 What we do differently, deliberately

| Topic | Strata | Cajonera (plan) | Why |
| --- | --- | --- | --- |
| Crate count | 11 + test peer | 2 (`cajonera-core`, `cajonera`) | Start small; extract `preview`/`platform` when they exist. |
| GLib | GIO/GLib everywhere outside Rune | No GLib requirement in core | Tests must run on the Windows dev host. |
| Remote files | GVfs (SMB/SFTP/MTP/...) | v1 local only; udisks-mounted devices | Scope; v1 non-goal. |
| Watcher | GIO monitors + own coalescer | `notify` + `notify-debouncer-full` + own merge rules | No GLib; inotify is the Linux native path. |
| Trash | GIO trash | `trash` crate | No GLib; same FreeDesktop spec. |
| Thumbnail cache | Shared freedesktop `large` | Private cache | Privacy and safety; can add standard writes later. |
| Preview isolation | bwrap + Landlock + seccomp for all native parsers | In-process bounded decode in v1 (open question) | Must be resolved; see §6.2. |
| Search | In-memory index | On-demand walk, no index | Simpler v1; revisit. |
| Splits | None | Planned | Product difference; defer if needed. |
| Windows | Not supported | Core kept portable | Development happens on Windows. |

---

## 7. License and attribution

Strata is **MIT**: `LICENSE` at the commit says `Copyright (c) 2026 LGSE Ltd.` Every source file carries `// SPDX-License-Identifier: MIT`.

MIT requires that the copyright notice and permission notice be included in all copies or substantial portions of the software. Therefore:

- **Ideas and architecture patterns** (staged publication, coalescing state machines, manifest-gated deletion, token registries, ...) are not copyrightable expression. This document cites their source files, which is good scholarship but not a legal requirement.
- **Short excerpts** quoted in this document (a handful of lines each, with file paths) are for study and commentary. They are not intended as paste-ready code.
- **If literal code is reused** in Cajonera (for example the token-registry shape, the merge rules, or the bounded-read helpers): keep the `SPDX-License-Identifier: MIT` header, add a comment such as `// Adapted from Strata (https://github.com/lgse/strata), Copyright (c) 2026 LGSE Ltd.`, include the full MIT notice (in `THIRD_PARTY_LICENSES.md` or a `LICENSE-STRATA` file), and note the commit. Attribution in the README is good practice in addition.
- **Do not assume** the MIT license covers Strata's bundled fonts, icons or themes; `THIRD_PARTY_LICENSES.md` in the Strata repo lists them separately. This deep dive does not reuse any assets.
- Cajonera itself is by Javier Cordero, part of "nothing installed. time to build."; the MIT notice above is about Strata, not about Cajonera's own licensing.

---

## 8. Reproducing this research

```bash
git clone --depth 1 https://github.com/lgse/strata /tmp/strata-deep
git -C /tmp/strata-deep log -1 --format='%H %ci %s'
# ec418e0ddc66f4c340c1471a5f7f1651f3b7e3a0 2026-12-11 00:12:59 -0600 feat(i18n): add Polish (pl) locale (#3422)
```

Start with `docs/workspace.md`, `docs/architecture.md`, `docs/performance/large-directory-open.md`, `docs/preview-sandbox.md`, then the source trees:

- `crates/strata-fs/src/app/browser/{loading,publication,freshness,directory_changes,live_changes}.rs`
- `crates/strata-fs/src/adapters/local_files/{native,monitors,monitor_changes,fill}.rs`
- `crates/strata-fs/src/services/search*`
- `crates/strata-fs/src/adapters/local_operations/`
- `crates/strata-fs/src/adapters/volume/`
- `crates/strata-fs/src/adapters/{bookmarks,trash,trash_restore,thumbnail_cache}.rs`
- `crates/strata-preview/src/sandbox/`
- `crates/strata-platform/src/{single_instance,glib_loop,dnd,clipboard}/`
- `crates/strata-kit/src/{tokens,look}.rs`
- `crates/strata-core/src/i18n.rs`
- `crates/strata-app/src/{slots,shell,lib,footer,dnd,clipboard,thumbnails,list,columns}/`
- `crates/strata-components/src/{collection,list_table,icons_grid,columns}/`
