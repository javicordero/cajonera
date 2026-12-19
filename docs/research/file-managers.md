# File Manager Landscape Research

**Project:** Cajonera (native file manager, Rust + Rune, Linux first)
**Date:** 2026-12-11
**Author:** research subagent
**Method:** 26 public repositories were cloned (shallow, `--depth 1`) into a scratch directory and read directly (manifests, READMEs, source trees, key modules). Spacedrive was read from its published files because of its size. Closed-source products were researched from vendor sites and public documentation. Network access worked from this machine. Nothing outside the working directory was modified; all clones live in the system temp directory.

Star counts are rounded values read from shields.io on 2026-12-11. For projects whose canonical home is not GitHub (Dolphin, Nautilus, Thunar, PCManFM-Qt, etc.) the GitHub star number reflects a mirror, not the project's real popularity; that is noted where relevant.

---

## 1. Executive summary

1. **Large directories are the dividing line.** The published benchmark from Flea (100,000 files, Linux) shows mainstream GTK/Qt file managers taking **19-35 s** to settle and **235-479 MiB PSS**, while newer Rust/GPU managers settle in **0.75-1.8 s** at **63-159 MiB**. The old ones are not slow because they are C/C++; they are slow because they enumerate, stat, sort and render everything eagerly, on one pipeline, without cancellation.
2. **The winning architecture is consistent across modern Rust projects:** a thin UI thread, a bounded/streaming directory loader with cancellation, a priority task scheduler, an inotify-based watcher with debounce and coalescing, off-process thumbnail/preview workers, and an incremental filename index for search. Yazi, Strata, Flea, Elio, COSMIC Files and Kiorg all converge on variants of this.
3. **Native syscalls for local paths, GIO only for remote paths.** Strata explicitly splits `local_files` (native) from `gio_location` (remote). GIO/GVfs is excellent for SMB/SFTP/MTP but a poor fast path for local directories, as the benchmark numbers for GIO-based file managers suggest.
4. **Thumbnails must not be decoded in the UI process.** Strata runs native parsers under Bubblewrap with seccomp/landlock; Flea uses a jail; Nautilus uses Glycin. Thumbnails are cached as normalized PNGs using the freedesktop Thumbnail Managing Standard (COSMIC Files implements it directly).
5. **Search should be filename/path first, bounded and incremental.** Strata keeps only the best 100 fuzzy matches, throttles publication to 50 ms, and stops at 10 s / 200,000 entries by default. Flea's search backend returns its first result in 166 ms across 1M files vs 1.6-5 s for FSearch-class tools. Content search is a later feature.
6. **Tabs + split panes + a places/devices rail are table stakes** in desktop managers (Dolphin, Nemo, Flea, Double Commander, File Pilot, OneCommander). Keyboard-first operation with a command palette (File Pilot, Strata) and preset keymaps (Flea ships Default/Vim/Mac/Windows) is the modern differentiator.
7. **Strata is the closest peer to Cajonera:** it is the only other file manager found that is built on Rune. Its crate split (`strata-fs`, `strata-preview`, `strata-app`, `strata-core`, `strata-platform`) and its sandboxed-preview model are the most directly reusable architectural lessons.
8. **Licensing matters for reuse.** MIT/Apache projects (Yazi, Strata, Flea, Elio, Kiorg, Rustyfiles, Broot, Xplr, lf, Superfile, Files, Spacedrive) allow code study and reuse with attribution. GPL/LGPL projects (Dolphin, Nautilus, Thunar, Nemo, PCManFM-Qt, COSMIC Files, Ranger, Vifm, MC, Double Commander, Joshuto) are safe for ideas and UX patterns but not for copied code unless Cajonera is GPL-compatible.

---

## 2. Comparison table

### 2.1 Open-source desktop GUI file managers

| Project | Platform | Stack | License | Stars | Status (last commit) | Listing approach | Watching | Search | Thumbnails |
|---|---|---|---|---|---|---|---|---|---|
| COSMIC Files | Linux (COSMIC) | Rust, libcosmic/iced, wgpu | GPL-3.0 | 322 | Active (2026-12-08) | `fs::read_dir` + GIO for GVfs | notify-debouncer-full | Filename (scan/search) | freedesktop spec + own thumbnailer |
| Strata | Linux (Wayland/X11) | Rust, **Rune**, wgpu | MIT | 1.8k | Very active (2026-12-11) | Cancellable, bounded streaming, virtualized | Incremental monitor | Own incremental index, fuzzy, bounded | Sandboxed helpers + cache |
| Flea | Linux (Omarchy) | Rust, GPUI | MIT | 1.4k | Very active (2026-12-10) | `jwalk` parallel scan | Custom inotify watch | Own index + nucleo/frizbee | Worker + jail |
| Elio | Linux/macOS/Win | Rust, Ratatui | MIT | 937 | Very active (2026-12-11) | Worker-based directory loading | notify, 45 ms debounce | Fuzzy finder worker | Preview workers, cache |
| Kiorg | Linux/macOS/Win | Rust, egui | MIT | 464 | Active (2026-12-09) | `read_dir` + sort + cached filter | notify | nucleo + zoxide teleport | ffmpeg-sidecar, pdfium, cache |
| Rustyfiles | Windows, macOS | Rust, GPUI | MIT | 6.2k | Very active (2026-12-11) | Off-thread listing, name index | notify | Instant name index | Own decoders + cache |
| fm | Linux/macOS | Rust, GTK4/Relm4 | MIT | 252 | Stalled (2025-03-22) | Miller columns | none seen | none | poppler/sourceview |
| Spacedrive | Linux/macOS/Win | Rust core + TS/Tauri UI | Apache-2.0 | 40k | Active | Indexed catalog (SQLite) | via core indexer | Catalog/search | Image crate + previews |
| Dolphin | Linux/KDE | C++/Qt6 + KF6 | GPL-2.0+ | 807 (mirror) | Active (2026-12-11) | KIO + KFileItemModel | KDirWatch | Baloo | KIO PreviewJob |
| Nautilus | Linux/GNOME | C/GTK4 + libadwaita | GPL-3.0 | 426 (mirror) | Active (2026-12-10) | Async GIO enumerator queues | GFileMonitor | LocalSearch (TinySPARQL) | gnome-desktop + Glycin |
| Thunar | Linux/Xfce | C/GTK3 | GPL-2.0+ | 286 (mirror) | Active (2026-08-06) | GIO | GFileMonitor | Pattern select only | Tumbler + own cache |
| Nemo | Linux/Cinnamon | C/GTK3 (Nautilus 3.4 fork) | GPL-2.0+ | 1.6k | Active (2026-12-09) | GIO | GFileMonitor | Tracker optional | Own + GStreamer |
| PCManFM-Qt | Linux/LXQt | C++/Qt6 + libfm-qt (GLib) | GPL-2.0+ | 584 | Active (2026-12-03) | libfm-qt/GFile | Fm::Folder monitor | none built-in | Qt image plugins |

### 2.2 Open-source terminal file managers

