# Rust crates for Cajonera

**Snapshot date:** 2026-12-11 · **Toolchain:** Rust 1.100.1 / cargo 1.100.1
**Target:** Linux first (Arch, KDE Plasma, Wayland), then Windows. UI is Rune (Anomaly), so every dependency must be UI-toolkit-agnostic: no GTK/GLib/Qt.
**Method:** every candidate was checked against live crates.io metadata (version, license, last release, dependency graph) and, where a claim mattered, against the project README. Numbers below are as published on crates.io on the snapshot date. Download counts are only mentioned where they help a comparison.

## 0. TL;DR

- **Filesystem core:** `std::fs` + `walkdir`/`ignore` + `notify`/`notify-debouncer-full` + `filetime`, `same-file`, `file-id`, `dunce` (+ `xattr`, `rustix` on Unix).
- **MIME:** `mime_guess` (extension) → `infer` (magic bytes) → optional shared-mime-info (`xdg-mime` or `tree_magic_mini`).
- **Thumbnails:** `image` (feature-gated) + `fast_image_resize` + `kamadak-exif`; `resvg` for SVG; optional `pdfium-render` (PDF), `image-webp` (WebP), `jxl-oxide` (JPEG XL).
- **Desktop integration:** `zbus` + `ashpd` (XDG portals) + `open`; `trash`; `xdg`/`directories`; `freedesktop-desktop-entry` + `freedesktop-icons`; `sysinfo` for mounts + optional `udisks2`.
- **Concurrency:** `rayon` + `crossbeam-channel` + `parking_lot`; add `tokio` + `tokio-util` only if async D-Bus/portals are used.
- **Config/i18n:** `serde` + `toml` + `rust-i18n` + `sys-locale`; `anyhow`/`thiserror` + `tracing`/`tracing-subscriber`.
- **Do not adopt:** `jwalk` (unmaintained), `hotwatch` (stale), `dbus`/`dbus-tokio` (C libdbus), `gtk4`/`glib`/`gdk-pixbuf` (GTK stack), `mupdf` (AGPL-3.0), `unrar` (restrictive license), `dirs-next` (dead), `unicode-collation` (placeholder).

## 1. Verdict legend

| Verdict | Meaning |
|---|---|
| **ADOPT** | Use in the first production version. |
| **CONSIDER** | Good fit for a feature or a later iteration; evaluate at integration time. |
| **REJECT** | Do not use: unmaintained, license problem, excessive weight, or wrong platform assumptions. |

Platforms: **L** = Linux, **W** = Windows, **M** = macOS. Weight = direct normal dependencies on default features (from crates.io) plus `.crate` size; "KB only" means the dependency count was not measured.

## 2. Caveats that apply to every crate

