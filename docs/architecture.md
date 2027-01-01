# Cajonera v1 Architecture

Status: v1 architecture, implemented and integrated at the pipeline level (see §17.4 for what remains).
Date: 2026-12-12 (as-built notes updated after the final wave).
Input: the binding product specification.

Cajonera is a native file manager written in Rust with the Rune UI framework, part of "My PC, My Software" (project #004, by Javier Cordero). This document decides how v1 is built. Where Rune's exact API is not yet verified, it says so instead of assuming.

---

## 1. Overview and guiding principles

Cajonera v1 is a single-window desktop file manager: sidebar, toolbar with breadcrumbs and an editable path bar, tabs, optional split panes, three file views (details, list, icons), a status bar, context menus, dialogs, and an optional preview panel. It performs copy/move/trash/delete/rename with conflict resolution, progress and cancellation; it watches the visible directory; it searches on demand; it decodes and caches thumbnails; and it integrates with the Linux desktop (MIME, default applications, trash, mounts, terminal, `.desktop` entry).

**Decisions that shape everything else:**

1. **Rune is the only UI toolkit.** No GTK/Qt/egui/Iced/Electron/Tauri. Native Rust modules do filesystem and desktop work; Rune renders and handles input.
2. **Linux first.** Arch Linux + KDE Plasma + Wayland is the primary target. Windows x64 also builds and has a per-user installer for packaging, kept behind small `cfg` modules; v1 does not design its native integration around Windows yet.
3. **The UI thread never blocks.** All filesystem IO, decoding, watching and D-Bus work runs on worker threads; results reach the UI as events over bounded channels.
4. **Strict core/UI split.** `cajonera-core` holds all file-manager logic as plain Rust with no Rune dependency; `cajonera` is the Rune application; `cajonera-winshare` isolates Windows shell bridges (Share UI and shell thumbnails). Shared UI utilities live in `vendor/rune-settings` and `vendor/rune-updater`. This keeps the core logic testable without a window or a GPU.
5. **No speculative abstraction.** Platform code is `cfg`-selected modules rather than a trait hierarchy, with `cajonera-winshare` isolating Windows COM/WinRT shell dependencies from the rest of the workspace.
6. **Never lose data.** No overwrite without an explicit conflict decision, copies go through a temporary file plus atomic rename, moves across devices copy-verify-then-delete, and every operation reports partial failures.
7. **Performance is a feature.** Virtualize every list, stream listings incrementally, fill metadata in a second pass, bound every cache, and cancel stale work by generation.
8. **Everything user-facing is translatable and themeable.** Ten UI languages, with English as the source; the default theme is dark, with optional system tracking.
9. **Tests use real filesystems in temporary directories.** Destructive tests never touch personal files.

**Non-goals for v1:** an index for folder search, plugin system, office thumbnails, privilege escalation, and mounting arbitrary network shares from the UI (udisks2-covered devices only).

---

## 2. Workspace and project layout

### 2.1 Decision: Cargo workspace layout

```
cajonera/                                  # repo root (workspace)
├── Cargo.toml                             # [workspace] + [workspace.dependencies] + [patch.crates-io]
├── Cargo.lock
├── rust-toolchain.toml                    # pinned toolchain (1.100.1)
├── .gitignore
├── README.md                              # English
├── README.<tag>.md                        # es, fr, de, it, pt-BR, zh-CN, zh-TW, ja, ko
├── docs/
│   ├── architecture.md                    # this document
│   ├── design.md                          # design system and UX specification
│   ├── features.md                        # normative behavior specification
│   ├── shortcuts.md                       # default keymap
│   ├── i18n.md                            # string catalog contract
│   ├── build.md · install.md · platform-linux.md
│   └── reviews/                           # historical QA reviews (context in reviews/README.md)
├── crates/
│   ├── cajonera-core/                     # library: no Rune, no GPU, no window
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── model.rs · events.rs · ids.rs
│   │       ├── core/                      # mod.rs (dispatcher), event.rs, listing.rs, ops.rs, search.rs, thumb.rs, tests.rs
│   │       ├── fs/                        # cancel, entry, listing, metadata, sort, stats
│   │       ├── archive/                   # list, extract, compress, decode, rar, zip_write, chunks, pool, safety, time, bsdtar, tests
│   │       ├── fsops/                     # copy, move_op, trash, delete, rename, create, conflict, progress, pace, journal, validate, tests
│   │       ├── in_use/                    # windows, linux (which programs keep an entry open)
│   │       ├── nav/                       # history, path
│   │       ├── path_format.rs             # a path as a name, quoted, relative, URI, UNC or WSL path
│   │       ├── session/                   # workspace, snapshot, restore, store
│   │       ├── search/                    # filter, matcher, walk (+ tests)
│   │       ├── thumb/                     # queue, decode, key, cache, service
│   │       ├── worker_pool.rs             # reusable child processes, used for previews
│   │       ├── watch/                     # mod, normalize, filter, revalidate, throttle, fallback
│   │       ├── config/                    # schema, store, session, atomic, issue
│   │       ├── mime/ · desktop/ · mounts/ · terminal/
│   │       └── platform/                  # mod.rs, unix.rs, windows.rs
│   ├── cajonera/                          # binary: Rune UI
│   │   ├── Cargo.toml
│   │   ├── rune.toml
│   │   └── src/
│   │       ├── main.rs                   # AppSpec + rune::run
│   │       ├── app.rs                    # setup/poll hooks, Wake adapter, root view
│   │       ├── state.rs                  # AppState, workspace projection, session saver
│   │       ├── geometry.rs               # window frames: capture, restore, fit to the displays
│   │       ├── poll.rs                   # deferred startup, event drain, apply_event, settle
│   │       ├── columns.rs                # Columns view: side listings read off the UI thread
│   │       ├── theme.rs · i18n.rs
│   │       └── views/
│   │           ├── shell/                # window shell, overlays, global key handling
│   │           ├── sidebar.rs · toolbar.rs · breadcrumbs.rs · tabs.rs · status.rs
│   │           ├── mod.rs                # layout metrics, glyphs, ShellActions
│   │           └── files/                # details.rs, list.rs, grid.rs, columns.rs, selection.rs, empty.rs, mod.rs
│   ├── cajonera-mmap/                     # library: read-only maps of immutable files
│   └── cajonera-winshare/                 # library: isolated Windows shell bridges (Share UI, shell thumbnails)
│       ├── Cargo.toml
│       └── src/
├── vendor/
│   ├── rune-settings/                     # vendored Rune settings window & widgets
│   └── rune-updater/                      # vendored Rune update checker/helper
├── locales/
│   ├── en.json                            # source catalog
│   └── <tag>.json                         # es, fr, de, it, pt-BR, zh-CN, zh-TW, ja, ko
├── assets/
│   ├── icons/                            # cajonera.svg, cajonera-symbolic.svg, png/16..512
│   └── linux/
│       └── cajonera.desktop
├── packaging/
│   ├── arch/PKGBUILD · arch/.SRCINFO
│   ├── install.sh
│   └── README.md
└── scripts/
    ├── gen-fixtures.ps1 · gen-fixtures.sh
    ├── measure.sh
    └── README.md
```

### 2.2 Crate boundaries

- **`cajonera-core` has no Rune, GPU or window dependency.** Its tests (`cargo test -p cajonera-core`) run on any machine, including this Windows host and WSL2, which is where the filesystem, conflict, cancellation, search, config and thumbnail bugs live.
- **`cajonera` is the Rune shell.** It owns `AppState`, views, theme and key handling, and links `rune` (plus the vendored `vendor/rune-settings` and `vendor/rune-updater` crates). UI behavior is tested with Rune's headless runtime (`Runtime::new`, `rt.frame`, `rt.pointer_down/up`, `rt.find`, `rt.accessibility_json`).
- **`cajonera-winshare` isolates Windows shell bridges.** Windows-only COM/WinRT integrations (Share UI, shell thumbnails) and the calls that tell which processes have a file open live in this separate workspace crate so they stay out of `cajonera-core` and Linux builds. General OS-specific platform helpers still live in `cajonera-core/src/platform/` behind `cfg` modules.
- **`cajonera-mmap` isolates memory maps.** The core forbids `unsafe`, and mapping a file is only sound while nobody changes it. This crate opens files that writers cannot open (Windows share mode) or that nobody has permission to write (Unix), and refuses the rest.
- **Dependency direction is one-way:** `cajonera` → `cajonera-core` → `cajonera-mmap` (and on Windows, `cajonera` → `cajonera-winshare`). Core never imports Rune, and UI code never performs raw filesystem IO (except reading assets it owns).

### 2.3 Workspace Cargo.toml (shape)

```toml
[workspace]
members = ["crates/cajonera-core", "crates/cajonera", "crates/cajonera-mmap", "crates/cajonera-winshare"]
resolver = "3"

[workspace.package]
version = "0.13.2"
edition = "2024"
rust-version = "1.100"

[workspace.dependencies]
rune = { git = "https://github.com/anomalyco/rune", rev = "45c195d24a0bd86f388a9f17d3a4446b45262c8f" }
cajonera-core = { path = "crates/cajonera-core" }
cajonera-mmap = { path = "crates/cajonera-mmap" }
cajonera-winshare = { path = "crates/cajonera-winshare" }

# Third-party versions (serde, toml, crossbeam-channel, rayon, notify, trash, image,
# zbus, ...) are declared here once.

# Required by Rune: every Rune line and every patch must share one URL and one rev.
[patch.crates-io]
wgpu-hal = { git = "https://github.com/anomalyco/rune", rev = "45c195d24a0bd86f388a9f17d3a4446b45262c8f" }
naga = { git = "https://github.com/anomalyco/rune", rev = "45c195d24a0bd86f388a9f17d3a4446b45262c8f" }
winit = { git = "https://github.com/anomalyco/rune", rev = "45c195d24a0bd86f388a9f17d3a4446b45262c8f" }
sctk-adwaita = { git = "https://github.com/anomalyco/rune", rev = "45c195d24a0bd86f388a9f17d3a4446b45262c8f" }
parley_engine = { git = "https://github.com/anomalyco/rune", rev = "45c195d24a0bd86f388a9f17d3a4446b45262c8f" }
```

As built, `crates/cajonera` also depends on `rune-kit` directly from the same Rune URL and rev (the Details view uses its `Table`/`TableState`), plus the local vendored crates `vendor/rune-settings` and `vendor/rune-updater`; `cajonera-core` has no Rune dependency at all.

`rust-toolchain.toml` pins `1.100.1` (the toolchain v1 was planned on). This is above the MSRVs of the adopted dependencies (`notify` 9 needs 1.91, `zbus` 6 needs 1.89).

`crates/cajonera/rune.toml`:

```toml
[dev]
patch = ["src/views/**/*.rs", "src/components/**/*.rs", "src/*.rs"]
features = []
bin = "cajonera"
```

---

## 3. Module map, responsibilities and boundaries

### 3.1 Core modules (`crates/cajonera-core`)

As built (2026-12-12): every module below is declared in `lib.rs`; tests live inline in `#[cfg(test)]` modules (there is no separate `tests/` or `benches/` directory yet).

| Module | Responsibility | Owns | Does not |
|---|---|---|---|
| `model` | Plain data types: `FileEntry`, `DirectoryModel`, `SortSpec`, `ViewMode`, `PaneState`, `TabState`, `SessionSnapshot` | Data definitions and pure helpers (sort, display name, hidden detection) | No IO, no threads, no Rune |
| `ids` | `Generation`, `PaneId`, `TabId`, `OpId`, `SearchId`, `CancelToken`, `GenerationSource` | Identity and cancellation primitives | No policy |
| `events` | `Command`, `UiEvent`, `FsEvent`, `OpProgress`, `OpConflict`, `SearchHit` | The complete contract between UI and workers | No implementation |
| `core` | `CoreHandle`, `Wake` trait, startup/shutdown, command dispatcher, worker registry | Thread lifecycle, channels, per-pane cancellation registry | No UI types |
| `fs` | Directory listing, metadata fill, sort, hidden/filter rules, directory stats | Streaming `read_dir`, parallel `stat`, pure sort functions | No copy/move |
| `fsops` | Copy, move, duplicate, trash, restore, permanent delete, rename, create, conflict policy, progress, cancellation, journal | All destructive and long-running file semantics | No UI; asks the UI through conflict events |
| `in_use` | Which programs keep a failed entry open: Restart Manager and file queries through `cajonera-winshare` on Windows, `/proc` on Linux | The search, its limits and its cancellation | Never closes a program; not asked unless an operation failed |
| `archive` | Archive listing, extraction, single-file cache extraction, compression, path safety checks, the ordered worker pool that both directions share, optional `bsdtar` for `.iso` | Everything read from or written to an archive | Never changes an existing archive; conflicts, passwords and progress go through `fsops::OpContext` or a password prompt |
| `nav` | Back/forward/up history semantics, path normalization, breadcrumb segments | Navigation state transitions | No listing |
| `session` | Tab/pane tree operations, session snapshot (de)serialization, restore validation | Tabs, splits, active pane, window/sidebar geometry | No live directory data |
| `search` | In-listing filter and recursive on-demand search, the PC index behind Quick Open (`search::global`, §8.3), matcher, result ranking, cancellation | Matching, walking and index storage policy | No index for folder search |
| `thumb` | Thumbnail request queue, decode/resize, bounded disk cache, eviction, safety limits | Thumbnail bytes and cache manifests | No GPU upload |
| `watch` | `notify` watcher setup per visible path, debounce, rename pairing, self-event suppression, overflow handling | Filesystem change stream | Applying changes to the model |
| `config` | `config.toml` schema, defaults, validation, atomic save; session file store | Configuration and persistence | UI settings widgets |
| `folder_views` | Saved view of each folder: priority and inheritance, renames, `folder-views.json` and the thread that writes it | Which view a folder opens with | Applying it to a pane |
| `usage` | What is opened most: weights that fade, renames, `usage.json` | How much each use counts and what is forgotten | What counts as a use; the order of the results |
| `mime` | Extension guess, magic sniff, shared-mime-info lookup, cached classification | MIME decisions and provenance | Launching apps |
| `desktop` | Desktop entries, default apps, icon theme lookup, `open`/portal launching, "open with" candidates | Linux desktop application integration | Mounts |
| `mounts` | Volume snapshot (mountinfo/sysfs or native Windows enumeration), labels, local free space | Device/volume model | Mounting policy UI |
| `terminal` | Detect terminal, expand `%d`, spawn argv with cwd | Terminal launch | Terminal emulation |
| `platform` | Small `cfg` functions: XDG/base dirs and user dirs, trash availability, `open`, hidden attributes, long-path display | The only OS-specific boundary | Product policy; volume enumeration (that is `mounts`) |

### 3.2 App modules (`crates/cajonera`)

| Module | Responsibility (as built) |
|---|---|
| `main` | `AppSpec`, `rune::run`, window title/size |
| `app` | `setup` (locale, shell, core startup, XDG paths), root view, `RuneWake` adapter for core |
| `state` | `AppState`: core handle, shell model, workspace, per-pane histories/generations/order, dirty panes, mounted `FilesPane`s, search, thumbnail cache, ops, session saver; also the shell projection (`sync_shell`) and navigation methods |
| `poll` | Deferred startup (config, session restore, first listings), visibility tracking, file-view actions, bounded `UiEvent` drain, `apply_event`, settle (coalesced watcher re-lists + session save) |
| `folder_views` | Applies saved views when a pane enters a folder, the folder view menu and the status bar sign |
| `usage` | Decides which files and folders were really opened and records them for the order of Quick Open |
| `theme` | Cajonera palette and tokens; dark/light selection from config |
| `i18n` | `rust-i18n` catalogs, locale negotiation, `t`/`t_args`/plural helpers |
| `views/mod` | Layout metrics from the design, glyphs/icons, the `ShellActions` seam |
| `views/shell` | Window shell (tab strip, sidebar, panes, status bar, inspector), overlays (menu, dialog, toast, task center) and global key handling |
| `views/shell/actions` | Action catalog: stable id, name, icon, shortcut, command and availability. The command bar, its menus, its editor and the command palette read it. Actions of the window are built from `cajonera-core::config::keymap`, which owns their id, name and shortcut |
| `views/shell/command_palette` | Command palette: search over the catalog, recent actions, and the pane and selection it opened on |
| `views/shell/command_bar` · `toolbar_editor` | Command bar built from the catalog and `[toolbar]`, with its overflow, and the editor that changes it |
| `views/sidebar` · `toolbar` · `breadcrumbs` · `tabs` · `status` | Region renderers over small plain view-model structs |
| `views/files` | `FilesPane`/`FilesState`: selection model, Details (`rune-kit Table`), List, Icons grid (marquee), empty/error/loading states, keyboard cursor |

**Adding an action to the command bar:**

1. Add one entry to the catalog, with its own id, icon and availability. That is enough to offer it in the editor, the bar and the More menu. An action that switches something also reports it in `checked`, which tints its button.
2. To show it by default, add the id to `DEFAULT_ITEMS` in `cajonera-core::config::toolbar`. A bar the user already customized does not change; there the action waits in the editor's list.
3. A button can be removed or end up in More, so it must not be the only sign that something is on. State such as active filters needs its own place in the bar, beside the actions: they give up that width and overflow on their own.

**Dependency rule:** views never call `std::fs`; they send a `Command` or mutate plain state. Core never imports `rune`. The only shared types are plain data in `cajonera-core`.

---

## 4. Core data model

### 4.1 IDs, generations and cancellation

```rust
// crates/cajonera-core/src/ids.rs
use std::sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering}};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Generation(pub u64);

#[derive(Default)]
pub struct GenerationSource(AtomicU64);
impl GenerationSource {
    pub fn next(&self) -> Generation {
        Generation(self.0.fetch_add(1, Ordering::Relaxed) + 1)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct PaneId(pub u32);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct TabId(pub u32);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct OpId(pub u64);
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct SearchId(pub u64);

#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);
impl CancelToken {
    pub fn cancel(&self) { self.0.store(true, Ordering::Relaxed); }
    pub fn is_cancelled(&self) -> bool { self.0.load(Ordering::Relaxed) }
}
```

No tokio in v1: `CancelToken` is an `Arc<AtomicBool>` checked between files, between directory entries and inside copy chunks. `tokio-util` would only be worth adding if an async runtime is adopted for portals; zbus 6 is async-only, so the Linux integration drives it with `zbus::block_on` on dedicated threads (the udisks2 listener, mount/unmount/eject and portal calls) instead of adding a runtime.

### 4.2 Entries and directory model

```rust
// crates/cajonera-core/src/model.rs
use std::{collections::HashMap, ffi::OsString, path::PathBuf, time::SystemTime};

pub type EntryId = u32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntryKind { File, Dir, Symlink, Other }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MetaState { Pending, Ready, Failed }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MimeSource { Extension, Magic, SharedMimeInfo }

#[derive(Clone, Debug)]
pub struct MimeInfo { pub mime: String, pub source: MimeSource }

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub id: EntryId,
    pub path: PathBuf,
    pub name: OsString,          // never lossy: display goes through display_name()
    pub kind: EntryKind,
    pub hidden: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub mime: Option<MimeInfo>,
    pub icon: String,            // freedesktop icon name
    pub meta: MetaState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ListingState { Loading, Streaming, Complete, Failed }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SortBy { Name, Size, Type, Modified }

#[derive(Clone, Copy, Debug)]
pub struct SortSpec {
    pub by: SortBy,
    pub dirs_first: bool,
    pub natural: bool,
    pub reverse: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DirStats { pub entries: u64, pub files: u64, pub dirs: u64, pub bytes: u64 }

#[derive(Clone, Debug)]
pub struct DirectoryModel {
    pub path: PathBuf,
    pub generation: Generation,
    pub state: ListingState,
    pub entries: Vec<FileEntry>,
    pub by_path: HashMap<PathBuf, EntryId>,
    pub sort: SortSpec,
    pub show_hidden: bool,
    pub stats: DirStats,          // this level only; never a recursive walk
    pub error: Option<FsError>,
}
```

`DirStats.bytes` is the sum of file sizes in this directory, not a recursive folder size. Recursive size is an explicit, cancellable user action later.

### 4.3 Navigation, panes, tabs, session

```rust
// crates/cajonera-core/src/model.rs (continued)
#[derive(Clone, Debug)]
pub struct NavigationState {
    pub current: Location,
    pub back: Vec<Location>,
    pub forward: Vec<Location>,
}

// crates/cajonera-core/src/nav/location.rs
pub enum Location {
    Home,
    Folder(PathBuf),
    Archive { archive: PathBuf, inner: PathBuf },   // read-only; `inner` is empty at its root
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewMode { Details, List, Icons }

#[derive(Clone, Debug)]
pub struct PaneState {
    pub id: PaneId,
    pub nav: NavigationState,
    pub dir: DirectoryModel,
    pub view: ViewMode,
    pub cursor: Option<EntryId>,   // keyboard cursor; selection itself lives in the UI widgets
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SplitAxis { Horizontal, Vertical }

#[derive(Clone, Debug)]
pub enum PaneNode {
    Leaf(Box<PaneGroup>),
    Split { axis: SplitAxis, ratio: f32, first: Box<PaneNode>, second: Box<PaneNode> },
}

#[derive(Clone, Debug)]
pub struct TabState {
    pub id: TabId,
    pub title: String,
    pub pane: PaneState,
}

#[derive(Clone, Debug)]
pub struct PaneGroup {
    pub id: GroupId,
    pub tabs: Vec<TabState>,
    pub active_tab: usize,
}
```

The home page has no path, so it is a variant and not a made-up one: code that lists, watches, pastes or creates asks for a folder with `Location::folder()` and handles its absence. A pane on `Location::Home` has no listing or watcher.

Selection is deliberately **not** in core. Rune's `TableState`/`TreeModel` own selection in the UI, and the icons view has its own selection set; core receives concrete paths for operations. `PaneState.cursor` preserves the keyboard cursor across refreshes.

The serializable session is separate from live state:

```rust
#[derive(serde::Serialize, serde::Deserialize)]
pub struct SessionSnapshot {
    pub schema: u32,                 // 2
    pub window: WindowGeometry,
    pub sidebar: SidebarSnapshot,
    pub layout: Option<GroupSnapshot>,
    pub active_group: usize,
    pub windows: Vec<WindowSnapshot>,
    // Legacy tab fields omitted here.
}
// Each window stores its split tree, paths, views and sort settings.
```

### 4.4 Commands and events

```rust
// crates/cajonera-core/src/events.rs
pub enum Command {
    ListDir { pane: PaneId, path: PathBuf, generation: Generation },
    WatchDir { pane: PaneId, path: PathBuf },
    SortDir { pane: PaneId, generation: Generation, sort: SortSpec },
    FsOp { id: OpId, request: FsOpRequest },
    ResolveConflict { id: OpId, decision: ConflictDecision, apply_to_all: bool },
    CancelOp { id: OpId },
    Undo { id: OpId, direction: UndoDirection, step: UndoStepId },
    ForgetUndo { step: UndoStepId },
    Search { id: SearchId, root: PathBuf, query: SearchQuery, generation: Generation },
    CancelSearch { id: SearchId },
    Thumb { key: ThumbKey, source: PathBuf, class: ThumbClass, generation: Generation },
    ThumbPath { source: PathBuf, class: ThumbClass, generation: Generation },
    RefreshVolumes,
    SetVisible { visible: bool },
    SetShowHidden { show_hidden: bool },
    Shutdown,
}

pub enum UiEvent {
    ListingBatch { pane: PaneId, generation: Generation, entries: Vec<FileEntry> },
    MetadataBatch { pane: PaneId, generation: Generation, updates: Vec<MetaUpdate> },
    Sorted { pane: PaneId, generation: Generation, order: Vec<EntryId> },
    ListingDone { pane: PaneId, generation: Generation, stats: DirStats },
    ListingFailed { pane: PaneId, generation: Generation, error: FsError },
    DirChanged { pane: PaneId, path: PathBuf, event: FsEvent },
    OpProgress(OpProgress),
    OpConflict(OpConflict),
    OpFinished(OpOutcome),
    UndoHistory(UndoHistory),
    UndoFinished(UndoOutcome),
    FoldersMoved(Vec<(PathBuf, PathBuf)>),
    ThumbReady { generation: Generation, key: ThumbKey, bytes: Vec<u8>, size: u32 },
    SearchBatch { id: SearchId, generation: Generation, hits: Vec<SearchHit> },
    SearchDone { id: SearchId, generation: Generation, outcome: SearchOutcome },
    VolumesChanged(Vec<Volume>),
    Toast(Toast),
}
```

```rust
// crates/cajonera-core/src/core.rs
pub trait Wake: Send + Sync + 'static { fn wake(&self); }

pub struct CoreHandle {
    pub commands: crossbeam_channel::Sender<Command>,
    pub events: crossbeam_channel::Receiver<UiEvent>,
    // worker join handles + cancellation registry, owned privately
}

impl CoreHandle {
    pub fn start(config: Config, wake: std::sync::Arc<dyn Wake>) -> Result<Self, CoreError>;
    pub fn shutdown(&mut self);   // cancel all tokens, drop sender, join workers
}
```

The app implements `Wake` with Rune's `Waker` (the mechanism used by Rune's `fetch` example: install the waker in `setup`, wake after enqueuing, drain in `poll`). Core stays Rune-free.