| Project | Language | License | Stars | Status | Key architecture |
|---|---|---|---|---|---|
| Yazi | Rust | MIT | 44k | Active | ~35-crate workspace, tokio, priority scheduler, chunked listing, Lua plugins |
| Ranger | Python | GPL-3.0 | 17k | Maintained | Curses, Miller columns, rifle launcher, shell preview scripts |
| nnn | C | BSD-2-Clause | 22k | Active | Single ~150 KB binary, <3.5 MB RSS claim, plugin scripts |
| lf | Go | MIT | 9.6k | Active | tcell, server/client IPC, shell-configured |
| Superfile | Go | MIT | 24k | Active | Bubble Tea v2, Lipgloss, multi-panel, themes |
| Xplr | Rust | MIT | 4.9k | Active | rayon parallel listing, Lua config, thread+channel watcher |
| Joshuto | Rust | LGPL-3.0 | 3.7k | Active | Ratatui, notify, image protocols |
| Felix | Rust | MIT | 923 | Low activity (2025-04) | Crossterm, walkdir, vim keys |
| Broot | Rust | MIT | 13k | Active | rayon tree build, debounced watcher, pattern language |
| Hunter | Rust | WTFPL | 1.3k | Abandoned (2020) | Termion, GStreamer previews, async |
| Vifm | C | GPL-2.0+ | 3.3k | Active | ncurses, vi modes, dual pane, Lua |
| Midnight Commander | C | GPL-3.0 | 1.1k | Active | Dual pane, VFS (tar/ftp/sftp), subshell |

### 2.3 Commercial / closed-source

| Product | Platform | Status | Notable |
|---|---|---|---|
| Windows File Explorer | Windows | Proprietary, Microsoft | Win32 shell, tabs since Win11 22H2, shell extension ecosystem, Windows Search index |
| Finder | macOS | Proprietary, Apple | NeXTSTEP/Cocoa heritage, icon/list/column/gallery views, Quick Look, tags, Spotlight |
| File Pilot | Windows | Closed beta 0.8.5 | ~2.5 MB single executable, panels/tabs, command palette, inspector, search; one-person team |
| OneCommander | Windows 10/11 | Commercial | WPF/.NET (XAML themes), tabs, dual pane, Miller columns, tags, scripts |
| Directory Opus | Windows | Commercial | Native C++ multithreaded, dual panes, tabs, fully configurable |
| Total Commander | Windows | Shareware | Delphi, dual pane, tabs, plugin ecosystem, FTP, archives |
| ForkLift | macOS | Commercial | Dual pane + FTP/SFTP/S3/WebDAV/SMB/NFS client, sync, activity view |
| fman | macOS/Windows/Linux | Commercial | Dual pane, GoTo, Python plugins |

---

## 3. Per-project notes

### 3.1 Linux desktop file managers

#### Dolphin (KDE)
- **Stack:** C++/Qt6 with KDE Frameworks 6. Build deps include KIO, KFileMetaData, Baloo, BalooWidgets, PackageKit-Qt, Solid. Source: https://invent.kde.org/system/dolphin (GitHub mirror https://github.com/KDE/dolphin).
- **Architecture:** classic model/view. `KFileItemModel` holds items; `KFileItemModelRolesUpdater` asynchronously resolves roles (icons, thumbnails, metadata) and requests thumbnails through `KIO::PreviewJob` with an explicit priority/plugin list. `KDirWatch` provides change notifications. File operations are KIO jobs, which is what gives Dolphin transparent SFTP/SMB/HTTP support and privilege escalation.
- **Views/UX:** Icons, Compact and Details; tabs plus a split view per tab (`DolphinMainWindow`, `DolphinViewContainer`); Places, Information, Folders and Terminal panels; service menus; configurable shortcuts.
- **Performance:** In the Flea 100k-file benchmark, Dolphin 26.08.2 took 791 ms to first window, 5.25 s to settle, 235 MiB PSS and 8.18 s CPU. Fast to start, slow to finish a huge directory.
- **Lessons:** The KIO model is the gold standard for Linux desktop integration, but it also ties the file manager to a large framework and to IO slaves. Thumbnail prioritization (sort role first, then visible items) is a good pattern. The split-view-per-tab concept is worth copying.

#### Nautilus / GNOME Files
- **Stack:** C, GTK4, libadwaita, GIO. Search via LocalSearch (TinySPARQL), images via Glycin, thumbnails via gnome-desktop, tags via gexiv2/GStreamer. https://gitlab.gnome.org/GNOME/nautilus
- **Architecture:** heavily asynchronous GIO-based directory loading in `nautilus-directory-async.c` with separate work queues (normal, low priority, extension), plus `nautilus-monitor.c` wrapping `GFileMonitor` and a file-changes queue consumed on an idle callback. Extensions (image properties, etc.) are separate processes/modules.
- **Views/UX:** Grid and list, tabs (no split view), recent/starred, batch rename, search with LocalSearch.
- **Performance:** 931 ms first window, 20.33 s settle, 337 MiB PSS, 21.67 s CPU on 100k files. The async object model is not the bottleneck; per-file work and thumbnails are.
- **Lessons:** Excellent async enumeration and change coalescing, but a very heavy object model. Search should be delegated to an indexer or owned end-to-end, not bolted on.

#### Thunar (Xfce)
- **Stack:** C, GTK3, GIO. Optional Tumbler, gvfs, gudev, polkit, libnotify, VTE terminal, gexiv2, pcre2. https://gitlab.xfce.org/xfce/thunar
- **Architecture:** `ThunarFile`/`ThunarFolder` with `GFileMonitor`; thumbnails through Tumbler over D-Bus plus a local thumbnail cache proxy (`thunar-thumbnail-cache.c`); uca custom actions; no indexed search.
- **Performance:** Fast to show a window (601 ms) but 19.71 s settle and 395 MiB PSS on 100k files.
- **Lessons:** Tumbler is a good example of externalizing thumbnail generation to a shared service; the price is D-Bus round-trips and no control over priority.

#### Nemo (Cinnamon)
- **Stack:** C, GTK3, fork of Nautilus 3.4. GIO, Tracker optional, own thumbnailer + GStreamer, XApp, cinnamon-desktop. https://github.com/linuxmint/nemo
- **Views/UX:** Icons/list/compact, tabs **and** split view (F3), plugins and actions, manages the Cinnamon desktop.
- **Performance:** 928 ms first window, 22.61 s settle, **479 MiB PSS**, 26.03 s CPU on 100k files - the heaviest of the benchmark.
- **Lessons:** A cautionary example of a long-lived fork accumulating features without reworking the IO path. Split view + plugins remain valuable.