- crates.io license strings are declarations made by the publisher. Check the actual `LICENSE` files before distributing binaries, and keep a `THIRD_PARTY_LICENSES` file in the repo.
- Transitive dependencies and enabled features matter more than direct ones. In CI run `cargo tree`, `cargo deny check`, `cargo audit` and `cargo machete`.
- MSRV is rising fast: `notify` 9 requires Rust 1.91 (per its README), `zbus` 6 requires 1.89. Pin the toolchain in `rust-toolchain.toml`.
- **Rune is the UI framework.** Never pull `glib`, `gtk4`, `gdk-pixbuf`, `gio` or any other toolkit, even transitively; verify with `cargo tree -i glib`.
- Wayland: X11-only crates (for example `arboard`'s Linux path uses `x11rb`) may work only through XWayland. Test clipboard and D-Bus behaviour on a bare Wayland session.

## 3. Filesystem operations & metadata

### 3.1 What `std::fs` already gives us

`std::fs` covers `File::open/create`, `copy`, `rename`, `remove_file`, `create_dir_all`, `read_dir`, `symlink`, `read_link`, `Permissions`, `Metadata` and `canonicalize`. It is enough for the primitives, but it does **not** give us:

- recursive copy with conflict policy, progress, cancellation and per-file error recovery;
- timestamp preservation (`fs::copy` copies permission bits, not mtime/atime);
- extended attributes, ACLs or ownership preservation;
- file identity across renames (needed to correlate watcher events);
- atomic replace on Windows (`rename` fails if the destination exists there, whereas it replaces on Unix);
- long-path handling on Windows (`\\?\` prefixes) and display-friendly path normalization.

These gaps are exactly what the crates below cover.

### 3.2 Candidates

| Crate | Ver | License | Released | Weight | Platforms | Verdict | Notes |
|---|---|---|---|---|---|---|---|
| `fs_extra` | 1.3.0 | MIT | 2023-02-03 | 31 KB | L/W/M | **REJECT** (as core) | Recursive copy/move with options, but no per-file conflict callback, progress or cancellation, and no release since 2023. Use as reference only. |
| `dircpy` | 0.3.21 | MIT | 2026-09-30 | 33 KB | L/W/M | **CONSIDER** | Maintained recursive copy with overwrite/skip/include options. Still no UI conflict callback; useful if we do not write our own engine. |
| `copy_dir` | 0.1.3 | MIT | 2023-07-25 | 6 KB | L/W/M | **REJECT** | Tiny, no repository, no release since 2023. |
| `fs4` | 1.1.1 | MIT OR Apache-2.0 | 2026-12-02 | 43 KB | L/W/M | **CONSIDER** | Cross-platform file locks (not a copy crate: successor of `fs2`). Useful for single-instance and "file is being copied" markers. |
| `filetime` | 0.2.30 | MIT/Apache-2.0 | 2026-11-16 | 17 KB | L/W/M | **ADOPT** | Read/write atime/mtime/ctime. Needed to preserve timestamps when copying and to normalize archives. |
| `same-file` | 1.0.6 | Unlicense/MIT | 2020-01-11 | 10 KB | L/W/M | **ADOPT** | Cheap path identity check (handles case-insensitive filesystems and hard links). Already a `walkdir` dependency. |
| `dunce` | 1.0.5 | CC0-1.0 OR MIT-0 OR Apache-2.0 | 2024-08-04 | 8 KB | W (no-op elsewhere) | **ADOPT** | Converts `\\?\C:\...` to `C:\...` when safe, for display and for handing paths to other programs. Keep the extended prefix for actual IO. |
| `file-id` | 0.2.3 | MIT OR Apache-2.0 | 2025-08-03 | 1 dep · 10 KB | L/W/M | **ADOPT** | Stable file identity (inode on Unix, file index on Windows). Needed to correlate rename/create/delete watcher events and to dedupe hard links. |
| `xattr` | 1.7.0 | MIT OR Apache-2.0 | 2026-10-28 | 2 deps · 14 KB | Unix | **ADOPT** (Linux) | Extended attributes: tags, comments, "downloaded from" markers; also preserve xattrs when copying. Windows uses ADS instead. |
| `rustix` | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 2026-10-27 | 416 KB | Unix + partial W | **ADOPT if needed** | Safe syscall layer with a pure-Rust `linux_raw` backend. Prefer it over raw `libc`/`nix` for `statx`, `renameat2`, `O_NOFOLLOW`, `copy_file_range`. |
| `nix` | 0.32.0 | MIT | 2026-11-17 | 341 KB | Unix | **CONSIDER** | Higher-level Unix APIs (mounts, statfs, uid/gid). Heavier than `rustix`; only add if it removes real code. |
| `path-absolutize` | 4.0.1 | MIT | 2026-07-11 | 6 KB | L/W/M | **REJECT** | `std::path::absolute` (Rust 1.79+) covers the common case without a dependency. |
| `tempfile` | 3.27.0 | MIT OR Apache-2.0 | 2026-03-11 | 44 KB | L/W/M | **ADOPT** | Atomic saves (write temp file in the same directory, fsync, rename), tests, and scratch space for archive extraction. |
| `users` | 0.11.0 | MIT | 2020-10-08 | 21 KB | Unix | **REJECT** | No release since 2020. Use the maintained fork `uzers`. |
| `uzers` | 0.12.2 | MIT | 2025-12-16 | 29 KB | Unix | **CONSIDER** | Maintained continuation of `users`: resolve uid/gid to names for the properties dialog and permission editing. |

### 3.3 The copy/move engine (do not outsource it)

A file manager needs a copy engine with semantics no generic crate exposes. Build `fs-ops` in-house on top of `std::fs` + the small crates above:

- **Options:** overwrite, skip, rename, keep both, merge directories, preserve metadata. A callback decides each conflict (`Conflict { src, dst, kind } -> Decision`), so the UI can offer "apply to all".
- **Progress and cancellation:** emit `CopyEvent::{Started, Progress{bytes}, FileDone, Error, Finished}` on a channel; check a cancellation token between files and during large copies.
- **Same-filesystem move:** `rename` is atomic and preserves everything. **Cross-device move:** copy tree → fsync → verify → remove source, with rollback on failure.
- **Partial failures:** continue, aggregate errors, never leave the UI stuck. Offer a retry list.
- **Symlinks:** explicit policy (follow or copy link), and a visited set of `(dev, ino)` via `file-id` to break loops.
- **Metadata:** permissions, mtime (`filetime`), xattrs (`xattr`), owner/group (`rustix`, only with privileges).
- **Conflicts:** compare size + mtime first; optional content hash for the "same file?" question.
- **Windows:** keep `\\?\` for IO, use `dunce` for display; handle read-only attributes, locked files and long paths.
- **Never on the UI thread:** this runs in a worker with a bounded channel to the Rune event loop.

## 4. Directory traversal & large listings

| Crate | Ver | License | Released | Weight | Platforms | Verdict | Notes |
|---|---|---|---|---|---|---|---|
| `walkdir` | 3.1.0 | Unlicense OR MIT | 2026-12-09 | 3 deps · 117 KB | L/W/M | **ADOPT** | The standard recursive walker: `follow_links`, `max_depth`, sorting, `contents_first`, per-entry errors. Used by `notify` itself. |
| `ignore` | 0.4.35 | Unlicense OR MIT | 2026-11-22 | 8 deps · 84 KB | L/W/M | **ADOPT** | ripgrep's parallel walker plus `.gitignore`/global ignore semantics. For browsing, disable hidden/git filters; for search, keep them. |
| `jwalk` | 0.9.0 | MIT | 2026-08-05 | 2 deps · 51 KB | L/W/M | **REJECT** | README now says "Unmaintained … use `dua-core` instead". Parallel sorted walk is nice, but dead code is a liability. |
| `dua-core` | 7.0.0 | MIT | 2026-12-03 | 70 KB | L/W/M | **CONSIDER** | "Fast parallel filesystem traversal iterators", the replacement `jwalk` points to. Young API; evaluate before relying on it. |
| `rayon` | 1.12.0 | MIT OR Apache-2.0 | 2026-04-14 | 179 KB | L/W/M | **ADOPT** | Work-stealing pool for parallel `stat`, thumbnail decode and search. Do not share one pool with blocking IO; tune thread counts. |

**Design notes.** `read_dir` is lazy but each entry's metadata is a separate syscall; on a 100k-entry directory, list names first, render immediately, and fill size/mtime/icon in a background pass (virtualized list in Rune). Sort in the background with natural order (`natord`) and re-sort when metadata arrives if the user chose size/date. Collect permission errors instead of aborting the listing. On Windows, watch out for junctions and long paths; on Linux, avoid following symlinks while walking by default.

## 5. Filesystem watching

| Crate | Ver | License | Released | Weight | Platforms | Verdict | Notes |
|---|---|---|---|---|---|---|---|
| `notify` | 9.0.0 | CC0-1.0 | 2026-11-21 | 14 (+8 opt) deps · 181 KB | L/W/M | **ADOPT** | The de-facto watcher. Linux backend is `inotify` + `mio` (verified in its dependency graph), Windows is `ReadDirectoryChangesW`, macOS FSEvents, BSD kqueue. MSRV 1.91. |
| `notify-debouncer-full` | 0.8.0 | MIT OR Apache-2.0 | 2026-11-21 | 54 KB | L/W/M | **ADOPT** | Coalesces bursts and pairs rename events; recommended by the notify project for editors. Our UI needs the rename pairing. |
| `notify-debouncer-mini` | 0.8.0 | MIT OR Apache-2.0 | 2026-11-21 | 18 KB | L/W/M | **CONSIDER** | Simple timeout debounce; fine for "something changed, rescan" but weaker than full for renames. |
| `hotwatch` | 0.5.0 | MIT OR Apache-2.0 | 2023-06-01 | 16 KB | L/W/M | **REJECT** | Thin convenience wrapper over notify with no release since 2023 and less control over events. |
| `inotify` | 0.11.5 | ISC | 2026-08-14 | 30 KB | L only | **CONSIDER** | Only if we need Linux-specific control (watch descriptors, limits reporting). `notify` already wraps it. |
| `file-id` | 0.2.3 | MIT OR Apache-2.0 | 2025-08-03 | 1 dep · 10 KB | L/W/M | **ADOPT** | Identity to match rename events and to detect move-in/move-out reliably. |

**Design notes.** Watch only the visible tree (current directory, plus sidebar roots if needed) and unwatch on navigation. Debounce 250–500 ms of quiet, coalesce per path, then re-validate with `metadata()` before touching the model (events for deleted paths are common). Suppress events caused by our own copy/move operations, or accept a rescan. inotify consumes one watch per directory: huge trees can hit `fs.inotify.max_user_watches`, so surface a clear error and fall back to a periodic refresh. Network filesystems (NFS/SMB) often deliver no events at all; offer a polling mode. Never block the UI thread on the watcher; send `FsEvent` values over a channel.
## 6. MIME detection

| Crate | Ver | License | Released | Weight | Platforms | Verdict | Notes |
|---|---|---|---|---|---|---|---|
| `mime_guess` | 2.0.5 | MIT | 2024-06-29 | 2 deps · 27 KB | L/W/M | **ADOPT** | Fast first pass by extension. Its README is explicit: only the extension is inspected, and the returned types are not a stable API. Never use it for security decisions. |
| `infer` | 0.22.0 | MIT | 2026-07-15 | 0 (+1) deps · 20 KB | L/W/M | **ADOPT** | Magic-number sniffing with zero mandatory dependencies. Covers the common image/archive/document formats; limited list. |
| `tree_magic_mini` | 3.2.2 | MIT | 2025-11-14 | 3 (+1) deps · 16 KB | L/W/M | **CONSIDER** | Content-based detection that walks the shared-mime-info type tree; reads the first 4 KB. More accurate than `infer` for office documents. Pure Rust. |
| `magic` | 0.17.0 | MIT OR Apache-2.0 | 2026-10-30 | 2 deps · 16 KB | L/W/M | **CONSIDER** | Bindings to `libmagic` (the `file` database). Most accurate, but adds a native C dependency and a system database. Only if accuracy beats portability. |
| `xdg-mime` | 0.4.0 | Apache-2.0 | 2024-04-19 | 103 KB | L/Unix | **CONSIDER** | Complete Rust re-implementation of the shared-mime-info database: extension and content detection plus icon-name lookup. Perfect for Linux desktop integration; no release since 2024. |
| `mime` | 0.3.18 | MIT OR Apache-2.0 | 2026-11-05 | 16 KB | L/W/M | **ADOPT** (type) | Strongly typed MIME values; already re-exported by `mime_guess`. |
| `mime-db` | 1.8.0 | MIT OR Apache-2.0 | 2024-11-23 | 23 KB | L/W/M | **CONSIDER** | Extension ↔ media-type database if we need a second opinion or aliases. |
| `file-format` | 0.29.0 | MIT/Apache-2.0 | 2026-03-27 | 56 KB | L/W/M | **CONSIDER** | Deeper format sniffing (many formats, file or stream). Useful for the properties dialog. |

**Recommended pipeline.** (1) Extension guess (`mime_guess`) for the icon and the "open with" default; (2) magic sniff (`infer`, then `tree_magic_mini` for documents) when the file exists; (3) on Linux, consult shared-mime-info (`xdg-mime`) for the desktop's own opinion before launching an application. Keep "detected" and "assumed" MIME separate in the model, never derive a security decision from MIME, and be conservative with executable/script types.

## 7. Thumbnails & image decoding

| Crate | Ver | License | Released | Weight | Platforms | Verdict | Notes |
|---|---|---|---|---|---|---|---|
| `image` | 0.25.10 | MIT OR Apache-2.0 | 2026-03-10 | 4 (+15) deps · 297 KB | L/W/M | **ADOPT** | The reference pure-Rust imaging crate. Enable only the formats we need (`png`, `jpeg`, `gif`, `webp`, `bmp`, `ico`, `tiff`); default features pull a lot. Use `image::Limits` against decompression bombs. |
| `fast_image_resize` | 6.2.0 | MIT OR Apache-2.0 | 2026-11-20 | 3 (+5) deps · 150 KB | L/W/M | **ADOPT** | SIMD-accelerated resizing to thumbnail buckets; much faster than `image`'s built-in resize for large photos. |
| `kamadak-exif` | 0.6.2 | BSD-2-Clause | 2026-11-05 | 57 KB | L/W/M | **ADOPT** | Read EXIF: orientation (must be applied before resizing), camera/date metadata for the properties panel. |
| `little_exif` | 0.6.23 | MIT OR Apache-2.0 | 2026-01-13 | 83 KB | L/W/M | **CONSIDER** | Read *and write* EXIF for PNG/JPEG/HEIF. Only needed if we edit metadata. |
| `zune-jpeg` | 0.5.16-rc3 | MIT OR Apache-2.0 OR Zlib | 2026-10-19 | 1 dep · 141 KB | L/W/M | **CONSIDER** | Very fast JPEG decoder. `image` may already use it; add directly only if we need decoder-level control. Note the newest version is a release candidate. |
| `jpeg-decoder` | 0.3.2 | MIT OR Apache-2.0 | 2025-06-21 | 728 KB | L/W/M | **REJECT** | Superseded by `zune-jpeg` for speed; no reason to add it directly. |
| `png` | 0.18.1 | MIT OR Apache-2.0 | 2026-02-14 | 123 KB | L/W/M | **CONSIDER** (transitive) | Pulled by `image`; only depend directly if we handle PNG streams ourselves. |
| `gif` | 0.14.2 | MIT OR Apache-2.0 | 2026-04-09 | 38 KB | L/W/M | **CONSIDER** (transitive) | Same: `image` covers animated GIF frames if we need them. |
| `image-webp` | 0.2.5 | MIT OR Apache-2.0 | 2026-12-02 | 81 KB | L/W/M | **ADOPT** | Pure-Rust WebP encode/decode. Prefer it over the `webp` binding. |
| `webp` | 0.3.1 | MIT OR Apache-2.0 | 2025-08-29 | 1 (+1) deps · 1817 KB | L/W/M | **REJECT** | Wraps `libwebp` (C). Huge build, native dependency, no benefit over `image-webp`. |
| `ravif` | 0.13.0 | BSD-3-Clause | 2026-01-19 | 7 (+1) deps · 18 KB | L/W/M | **CONSIDER** | Pure-Rust AVIF encoder on top of `rav1e`. Encoding thumbnails to AVIF is slow; only for the on-disk cache format, not v1. |
| `jxl-oxide` | 0.12.6 | MIT OR Apache-2.0 | 2026-05-29 | 11 (+4) deps · 31 KB | L/W/M | **CONSIDER** | Pure-Rust JPEG XL decoder. Optional feature if we want JXL thumbnails. |
| `libheif-rs` | 3.0.0 | MIT | 2026-08-18 | 5 (+1) deps · 1881 KB | L/W/M | **CONSIDER** | HEIC/HEIF support, but requires the native `libheif` (LGPL) plus decoders. Only if iPhone photos are in scope. |
| `heif` | 0.1.0 | MIT | 2025-09-09 | 1 KB | L/W/M | **REJECT** | Immature pure-Rust HEIF decoder (0.1.0). Not production material. |
| `resvg` | 0.51.0 | Apache-2.0 OR MIT | 2026-12-07 | 7 (+3) deps · 62 KB | L/W/M | **ADOPT** | Pure-Rust SVG rendering for thumbnails (and icons). Uses `usvg` internally; do not depend on `usvg` separately. |
| `hayro` | 0.10.0 | MIT OR Apache-2.0 | – | – | L/W/M | **ADOPT** | Pure-Rust PDF rendering, used for first-page thumbnails. No native library to ship, unlike Pdfium. |
| `lofty` | 0.26 | MIT OR Apache-2.0 | – | – | L/W/M | **ADOPT** | Audio tags; used for embedded covers. |
| `zip` | 9 | MIT | – | – | L/W/M | **ADOPT** | Reads EPUB and CBZ covers (`deflate` only). |
| `usvg` | 0.51.0 | Apache-2.0 OR MIT | 2026-12-07 | 143 KB | L/W/M | **REJECT** (direct) | Transitive through `resvg`; a direct dependency would just duplicate the version. |
| `pdfium-render` | 0.9.7 | MIT OR Apache-2.0 | 2026-12-06 | 16 (+5) deps · 4121 KB | L/W/M | **CONSIDER** | PDF page rendering via a dynamically loaded Pdfium (BSD-3). Great thumbnails, but we must ship the native library and handle its versioning. Optional feature. |
| `mupdf` | 0.8.0 | AGPL-3.0 | 2026-06-22 | 5 (+5) deps · 8755 KB | L/W/M | **REJECT** | MuPDF is AGPL-3.0: linking it forces the whole app to be AGPL. Also a huge native build. |
| `rawler` | 0.8.0 | LGPL-2.1 | 2026-08-30 | 975 KB | L/W/M | **CONSIDER** (license) | Camera RAW extraction. LGPL: acceptable only if we keep it as a dynamically linked/optional component and comply. |
| `ffmpeg-next` | 9.1.0 | WTFPL | 2026-11-11 | 3 (+1) deps · 131 KB | L/W/M | **CONSIDER** | Video thumbnails via FFmpeg. The wrapper is WTFPL but FFmpeg itself is LGPL/GPL depending on the build; alternatively spawn `ffmpegthumbnailer`/`ffmpeg` as an external process. |
| `dav1d` | 0.12.1 | MIT | 2026-11-28 | 21 KB | L/W/M | **CONSIDER** | libdav1d bindings, only if AVIF/AV1 decoding is needed and the pure-Rust path is too slow. Native dependency. |
| `ttf-parser` | 0.25.1 | MIT OR Apache-2.0 | 2024-11-29 | 196 KB | L/W/M | **CONSIDER** | Font parsing for font-file previews and family names. Zero-allocation and safe. |
| `icns` | 0.5.0 | MIT | 2026-09-14 | 101 KB | L/W/M | **CONSIDER** | Apple `.icns` decoding; only relevant when we port to macOS. |
| `gdk-pixbuf` | 0.22.11 | MIT | 2026-11-14 | 4 deps · 21 KB | L/Unix | **REJECT** | Pulls `glib`/`gio` and the GTK stack. Contradicts the Rune-only UI constraint, even for thumbnails. |

**Thumbnail pipeline design.**

- **Cache key:** file identity (or path) + mtime + size + thumbnail class + codec version, hashed. Store under `$XDG_CACHE_HOME/cajonera/thumbnails/<2-char shard>/<hash>.png` with LRU eviction and a size cap.
- **Classes:** e.g. 128, 256, 512 px on the long edge, generated on demand and never upscaled.
- **Workers:** a bounded pool (rayon or dedicated threads), priority queue where visible items win, and a cancellation token per navigation so scrolling never builds a backlog.
- **Safety:** cap input dimensions and total pixels before decoding (`image::Limits`), time-bound SVG/PDF rendering, never load external resources from SVG, and treat every decoder as hostile input.
- **Format matrix:** raster via `image`; SVG via `resvg`; PDF/HEIC/video/RAW behind optional features with their native dependencies isolated.
- **Orientation:** EXIF orientation before resize; strip metadata from the cached thumbnail.
- **Fallback:** MIME → icon theme icon (see §9) when no thumbnail is possible.

## 8. Search & filtering

| Crate | Ver | License | Released | Weight | Platforms | Verdict | Notes |
|---|---|---|---|---|---|---|---|
| `nucleo-matcher` | 0.3.1 | MPL-2.0 | 2024-02-20 | 49 KB | L/W/M | **ADOPT** | Helix's fuzzy matcher: fast, Unicode-aware, fzf-compatible scoring. Use it for incremental filename filtering. MPL-2.0 is file-level copyleft: fine as a dependency, keep its files unmodified. |
| `nucleo` | 0.5.0 | MPL-2.0 | 2024-04-02 | 3 deps · 35 KB | L/W/M | **CONSIDER** | Managed matcher with worker threads; redundant if we already own a rayon pool. |
| `fuzzy-matcher` | 0.3.7 | MIT | 2020-10-04 | 18 KB | L/W/M | **CONSIDER** | Simple, MIT, stable; older scoring than nucleo. Fallback option. |
| `skim` | 5.9.0 | MIT | 2026-10-27 | 1190 KB | L/W/M | **REJECT** (as library) | It is a full TUI fuzzy finder; pulling it for a matcher brings a terminal UI and lots of weight. |
| `regex` | 1.13.2 | MIT OR Apache-2.0 | 2026-11-19 | 159 KB | L/W/M | **ADOPT** | Pattern search for filenames and file contents; linear-time guarantees. |
| `globset` | 0.4.22 | Unlicense OR MIT | 2026-11-22 | 33 KB | L/W/M | **ADOPT** | Glob filters ("*.rs", "!target/**"), used by `ignore` and by our filter UI. |
| `grep-searcher` | 0.1.18 | Unlicense OR MIT | 2026-11-22 | 47 KB | L/W/M | **CONSIDER** | ripgrep's line searcher: binary detection, encoding handling, context lines. Great for content search without the CLI. |
| `grep` | 0.4.2 | Unlicense OR MIT | 2026-11-22 | 7 KB | L/W/M | **REJECT** | Meta-crate for the ripgrep CLI; `grep-searcher` + `regex` + `ignore` is what we actually need. |
| `tantivy` | 0.27.0 | MIT | 2026-10-17 | 42 (+12) deps · 1224 KB | L/W/M | **REJECT** (v1) | Full-text search engine with an on-disk index. Powerful but heavy: index maintenance, schema, disk usage. Reconsider only if indexed search becomes a product feature. |
| `sublime_fuzzy` | 0.7.0 | non-standard | 2020-12-19 | 14 KB | L/W/M | **REJECT** | Non-standard license and unmaintained. |
| `fzyr` | 0.1.2 | non-standard | 2018-09-07 | 12 KB | L/W/M | **REJECT** | Non-standard license, abandoned since 2018. |

**Design notes.** Filename search is in-memory over the current listing (or the current recursive result set): `nucleo-matcher` on a snapshot, re-scored incrementally as the user types, with smart-case and path-aware matching. Content search is opt-in, runs through `ignore`'s parallel walker + `regex` + `grep-searcher`, streams hits to the UI and is cancellable. Do not build an index in v1; add `tantivy` only if "search my whole home instantly" becomes a requirement.
## 9. Trash, XDG dirs, desktop entries & icon themes

| Crate | Ver | License | Released | Weight | Platforms | Verdict | Notes |
|---|---|---|---|---|---|---|---|
| `trash` | 5.4.0 | MIT | 2026-11-17 | 8 (+7) deps · 87 KB | L/W/M | **ADOPT** | Moves files to the Recycle Bin on Windows, the Trash on macOS, the XDG Desktop Portal trash in sandboxes, and the FreeDesktop Trash on GNOME/KDE/XFCE/…. Exactly the portability we need. |
| `xdg` | 3.0.0 | Apache-2.0 OR MIT | 2025-05-04 | 0 (+1) deps · 15 KB | L/Unix | **ADOPT** | XDG Base Directory implementation (`$XDG_CONFIG_HOME`, cache, data, runtime). Pure Rust, no native dependency. |
| `directories` | 6.0.0 | MIT OR Apache-2.0 | 2025-01-12 | 1 dep · 17 KB | L/W/M | **ADOPT** | `BaseDirs` plus `UserDirs` (Downloads, Documents, Desktop, Pictures…). Use it for the sidebar and default folders; `xdg` covers the strict Linux paths. |
| `etcetera` | 0.11.0 | MIT OR Apache-2.0 | 2025-10-28 | 2 deps · 14 KB | L/W/M | **CONSIDER** | Unopinionated choice between XDG and platform-native directories. Alternative to `directories` if we want our own policy. |
| `dirs` | 7.0.0 | MIT OR Apache-2.0 | 2026-09-05 | 13 KB | L/W/M | **CONSIDER** | Low-level ancestor of `directories`; only if we want the raw platform answers without the `UserDirs` wrapper. |
| `dirs-next` | 2.0.0 | MIT OR Apache-2.0 | 2020-10-22 | 11 KB | L/W/M | **REJECT** | Abandoned fork of `dirs`; no release since 2020. |
| `freedesktop-desktop-entry` | 0.8.4 | MPL-2.0 | 2026-10-19 | 6 (+1) deps · 37 KB | L/Unix | **ADOPT** | Parses `.desktop` files (including localized names and `Exec` field codes) and iterates the standard application directories. MPL-2.0 is file-level copyleft. |
| `freedesktop-icons` | 0.4.0 | MIT | 2025-04-16 | 6 deps · 21 KB | L/Unix | **ADOPT** | Icon-theme lookup per the freedesktop icon-theme spec (`lookup("firefox").with_size(48).with_theme(…).find()`), with an optional cache. |
| `xdg-mime` | 0.4.0 | Apache-2.0 | 2024-04-19 | 103 KB | L/Unix | **CONSIDER** | Shared-mime-info lookup plus icon-name resolution (see §6). Bridges MIME → icon → default application. |

**Design notes.** Trash is not just "delete to a folder": the FreeDesktop spec defines per-filesystem trash directories, `.trashinfo` files with the original path and deletion date, and restore semantics; the crate implements it, including the portal path used by sandboxes. Keep a "restore" entry in the UI. For configuration use `$XDG_CONFIG_HOME/cajonera/config.toml`, cache under `$XDG_CACHE_HOME`, state under `$XDG_STATE_HOME`. When launching a desktop entry, parse `Exec` and pass arguments as an argv vector (never through a shell), honour `TryExec`/`NoDisplay`/`OnlyShowIn`, and resolve the icon name through `freedesktop-icons` with a fallback to `hicolor`.

## 10. D-Bus, portals & opening files

| Crate | Ver | License | Released | Weight | Platforms | Verdict | Notes |
|---|---|---|---|---|---|---|---|
| `zbus` | 6.6.0 | MIT | 2026-11-30 | 6 (+25) deps · 556 KB | L (D-Bus) | **ADOPT** | Pure-Rust D-Bus client/server with blocking and async APIs. ~135M all-time downloads; the foundation of `ashpd` and `udisks2`. |
| `dbus` | 0.9.12 | Apache-2.0/MIT | 2026-07-03 | 3 (+3) deps · 103 KB | L/Unix | **REJECT** | Binds the C `libdbus` (via `libdbus-sys`). Adds a native dependency and an older API for no benefit over zbus. |
| `dbus-tokio` | 0.7.6 | Apache-2.0/MIT | 2023-03-09 | 17 KB | L/Unix | **REJECT** | Stale Tokio integration for the C `dbus` crate; no release since 2023. |
| `ashpd` | 0.14.3 | MIT | 2026-11-21 | 5 (+14) deps · 132 KB | L/Unix | **ADOPT** | XDG portals via zbus: file chooser, open URI, trash, settings, screenshot, notifications. Mandatory in Flatpak/Snap, useful on Wayland desktops. |
| `open` | 5.4.5 | MIT | 2026-10-22 | 2 (+1) deps · 42 KB | L/W/M | **ADOPT** | Opens a path or URL with the system default. README documents the Linux chain `xdg-open || gio open || gnome-open || kde-open`, `start` on Windows and `open` on macOS. |
| `opener` | 0.9.0 | MIT OR Apache-2.0 | 2026-09-29 | 4 (+1) deps · 42 KB | L/W/M | **CONSIDER** | Equivalent alternative; no reason to take both. |
| `notify-rust` | 4.19.0 | MIT OR Apache-2.0 | 2026-11-08 | 4 (+8) deps · 71 KB | L/M/W | **CONSIDER** | Desktop notifications (copy finished, errors). Pure-Rust D-Bus on Linux. Optional polish, not core. |

**Design notes.** Prefer the portal (`ashpd`) when running inside a sandbox or when the desktop provides it, and fall back to `open` otherwise. Check portal availability by watching the `org.freedesktop.portal.Desktop` name on the session bus (`zbus`), not by assuming. Use zbus's blocking API on a dedicated worker thread so the Rune event loop never blocks; switch to async only if we adopt an async runtime anyway. Never invoke `sh -c` with a filename; always argv.

## 11. Mounts & devices

| Crate | Ver | License | Released | Weight | Platforms | Verdict | Notes |
|---|---|---|---|---|---|---|---|
| `sysinfo` | 0.40.5 | MIT | 2026-11-30 | 1 (+8) deps · 305 KB | L/W/M | **ADOPT** | Cross-platform system info including the disk list (mount point, filesystem type, total/available space). The fastest way to a sidebar with free-space bars. |
| `proc-mounts` | 0.3.0 | MIT | 2022-03-21 | 1 dep · 8 KB | L only | **CONSIDER** | Parses the Linux mount tables into `MountEntry` values. Tiny and stable, but no release since 2022; parsing `/proc/self/mountinfo` ourselves is also viable. |
| `udisks2` | 0.4.0 | LGPL-2.0-or-later | 2026-10-20 | 5 deps · 105 KB | L only | **CONSIDER** | zbus client for the udisks2 daemon: mount/unmount/eject/loop devices, plus signals for hotplug. Requires the daemon; the crate itself is LGPL-2.0-or-later. |
| `udev` | 0.9.3 | MIT | 2025-01-23 | 3 (+4) deps · 21 KB | L only | **CONSIDER** | libudev bindings for raw hotplug events. Only if udisks2 signals are not enough; adds a native dependency. |

**Design notes.** Build a `VolumeMonitor` that (a) snapshots mounts with `sysinfo`, (b) refines Linux mount points with `/proc/self/mountinfo` (or `proc-mounts`), and (c) subscribes to udisks2 signals via `zbus` for mount/unmount/hotplug. Refresh lazily and coalesce events; never poll every disk in a tight loop. Show removable drives, network shares and the trash in the sidebar, with free-space indicators.

## 12. Async, threads, channels & cancellation

| Crate | Ver | License | Released | Weight | Platforms | Verdict | Notes |
|---|---|---|---|---|---|---|---|
| `rayon` | 1.12.0 | MIT OR Apache-2.0 | 2026-04-14 | 179 KB | L/W/M | **ADOPT** | CPU-bound work: thumbnails, hashing, parallel metadata. Separate pools for IO and CPU if they interfere. |
| `crossbeam-channel` | 0.5.17 | MIT OR Apache-2.0 | 2026-09-05 | 92 KB | L/W/M | **ADOPT** | Bounded MPMC channels for worker → UI events. Select with timeouts, no async runtime required. |
| `flume` | 0.12.0 | Apache-2.0/MIT | 2025-12-08 | 67 KB | L/W/M | **CONSIDER** | Sync + async channel in one crate; useful only if both worlds coexist. `crossbeam-channel` is enough otherwise. |
| `kanal` | 0.1.1 | MIT | 2025-03-23 | 29 KB | L/W/M | **REJECT** | Fast but niche, low adoption and redundant with crossbeam/flume. |
| `parking_lot` | 0.13.0 | MIT OR Apache-2.0 | 2026-10-21 | 48 KB | L/W/M | **ADOPT** | Compact, fast mutex/RwLock/Condvar without poisoning. Use it for shared state, never across UI callbacks. |
| `tokio` | 1.54.1 | MIT | 2026-10-21 | 1 (+15) deps · 960 KB | L/W/M | **CONSIDER** | Only needed if we go async (ashpd futures, async zbus, async IO). Run it on a worker thread with `current_thread`, never on the Rune thread. |
| `tokio-util` | 0.7.20 | MIT | 2026-10-09 | 146 KB | L/W/M | **CONSIDER** | With tokio: `CancellationToken` is the cleanest way to cancel navigation/search/thumbnail jobs. |
| `async-channel` | 2.5.0 | Apache-2.0 OR MIT | 2025-07-06 | 18 KB | L/W/M | **CONSIDER** | Only if an async runtime is adopted; crossbeam covers the sync side. |
| `futures` | 0.3.34 | MIT OR Apache-2.0 | 2026-11-02 | 61 KB | L/W/M | **CONSIDER** | Async combinators for ashpd/zbus futures. |
| `smol` | 2.0.2 | Apache-2.0 OR MIT | 2024-09-07 | 269 KB | L/W/M | **CONSIDER** | Alternative lightweight runtime; pick one runtime, not both. |
| `dashmap` | 7.0.0-rc2 | MIT | 2026-05-17 | 25 KB | L/W/M | **CONSIDER** | Concurrent hash map; the newest version is a release candidate. `parking_lot<HashMap>` is enough for v1. |
| `moka` | 0.12.16 | (MIT OR Apache-2.0) AND Apache-2.0 | 2026-08-09 | 9 (+5) deps · 246 KB | L/W/M | **CONSIDER** | Concurrent LRU cache: a good fit for decoded thumbnails and icon lookups. A small hand-written LRU avoids the dependency. |

**Recommended threading model.**

```
Rune UI thread (main)
  ├─ receives UiEvent over crossbeam-channel (bounded)
  ├─ never does IO, never blocks on a lock
  └─ sends Command { navigate, copy, cancel, search, … }

IO worker pool (std threads or rayon)     Thumbnail pool (rayon)
  ├─ directory listing / stat               ├─ decode + resize
  ├─ copy/move engine                      └─ cancellation per navigation
  └─ trash / mount actions

Watcher thread (notify + debouncer)        D-Bus thread (zbus blocking, ashpd)
  └─ FsEvent → debounce → UiEvent           └─ portals, udisks, notifications
```

Cancel with a token (`tokio_util::CancellationToken` if tokio is present, otherwise `Arc<AtomicBool>`) checked between files and inside long loops. Use bounded channels for backpressure; drop stale thumbnail results by generation number. Prefer scoped threads (`std::thread::scope`) for short-lived jobs.
## 13. Configuration, i18n, logging, clipboard & text handling

| Crate | Ver | License | Released | Weight | Platforms | Verdict | Notes |
|---|---|---|---|---|---|---|---|
| `serde` | 1.0.230 | MIT OR Apache-2.0 | 2026-12-08 | 81 KB | L/W/M | **ADOPT** | Derive-based (de)serialization for the config file, session state and cache manifests. |
| `toml` | 1.2.3+spec-1.1.0 | MIT OR Apache-2.0 | 2026-11-25 | 56 KB | L/W/M | **ADOPT** | Human-editable TOML for `config.toml`; pairs with `serde`. |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | 2026-12-07 | 157 KB | L/W/M | **ADOPT** | Machine state, thumbnail manifests and IPC payloads. |
| `rust-i18n` | 4.2.4 | MIT | 2026-09-29 | 3 deps · 36 KB | L/W/M | **ADOPT** (v1) | YAML/TOML catalogs compiled into the binary, `t!` macro, locale fallback. Simplest path to a translated UI. |
| `fluent` | 0.17.0 | Apache-2.0 OR MIT | 2025-05-23 | 2 (+1) deps · 10 KB | L/W/M | **CONSIDER** | Mozilla's Fluent: proper plurals, genders and translator tooling. More setup than `rust-i18n`, better long-term i18n. |
| `i18n-embed` | 0.16.0 | MIT | 2025-07-09 | 5 (+12) deps · 37 KB | L/W/M | **CONSIDER** | Embeds Fluent assets with hot-reload during development. Only if we choose Fluent. |
| `gettext-rs` | 0.9.0 | MIT | 2026-11-29 | 3 deps · 17 KB | L/W/M | **CONSIDER** | GNU gettext workflow (`.po`/`.mo`). Great for translators, but adds a native gettext dependency. |
| `sys-locale` | 0.3.2 | MIT OR Apache-2.0 | 2024-11-01 | 15 KB | L/W/M | **ADOPT** | Detects the active system locale to pick the initial UI language. |
| `human_bytes` | 0.4.3 | BSD-2-Clause | 2023-09-10 | 6 KB | L/W/M | **ADOPT** | "1.4 MB" formatting for sizes. Tiny; could also be 10 lines of our own. |
| `jiff` | 1.1.1 | Unlicense OR MIT | 2026-12-09 | 704 KB | L/W/M | **ADOPT** (pick one) | Modern, correct date/time with time zones and formatting. Pick exactly one of `jiff`/`time`/`chrono`. |
| `time` | 0.3.55 | MIT OR Apache-2.0 | 2026-08-01 | 273 KB | L/W/M | **CONSIDER** | Lighter alternative to `jiff`; good formatting/parsing. |
| `chrono` | 0.4.46 | MIT OR Apache-2.0 | 2026-12-10 | 238 KB | L/W/M | **CONSIDER** | Ubiquitous and stable, but the ecosystem is migrating to `jiff`/`time`. |
| `anyhow` | 1.0.105 | MIT OR Apache-2.0 | 2026-11-23 | 48 KB | L/W/M | **ADOPT** | Ergonomic error propagation at application boundaries (UI commands, workers). |
| `thiserror` | 2.0.21 | MIT OR Apache-2.0 | 2026-09-23 | 28 KB | L/W/M | **ADOPT** | Typed errors for the fs-ops/search/thumbnail libraries; `anyhow` for the app shell. |
| `tracing` | 0.1.44 | MIT | 2025-12-18 | 452 KB | L/W/M | **ADOPT** | Structured spans for navigation, copy jobs and thumbnail work. |
| `tracing-subscriber` | 0.3.23 | MIT | 2026-03-13 | 1 (+17) deps · 209 KB | L/W/M | **ADOPT** | Env-filtered stdout/file logging; pair with `tracing`. |
| `log` | 0.4.35 | MIT OR Apache-2.0 | 2026-10-30 | 53 KB | L/W/M | **CONSIDER** | Facade for dependencies that log; `tracing` can capture it with the `log` feature. |
| `env_logger` | 0.11.13 | MIT OR Apache-2.0 | 2026-12-09 | 31 KB | L/W/M | **CONSIDER** | Simple `RUST_LOG` logger if we skip tracing. |
| `arboard` | 3.7.0 | MIT OR Apache-2.0 | 2026-10-15 | 10 (+6) deps · 54 KB | L/W/M | **ADOPT** (with caveat) | Text and image clipboard. On Linux it uses `x11rb`, so on a pure Wayland session it may only work via XWayland; evaluate `wl-clipboard-rs` for Wayland. |
| `bstr` | 1.14.0 | MIT OR Apache-2.0 | 2026-11-18 | 1 (+2) deps · 357 KB | L/W/M | **ADOPT** | Byte strings for non-UTF-8 filenames (common on Linux). Lossless display/escape plus fast search. |
| `os_str_bytes` | 7.2.1 | MIT OR Apache-2.0 | 2026-07-16 | 28 KB | L/W/M | **CONSIDER** | Lossless platform-native string conversion; `bstr` covers most needs. |
| `unicode-normalization` | 0.1.26 | (MIT OR Apache-2.0) AND Unicode-3.0 | 2026-10-16 | 127 KB | L/W/M | **CONSIDER** | NFC/NFD normalization for search and sort consistency (macOS creates NFD names). |
| `natord` | 1.0.9 | MIT | 2015-12-16 | 4 KB | L/W/M | **CONSIDER** | Natural sort ("file2" < "file10"). Old but a stable, tiny algorithm. |
| `human-sort` | 0.2.2 | MIT | 2019-04-14 | 3 KB | L/W/M | **CONSIDER** | Alternative natural sort; same caveat. |
| `icu_collator` | 2.4.1 | Unicode-3.0 | 2026-12-03 | 1261 KB | L/W/M | **CONSIDER** | Locale-aware collation if we want Spanish/German sorting to be *correct*. Heavy ICU4X data; only when needed. |
| `unicode-collation` | 0.0.0 | no license metadata | 2018-03-19 | 3 KB | L/W/M | **REJECT** | A 0.0.0 placeholder from 2018; not usable. |

## 14. Archives & miscellaneous

| Crate | Ver | License | Released | Weight | Platforms | Verdict | Notes |
|---|---|---|---|---|---|---|---|
| `zip` | 9.9.0 | MIT | 2026-11-28 | 11 (+20) deps · 258 KB | L/W/M | **ADOPT** | Browse/extract ZIP (and many ZIP-based formats) directly in the file manager. |
| `tar` | 0.4.46 | MIT OR Apache-2.0 | 2026-05-18 | 69 KB | L/W/M | **ADOPT** | TAR reading/writing; pair with `flate2` for `.tar.gz`. |
| `flate2` | 1.1.11 | MIT OR Apache-2.0 | 2026-11-06 | 87 KB | L/W/M | **ADOPT** | DEFLATE/gzip; also needed by several archive formats. |
| `sevenz-rust` | 0.6.1 | Apache-2.0 | 2024-07-17 | 9 (+5) deps · 521 KB | L/W/M | **CONSIDER** | Pure-Rust 7z. No release since 2024; verify correctness before trusting it with untrusted archives. |
| `zstd` | 0.14.5 | BSD-3-Clause | 2026-11-24 | 62 KB | L/W/M | **CONSIDER** | Zstandard via the C library. Only if we browse `.zst` archives; evaluate a pure-Rust decoder if native builds are a problem. |
| `lz4_flex` | 0.14.2 | MIT | 2026-11-15 | 45 KB | L/W/M | **CONSIDER** | Pure-Rust LZ4; only for LZ4-compressed archives. |
| `unrar` | 0.5.8 | MIT OR Apache-2.0 | 2025-02-19 | 43 KB | L/W/M | **REJECT** | The crate license is permissive but it binds the unRAR source, whose license forbids using it to create a RAR compressor and has distribution conditions. Avoid in a shipping product. |
| `lofty` | 0.26.0 | MIT OR Apache-2.0 | 2026-12-05 | 6 (+2) deps · 322 KB | L/W/M | **CONSIDER** | Audio metadata (tags, duration, bitrate) for the properties panel and audio previews. |
| `sha2` | 0.11.3 | MIT OR Apache-2.0 | 2026-11-30 | 33 KB | L/W/M | **CONSIDER** | Checksums for "compare files" / integrity display. |
| `blake3` | 1.8.9 | CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception | 2026-12-01 | 209 KB | L/W/M | **CONSIDER** | Fast hashing for thumbnail cache keys and duplicate detection. |
| `single-instance` | 0.3.3 | MIT | 2021-12-16 | 4 KB | L/W/M | **CONSIDER** | Small but no release since 2021. Alternatively `fs4` lock + a D-Bus name gives a robust single-instance scheme. |
| `chardetng` | 1.0.0 | Apache-2.0 OR MIT | 2026-03-30 | 57 KB | L/W/M | **CONSIDER** | Detect legacy encodings for the text preview (then convert with `encoding_rs`). |
| `syntect` | 5.3.0 | MIT | 2025-09-27 | 5 (+9) deps · 814 KB | L/W/M | **CONSIDER** | Syntax highlighting for text previews. Heavy-ish; make it a feature. |
| `quick-xml` | 0.42.0 | MIT | 2026-08-22 | 228 KB | L/W/M | **CONSIDER** | Only if we parse XML metadata ourselves; likely already transitive. |

## 15. Consolidated "avoid" list

| Crate / family | Why | Use instead |
|---|---|---|
| `jwalk` | README: unmaintained | `walkdir` / `ignore` / `dua-core` |
| `hotwatch` | Thin wrapper, no release since 2023 | `notify` + `notify-debouncer-full` |
| `dirs-next` | Abandoned fork (2020) | `directories` / `dirs` |
| `unicode-collation` | 0.0.0 placeholder | `icu_collator` if needed |
| `fzyr`, `sublime_fuzzy` | Non-standard licenses | `nucleo-matcher` |
| `dbus`, `dbus-tokio` | C `libdbus`, stale Tokio glue | `zbus` |
| `webp` | C `libwebp`, 1.8 MB crate | `image-webp` |
| `gdk-pixbuf`, `gtk4`, `glib`, `gio` | GTK stack; contradicts Rune-only UI | `image` / `resvg` / `freedesktop-icons` |
| `mupdf` | AGPL-3.0 infects the app | `pdfium-render` (optional) |
| `unrar` | unRAR license restrictions | Native `tar`/`zip`/`7z` support |
| `rawler` | LGPL-2.1 (not necessarily fatal, but a licensing decision) | Keep optional and isolated |
| `users` | No release since 2020 | `uzers` |
| `fs_extra`, `copy_dir` | Stale, no conflict/progress hooks | Own copy engine |
| `heif` | 0.1.0, incomplete | `libheif-rs` (optional) |
| `jpeg-decoder` | Superseded for speed | `zune-jpeg` / `image` |
| `skim` | Full TUI app, not a matcher | `nucleo-matcher` |
| `kanal` | Redundant niche channel | `crossbeam-channel` |

## 16. Recommended dependency set

```toml
[dependencies]
# errors & logging
anyhow = "1"
thiserror = "2"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter"] }

# config & state
serde = { version = "1", features = ["derive"] }
toml = "1"
serde_json = "1"

# fs operations
filetime = "0.2"
same-file = "1"
file-id = "0.2"
tempfile = "3"

# traversal
walkdir = "3"
ignore = "0.4"

# watching
notify = "9"
notify-debouncer-full = "0.8"

# mime
mime_guess = "2"
infer = "0.22"

# thumbnails
image = { version = "0.25", default-features = false, features = [
  "png", "jpeg", "gif", "webp", "bmp", "ico", "tiff",
] }
fast_image_resize = "6"
kamadak-exif = "0.6"
resvg = "0.51"

# search
nucleo-matcher = "0.3"
regex = "1"
globset = "0.4"

# desktop / directories
trash = "5"
directories = "6"
sysinfo = "0.40"

# concurrency
rayon = "1"
crossbeam-channel = "0.5"
parking_lot = "0.13"

# i18n & formatting
rust-i18n = "4"
sys-locale = "0.3"
human_bytes = "0.4"
jiff = "1"

# paths & text
bstr = "1"

[target.'cfg(unix)'.dependencies]
xdg = "3"
freedesktop-desktop-entry = "0.8"
freedesktop-icons = "0.4"
xattr = "1"
rustix = { version = "1", features = ["fs"] }
uzers = "0.12"

[target.'cfg(target_os = "linux")'.dependencies]
zbus = "6"
ashpd = "0.14"
open = "5"

[target.'cfg(windows)'.dependencies]
dunce = "1"
open = "5"

[dev-dependencies]
assert_fs = "1"
insta = "1"
proptest = "1"
mockall = "0.15"
divan = "0.1"

# optional features (off by default)
[features]
pdf = ["dep:pdfium-render"]
heic = ["dep:libheif-rs"]
jxl = ["dep:jxl-oxide"]
video = ["dep:ffmpeg-next"]
sevenz = ["dep:sevenz-rust"]
syntax = ["dep:syntect"]
portal = ["dep:ashpd"]
```

**Why each adopted crate.** `std::fs` cannot do recursive copy with conflict UI, timestamp/xattr preservation or Windows atomic replace, so `filetime`+`same-file`+`file-id`+`xattr`+`rustix` fill exactly those gaps. `walkdir` is the standard recursive walker and `ignore` adds a parallel walker with ignore semantics for search. `notify` is the only mature cross-platform watcher and `notify-debouncer-full` gives rename pairing. `mime_guess`+`infer` cover the 95% case without native libraries. `image`+`fast_image_resize`+`kamadak-exif`+`resvg` cover raster/SVG thumbnails in pure Rust. `nucleo-matcher` is the fastest maintained fuzzy matcher with a permissive-enough (MPL-2.0, file-level) license. `trash` is the only crate that handles the FreeDesktop spec, the portal and the Windows Recycle Bin. `zbus` is pure Rust and powers `ashpd`, `udisks2` and notifications. `sysinfo` gives cross-platform mounts. `rayon`+`crossbeam-channel`+`parking_lot` are the boring, proven concurrency stack. `serde`+`toml`+`rust-i18n`+`sys-locale` cover config and translation. `anyhow`+`thiserror`+`tracing`+`tracing-subscriber` cover errors and diagnostics. `bstr` is non-negotiable for non-UTF-8 Linux filenames. `jiff` handles timestamps and formatting (pick one time crate).

**Deliberately deferred:** `tantivy` (indexed search), `pdfium-render`/`libheif-rs`/`ffmpeg-next` (heavy native thumbnails), `fluent` (i18n upgrade), `udisks2` (mount actions), `tokio`+`tokio-util` (only if async portals), `moka` (thumbnail cache), `syntect` (preview highlighting).

## 17. Testing & benchmarks

| Crate | Ver | License | Released | Verdict | Notes |
|---|---|---|---|---|---|
| `assert_fs` | 1.1.4 | MIT OR Apache-2.0 | 2026-05-26 | **ADOPT** | Filesystem fixtures with assertions: create trees, symlinks, permissions; perfect for copy/trash tests. |
| `tempfile` | 3.27.0 | MIT OR Apache-2.0 | 2026-03-11 | **ADOPT** | Already a dependency; temporary roots for every test. |
| `proptest` | 1.12.0 | MIT OR Apache-2.0 | 2026-10-10 | **ADOPT** | Property tests for path parsing, conflict resolution and archive extraction. |
| `insta` | 1.49.0 | Apache-2.0 | 2026-10-03 | **ADOPT** | Snapshot tests for config serialization, MIME tables and UI-facing event streams. |
| `mockall` | 0.15.0 | MIT OR Apache-2.0 | 2026-06-28 | **CONSIDER** | Mock the filesystem/trash/portal traits in unit tests. |
| `divan` | 0.1.21 | MIT OR Apache-2.0 | 2025-04-10 | **ADOPT** | Simple benchmarks for directory listing, MIME sniffing and thumbnail resizing. |
| `criterion` | 0.8.2 | Apache-2.0 OR MIT | 2026-02-04 | **CONSIDER** | Alternative benchmark harness; heavier but more statistical tooling. |

**Test matrix.** Unit tests on both Linux and Windows runners; integration tests with real directories containing symlinks, non-UTF-8 names (Unix), read-only files, deep trees and large files. Watcher tests must be tolerant (poll with timeout) because inotify/kqueue delivery is asynchronous. Fuzz the parsers fed by untrusted input: `.desktop` files, MIME sniffers and archive readers (`cargo fuzz`). Do a manual Wayland/KDE pass for portals, clipboard, drag-and-drop and icon themes.

## 18. Sources

- crates.io API (live metadata and dependency graphs, queried 2026-12-11): <https://crates.io/api/v1/crates/{name}>.
- docs.rs pages for the discussed crates (API and feature documentation): <https://docs.rs/>.
- notify: <https://github.com/notify-rs/notify> · trash: <https://github.com/ArturKovacs/trash> · jwalk (unmaintained notice): <https://github.com/Byron/jwalk> · open: <https://github.com/Byron/open-rs>.
- mime_guess (extension-only note): <https://github.com/abonander/mime_guess> · tree_magic: <https://github.com/mbrubeck/tree_magic> · xdg-mime: <https://github.com/ebassi/xdg-mime-rs>.
- freedesktop-icons: <https://github.com/oknozor/freedestkop-icons> · freedesktop-desktop-entry: <https://github.com/pop-os/freedesktop-desktop-entry>.
- FreeDesktop specifications: Trash (<https://specifications.freedesktop.org/trash-spec/>), XDG Base Directory (<https://specifications.freedesktop.org/basedir-spec/>), Desktop Entry (<https://specifications.freedesktop.org/desktop-entry-spec/>), Icon Theme (<https://specifications.freedesktop.org/icon-theme-spec/>), shared-mime-info (<https://specifications.freedesktop.org/shared-mime-info-spec/>), XDG Portals (<https://flatpak.github.io/xdg-desktop-portal/>).
- Licenses of native libraries: MuPDF AGPL-3.0 (<https://mupdf.com/license>), unRAR (<https://www.rarlab.com/license.htm>), libheif LGPL (<https://github.com/strukturag/libheif>), Pdfium BSD-3 (<https://pdfium.googlesource.com/pdfium/>), FFmpeg (<https://ffmpeg.org/legal.html>).