### 4.5 Ownership rules

- The **Rune thread owns all live UI state**: directory models, tab tree, selection, overlays, caches of handles.
- **Workers own only their job input and cancellation token.** They never touch UI state.
- **Results are owned values tagged with `PaneId`/`SearchId` and `Generation`.** The UI applies a result only if the tag still matches; everything else is dropped.
- **No shared mutable state across threads** except cancellation tokens, an `Arc<Config>` snapshot, and internal caches behind `parking_lot` inside the thumbnail service.

---

## 5. UI architecture in Rune

### 5.1 App state

```rust
// crates/cajonera/src/state.rs (as built)
pub struct AppState {
    pub core: Option<CoreHandle>,
    pub shell: ShellView,                    // the window model the root view reads
    pub workspace: Workspace,                // tabs/panes (core types), active tab
    pub histories: HashMap<PaneId, History>,
    pub generations: GenerationSource,       // one monotonic source for listings/searches
    pub pane_generations: HashMap<PaneId, Generation>,
    pub pane_order: HashMap<PaneId, Vec<EntryId>>,
    pub dirty_panes: HashSet<PaneId>,
    pub files: HashMap<PaneId, FilesPane>,    // mounted file views: selection, filter, sort
    pub search: Option<SearchUi>,
    pub thumbs: ThumbCacheUi,                // bounded decoded-thumbnail cache
    pub ops: HashMap<u64, OpKind>,
    pub windows: windows::Explorer,           // identity and shared session writer
    pub config: Option<ConfigFile>,
    pub paths: Option<Paths>,
    // startup, visibility, toasts, status, show_hidden, ...
}
```