#### PCManFM-Qt (LXQt)
- **Stack:** C++/Qt6 widgets, but file management delegated to libfm-qt, which is GLib/GIO based. https://github.com/lxqt/pcmanfm-qt
- **Architecture:** `Fm::Folder` + file monitor, Qt item views, `showThumbnails` settings, tabs (`TabPage`), desktop window management, Wayland and X11 support. Qt has no native file IO abstraction here; GLib does the work.
- **Performance:** The Flea benchmark measured **PCManFM 1.4.0 (the GTK/LibFM variant)** at 479 ms first window, 35.29 s settle, 124 MiB PSS - the slowest settle, but low memory. PCManFM-Qt was not in that table.
- **Lessons:** Low memory is achievable with a minimal UI process, but the GLib file path plus Qt rendering does not make a fast large-directory browser. Confirms that the listing pipeline, not the toolkit, dominates.

### 3.2 Rust desktop GUI file managers

#### COSMIC Files (System76)
- **Stack:** Rust, libcosmic (COSMIC UI, iced-based) on wgpu; tokio for async; **compio** (io_uring) for file operations on Linux; jemalloc; notify-debouncer-full; gio/gvfs; zbus; image; archive crates. https://github.com/pop-os/cosmic-files (GPL-3.0)
- **Architecture:** `src/scan/` (path, desktop, search), `src/operation/` (controller, recursive copy/move, conflict dialogs, notifiers), `src/mounter/` (GVfs and device mounting), `src/trash/`, `src/tab.rs` (tabs and split view state), `src/thumbnailer.rs` + `src/thumbnail_cacher.rs` (freedesktop Thumbnail Managing Standard), plus a separate `cosmic-files-thumbnailer` binary. Local listing is `fs::read_dir` with a locale-aware sorter; GVfs paths go through `gio::File::enumerate_children`.
- **Views/UX:** COSMIC design language, tabs, split view, context menus, dialogs, archive browsing, trash, mount prompts.
- **Lessons:** Clean separation of scan/operation/mounter/thumbnailer; the freedesktop thumbnail cache implementation is a good reference. Listing is not parallel or chunked, so it is not the performance reference.

#### Strata (the closest peer: also built on Rune)
- **Stack:** Rust 2024, **Rune** (wgpu UI, `rune::AudioOutput`), winit/Wayland/X11, GIO/GLib, Poppler, syntect, resvg, rquickjs, zbus, archive crates, Landlock + seccomp, single-instance, rust-i18n. MIT. https://github.com/lgse/strata
- **Crate split:** `strata-app` (views, columns, listings, thumbs, filter, preview, settings, search palette), `strata-components`, `strata-core` (model, storage, i18n, logging, metrics), `strata-desktop`, `strata-fs`, `strata-gallery`, `strata-kit`, `strata-platform`, `strata-preview`, `strata-qa`, `strata-test-support`.
- **Filesystem layer (`strata-fs`):** adapters for `local_files` (native enumeration, icon cache, monitors, stamps, camera photos, remote), `gio_location`, `trash`, `volume`, `bookmarks`, `thumbnail_cache`, `local_jobs`, and a serious `local_operations` copy engine (copying, moving, merging, deferred close, leftovers, mount profiles, progress). There is a dedicated `search` engine (walk, index, postings, ranking, cache, watch) and `watch.rs`/`watchpoll.rs`.
- **Performance approach (from README):** cancellable directory loading, bounded streaming, incremental monitoring, stable selection, virtualized large directories. Search indexes on a background thread, normalizes names once, keeps only the best 100 fuzzy matches, coalesces keystrokes, publishes results at most every 50 ms, and stops at 10 s / 200,000 entries by default (both adjustable). Exact/contiguous/word-boundary matches rank above loose path subsequences.
- **Preview security (from README):** native parsers (images, RAW, PDF, thumbnails, media) run **out of process under Bubblewrap**, with namespace isolation, one canonicalized input, private output/temp dirs, no network, no capabilities, and memory/CPU/file/output limits. Only media helpers may get allowlisted GPU devices. Failure is closed ("Preview unavailable"), never an unsandboxed retry. Plain text/source previews stay in-process, capped at 1 MiB.
- **Views/UX:** Columns (Miller), Icons, List; 95 bundled themes; footer with clipboard status; F1 shortcut reference; 10xer (zen, Yazi-style keys) mode; editable keymap per mode; live fuzzy search and separate folder filter; previews for Markdown/HTML/text/code/images/GIF/WebP/RAW/PDF/audio/video; drive rail with volumes grouped by drive; properties dialogs; polkit admin access; GVfs remote locations; updates in-app.
- **Integration:** GIO/GVfs, devices/mounts, trash, portal, Wayland + X11, polkit, Omarchy theme following.
- **Lessons:** This is the best architectural blueprint found for a Rune-based file manager: split `fs` from `app`, sandbox every native parser, make listing cancellable and bounded, keep search results bounded, virtualize, and keep selection stable across updates. MIT license means its ideas and even code can be reused with attribution (check with the author for code-level reuse).

#### Flea
- **Stack:** Rust, GPUI (GPU UI), MIT. https://github.com/thisisgm/flea
- **Dependencies that reveal the architecture:** `jwalk` (parallel directory walking), `nucleo`/`frizbee`/`fuzzy-matcher`/`sublime_fuzzy` (fuzzy search), `rayon`, `memmap2`, `zbus`, `x11rb`, `dua-core` (disk usage), `fff-search`, `async-io`, `image`, `ignore`.
- **Code layout:** a huge flat backend (`src/backend/`) with explicit modules for listing (`listwork_scanner`, `listing`), search (`searchindex`, `searchwalk`, `searchmatch_ranking`, `searchrowcache`), thumbnails (`thumbworker`, `thumbidentity`, `thumbcache`), sandboxing (`jail`, `sandbox`), copy engine (`copyfile`, `copytree`, `copymanifest`, `merge*`), archives, git status, devices, rclone, LocalSend/AirDrop, and a GUI crate (`crates/flea-gui`) plus a TUI.
- **Published performance (Flea README, 2026-11-02, 100k empty files on btrfs):** first window 319 ms, settled 0.75 s, PSS 63.0 MiB, CPU 0.53 s. Search across 1M files: first result 166 ms, backend PSS 75.7 MiB after indexing.
- **Views/UX:** List, Columns, Grid, Dual pane; tabs; Quick Look; tags with `tag:red` search; 50 languages; Omarchy themes; plugin runtime; shelf in the bar; `flea --tui`.
- **Lessons:** Concrete proof that a Rust + GPU UI can be an order of magnitude faster than GTK/Qt on huge directories. Its benchmark methodology (first window / settled / PSS / cgroup CPU) is worth reusing for Cajonera.

#### Elio
- **Stack:** Rust, Ratatui + crossterm, MIT. https://github.com/elio-fm/elio
- **Key deps:** notify (45 ms debounce constant in `directory_watching.rs`), rusqlite, image, syntect, lofty, swash/ttf-parser, zbus, trash, archive crates (zip/tar/7z/xz/bzip2/zstd), Wayland/X11 clipboard, windows-sys.
- **Architecture:** `src/app` (actions, state, screen regions, job results), `src/filesystem` (directory watching), `src/background_jobs` (scheduler + worker modules: directory_loading, copy_move, trash_delete, duplicate_finder, fuzzy_finder, git_status, pdf_page_rendering, preview_building, static_image_preparation, system_clipboard...), `src/preview` (many formats including archives/comics), `src/places`, `src/portal`, `src/shell_integration`, `src/elevated_session`, `src/terminal_images`.
- **Views/UX:** Three-pane (Places, Files, Preview), grid and list, mouse + keyboard, quick actions, goto menu, themes.
- **Lessons:** The worker/scheduler decomposition is a good template for a TUI or any Rust app; SQLite is used for persistent state; archive/comic preview shows how far previews can go.

#### Kiorg
- **Stack:** Rust, egui/eframe, MIT. https://github.com/houqp/kiorg
- **Key deps:** egui/eframe, nucleo, notify, rayon, ffmpeg-sidecar, pdfium-bind, yazi-prebuilt, syntect, rkyv, image, self_update.
- **Architecture:** `crates/kiorg` (models/tab.rs with entries, parent entries, marked set, reverse index, cached filtered entries; ui/preview; ui/popup; plugins/manager; utils/file_operations; utils/preview_cache), `kiorg_plugin`, `mimeapps`, `pdfium-bind`.
- **Views/UX:** Tabs, Vim-inspired keys, zoxide-like directory teleport, previews (code, image, video, PDF, epub), built-in terminal emulator, plugin system, undo/redo, bookmarks, session persistence, TOML themes.
- **Lessons:** Caching the filtered index instead of re-filtering on every frame is a cheap, effective optimization. ffmpeg-sidecar and pdfium show how to get rich previews without linking huge libraries.

#### Rustyfiles
- **Stack:** Rust, GPUI, MIT, Windows first (macOS beta). https://github.com/gelenmedya/rustyfiles
- **Crates:** `rf-app`, `rf-archive`, `rf-convert`, `rf-core`, `rf-dialog`, `rf-elevate`, `rf-jxl`, `rf-launcher`, `rf-linux`, `rf-mac`, `rf-nearby`, `rf-player`, `rf-shellguard`, `rf-win`, `rustdecoder`.
- **Published claims (README):** 0.1 s to open 100,000 files (File Explorer: 1.15 s), 17x faster copying of 10,000 small files, 0.02 s to recycle 20,000 files, 10x faster RAR extraction than UnRAR. "Listing, icons, thumbnails, the context menu and every copy run off the window's thread."
- **Views/UX:** Tabs, dual panes, archives as folders, Space preview, bulk rename, undo, name index for instant search, self-updater.
- **Lessons:** Platform crates per OS (`rf-win`, `rf-linux`, `rf-mac`) keep the shell integration clean. Marketing-grade performance claims should be verified independently, but the architecture (off-thread everything + own copy engine) matches the fast group.

#### fm (euclio/fm)
- **Stack:** Rust, GTK4 + Relm4, MIT, 252 stars, last commit 2025-03-22 (stalled). https://github.com/euclio/fm
- **Deps:** relm4, poppler-rs, sourceview5. Miller columns. README warns it is early-stage.
- **Lessons:** A small, readable example of GTK4 + Rust; not a performance or feature reference.

#### Spacedrive
- **Stack:** Rust core + TypeScript UI (Tauri), Apache-2.0, 40k stars. https://github.com/spacedriveapp/spacedrive
- **Architecture (from Cargo workspace):** `core`, `crates/*`, `apps/server`, `apps/cli`, `apps/native`, `apps/tauri`, mobile core. Uses tokio, SQLx (SQLite), image, specta (type-safe IPC), uuid/uhlc.
- **Model:** a cross-device "personal data infrastructure": a library catalog in SQLite, indexers, mounts, history, one API. The README announces Spacedrive 2.0 Beta for 2026-12-05 with portable source indexes, private remote access and mounts.
- **Lessons:** Relevant for catalog/index ideas and cross-device sync; it is a data platform, not a lightweight file manager. Do not copy its weight into Cajonera.

### 3.3 Terminal file managers