There is no `PaneUi` wrapper as planned: each `FilesPane` owns its Rune widget state (the `rune-kit` table for Details, the icon-grid state for Icons) and is keyed by `PaneId`. `AppState` is one plain struct per window, as Rune requires (`AppSpec::new(title, size, init, view)`). Each explorer uses an independent Rune `WindowSpec` in the same process. Its workspace, worker queues, focus, history, undo stack and operations belong to that window. The windows share one session writer, an operation ID allocator for the journal and notifications for changes to settings and libraries.

Only the first explorer reads the session and recovers interrupted operations. Moving a tab to a new window (via the tab menu or by releasing a dragged tab outside all Cajonera windows) waits for the destination window and workers to start; when desktop coordinates are available, the new window opens at the drop point. Dragging a tab into another open explorer window shows the same strip insertion line, panel guides and outer split edges, transfers the live tab (or clones it when `Ctrl`/`⌘` is held) onto the UI thread with fresh window-local IDs, and closes an idle source window if its sole tab moved away. The source releases its watch and the destination refreshes the listing under a new generation. Operations continue in the source window. Closing a busy window asks the user to wait. Any remaining explorer can keep the process alive.

### 5.2 View decomposition

```rust
fn view(s: &AppState, cx: &mut Cx<AppState>) -> El {
    // SplitView: sidebar | main | optional inspector
    // main = col(
    //   toolbar (back/forward/up, breadcrumbs/path bar, search, view toggle),
    //   tab strip,
    //   active tab content (recursive SplitPane of panes),
    //   status bar,
    // )
    // overlays rendered last: context menu, dialogs, toasts
}
```

| Region | Content |
|---|---|
| Sidebar | Favorites (user-pinned folders from config), Devices/Drives, Trash; collapsible sections; free-space hint |
| Toolbar | Back/forward/up, breadcrumb segments, editable path bar, search field, view-mode toggle, new tab, split, overflow menu |
| Tab strip | Keyed tabs with close buttons; drag reorder; active tab |
| Main area | Active tab's pane tree; each pane has its own file view and optional header |
| Status bar | Item count/selection and size, current job, free space, read-only badge, clipboard, view/zoom, task center, search status |
| Inspector | Optional preview panel (metadata, image, capped text) |
| Overlays | Context menus, conflict/progress dialogs, rename/properties/settings, toasts |

### 5.3 Mapping product needs to Rune primitives

All primitives below exist in the pinned Rune revision; nothing else is assumed.