#### Yazi
- **Stack:** Rust, MIT, 44k stars, ~35-crate workspace. https://github.com/sxyazi/yazi
- **Crates of interest:** `yazi-fs` (local/remote engines, dir reader), `yazi-vfs`, `yazi-watcher` (local/patch/virtual backends), `yazi-scheduler` (custom/fetch/file/hook/plugin/preload/process/size task kinds with low/normal/high priority), `yazi-dds` (data distribution service across instances), `yazi-adapter`, `yazi-emulator`, `yazi-plugin` (Lua), `yazi-config`, `yazi-core`, `yazi-fm`.
- **Performance approach (from the official "Why is Yazi fast?" article, https://yazi-rs.github.io/blog/why-is-yazi-fast):** fully async on tokio; **chunked loading** for huge directories; **background preloading** of directory lists; **paged preloading** (only files on the current page are processed); **discardable tasks** (abort for IO, atomic "ticket" checks for CPU work such as syntax highlighting, Lua instruction-count cancellation for plugins); **two-pass image processing** with a compressed cache (preprocess to max size, then downscale to terminal size); batched `file(1)` mimetype detection per page; lazy directory sizes only when sorting by size.
- **Views/UX:** Miller columns, preview pane, Lua plugins, themes, keymap, multiple instances via DDS, SFTP support, a headless mode and a terminal emulator crate.
- **Lessons:** The single best reference for async task scheduling, cancellation and preview caching in a file manager. Its "discard stale work" model is exactly what Cajonera needs.

#### Xplr
- **Stack:** Rust, MIT, Lua config. https://github.com/sayanarijit/xplr
- **Architecture:** `explorer.rs` does `fs::read_dir` then `par_bridge` + `par_sort_unstable_by` with rayon (sync path when a searcher is active, for stable ordering); `pwd_watcher.rs` runs a dedicated watcher thread with mpsc channels; `directory_buffer.rs`, `search.rs`, `ui.rs`.
- **Lessons:** Shows that rayon + unstable sort is a cheap, low-complexity win for listing; thread + channel is enough for watching if you do not need async.

#### Joshuto
- **Stack:** Rust, LGPL-3.0. https://github.com/kamiyaa/joshuto
- **Architecture:** `src/fs/app_dirlist.rs` (read directory, sort, cursor/viewport state), `src/tasks` (app event, input listener, signal listener), `src/ui` views, notify watcher, ratatui-image for sixel/kitty, syntect, devicons, lscolors.
- **Lessons:** Clear separation of dir list state and event tasks; good terminal image protocol support.

#### Felix
- **Stack:** Rust, MIT, 923 stars, last commit 2025-04-13. https://github.com/kyoheiu/felix
- **Architecture:** crossterm + a hand-written state machine (`state.rs`, `run.rs`, `layout.rs`), walkdir + rayon, natord sorting, archives, git2-based preview.
- **Lessons:** Minimal and readable, but no watcher and low maintenance; a historical reference.

#### Broot
- **Stack:** Rust, MIT, 13k stars. https://github.com/Canop/broot
- **Architecture:** rayon parallel tree building (`tree_build/builder.rs`), notify watcher with a documented debounce policy (immediate first event, at most one refresh per 500 ms, last event always delivered), memmap2, syntect, resvg, sixel/kitty graphics, LRU, gix (git), trash.
- **Lessons:** Its debounce policy and tree-building pipeline are directly reusable ideas; Broot is a tree navigator rather than a full file manager.

#### Ranger
- **Stack:** Python, GPL-3.0, 17k stars. https://github.com/ranger/ranger
- **Architecture:** curses UI, Miller columns, `rifle` file launcher, preview via `scope.sh` shell scripts, config in Python. Single-threaded; no watcher; reloads on demand.
- **Lessons:** The script-based preview/extensibility model is powerful and easy to extend, but the synchronous pipeline is why it struggles with huge directories.

#### nnn
- **Stack:** C, BSD-2-Clause, 22k stars. https://github.com/jarun/nnn
- **Facts from README:** typically <3.5 MB RSS, ~150 KB binary, no FPU usage, minimal dependencies, compile-time feature toggles, language-agnostic plugins, contexts (workspaces), session restore, batch rename, preview plugins.
- **Lessons:** Extreme frugality is achievable with C and no framework; the plugin model (shell scripts) is a good way to keep the core small. No watcher.

#### lf
- **Stack:** Go, MIT, 9.6k stars. https://github.com/gokcehan/lf
- **Architecture:** tcell, fsnotify, **server/client architecture** with remote commands, shell-based configuration and previews, asynchronous IO.
- **Lessons:** The server/client IPC is an interesting model for scriptable multi-instance control; Go gives easy static binaries.

#### Superfile
- **Stack:** Go, MIT, 24k stars. https://github.com/yorukot/superfile
- **Deps:** Bubble Tea v2, Bubbles, Lipgloss, Chroma, fzf-lib, go-zoxide, exiftool wrapper, xtractr.
- **Views/UX:** Sidebar + multi-panel, tabs, themes, plugins, hotkeys; polished TUI.
- **Lessons:** Best-in-class TUI visual design in Go; shows the value of a theme system and a sidebar.

#### Vifm
- **Stack:** C, GPL-2.0+, 3.3k stars. https://github.com/vifm/vifm
- **Architecture:** ncurses, vi-like modes/registers/options, two panes, Lua plugins, external previews.
- **Lessons:** The modal vi paradigm is powerful for power users but has a steep learning curve.

#### Midnight Commander
- **Stack:** C, GPL-3.0, 1.1k stars. https://github.com/MidnightCommander/mc
- **Architecture:** ncurses, dual pane, VFS layer (tar, ftp, sftp), subshell, mcedit.
- **Lessons:** The VFS abstraction and embedded editor are still influential; classic dual-pane UX.

#### Hunter
- **Stack:** Rust, WTFPL, 1.3k stars, abandoned 2020-05-25. https://github.com/rabite0/hunter
- **Architecture:** termion, crossbeam, rayon, notify, GStreamer video previews, sixel.
- **Lessons:** Historical only; the async/multithreaded design was ahead of its time but it is unmaintained.

### 3.4 Cross-platform and Windows open source

#### Double Commander
- **Stack:** Free Pascal/Lazarus, GPL-2.0, 4.9k stars. https://github.com/doublecmd/doublecmd
- **Features:** two panels side by side or stacked, tabs, Total Commander-style plugins (WCX/WDX/WFX), built-in FTP, archive support, thumbnail plugins on Unix (video, JPEG, ImageMagick, folder, audio).
- **Lessons:** Plugin compatibility with Total Commander is a moat; GUI dual-pane works well for power users.

#### Files (Windows)
- **Stack:** C#, WinUI 3 / Windows App SDK, MIT, 47k stars. https://github.com/files-community/Files
- **Dependencies:** CommunityToolkit.Mvvm/WinUI, Microsoft.Data.Sqlite, SevenZipSharp, SharpZipLib, FluentFTP, LibGit2Sharp, TagLibSharp, Win2D, Sentry.
- **Architecture:** `src/Files.App` (Actions, Data, Services, ViewModels, Views), `Files.App.BackgroundTasks`, `Files.App.Server` (Caching, Catalogs, Cloud, Services, Settings, Shell, Tags, Tray), `Files.Storage`, `Files.Shared`. The server process owns catalogs/indexing and tags (SQLite).
- **Views/UX:** Tabs, details/grid layouts, sidebar, tags, archives, Git/FTP integration, shell integration.
- **Lessons:** Modern Windows shell app architecture with a separate server process; tags via SQLite are a good example of persistent metadata.

#### Glint
- **Stack:** Rust, GPUI, MIT, Windows 10/11. "The file explorer for Windows that doesn't make you wait." https://github.com/shadijhade/glint · https://glint.rafd.tech/
- **Reference:** Added to check what Glint does — fast folder opening, per-folder sizes, instant NTFS search and content search (see its README/`docs/features.md`). Published timings are vendor claims, not independently verified here.
- **Deep dive (2026-12-18):** Read-ahead on pointer/keyboard rest and an honest status bar (elapsed + answering engine) transfer cheaply; folder sizes, content search and disk-usage maps are adaptable only as on-demand walks, never via its opt-in NTFS index service, which Cajonera's no-daemon/no-index v1 rules reject. See [glint-deep-dive.md](glint-deep-dive.md). Rune/Linux applicability (patterns, not code or figures; only the primitives exist so far) is documented in [glint-deep-dive.md §5.1](glint-deep-dive.md).

### 3.5 Commercial / closed source

#### Windows File Explorer
- **Vendor:** Microsoft. Win32 shell heritage; Windows 11 added tabs (22H2), a command bar and Gallery; OneDrive integration; no split view. Search is backed by the Windows Search index and shell property system; thumbnails come from shell extensions.
- **Sources:** https://en.wikipedia.org/wiki/File_Explorer, https://learn.microsoft.com/windows/
- **Lessons:** Extension ecosystem is its superpower and its security/stability liability; UX is conservative and familiar.

#### Finder (macOS)
- **Vendor:** Apple. Cocoa/Objective-C with NeXTSTEP heritage; icon, list, column and gallery views; Quick Look (Space); tags; Spotlight search; `.DS_Store` per-folder view metadata; SMB/AFP/NFS network browsing.
- **Sources:** https://support.apple.com/guide/mac-help/ (Finder guide), https://en.wikipedia.org/wiki/Finder_(software)
- **Lessons:** Column view + Quick Look + tags is a beloved combination; the per-folder `.DS_Store` is a controversial design (hidden metadata files).

#### File Pilot
- **Vendor:** Voidstar (one-person team), closed beta 0.8.5, Windows, ~2.5 MB download. https://filepilot.tech/
- **Facts from the vendor site:** "low level native approach", a single small executable with no background services, optional built-in installer, panels & tabs, search over flattened hierarchies with fuzzy matching and extension filters, inspector previews, batch rename, GoTo, command palette with hotkeys/aliases, themes and layouts.
- **Lessons:** Its positioning ("fast", "standalone", "no background services") is exactly the niche Cajonera can own on Linux. The command palette + inspector + panels/tabs combination is a strong UX target.

#### OneCommander
- **Vendor:** Milos Paripovic, Windows 10/11, commercial with a free tier. https://onecommander.com/
- **Facts from the vendor site:** themes are XAML files ("WPF flavor"), scripts can run bat/ps1/py, tabs, dual pane, Miller columns, preview, favorites, tags. It is a WPF/.NET application.
- **Lessons:** Proves that a single developer can build a highly regarded Windows file manager with a rich feature set; its column-centric layout is worth studying.

#### Directory Opus
- **Vendor:** GPSoftware, Windows, commercial. https://www.gpsoft.com.au/
- **Facts from the vendor site:** native C++ multithreaded 64-bit code, dual panes, dual trees, multiple tabs, queued copies, batch rename, archives, search, duplicate finding, sync, tags/ratings, metadata editing, full configurability.
- **Lessons:** The "everything configurable" approach is powerful but can overwhelm; performance is a stated first principle.

#### Total Commander
- **Vendor:** Christian Ghisler, Windows (and mobile), shareware. https://www.ghisler.com/
- **Facts from the vendor site:** two file windows, tabs, quick view, archive handling, built-in FTP/FTPS, multi-rename, search, compare/sync, thumbnails, custom columns, plugins.
- **Lessons:** The dual-pane + plugin ecosystem formula has survived decades; keyboard shortcuts are core.

#### ForkLift
- **Vendor:** BinaryNights, macOS, commercial. https://binarynights.com/
- **Facts from the vendor site:** dual pane, FTP/SFTP/WebDAV/S3/B2/Google Drive/OneDrive/Dropbox/SMB/AFP/NFS, sync, preview, activity view, quick open, favorites.
- **Lessons:** Remote protocols in a desktop file manager are a major differentiator; a job/activity view builds trust.

#### fman
- **Vendor:** fman.io, macOS/Windows/Linux, commercial. https://fman.io/
- **Facts from the vendor site:** dual pane, GoTo with frequent-folder memory, plugin system.
- **Lessons:** A cross-platform dual-pane manager with plugins; simple and focused.

---

## 4. Cross-cutting analysis

### 4.1 Large-directory listing strategies

| Strategy | Seen in | Effect |
|---|---|---|
| Plain `read_dir` + eager stat/sort on one thread | COSMIC Files, Felix, classic GTK/Qt managers | Simple but 10-30 s on 100k files |
| Parallel walk + parallel sort | Xplr (`par_bridge` + `par_sort_unstable`), Broot (rayon tree build), Flea (`jwalk`) | Large speedup with little complexity |
| Chunked/streamed loading with cancellation | Yazi, Strata | UI stays responsive; work stops when you navigate away |
| Virtualized rendering (only visible rows) | Strata, Yazi (paged), Kiorg (cached filtered entries) | Constant render cost regardless of directory size |
| Background preloading of neighboring dirs | Yazi | Instant navigation feel |
| Lazy/off-thread metadata (stat, mime, thumbnails) | Dolphin roles updater, Nautilus async queues, Flea backend, Strata adapters | Decouples listing from expensive per-file work |
| Incremental index for search | Strata, Flea, Rustyfiles, Files server | Sub-second first result on millions of files |

**Evidence:** Flea README benchmark (100k files): Flea 0.75 s settled / 63 MiB PSS; Strata 1.80 s / 159 MiB; Dolphin 5.25 s / 235 MiB; Thunar 19.71 s / 395 MiB; Nautilus 20.33 s / 337 MiB; Nemo 22.61 s / 479 MiB; PCManFM (GTK) 35.29 s / 124 MiB. Source: https://github.com/thisisgm/flea#performance

### 4.2 Directory-change updates

- **notify crate (inotify on Linux):** COSMIC Files (notify-debouncer-full), Yazi (`yazi-watcher`), Joshuto, Broot (500 ms max debounce), Elio (45 ms debounce), Kiorg, Flea (custom inotify), Rustyfiles.
- **GIO GFileMonitor:** Nautilus, Thunar, Nemo, PCManFM-Qt/libfm-qt.
- **KDirWatch:** Dolphin.
- **Windows:** FileSystemWatcher / ReadDirectoryChangesW (Files).
- **Custom thread + channel:** Xplr.
- **No watcher (manual reload):** Ranger, nnn, Felix, MC, Vifm.

Pattern that works: watch **non-recursively** the current directory (and the git HEAD file for git status, as Elio does), coalesce events, keep a short debounce (40-100 ms for UI; 500 ms max for tree views), and on overflow/rescan events re-enumerate with cancellation while preserving selection. Network mounts need polling fallback (Strata has `watchpoll.rs` and stalled-mount tests).

### 4.3 Thumbnails and previews

- **freedesktop Thumbnail Managing Standard** is the interoperable cache format (COSMIC Files implements it explicitly; Nautilus/Thunar/Dolphin use it via their toolkits).
- **External/sandboxed decoders:** Strata (Bubblewrap + seccomp/landlock), Flea (jail), Nautilus (Glycin), Thunar (Tumbler D-Bus service).
- **Two-pass downscale + cache:** Yazi.
- **Video/PDF:** Kiorg (ffmpeg-sidecar, pdfium), Elio (workers), Strata (Poppler, ffmpegthumbnailer optional), Rustyfiles (own codecs).
- **Never decode untrusted formats in-process** is the emerging consensus among the security-conscious projects.

### 4.4 Search and indexing

| Approach | Projects | Notes |
|---|---|---|
| No index; filter current dir | Ranger, nnn, MC, Vifm, Thunar | Cheap, limited |
| Fuzzy matcher over a loaded list | Kiorg (nucleo), Superfile (fzf-lib), Joshuto (fzf external) | Great for small/medium dirs |
| Own background filename index | Strata, Flea, Rustyfiles | Best latency; bounded results and throttled publication |
| External desktop indexer | Nautilus (LocalSearch), Dolphin (Baloo), Nemo (Tracker optional) | Integration-heavy, inconsistent availability |
| Catalog database | Spacedrive, Files (server) | Persistent metadata, tags, cross-device |

**Numbers:** Flea search over 1M files: 166 ms first result, 75.7 MiB backend PSS. FSearch 4.9 s / 157 MiB; fff 3.2 s / 221 MiB; macOS fsearch core 1.6 s / 146 MiB. Source: https://github.com/thisisgm/flea#performance

### 4.5 Background operations and copy engines

- **Yazi:** priority scheduler with task kinds and cancellation.
- **Elio:** scheduler + worker modules with metrics.
- **Flea:** own copy engine with manifests, merge/conflict handling, undo.
- **Strata:** `local_operations` with copy engine, merge-aside, leftovers, progress, undo journal.
- **Rustyfiles:** own copy engine, claims 17x Explorer on small files.
- **COSMIC Files:** operation controller + recursive context + conflict dialogs.
- **Dolphin/Nautilus:** KIO jobs / GIO operations.

Common ingredients: a job queue, per-job progress and cancellation, conflict policy (replace/skip/rename/merge), an undo journal, and an activity/notification UI.

### 4.6 Caches

- Thumbnail caches: freedesktop spec directories, per-app fail markers (COSMIC Files writes `fail/cosmic-files-<version>/...`).
- Icon caches: Strata `icon_cache`, Flea `icons.rs`.
- Preview caches: Kiorg `preview_cache`, Elio `preview/cache.rs`, Yazi image cache.
- Search index caches: Flea `searchrowcache`, Strata `searchrowcache`/`searchcache`.
- Persistent UI state: Kiorg session persistence, Dolphin state, Files settings, Elio SQLite.

### 4.7 Startup, memory and navigation speed

| Evidence | Number |
|---|---|
| nnn RSS | <3.5 MB typical, ~150 KB binary |
| Flea 100k files | 319 ms first window, 0.75 s settled, 63 MiB PSS |
| Strata 100k files | 835 ms first window, 1.80 s settled, 159 MiB PSS |
| Rustyfiles 100k files | 0.1 s claim (vendor) |
| Dolphin 100k files | 791 ms / 5.25 s / 235 MiB |
| Nautilus 100k files | 931 ms / 20.33 s / 337 MiB |
| Nemo 100k files | 928 ms / 22.61 s / 479 MiB |
| Thunar 100k files | 601 ms / 19.71 s / 395 MiB |
| PCManFM (GTK) 100k files | 479 ms / 35.29 s / 124 MiB |

Startup is dominated by framework initialization (GTK/Qt vs GPU toolkit); time-to-settle is dominated by per-file work and lack of cancellation. nnn shows the floor for a TUI. Rust GPU apps land in the 300-800 ms first-window range, which is competitive with native toolkits.

### 4.8 Linux integration checklist (what mature managers do)

- **Mounts/devices:** udisks2 (Dolphin Solid, Strata devices, Flea device rail, Elio places, COSMIC mounter), unmount/eject, encrypted volumes (LUKS unlock with polkit).
- **Remote filesystems:** GIO/GVfs (SMB, SFTP, MTP, WebDAV) or KIO; explicit host-key decisions for SFTP (Strata).
- **Trash:** freedesktop trash spec, restore, empty, per-mount trash.
- **Portals:** xdg-desktop-portal file chooser (Flea, Strata, Elio implement picker modes); OpenURI.
- **Privilege escalation:** polkit admin mode (Dolphin, Strata), elevate helpers (Rustyfiles, Elio).
- **Desktop integration:** default file manager registration, "Open with", MIME apps, single instance, desktop files.
- **Appearance:** follow the desktop theme (Omarchy/Quattro in Strata and Flea), dark/light, font scaling, Wayland fractional scaling and client-side decorations.
- **Wayland specifics:** clipboard via wl-data-control or X11 fallback, drag and drop, layer-shell where needed.

### 4.9 Visual design and layout patterns

- **Views:** icons, list/details, compact, Miller columns, gallery/grid, content view. Most full-featured managers offer at least 2-3.
- **Panes:** tabs everywhere; split/dual pane in Dolphin, Nemo, Flea, Double Commander, File Pilot, OneCommander, ForkLift, fman; no split in Nautilus/Thunar.
- **Sidebar:** places, devices, network, bookmarks, tags, recent. Flea and Strata group volumes by physical drive.
- **Preview:** side pane (Elio three-pane), bottom pane, Quick Look overlay (Flea, Finder).
- **Chrome:** breadcrumb + editable location, filter bar, status bar with selection size and clipboard state (Strata footer), command palette (File Pilot, Strata).
- **Density/themes:** compact vs airy, 95 themes (Strata), Omarchy theme following (Flea, Strata), custom themes (Kiorg TOML, OneCommander XAML).

### 4.10 Tabs, split panes and keyboard shortcuts

- **Tabs:** universal in GUI managers; each tab owns its own view state and (in Dolphin) its own split view.
- **Splits:** Dolphin (per tab), Nemo, Flea (dual pane), Double Commander, File Pilot, OneCommander, ForkLift, fman, and Files (multi-pane with horizontal arrangement). Nautilus, Thunar and PCManFM-Qt lack a true split.
- **Keyboard:** vi-style hjkl everywhere in TUIs; Flea ships Default/Vim/Mac/Windows presets; Strata has per-mode editable keymaps and a Yazi-style "10xer" mode; File Pilot and Strata expose a command palette; Dolphin/Nautilus have configurable accelerators.
- **Input model:** type-ahead selection vs filter vs search should be distinct modes (Strata separates folder filter from global search; Nautilus has a search mode; Yazi has filter/find).

---

## 5. Ideas selected for Cajonera

Priorities: **P0** = foundational, do first; **P1** = strong differentiator; **P2** = later / polish.

### Adopt

| # | Idea | Priority | Rationale / source |
|---|---|---|---|
| A1 | Thin UI thread + a bounded, cancellable directory loader that streams results and virtualizes rendering | P0 | The 100k benchmark proves eager pipelines cost 20-30 s and hundreds of MiB. Yazi (chunked), Strata (bounded streaming, virtualized), Flea (jwalk). |
| A2 | Priority task scheduler with cancellation tokens for listing, metadata, thumbnails, search and file ops | P0 | Yazi's low/normal/high scheduler, Elio's scheduler/workers, Strata's cancellable loads. Prevents stale work from starving the UI. |
| A3 | inotify watcher per current directory, non-recursive, debounced ~50 ms, coalesced, with rescan on overflow and polling fallback for network mounts | P0 | Elio uses 45 ms; Broot documents a 500 ms max policy; Strata has `watchpoll` and stalled-mount handling. |
| A4 | Stable selection and scroll position across directory updates | P0 | Strata README calls it out; Nautilus queues changes. Nothing is more annoying than selection jumping while files change. |
| A5 | Parallel enumeration + unstable sort when ordering does not need stability | P0 | Xplr's `par_bridge` + `par_sort_unstable_by`; Broot's rayon tree build; Flea's jwalk. Cheap, low-risk speedup. |
| A6 | Out-of-process, sandboxed thumbnail/preview workers; cache normalized PNGs using the freedesktop Thumbnail Managing Standard | P0 | Strata (Bubblewrap + seccomp/landlock, fail closed), Flea (jail), Nautilus (Glycin), COSMIC Files (spec cache). Security and crash isolation for free. |
| A7 | Incremental filename index in the background, fuzzy-ranked, bounded to the best N results, throttled publication, configurable time/entry limits | P1 | Strata's design (top 100, 50 ms, 10 s/200k defaults) and Flea's 166 ms over 1M files. Fast without eating the machine. |
| A8 | Native syscalls for local paths, GIO/GVfs only for remote locations | P1 | Strata's `local_files` vs `gio_location`; GIO-based managers are the slowest on local 100k dirs. |
| A9 | Tabs + split/dual pane per tab | P1 | Dolphin (split per tab), Nemo, Flea, File Pilot, OneCommander, Double Commander. Expected by power users. |
| A10 | Places/devices rail with udisks2, mount/unmount, trash, and portal file-chooser support | P1 | Strata devices + polkit, Flea device rail + portal, Elio places/portal, Dolphin Solid. |
| A11 | Job queue for copy/move/delete/archive with progress, cancel, conflict policy and undo journal | P1 | Flea, Strata, Yazi, Elio, Rustyfiles all converge on this. |
| A12 | Command palette + keyboard-first operation with Vim and non-Vim presets | P1 | File Pilot, Strata (palette, per-mode keymaps), Flea (4 presets). |
| A13 | Multiple first-class views: Columns (Miller), List, Icons, with compact/airy density | P1 | Strata, Flea, Finder, Ranger. Columns are the spatial navigation mode; list is the workhorse. |
| A14 | Preview pane with two-pass image scaling and per-format workers, bounded by memory/time | P1 | Yazi's two-pass, Strata's budgets, Elio's preview workers. |
| A15 | Cached filtered/sorted index for the visible directory instead of re-filtering every frame | P2 | Kiorg's `cached_filtered_entries`. |
| A16 | Session restore: tabs, paths, view mode, sort, scroll, split state | P2 | Kiorg, Dolphin, Files. Cheap and beloved. |
| A17 | Tags and persistent metadata in SQLite (later) | P2 | Flea tags, Files tags, Kiorg state. Start with a tiny schema, not a catalog. |
| A18 | Archive browsing as folders (later) | P2 | Flea, Files, Double Commander, Rustyfiles, Elio. Big scope; do it after the core is fast. |
| A19 | Leftover/merge semantics and safe delete (trash first, permanent delete explicit) | P2 | Strata `leftovers`, `merge_aside`; all majors use the trash spec. |
| A20 | Single-instance mode and DDS-style cross-instance state (later) | P2 | Yazi DDS, Strata single-instance. Useful for "open in existing window". |

### Avoid

| # | Anti-pattern | Why (evidence) |
|---|---|---|
| V1 | Eagerly enumerating, stat-ing, sorting and rendering an entire directory on the UI thread | 19-35 s settle and 235-479 MiB PSS in the Flea benchmark. |
| V2 | Decoding untrusted images/PDF/video in the UI process | Strata, Flea and Nautilus all isolate parsers; a malformed file should never take down the file manager. |
| V3 | Unbounded search result sets walking the whole filesystem on every keystroke | Strata caps at top 100 and coalesces; otherwise the UI stalls. |
| V4 | Depending on Baloo/Tracker/LocalSearch as the only search path | Availability and index freshness vary; all three projects carry fallbacks or accept degraded search. |
| V5 | A heavyweight object model inherited from a legacy fork | Nemo (Nautilus 3.4 fork) is the heaviest at 479 MiB PSS. |
| V6 | A mandatory background daemon | File Pilot sells "no background services"; nnn has none. Keep any indexer optional or in-process. |
| V7 | Polling watchers or no watcher at all | Ranger/nnn/MC require manual reloads; polling wastes CPU. Use inotify with a poll fallback only for network mounts. |
| V8 | Per-folder hidden metadata files (Finder's `.DS_Store`) | Widely criticized; keep view state in one XDG cache location. |
| V9 | Blocking network mounts on the UI thread | Strata has explicit stalled-mount tests; a dead SMB share must not freeze the window. |
| V10 | Copying GPL code into a non-GPL project | Dolphin/Nautilus/Thunar/Nemo/PCManFM-Qt/COSMIC/Ranger/Vifm/MC/DoubleCmd are GPL; Joshuto is LGPL. Study, don't copy. |

### Open questions to validate with prototypes

1. What is the real cost split on 100k files: `read_dir` + stat vs sorting vs icon/thumbnail loading vs text layout? Instrument before optimizing.
2. Does Rune's GPU text pipeline handle 100k-row virtualization smoothly, and what is the per-row cost? Strata (1.8 s / 159 MiB) is the current Rune reference.
3. Is a per-directory inotify watch enough for typical use, or do users expect recursive watching (e.g., folder-size updates)? Recursive watches are expensive; prefer targeted watches.
4. Which thumbnail sizes and cache policy keep PSS under ~150 MiB while scrolling a photo folder?
5. Can the search index live entirely in memory for a home directory, or does it need an on-disk cache? Flea uses 75 MiB after indexing 1M files.

---

## 6. Source list

**Repositories cloned and read (all at HEAD on 2026-12-11):**
https://github.com/pop-os/cosmic-files · https://github.com/sxyazi/yazi · https://github.com/sayanarijit/xplr · https://github.com/kamiyaa/joshuto · https://github.com/kyoheiu/felix · https://github.com/Canop/broot · https://github.com/lgse/strata · https://github.com/thisisgm/flea · https://github.com/rabite0/hunter · https://github.com/elio-fm/elio · https://github.com/houqp/kiorg · https://github.com/euclio/fm · https://github.com/gelenmedya/rustyfiles · https://github.com/KDE/dolphin · https://github.com/GNOME/nautilus · https://github.com/xfce-mirror/thunar · https://github.com/linuxmint/nemo · https://github.com/lxqt/pcmanfm-qt · https://github.com/ranger/ranger · https://github.com/jarun/nnn · https://github.com/doublecmd/doublecmd · https://github.com/files-community/Files · https://github.com/yorukot/superfile · https://github.com/gokcehan/lf · https://github.com/vifm/vifm · https://github.com/MidnightCommander/mc

**Read without cloning:** https://github.com/spacedriveapp/spacedrive (README, Cargo.toml)

**Other sources:**
- Flea performance benchmark: https://github.com/thisisgm/flea#performance
- Yazi engineering article: https://yazi-rs.github.io/blog/why-is-yazi-fast
- Strata documentation: https://github.com/lgse/strata (README, docs/)
- File Pilot: https://filepilot.tech/ and https://filepilot.tech/about
- OneCommander: https://onecommander.com/
- Directory Opus: https://www.gpsoft.com.au/
- ForkLift: https://binarynights.com/
- fman: https://fman.io/
- Total Commander: https://www.ghisler.com/
- Finder: https://en.wikipedia.org/wiki/Finder_(software), https://support.apple.com/guide/mac-help/
- Windows File Explorer: https://en.wikipedia.org/wiki/File_Explorer, https://learn.microsoft.com/windows/
- Glint (added 2026-12-18): https://github.com/shadijhade/glint and https://glint.rafd.tech/

**Licenses of the studied projects:** MIT (Yazi, Xplr, Felix, Broot, Strata, Flea, Elio, Kiorg, fm, Rustyfiles, lf, Superfile, Files, Glint), Apache-2.0 (Spacedrive), GPL-3.0 (COSMIC Files, Nautilus, Ranger, MC), GPL-2.0+ (Dolphin, Thunar, Nemo, PCManFM-Qt, Vifm), GPL-2.0 (Double Commander), LGPL-3.0 (Joshuto), BSD-2-Clause (nnn), WTFPL (Hunter). Any code reuse must respect these terms.