| Need | Rune primitive | Cajonera decision |
|---|---|---|
| App shell | `rune_kit::shell::SplitView` (`Sidebar`, `Toolbar`, `Page`, inspector) | Outer shell: sidebar + main + optional preview |
| Sidebar rows | `Sidebar::virtual_rows`, `SidebarSection`, `SidebarRow` | Virtualized places/devices/favorites |
| Details view | `rune_kit::Table` + `TableState` | Sortable columns: Name, Size, Type, Modified; multi-select |
| List view | `Table` with a compact single column (or `virtual_rows`) | Icon + name + size on one line |
| Icons view | `El::virtual_grid_sections` with `GridSection` | No high-level icon-grid widget exists; selection/marquee is ours |
| Folder tree | `rune_kit::Tree` + `TreeModel` / `FileTree` | Available if a tree mode is added; v1 sidebar uses virtual rows |
| Tabs | `rune_kit::shell::TabStrip` | Reorder, dock, close, drag between windows and tear out to a new native window |
| Split panes | `rune_kit::SplitPane` | Recursive split of a tab; ratios persisted |
| Context menu | `rune::PopupHost` (`views/shell/floating_menu.rs`) | `OverlayView::open_menu` stores the menu and its point; `poll` mirrors it into a native popup, and the shell draws it in the window when there is none |
| Context menu search | `views/shell/menu_search.rs` | `MenuSearch` holds the query, the selected entry and the pinned ids. One `surface` and one `key` serve the popup and the window. On Windows a popup never receives letters, so the window keeps the focus in an invisible text field and `floating_menu` copies the search both ways. Popups have no accessibility tree: with a system screen reader on, this menu is drawn in the window |
| Drag and drop | `on_drag`, payload handlers, `accepts_drag`, `on_drop_*`, `El::drag_out` | Internal pane-to-pane drag; OS file drop in; drag out to other apps |
| Clipboard | `Tx::copy_rich(ClipboardContent::with_files(...))`, `Tx::paste` | Internal copy/cut plus OS file clipboard |
| Shortcuts | `Keybind`, `App::on_key_capture`, `AppSpec::on_key`, `El::on_key_preview` | One central keymap |
| Images | `ImageCache::load_keyed`, `El::pixels_fit` | Thumbnails and icons |
| Partial updates | `region`, `memo`, `Tracked`, `Selector` | One region per pane and per sidebar section; status bar isolated |
| Theming | `Kit::from_palette(PaletteSeed { bg, fg, accent })`, `tok::theme(dark)`, `ColorScheme` | Single palette source for both themes |
| Background work | `AppSpec::poll` + `Waker`; `rune::task` for UI-only timers | Core workers do file work; `task::spawn_after` only for toasts/delays |

### 5.4 Virtualization and selection

- **Details/list:** `Table` is virtualized by row count; `TableState::multi_select(true)` gives Shift range, Ctrl toggle and Ctrl-A. Entry id (as string) is the row key. The table's sort callback sends `SortDir` to core; core returns a `Sorted { order }` event and the UI reorders its entry vector.
- **Icons:** `El::virtual_grid_sections` with `GridSection`s, keyed by entry id. Selection is app-owned (`BTreeSet<EntryId>`, anchor, cursor): click toggles with Ctrl, Shift extends by index range, rubber-band selection is v1. Only visible tiles request thumbnails.
- **Keys:** the focused view handles Up/Down, PageUp/PageDown, Home/End, Space, Ctrl+A/Ctrl+Shift+A and Enter; global actions (tabs, search, path bar) are handled by the shell's key layer (`views::shell::shortcut`), following Rune's documented routing order.
- **Stable identity:** keys are scoped (`pane/{PaneId}/row/{EntryId}`) so Rune's retained identity never collides with component internals.

### 5.5 Event flow

```
view handler / key handling (views::shell::shortcut, FilesPane keys)
      │ mutate AppState  ── or ──►  FilesAction  ── or ──►  Command
      ▼                                                       │
AppState (workspace, histories, files, search, ops…)           ▼
      ▲                                        bounded commands (256) ──► dispatcher
      │                                                                    │
      │                                                                    ▼
      │                                        workers: listing pool · ops · search ·
      │                                        thumbnails · watcher · volumes/udisks2
      │                                                                    │
      │                                                                    ▼
      └── apply_event ◄── poll drains UiEvent ◄── bounded events (2048) ◄── wake()
                              │
                              └── settle: coalesced watcher re-lists + session save
```

`poll` is the only place where worker results become UI state. It runs the deferred startup once, drains at most 256 events or 4 ms of them per frame, and if events remain it re-wakes so Rune schedules the next frame. Applying an event checks `PaneId` + `Generation` (or `SearchId`) before touching state. The `settle` phase then turns coalesced `DirChanged` events into one re-listing per pane and hands the workspace snapshot to the debounced session saver. The `ShellView` the root view draws is a projection of `AppState` rebuilt by `sync_shell` after changes, never a second source of truth.

### 5.6 Theming

- One palette in `theme.rs`, expressed as `PaletteSeed { bg, fg, accent }` and derived tokens; `Kit::from_palette` for components and `tok::theme(dark)` for built-ins.
- `ThemeMode::{Dark, DarkGray, DarkLegacy, Light, LightRose, System}`. **Dark** is the default. **System** uses `Cx::system_dark()` and `ColorScheme::System`.
- No component hard-codes a color. Status colors (error, warning, success) come from the same token set.
- Dark and light are both first-class from the first UI commit so no view is written against one theme only.

### 5.7 i18n

- `rust-i18n` with one catalog per language in `locales/` (en, es, fr, de, it, pt-BR, zh-CN, zh-TW, ja, ko), English fallback, keys namespaced (`menu.file.copy`, `dialog.conflict.title`, `status.selected`).
- `general.language` holds one of those tags (`en` by default). Resolution order is `CAJONERA_LANG` → configured setting → system locale → English (`i18n::negotiate`); the Settings selector switches through `i18n::set_language`, which re-renders immediately. See `docs/i18n.md` §2.
- All user-facing strings go through the catalog; no string concatenation for sentences; placeholders for counts and paths.
- `jiff` formats dates, `human_bytes` formats sizes. Locale-aware collation is deferred; natural sort is case-insensitive and locale-neutral in v1.

### 5.8 Dialogs, menus and preview

- **Context menus:** file menu (open, open with, open in new tab, cut/copy/paste, rename, duplicate, trash, delete, copy path, properties), background menu (new folder/file, paste, refresh, open terminal, properties, sort/view toggles), tab menu (close, close others, duplicate), sidebar menu (open in new tab, add/remove favorite).
- **Conflict dialog:** source and destination metadata side by side; actions Replace, Skip, Keep both, Merge (directories only), Apply to all, Cancel. Rename conflicts use Replace / Choose another name / Skip.
- **Task center:** running/queued operations with progress, cancel, errors and retry.
- **Permanent delete:** explicit confirmation with item count; trash is the default action.
- **Properties:** the shell owns the tab state and worker replies. `cajonera-core::properties` handles disk usage, permission writes, format probes and streaming SHA-256. Closing the modal drops pending replies and requests cancellation of long reads. An in-flight permission write finishes before the panel closes.
- **Preview:** optional inspector with a 512 px thumbnail, metadata and a capped text preview (first 64 KiB, read on a worker). Markdown, archive trees and font samples come from `cajonera_core::preview`, which reads and decodes on the same worker without a helper program (ZIP and 7z indexes; TAR over `flate2`, `lzma-rust2` or `ruzstd`; WOFF2 through `wuff`; samples shaped with `harfrust`) and hands the view parsed blocks, tree rows or pixels. PDF pages and covers use the thumbnail; paged PDF and office previews are out of v1.

---

## 6. Threading and concurrency model

### 6.1 Threads and pools

```
Rune UI thread (main)
  ├─ owns AppState, runs view() and poll()
  ├─ never does IO, never blocks on a lock
  └─ sends Command over a bounded channel

Dispatcher thread   1 std thread           routes commands; owns watcher scope and watch-event registry
Listing pool        rayon, 2–4 threads     read_dir, stat, metadata fill, sort
Ops worker          1 std thread           one filesystem operation at a time
Search controller   1 std thread per run   recursive walk + matching (latest query only)
Thumbnail host      decode pool 1–3 thr    lazy start; decode/resize/cache; results as UiEvents
Folder sizes        1 lazy thread/window   one extra scoped thread for later NVMe passes
Watcher service     notify + debouncer     one service for the visible panes' paths
Folder views        1 std thread/window    writes `folder-views.json`; joined on quit
In-use search       short-lived threads  only after a failure: a worker and the search it can abandon
Volumes             short-lived thread    one per RefreshVolumes (blocking mount snapshot)
udisks2 listener    dedicated zbus thread (Linux) hotplug signals; mount/unmount/eject calls
```

Thread counts derive from `std::thread::available_parallelism()` with caps (`core::Config`). These are design parameters, not measured performance claims.

Folder size requests and replies use two single-slot channels. The UI submits at most one batch, retains results for the active listing across viewport changes, cancels stale automatic work when the viewport changes, and prioritizes a manual request. An explicit, cancellable calculate-all action scans listed folders sequentially even outside the viewport. Size sorting uses partial totals as provisional lower bounds, while folders without a result follow those with a value. File operations suspend scheduling. The worker keeps an LRU limited to an estimated 16 MiB and 32,768 directories. Complete subtree totals are served for up to 60 seconds without touching the disk, and navigation can reuse them. Each record also keeps the directory's stamp (`mtime`, plus device, inode and `ctime` on Unix or creation time on Windows), its direct byte count and its subfolder names. A later calculation reads one stamp per directory: an unchanged directory is not listed again, only its subfolders are visited, and a changed one is listed without relisting its ancestors or siblings. A manual request checks every stamp, even for recent totals. These visits use the same traversal as a listing, so link, mount, depth, budget and cancellation rules do not differ. A partial total is recorded as such and never served as complete. Only complete listings with no hidden entries omitted and no errors can contribute their direct byte counts. For non-leaf folders, at most 512 entries and 64 child directories are inspected, and every child total must be cached. A parent inherits the earliest expiry. A directory's `mtime` does not change when a file inside is rewritten in place, so a listing is reused for at most 10 minutes. Directories modified less than 2 seconds before being read, or with more than 4,096 subfolders, are always listed again. Stamps are trusted only on ext4, XFS, Btrfs, F2FS and tmpfs on Linux and on fixed NTFS or ReFS drives on Windows; elsewhere, including macOS, only the 60-second totals apply. Up to 16 listing summaries wait for a worker request.

Fine-grained changes invalidate affected subtrees and their ancestors. F5, operation roots and rescan events invalidate the corresponding directory scope. Volume changes and excessive queued changes clear the cache. Each scan worker can retain up to 64 open directory frames for resumption. Cursors are dropped on navigation or after 60 idle seconds, and the cache after 10 idle minutes. Already displayed values remain snapshots until a viewport change or refresh. No cache files or recursive watches are created.

### 6.2 Channels and backpressure

| Channel | Bound | Policy |
|---|---|---|
| `Command` (UI → core) | 256 | `send`; the UI is the producer and cannot outrun itself |
| `UiEvent` (workers → UI) | 2048 | `send_timeout` in a loop that checks cancellation; a full channel slows the worker instead of growing memory |
| Thumbnail requests | bounded per generation | `try_send`; dropped requests are re-requested when visible |
| Thumbnail results | shared `UiEvent` | `try_send`; stale or full results are dropped and regenerated on demand |
| Op progress | coalesced | At most ~10 Hz per operation; progress never blocks the operation. Speed and time left (`fsops::pace`) are worked out only when an event is due, never per block. Copies done by the system (`CopyFile2`, parallel folders) keep counters that the operation's thread reads on that beat, and only while they run |
| Conflict request/decision | one in-flight per op | Operation waits cancellably for the UI's decision |

Listing batches are 256 entries and 512 metadata updates. Search batches hold up to 256 hits. If fewer hits are available after 2,048 scanned entries, the UI receives a partial first batch as soon as any hit is available. The UI drains at most a 4 ms budget per frame.

### 6.3 Cancellation and generations

- Every navigation gets a new `Generation`. The listing pool keeps one slot per `PaneId` with a `TaskGuard`; a new `ListDir` for a pane begins a new generation there and the previous worker stops between entries. Results whose generation no longer matches are dropped.
- A new search cancels the previous one (`SearchId` + generation).
- A pane drops pending thumbnail correlations when starting a new listing. An old decode may finish, but its result cannot populate a new listing. The service also supports explicit generation cancellation and closes its queue on shutdown.
- Operations have explicit cancellation (`CancelOp`); a conflict wait is cancellable.
- Thumbnail work checks its generation before decoding and again before delivering a result.

### 6.4 Startup and shutdown

- `setup` initializes i18n and the shell model, resolves XDG paths, starts `CoreHandle` and installs the `Waker`; it does not read config or session files.
- The first `poll` loads config and session (small files), restores the workspace and starts the initial listings, so the first frame is not gated on disk.
- `CoreHandle::shutdown` cancels all tokens, sends `Shutdown` (waiting a bounded time if the queue is full), joins the dispatcher and workers (the joins are unbounded on purpose: every worker checks the token between chunks), and is called from `AppState`'s drop path. Session state is saved debounced during use (atomic write), not only at exit, so a crash or `process::exit` cannot lose it.

---

## 7. Filesystem operations engine

### 7.1 API

```rust
// crates/cajonera-core/src/fsops/mod.rs
pub struct FsOpRequest {
    pub sources: Vec<PathBuf>,
    pub destination: Destination,      // IntoDir(PathBuf) | Replace(PathBuf) | Targets(Vec<PathBuf>), one per source, for batch renames
    pub kind: OpKind,                 // Copy | Move | Duplicate | Trash | Delete | RestoreTrash | Rename | CreateDir | CreateFile
    pub options: OpOptions,
}

pub struct OpOptions {
    pub conflict: ConflictPolicy,     // Ask | Replace | Skip | KeepBoth | Merge
    pub preserve_metadata: bool,      // mode, mtime, xattrs where permitted
    pub follow_symlinks: bool,        // false by default
}

pub enum ConflictDecision { Replace, Skip, KeepBoth, Merge, ChooseName, Cancel }

pub struct OpProgress {
    pub id: OpId,
    pub phase: OpPhase,              // Planning | Running | Finalizing | Done
    pub files_done: u64,
    pub files_total: Option<u64>,     // None while planning a huge tree
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub current: PathBuf,
    pub errors: u32,
}
```

### 7.2 Operation loop

1. **Validate:** sources exist; destination is not inside a source; source and destination are not the same file (`same-file`); destination directory exists or is created.
2. **Plan:** walk sources to count files/bytes when feasible; otherwise show indeterminate progress and refine as it goes.
3. **Per entry:** check cancellation → resolve conflict → create parent directories → copy to a temporary file in the destination directory (`.cajonera-<opid>-<rand>.tmp`) → stream in 64 KiB IO chunks updating progress, checking cancellation every 4 MiB → set mtime/mode/xattrs → fsync → atomic rename into place.
4. **Move:** same filesystem uses `rename` (atomic, preserves everything). Cross-device (`EXDEV`) copies the tree, fsyncs, verifies size/mtime, then removes the source; a failed copy leaves the source untouched.
5. **Finish:** emit `OpFinished` with counts, duration and the error list.

### 7.3 Conflict policy

- Default is **Ask**. The engine emits `OpConflict { source, destination, kind, metadata }` and waits for `ConflictDecision`; closing the dialog means Cancel.
- "Apply to all" is per operation, never global.
- Decisions: Replace (atomic replace), Skip, Keep both (auto-numbered `name (2).ext`), Merge (directory into directory), Choose another name (rename flow), Cancel.
- No overwrite ever happens without a decision.

### 7.4 Cancellation and partial failure

- Cancellation is checked between files and inside the copy loop. The temporary file is removed; completed files stay and are reported. The source is never removed unless the move fully copied that source.
- Per-file errors (permission denied, busy/locked, too long, read error) are collected and the operation continues, unless the error is fatal (destination gone). At the end the task center offers a retry list.
- Disk full (`ENOSPC`) pauses the job with a Retry / Cancel dialog (default Cancel) after removing the partial file; this matches the v1 UX contract in features §4.12.
- A per-job journal (`$XDG_STATE_HOME/cajonera/journal/<job>.jsonl`) records operation start/end and temporary files, so startup shows the interruption notice and offers a review action; leftover cleanup runs only after explicit confirmation. It never repairs automatically, and restore-from-trash pointers survive restarts.

### 7.5 Symlinks, special files and metadata

- Symlinks are copied as symlinks by default; "follow" is an explicit option. Broken links produce a warning, not a crash.
- Recursive walks keep a visited set of `(dev, ino)` (`file-id`) to break loops.
- Regular files only for v1 copy; FIFOs/sockets/devices are skipped with a warning (never opened).
- Preserve permissions and mtime best-effort (`filetime`, `xattr` on Unix). Owner/group only when running with privileges; v1 never escalates.

### 7.6 Trash, restore and delete

- Trash uses the `trash` crate (FreeDesktop Trash on Linux, Recycle Bin on Windows later), including per-filesystem trash directories and `.trashinfo`.
- The Trash view lists trashed items with original path and deletion date; restore uses the crate's restore API where available, otherwise the `.trashinfo` data is parsed directly (verify the exact crate API at integration).
- Permanent delete is recursive, cancellable, never follows symlinks, and always requires confirmation.

### 7.7 Platform notes

- **Linux:** `rename` replaces atomically; `copy_file_range` can be considered later via `rustix`, not v1; xattrs best effort.
- **Windows (later):** keep `\\?\` paths for IO and `dunce` for display; handle read-only attributes, sharing violations and rename-not-replacing; Recycle Bin instead of XDG trash.

---

## 8. Search design

### 8.1 Two modes

1. **Filter current directory (instant):** as the user types, a case-insensitive substring match runs over the current listing in memory on the UI side or a short worker job. No IO, no cancellation complexity, results update the visible model.
2. **Recursive search (on demand):** started by Enter or the "search subfolders" action, rooted at the current directory (or a selected directory).

### 8.2 Recursive search

- On Linux, ordinary searches use `rustix::fs::RawDir` for the first 16 directory levels. Deeper subtrees, ignore rules, glob filters and other platforms use `ignore`/`walkdir`. Both run on a dedicated search thread: do not follow symlinks by default, skip unreadable directories with a collected error count, optionally respect `.gitignore` (off by default for a file manager), skip the trash and pseudo filesystems.
- Match file names with a case-insensitive substring match (Unicode simple case folding); optional glob/regex filters via `globset`/`regex` are later.
- The search worker sends ranked batches directly to the bounded UI queue before sending completion (10,000 results by default, with a cap indicator). The UI requests only path, name, kind and score. Detailed callers still get parent, size and modification time. Ranking is per batch; the UI appends in arrival order.
- Cancellable: new query, Esc, or navigation cancels the token.
- Results show name, path and parent; Enter navigates to the parent and selects the entry; Ctrl+Enter opens in a new tab.
- Content search (`grep-searcher` + `regex`) is a later feature, not v1.

### 8.3 Index of the search across the PC

Quick Open (`Ctrl+P`) is the only search with an index (`search::global`). It holds names and folders, never contents.

- **Segments.** Scan workers fill independent segments of up to about 65,536 entries. Each is one little-endian buffer that queries read in place: a directory tree of (parent, name) nodes, the listings of the directories it scanned, a stamp per listed directory, and 12 bytes plus the name per entry. The parent of a directory is often listed by another worker, so a segment repeats the ancestors it needs up to the root and never points into another segment.
- **Files.** Every segment is a file of `global-index.v2/`, written once under a new name and then mapped. `manifest.json` names the current generation and is replaced atomically. An update writes new segments, replaces the manifest, swaps the segments in memory and then deletes the unused files. A mapped file is never replaced or truncated by Cajonera.
- **Refresh.** A directory's times change whenever a name in it does. A check compares the stamp of every directory in a tier (its times, plus the inode on Unix) and reads only those that differ. Known changes, from operations, undo, administrator retries and the watcher, name the directories to read. Only the segments that hold them are written again; folders that appeared are scanned and folders that vanished take their subtree along. Small segments are merged. Each pass takes effect as a whole and then saves the manifest; a cancelled pass leaves nothing behind. Workers hold one segment builder each, so there is never a second index in memory.
- **Stamps.** A directory changed within the last two seconds gets no stamp, because another change could share its clock tick. Nor does one on a Windows volume other than NTFS or ReFS. Directories without a stamp are read in every check.
- **Threads.** The index worker starts with the first Quick Open and then waits. It follows changes only while results are on screen; otherwise they are noted, up to 4,096 paths, and applied at the next opening. Past that, a check of everything replaces them.
- **Order.** What is opened most (`cajonera_core::usage`) goes first without a cost for the scan, which knows nothing about it. The at most 1,000 used paths are looked up in the segments once per index and log, matched apart in each query, and merged with the best matches of the scan (`search::global::ranking`). That is also why a habit shows when hundreds of names match better. The looked-up entries are released with the index.
- **Used items that are gone.** Opening Quick Open checks on the index worker whether they still exist, and reports the missing ones as changes, which removes them from the index within about a second. The query worker never touches the disk for this.
- **Validation.** Opening checks the format version, section lengths, offsets, tree order and a checksum of the directory tables without reading the entries. A second checksum over the entries is compared in the background after the first results. Any mismatch discards the saved index and rebuilds it. Reads are bounds-checked, so damage never panics.
- **Changes from outside.** Windows denies writers while a segment is mapped. Unix segments are read-only files, and their length is checked before each query, because reading past a shortened end would kill the process. The check narrows that window but cannot close it against a program that restores the write permission and truncates the file during a query.
- **No map.** Network and removable drives can vanish under a map, so there the segments are read into memory. The same happens with the segments of an index that cannot be written.
- **Several processes.** A file lock admits one writer. Other processes keep serving the generation they opened, and load a newer one before they show or change the index again.

### 8.4 Why no index for folder search in v1

An index must be maintained against external changes, permissions, removals and disk cost, and a stale index is worse than no index. A full-text engine such as `tantivy` is rejected for v1. On-demand parallel walking with early streaming gives fast enough results for the directories a file manager is actually used in, with zero background service. Revisit only if "search my whole home instantly" becomes a product requirement.

---

## 9. Thumbnails

### 9.1 Pipeline

```
visible row requests thumb
  → app sends Command::Thumb { key, source, class, generation }
  → thumbnail queue (bounded, priority = visible first, stale generations dropped)
  → worker: stat/validate → check disk cache → on miss render within limits
           → recheck source identity → write PNG atomically
  → UiEvent::ThumbReady { bytes } → pane matches generation → lazy PNG decode to Pixels
```

### 9.2 Cache layout and bounds

- Key: hash of file identity (dev+ino or path) + mtime + size + class + codec version.
- Path: `$XDG_CACHE_HOME/cajonera/thumbnails/<2-char shard>/<hash>.png`.
- Classes: 128, 256, 512 px on the long edge; never upscale.
- Disk cap 512 MiB, LRU eviction at startup and when exceeding the cap.
- Each pane holds up to 64 PNG keys in insertion order. Evicting a key also releases its decoded pixels and path associations. On re-listing, paths need fresh metadata keys. Cache reads are capped at 2 MiB and checked for PNG framing and class dimensions before lazy decoding.

### 9.3 Safety and fallbacks

- Source cap: 100 MiB (8 MiB for SVG). Raster limits: 16,384 px per side and 33,554,432 pixels. Check recognized headers early, apply decoder limits and check the decoded dimensions. Resize RGB8 before expanding to RGBA.
- Two to four threads make thumbnails, by the number of processors. Cache misses and text previews on Linux, and PDF on Windows and macOS, are rendered in child processes of the same executable, which branch off before Rune starts; the other formats decode in process on Windows and macOS. Filesystem access remains unrestricted by this mechanism.
- `worker_pool` starts, reuses and ends those processes. A process answers one request at a time over its standard input and output, and a request never waits for another: with no unused process it starts one, so a file that blocks its decoder holds one thumbnail and not the rest.
  - **Time:** 8 s per request, then the process is killed. A cancelled request has 50 ms to end on its own, which saves its process; after that it is killed too.
  - **Failure:** a process that crashes, or writes anything that is not an answer, is replaced. If it had already served other requests, the request runs once more in a new one, within the same 8 s.
  - **Reuse:** a process ends after 256 requests, or when it still holds more than 64 MiB after an answer. That is private memory; on Linux also the growth of its address space, and on macOS its resident memory.
  - **Idle:** at most four unused processes are kept, for 30 s. The most recent one is reused first, so a burst shrinks back to what is needed.
  - **Bound:** 12 processes at most, counting killed ones that the system has not ended, such as those blocked on a network folder that does not answer. Beyond that a request fails at once.
  - **Linux limits:** 384 MiB of address space, 2 MiB per written file and about 5 CPU seconds per request. Windows and macOS have no memory or CPU limit during a request.
  - The first argument after the flag is the protocol number. After an update replaces the program, an old window and a new worker do not talk: the worker ends.
- SVG via `resvg` with no external resource loading.
- Treat every decoder as hostile; a failed decode falls back to the MIME icon and is cached as a negative result for the session.
- Formats in v1: raster images (`image`: PNG/JPEG/GIF/WebP/BMP/ICO/TIFF) and SVG. Documents (`thumb::document`): PDF first page (`hayro`), audio cover (`lofty`), EPUB cover and first CBZ page (`zip`, at most 32 MiB for the image and 2 MiB per XML part), first page of RAR, tar and 7z comics (a `bsdtar` child with an 8 s deadline and bounded output), the JPEG preview of PSD/PSB files, and a font sample (`ttf-parser`). Embedded images go through the raster limits; parser panics become decode errors. Audio, books and photos are read partially, so the source cap does not apply to them. HEIC, AVIF, JPEG XL, DDS, camera raw, program and shortcut icons come from the Windows shell only. JPEG XL is an optional feature later. Video frames come from the Windows shell (`cajonera-winshare`) or, elsewhere, from an optional `ffmpeg` child with an 8 s deadline and bounded output, started outside the preview worker.
- Fallback icon comes from `freedesktop-icons` via the MIME/icon mapping; icons are cached separately.

---

## 10. Watcher and incremental updates

### 10.1 Scope

- Watch only the directories the user can see: the active pane directory, plus any pane directory in visible tabs. Unwatch on navigation/tab close.
- Sidebar roots and trash are not recursively watched in v1; volumes refresh through udisks2.
- One `notify` watcher set per app, with `notify-debouncer-full` (250 ms quiet period, rename pairing; longer than a plain UI debounce because rename pairs need a quiet window).

### 10.2 Pipeline

```
notify events → debouncer (pair renames, coalesce bursts) → self-event filter
              → re-validate metadata (deleted paths are common)
              → UiEvent::DirChanged { pane, path, event }
```

After suppression, more than 64 changes in a batch yield a single Rescan. Overflow takes priority even at the end of the batch. The UI collects dirty pane IDs and requests one fresh listing per dirty pane after draining events. Selection is keyed by path.

On Linux, a selected directory in a complete listing can trigger one speculative read after 350 ms of stability. A background job checks the local mount type and opens without following symlinks. It reads up to 128 entries with a cooperative 20 ms budget. Navigation always obtains a fresh listing.

### 10.3 Self-event suppression

Before an operation, its destination roots are registered with the `OpId`. Watcher events under an active operation's destination are dropped (the operation's own progress is authoritative). After completion, the affected visible directories get an explicit rescan. This is simpler and more reliable than trying to match every inotify event.

### 10.4 Fallbacks

- inotify watch limit (`fs.inotify.max_user_watches`) → clear status message, keep working with manual refresh and optional periodic refresh.
- Network filesystems without events → polling mode (manual or a configurable interval), never a tight loop.
- Overflow/many events → full rescan of that directory with a new generation.
- If the watched directory disappears, navigate to the nearest existing ancestor and show a toast.

---

## 11. Configuration and session

### 11.1 XDG paths

| Purpose | Path |
|---|---|
| Config | `$XDG_CONFIG_HOME/cajonera/config.toml` (default `~/.config/cajonera/`) |
| Cache | `$XDG_CACHE_HOME/cajonera/` (thumbnails, icon cache manifests) |
| State | `$XDG_STATE_HOME/cajonera/` (`session.toml`, `folder-views.json`, `journal/<job>.jsonl`, `icons/<content-hash>.png` custom sidebar icons, `recent-files.json`, `recent-actions.json`, `usage.json`, logs) |
| Data | `$XDG_DATA_HOME/cajonera/` (reserved; no database in v1) |

`directories`/`xdg` provide these paths on Linux; `platform` maps them on Windows later. Development builds replace `cajonera` with `cajonera-dev` in the config, cache and state roots (`config::Paths::discover`): debug builds always, and release builds while they sit next to Cargo's `.cargo-lock`. A `portable.txt` marker takes precedence.

### 11.2 config.toml

The single config schema (keys, types, defaults and validation) is normative in [`features.md` §10](features.md). This document keeps no second draft: `cajonera-core::config` implements that schema with `serde(default)` so partial files work, preserves unknown keys, clamps values, and saves atomically (temp file + rename). A broken config starts the app with defaults and a toast. Unknown keys are only logged: they usually come from a newer version and need no action.

### 11.3 Session

`session.toml` (schema-versioned, `SessionSnapshot`) stores one split tree per explorer window with sidebar width/visibility, focused panel and ordered tabs. The first window remains at the root for compatibility with existing single-window snapshots. Additional windows use an optional `windows` array. Closing one window promotes a survivor. Quitting with several still open preserves all of them. It is written debounced (2 s) and atomically. Each window also stores its geometry: the outer position and content size it has while not maximized, in physical pixels with their scale, plus the maximized flag. `geometry.rs` captures it from Rune's placement events (`App::on_window_geometry` on Wayland, which hides positions). There is no preview-panel state to store yet.

The first window needs its geometry before it opens, so `main` reads only that part of the file (`SessionStore::load_geometry`); the rest of the session still loads after the first frame. Rune drops a position that no display shows, and `sanitize_geometry` brings back a window that no longer fits the displays.

Restore policy (`general.session_restore`):
- `last` (default): restore the previous session; a missing path falls back to its nearest existing ancestor with a toast naming the original path; a corrupt session file falls back to Home with a notice.
- `home`: one tab at the home folder.
- `home_page`, `devices`, `folder`: one tab at the home page, at the home page with the disks first, or at `general.startup_folder`. `RestoreOutcome::start_at` replaces the home tab on the startup thread, with the path rules of a restored pane.

The view and sort of each pane are its normal ones, never those of a folder with a saved view: `PaneState::normal_view` returns them. The saved view is applied again when the restored pane opens its folder.

Only the last focused window is restored; extra windows are later. Favorites live in config (user-editable), not in the session.

### 11.4 Folder views

`folder-views.json` (schema-versioned) lists the saved folders, from the oldest save to the latest: path, view (or none, to keep the normal one) and whether it applies to the folders inside. It is loaded with the config and the session on the startup thread, and resolved from memory: entering a folder reads nothing from disk. Paths are normalized; on Windows they compare without case and without the verbatim prefix.

`AppState::start_listing` applies the view before the listing starts, so the first batch already uses its sort. That listing is held until it is sorted, up to `BUFFERED_ROWS`. `FoldersMoved` arrives before `OpFinished` and `UndoFinished`, so the view is in its new place before the panes list again.

---

## 12. Platform integration

### 12.1 Linux (v1 target)

- **MIME:** extension guess (`mime_guess`) for icons and early display → magic bytes (`infer`) when the file is read → shared-mime-info read directly from `$XDG_DATA_{HOME,DIRS}/mime/globs2`/`globs` (there is no `xdg-mime` dependency) for filename globs. Detected and assumed MIME stay distinct in the model (`MimeSource`).
- **Default applications:** `open` (xdg-open chain, which includes KDE's `kde-open`) for "Open"; "Open with" lists desktop entries parsed by `freedesktop-desktop-entry` and launches their `Exec` as argv (never through a shell), honoring `TryExec`, `NoDisplay`, `OnlyShowIn`, localized names and field codes.
- **Icons:** `freedesktop-icons` with the active theme (Breeze on KDE), hicolor fallback, cached.
- **Trash:** `trash` crate (FreeDesktop spec); Trash entry in the sidebar; restore view.
- **Mounts/devices:** Linux reads `/proc/self/mountinfo`, sysfs and local filesystem capacity. Existing network filesystems and network automounts configured through fstab or paired systemd units are listed separately. Windows uses native drive and existing-connection enumeration, including remembered connections. Bounded workers refresh Windows snapshots every five seconds. Linux checks the mountinfo descriptor for change notifications every five seconds, with a full refresh on request, on change, or after a minute. On Windows, local drives refresh independently of the network-provider worker, even if a provider stalls. No network location is probed for capacity or offered block-device actions. Restored network tabs do not stat or list their paths until an explicit open or retry. Linux device actions use udisks2 and require confirmation. If mountinfo cannot be read, only the root placeholder is shown. Symlinked drop-in directories, systemd unit fragments linked outside their search directories and GVfs locations absent from mountinfo are not enumerated.
- **Portals:** availability is a zbus name check for `org.freedesktop.portal.Desktop` on the session bus, never assumed. `ashpd` is not a dependency, so the OpenURI portal (`OpenFile` with a file descriptor, `OpenURI` for web links) is called directly over zbus; the `open` (xdg-open) chain is used when the portal is missing or fails. No system file dialog is used: `windows::pick` opens an explorer window that returns a folder or an image to the window that asked (`views/shell/folder_picker.rs`). `Command::OpenPath` resolves links and shortcuts on its own thread and answers with `UiEvent::OpenFolder` when they lead to a folder.
- **Terminal:** config template with `%d`; resolution order `navigation.terminal` → `$TERMINAL` → `xdg-terminal-exec` → `konsole` → `gnome-terminal` → `kitty` → `alacritty` → `xterm` (first found on `PATH` wins). On Windows the list is `alacritty` → `wt` → `pwsh` → `powershell` → `cmd`. Spawn argv with `current_dir`, detached.
- **KDE specifics:** Breeze icons, Konsole, KDE default-app chooser; Rune uses client-side decorations on Wayland (`sctk-adwaita`), which is a visual check item on Plasma. No KIO dependency, no global menu.
- **`.desktop` entry** (`assets/linux/cajonera.desktop`):

```ini
[Desktop Entry]
Type=Application
Name=Cajonera
GenericName=File Manager
Comment=A fast, lightweight and modern native file manager built with Rust and Rune.
Exec=cajonera %f
Icon=cajonera
Terminal=false
Categories=System;FileTools;FileManager;
MimeType=inode/directory;
Keywords=files;folders;explorer;manager;
StartupNotify=true
```

- **"Set as default file manager":** never silently. The settings action explains what changes, requires explicit confirmation, backs up `~/.config/mimeapps.list`, and writes only the user-level association (`xdg-mime default cajonera.desktop inode/directory` equivalent). KDE may still use its own component chooser; the UI links to it instead of overriding it. No system-wide changes, ever, without authorization.

### 12.2 Windows later

Windows x64 builds (including the `cfg` platform boundary) and has a per-user
Inno Setup installer in `packaging/`, while its native integration remains
pending. Keep the same core APIs and swap the platform module: drive letters and volumes instead of mounts, `Recycle Bin` instead of XDG trash, `ShellExecute`/`open` and registry associations instead of desktop entries, `ReadDirectoryChangesW` through the same `notify` API, Windows Terminal/`cmd` instead of Konsole, `\\?\` long paths with `dunce` display, junctions and sharing violations handled explicitly, system theme/DPI instead of XDG portals. No XDG paths, no `.desktop`, no udisks. v1 only needs the `cfg` boundary to exist; Windows code is not written until the Linux product is solid.

---

## 13. Error handling strategy

### 13.1 Types

```rust
// crates/cajonera-core/src/errors.rs
#[derive(Debug, thiserror::Error)]
pub enum FsError {
    #[error("permission denied: {path}")] PermissionDenied { path: PathBuf },
    #[error("not found: {path}")] NotFound { path: PathBuf },
    #[error("not a directory: {path}")] NotADirectory { path: PathBuf },
    #[error("read-only filesystem: {path}")] ReadOnly { path: PathBuf },
    #[error("no space left on device")] NoSpace,
    #[error("file is busy or locked: {path}")] Busy { path: PathBuf },
    #[error("name too long: {path}")] NameTooLong { path: PathBuf },
    #[error("I/O error at {path}")] Io { path: PathBuf, #[source] source: std::io::Error },
}
```

Libraries use typed `thiserror` errors (`FsError`, `OpError`, `ConfigError`, `SearchError`, `ThumbError`, `PlatformError`). `anyhow` is used only at the app boundary (startup, top-level task wrappers) and never inside core APIs. Workers convert errors into events; no error path panics.

### 13.2 User-facing model

| Severity | Surface |
|---|---|
| Transient | Status bar inline message with the path (e.g. permission denied on navigation) |
| Success | Toast ("Copied 3 items") |
| Long-running | Task center: progress, cancel, per-file errors, retry list |
| Blocking | Conflict dialog, permanent-delete confirmation, fatal startup config error |
| Diagnostic | `tracing` to stderr, filtered by `RUST_LOG` (default `warn`); no telemetry and no file sink |

Navigation to an unreadable directory keeps the previous listing visible and reports the error; it never leaves a blank window. Operations aggregate errors instead of stopping at the first one, except fatal conditions (disk full, destination gone).

---

## 14. Performance strategy and measurement

### 14.1 Design rules

- **Virtualize everything:** `Table`/`virtual_rows` mount only visible rows; no view ever builds an element per entry.
- **Incremental listing:** stream names first (readdir batches), render immediately, then fill metadata in a parallel pass. Icons/MIME from extension are instant; magic sniffing is lazy.
- **Background sort:** core sorts snapshots and returns an order vector; the UI never sorts 100k entries on the Rune thread.
- **Bounded everything:** thumbnail disk/memory caches, icon cache, channel bounds, search result cap.
- **Cancel stale work:** generation counters stop old navigations, searches and thumbnail queues from wasting CPU.
- **No polling:** the watcher is event-driven; idle CPU is meant to be near zero (verify by measurement).
- **Startup:** first frame does not wait for disk. Config/session are small; listing starts in `on_ready`/tasks.
- **Partial updates:** `region` per pane/sidebar section and `Tracked`/`Selector` for derived values so a progress tick does not rebuild the file table.

### 14.2 How we measure

`docs/performance.md` only receives measured values, with hardware, OS, build profile and method; the first baseline (Windows development host, 2026-12-11) is recorded there. Metrics and methods:

| Metric | Method |
|---|---|
| Startup to first frame / first listing | `tracing` spans in `setup`/`on_ready`; repeated runs on release build |
| Idle RAM / CPU | process RSS after 60 s idle, CPU time delta with no interaction |
| Opening directories (1k/10k/100k files) | generated fixtures; time to first batch, full listing, metadata complete |
| Scroll fluidity | Rune trace/video (`--trace`, `--video`) on Linux; frame times while scrolling a 100k directory |
| Search | fixture tree; time to first hit and to completion, cancellation latency |
| Copy/move | fixture trees (many small files, one large file); throughput, cancellation latency, UI responsiveness during the op |
| Thumbnails | generated images; thumbnails/second, cache hit rate, memory ceiling |
| Binary size | release binary size per target, with and without optional features |
| Comparison | Other file managers via portable packages in a VM or installed temporarily and removed; never permanently installed on the experiment system |

Core micro-benchmarks use `divan` (listing, sort, MIME, resize). Fixtures are generated by `scripts/gen-fixtures.*` so runs are reproducible.

**Where numbers may come from:** this Windows host can measure core code and informal UI checks only. WSL2 (Arch Linux, available on this machine) can compile and run the Linux core suite and gives a more faithful Linux signal, but it is virtualized on a different CPU (Ryzen 7800X3D) and has no target GPU, screen, battery or thermals: **WSL numbers are never reported as target performance**. Representative app-level numbers (startup, scroll, memory, CPU idle, binary size on target, comparison with other explorers) require the real Pavilion hardware with Arch + KDE Plasma + Wayland. `docs/performance.md` records the environment next to every number so virtualized results cannot be mistaken for target results.

---

## 15. Testing strategy

| Layer | Tools | What |
|---|---|---|
| Unit | `cargo test`, inline modules | sort, path normalization, display names, hidden rules, MIME mapping, config serde/defaults, conflict decision matrix, thumbnail keys/eviction, search matching |
| Integration (real FS) | `assert_fs`, `tempfile`, `proptest`, `insta` | copy/move/trash/delete/rename with conflicts, cancellation, symlinks, broken links, loops, permissions, read-only, disk-full simulation, Unicode, spaces, long paths, non-UTF-8 names on Unix, cross-device move when available |
| Property tests | `proptest` | generate trees + policies + random cancellation points; invariants: source intact unless move completed, no overwrite without a decision, no temp files left after cancel |
| Watcher | real temp dirs, tolerant polling with timeouts | create/modify/rename/delete, overflow fallback, self-event suppression |
| UI headless | Rune `Runtime::new`/`App::headless_runtime` | keymap actions, selection, tabs/panes, breadcrumbs, conflict dialog state, virtual row counts |
| Golden/manual UI | `--snap`, `--tree`, `--script` on Linux | layout regressions; screenshots reviewed by a human |
| Manual Wayland/KDE checklist | real machine | portals, clipboard, drag in/out, trash, terminal, Breeze icons, fractional scaling, CSD, dark/light |
| Benchmarks | `divan` (core), app measurement script | see section 14 |

**What is testable where:**

- **Windows host (native):** all core logic, Windows path quirks, fs-ops against NTFS semantics, search, config, thumbnails, headless Rune UI; the Rune app also runs natively for visual checks. Linux integration (XDG, trash spec, desktop entries, udisks, portals, inotify) cannot be validated here.
- **WSL2 Arch Linux (available now):** compile the full Linux-targeted workspace, run the core test suite with real Linux path semantics (symlinks, permissions, non-UTF-8 names, inotify watcher, XDG trash). WSLg is present (`DISPLAY`/`WAYLAND_DISPLAY` are set) but the GUI stack must be verified before relying on it; even then it is a virtualized GPU-less environment. WSL performance numbers are not representative of the target and are not published as such.
- **Real Pavilion hardware (Arch + KDE Plasma + Wayland):** full app GUI, Wayland/KDE behavior, portals, mounts, default apps, terminal, drag and drop, hardware metrics (RAM, CPU idle, startup, scroll fluidity, temperature, battery) and comparison with other file managers.

Destructive tests only ever operate inside `tempfile`/`assert_fs` roots. A test that touches `$HOME` is a bug.

---

## 16. Rune version pinning

- **One pinned dev rev everywhere:** `45c195d24a0bd86f388a9f17d3a4446b45262c8f` (the rev v1 was planned on). It appears in `[workspace.dependencies]` for `rune` and in every `[patch.crates-io]` entry (same URL, same rev). `rune.toml` lives in `crates/cajonera`.
- **Why a pin:** Rune has no releases and no semver; only `dev` revs. `dev` is never rewritten per the Rune README, so a rev is reproducible. Upgrades are deliberate: read the changelog, bump all pins together, run `rune check`.
- **`rune check`** verifies the pins and runs `cargo check`; it is part of the merge gate. `rune pins sync` is the intended way to align pins if a tool writes them.
- **Local CLI caveat:** this machine's installed CLI is `rune 0.0.1 (a32440d3cf78)`, older than the pinned rev. It may scaffold with older pins; pins are kept in version control and reviewed, never blindly rewritten by the CLI. If the CLI cannot work against the newer pin, scaffold manually and use the CLI only for `rune check`/`rune dev` after syncing.
- **Toolchain:** `rust-toolchain.toml` pins `1.100.1`. Any CI must use the same file; there is no CI configuration in the repository yet.
- **Hot reload:** on Linux `rune dev` can hot-patch when `dx` 0.7.10 is installed; on Windows it is watch-and-restart. Developer convenience only.

---

## 17. Workstream plan for parallel implementation

### 17.1 Rules

- **Disjoint file ownership.** A worker only writes inside its listed paths. Cross-cutting changes are requested from the owner or done by the orchestrator.
- **Contracts first.** W0 publishes `model.rs`, `events.rs`, `ids.rs` and `core.rs`. After wave 0 these are frozen except additive changes approved by the orchestrator.
- **Every workstream writes its own tests** (inline `#[cfg(test)]`), and W15 owns integration tests/benches.
- **No commits or pushes** during the current restriction; everything stays in the working tree.
- Each wave ends with a build gate: `cargo fmt --check`, `cargo clippy --workspace -- -D warnings`, `cargo test --workspace`, and `rune check` in `crates/cajonera`. Core tests also run under WSL2 Arch Linux for the Linux semantics.

### 17.2 Workstreams

Historical plan: the ownership below guided the parallel implementation. The as-built layout is §2.1/§3.2; some planned files were merged or never split out (key handling and command dispatch live in `views/shell.rs` and `state.rs`, and there are no separate `views/ops`, `views/dialogs`, `views/menu` or `views/preview` modules yet).

| ID | Workstream | Wave | Owns (paths) | Depends on | Delivers |
|---|---|---|---|---|---|
| W0 | Foundation | 0 | root `Cargo.toml`, `rust-toolchain.toml`, `.gitignore`, both crate `Cargo.toml`s, `crates/cajonera/rune.toml`, `crates/cajonera/src/{main,app,state,poll}.rs`, `crates/cajonera-core/src/{lib,model,events,ids,core}.rs` | — | Workspace builds, Rune pin, channels, skeleton window |
| W1 | Listing & sort | 1 | `crates/cajonera-core/src/fs/**` | W0 | Streaming listing, metadata fill, hidden rules, sort service, stats |
| W2 | Navigation & session | 1 | `crates/cajonera-core/src/{nav,session}/**` | W0 | History, pane tree operations, session snapshot/restore |
| W3 | fs-ops engine | 1 | `crates/cajonera-core/src/fsops/**` | W0 | Copy/move/trash/delete/rename, conflicts, progress, cancel, journal |
| W4 | Watcher | 1 | `crates/cajonera-core/src/watch/**` | W0 | Debounced watch, rename pairing, self-event filter, overflow fallback |
| W5 | Search | 1 | `crates/cajonera-core/src/search/**` | W0 | In-listing filter, recursive search, ranking, cancellation |
| W6 | Thumbnails | 1 | `crates/cajonera-core/src/thumb/**` | W0 | Queue, decode/resize, disk cache, eviction, safety limits |
| W7 | Config & persistence | 1 | `crates/cajonera-core/src/config/**` | W0 | `config.toml` schema/defaults/validation, atomic save, session store |
| W8 | Platform Linux | 1 | `crates/cajonera-core/src/{mime,desktop,mounts,terminal,platform}/**`, `docs/platform-linux.md` | W0 | MIME, open/open-with, icons, volumes, terminal, `.desktop`/default-app mechanics |
| W9 | i18n, theme & assets | 1 | `locales/**`, `assets/icons/**`, `crates/cajonera/src/{theme,i18n}.rs` | W0 | en/es catalogs, palette/tokens, original app icon |
| W10 | UI shell | 2 | `crates/cajonera/src/views/{shell,sidebar,toolbar,breadcrumbs,tabs,status}.rs` | W0, W1, W2 | SplitView shell, sidebar, toolbar/path bar, tabs, status bar |
| W11 | File views | 2 | `crates/cajonera/src/views/files/**` | W0, W1 | Details/list/icons, selection, keyboard cursor, sort UI |
| W12 | Overlays, dialogs & preview | 2 | `crates/cajonera/src/views/{menu,preview}.rs`, `views/dialogs/**` | W0, W2, W8 | Context menus, rename/delete/properties/settings, preview panel |
| W13 | Operations UI | 2 | `crates/cajonera/src/views/ops/**` | W3, W12 | Conflict dialog, progress/task center, retry list |
| W14 | Input, commands & clipboard | 2 | `crates/cajonera/src/{keymap,commands}.rs` | W0, W10, W11 | Keymap, action dispatch, copy/cut/paste, drag state |
| W15 | Testing, benchmarks & CI | 3 | `crates/cajonera-core/tests/**`, `crates/cajonera-core/benches/**`, `crates/cajonera/tests/**`, `scripts/**`, `.github/workflows/**`, `docs/performance.md` | W1–W8 | Fixtures, integration/property tests, benches, CI, measurement report |
| W16 | Docs & packaging | 3 | `README.md`, `README.es.md`, `docs/{install,build,features,shortcuts}.md`, `packaging/**`, `assets/linux/**` | W8, W14 | READMEs, install/build/features/shortcuts docs, desktop file, PKGBUILD, icon install |

### 17.3 Dependency graph

```
W0
├── W1 ──┬── W10 ── W14
├── W2 ──┤
├── W3 ──┼── W13
├── W4 ──┤
├── W5 ──┤
├── W6 ──┤
├── W7 ──┤
├── W8 ──┼── W12
└── W9 ──┘
W15 after W1..W8
W16 after W8, W14
```

### 17.4 Milestones

M0 (skeleton) is long done: the app integrates the full pipeline today, so the table starts at M1.

| Milestone | After | Acceptance | Status (2026-12-12) |
|---|---|---|---|
| M1 Browse | W1, W10 | Navigate directories, sidebar, breadcrumbs, details view | Done: streaming listing, navigation, breadcrumbs/path bar, Details/List/Icons |
| M2 Workspace | W2, W11, W14 | Tabs, split panes, history, selection, keymap, views | Done: tabs, split model with two-pane rendering, per-pane history, selection, global keys (the split opens/closes from the overflow menu; F3/Shift+F3 are not bound) |
| M3 Operations | W3, W13 | Copy/move/trash/delete with conflict, progress, cancel, retry | Core engine done and tested; UI wired for copy, cut, paste, rename, trash, permanent delete and new folder/file (menu + keys), with progress/toasts and a real conflict dialog. Duplicate, undo/redo with a history panel and Trash restore are wired |
| M4 Live | W4, W5, W6 | Watcher updates, search, thumbnails | Core done (watcher, recursive search, thumbnail service); UI wired: watcher re-lists, search shows a results panel, thumbnails are drawn from a bounded cache |
| M5 Complete v1 | W7, W8, W9, W12 | Config/session, Linux integration, i18n/theme, dialogs/preview | Partial: config/session, i18n and theme are integrated; Linux integration is written and tested; conflict, rename and properties dialogs are wired; Settings, Trash view and the preview pipeline are pending |
| M6 Validated | W15, W16 | Tests green, benchmarks recorded, docs and packaging done | Partial: tests are green (563 Windows / 598 WSL2, see build.md), benchmarks are recorded in performance.md, and the docs pass is done; the Arch package builds locally (`makepkg --nodeps`, 27.5 MB, never installed) but is not publishable (placeholder source/url, `SKIP` checksum, no LICENSE, unsigned) and there is no release |

---

## Open questions for the user

Only two decisions could change the plan; both have a proposal:

1. **Rune rev:** the plan pins `45c195d…` (the rev v1 was planned on). A newer `dev` rev must be checked against the APIs used here and all pins updated together.
2. **Distribution targets:** Linux has local packaging scripts for a portable tarball, a `.deb`, an `.rpm` and an AppImage (plus an unpublished Arch PKGBUILD); Windows x64 has a per-user Inno Setup installer and the release workflow matrix covers both platforms. No release is published yet; licensing, a real upstream URL and native validation remain pending.
