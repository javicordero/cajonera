# Glint deep dive: what transfers to Cajonera

**Subject:** Glint 0.23.0, a Windows file explorer in Rust on GPUI, MIT
(`Copyright (c) 2025-2026 Shadi Sadi`).
**Repository:** <https://github.com/shadijhade/glint> · **Web:** <https://glint.rafd.tech/>
**Commit read:** `5a1bf1732294b1bba4e09c7e1169b858ae8e1584` (shallow clone, 2026-12-18).
**Author:** research subagent for Cajonera.
**Date:** 2026-12-18.
**Companion documents:** `docs/research/file-managers.md` §3.4 (landscape entry),
`docs/features.md`, `docs/architecture.md`, `docs/design.md` §11,
`docs/performance.md`.

Evidence is tagged throughout: **[code]** read in the Glint source at the commit
above, **[docs]** stated in Glint's own `README.md` / `docs/`, **[vendor]** a
published Glint measurement that was not reproduced here, **[not verified]**
asserted but not found in code or docs. Nothing here measures the HP Pavilion;
per `docs/performance.md`, no number from another machine is target data.

---

## 0. Executive summary

1. **Glint is a mature, very large Windows-only product, not a library.** 0.23.0,
   11 workspace crates, ~446,000 lines of Rust in `crates/` (counted over
   `*.rs`, tests included), Windows 10/11 64-bit only **[code]**. It is MIT,
   so study and even reuse with attribution are licensed; its UI and platform
   layers are nevertheless not reusable in Cajonera (see §2).
2. **Its speed comes from three mechanisms, only one of which needs the index:**
   (a) one Win32 enumeration pass that returns name, size, date and attributes
   together, sorted off the UI thread and drawn virtualized **[code]**;
   (b) read-ahead — resting the pointer or the arrow keys on a folder reads it
   before Enter, so opening only draws **[code]**; (c) when the user opts in,
   a small elevated service (`glint-index`) that parses each NTFS Master File
   Table once and follows the USN journal, answering name search, folder sizes
   and disk-usage maps from memory **[code][docs]**.
3. **Without the service, Glint already behaves the way Cajonera is specified
   to:** fd streams name results, ripgrep streams content results, the pdu
   engine measures folder sizes **[code]**. That fallback path — on-demand,
   no daemon — is the part that transfers. The MFT service contradicts
   Cajonera's explicit v1 posture (`docs/features.md` §6 "No permanent index.
   No background daemon"; `docs/architecture.md` §8.3; `docs/design.md`
   §10.7 "Tray icons and background daemons in v1" under *What to avoid*).
4. **The most valuable transfers are small and cheap:** keyboard/pointer
   read-ahead with cancellation, speculative probing on a separate
   low-priority lane, honest status-bar reporting (elapsed time, which engine
   answered, what was skipped), and the two-phase batch-rename algorithm
   (stage through temporary names, roll back whole, undo by inverse pairs).
5. **Folder sizes in the list are Glint's signature UI and the hardest
   transfer.** On Windows-with-index they are free; on Linux there is no
   equivalent cheap source. The viable Cajonera version is an on-demand,
   cancellable, background parallel walk whose results fill in after the
   listing — never a daemon index, and never allowed to block first paint.
   This would also change `docs/features.md` §2.5, which today states folder
   sizes are *not* computed recursively for the status bar.
6. **Published timings are well-documented vendor claims, reproducible in
   principle on Windows, and not transferable as numbers.** Glint ships
   `Glint.exe bench` / `npm run bench` and a `glint-index bench` CLI that
   time the real code paths **[code]**, and discloses machine, warm-cache
   condition and medians **[docs]**. The headline figures (System32 in 12 ms,
   100,000 files in 47 ms, 3M names searched in 7.7 ms) were measured on an
   Intel Core Ultra 7 265K / NVMe desktop **[vendor]**. They say nothing
   about the Pavilion (i7-1255U, Iris Xe).
7. **GPUI vs Rune is a hard wall for code, not for ideas.** Glint's views are
   ~195,000 lines of GPUI-specific code on a vendored, patched GPUI
   **[code]**; Cajonera's views are Rune. Its GPUI-free crates are either
   pure logic (`glint-model`, `glint-query`, `glint-num`) or Windows-bound
   (`glint-core` drives COM, `IFileOperation`, the shell). Reuse is
   algorithm-level, under MIT attribution — exactly the posture
   `docs/research/file-managers.md` §1 already takes for MIT peers.

---

## 1. What Glint is

From `README.md`: "The file explorer for Windows that doesn't make you wait."
Rust end to end on GPUI (Zed's UI framework), talking to Windows through the
`windows` crate; no WebView/HTML/JS since 0.10 (the UI was Tauri+React
before) **[docs]**. Distributed via installer, Microsoft Store, winget and
Scoop; the installer copy self-updates, the Store copy cannot change
Explorer's settings **[docs]**.

Scale at this commit (lines over `crates/**/*.rs`, tests included):

| Crate | Rust lines | Role |
| --- | ---: | --- |
| `glint-views` | 194,816 | GPUI views: list, grid, menus, dialogs, preview |
| `glint-core` | 87,058 | Engine with no window: files, search, archives, tools |
| `glint-explorer` | 49,205 | Explorer-shaped state, persistence, platform glue |
| `glint-index` | 33,753 | The instant-search service (separate exe) |
| `glint-model` | 31,915 | Pure logic: entries, sorting, paths, saved state |
| `glint-win` | 19,473 | Windows API wrappers (files, shell, COM, preview) |
| `glint-ui` | 20,633 | GPUI app wiring, workspace, selftest/bench |
| `glint-kit` | 6,790 | Styled controls on vendored gpui-component |
| `glint-query` | 1,928 | Search-term/filter parsing |
| `glint-num` | 240 | Checked numeric conversions |
| `glint` | 116 | `Glint.exe` entry point, installer, bundled tools |

Workspace: edition 2024, `rust-version = "1.95"`, version 0.23.0, MIT
**[code]** (`Cargo.toml`, `LICENSE`). Note `docs/features.md` says "This
page describes Glint 0.17" — Glint's feature docs lag its releases **[docs]**;
the README "What's new" reaches 0.23.0 (2026-12-15) **[docs]**.

Bundled external tools: ripgrep 15.2.0 (content search) and fd 10.5.2 (name
search fallback) are downloaded by `scripts/fetch-tools.mjs`, pinned by
SHA-256 in `crates/glint/binaries/pinned.json` and copied next to the exe;
pdu's engine is built in as a library and run through a worker copy of
Glint itself **[code][docs]**. Everything else (FFmpeg, 7-Zip, Difftastic,
hexyl, jaq, Windows OCR codecs) installs on demand, per user **[docs]**
(`docs/tools.md`).

## 2. Architecture

### 2.1 Crate split and the GPUI wall

Glint's layering rhymes with Cajonera's two-crate rule
(`docs/architecture.md` §2): a Rune/GPUI-free engine
(`glint-core` + `glint-model`) under a UI crate. But the resemblance ends
at the platform seam:

- **GPUI is vendored and patched.** `[patch.crates-io]` replaces
  `gpui-pre` 0.3.12, `gpui-base` and `gpui-component` 0.9.1 with
  `vendor/` copies carrying an RTL fix (`docs/gpui/rtl-fix.patch`,
  `docs/gpui/VENDOR.md`) **[code]**. Glint's views use GPUI entities,
  `cx.notify()`, `cx.background_executor()` and its own component kit.
  None of that compiles against Rune, and Cajonera's pinned-Rune rules
  (`docs/architecture.md` §16) forbid adopting a second patched UI stack.
- **The engine is Windows-bound below the surface.** `glint-core` itself
  has no window **[docs]**, but file operations run through Windows'
  `IFileOperation`, thumbnails through `IShellItemImageFactory` /
  `IThumbnailCache`, previews through `IPreviewHandler` hosted in a
  pop-up window (GPUI's DirectComposition window cannot be drawn over by a
  handler's child window), clipboard/drag through OLE **[docs]**.
  `glint-win` (19k lines) exists only to wrap COM/Win32.
- **What is genuinely portable:** the pure-logic crates' *algorithms*
  (natural sort, query parsing in `glint-query`, saved-state shapes) and
  the *patterns* in `glint-core` modules that never touch Win32 —
  batch-rename staging, search-plan/fallback segmentation, probe lanes.
  Even there, reuse means reimplementing against Cajonera's
  `cajonera-core` contracts, with MIT attribution, not copying files.

### 2.2 Threads: UI never waits, speculation has its own lane

**[code]** (`docs/architecture/threads.md`, `crates/glint-core/src/aware/pool.rs`):

- UI thread draws and takes input only. GPUI background executor, core's
  async runtime (4 workers + tokio blocking threads), named threads for
  long-running loops, scoped threads for fan-out inside one call.
- Results return on a `Sink` that updates the view at most once per frame;
  UI-thread-only work is posted via a message-only window.
- **Two probe lanes** (`aware::pool`): *quiet* — half the cores (2–8
  threads), Windows efficiency mode (EcoQoS) + background I/O priority, for
  look-ahead nobody waits for; *now* — all cores (2–12), for what something
  on screen waits for. A panicking probe loses only its own answer.
  Speculative facts (the right-click menu card) are bounded in the docs:
  not for cloud-only/network/removable items, at most 200 items, and a menu
  waits at most 40 ms for outstanding facts **[docs]**.

Cajonera's equivalent is capped thread pools + priority-by-design
(`docs/architecture.md` §6.1: listing pool 2–4 threads, thumbnail host
1–3 threads, no polling). Linux has no EcoQoS; the transferable part is the
*lane separation and the caps/timeouts*, implemented as Cajonera's own
bounded pools in `cajonera-core` (no priority knob or OS nice assumed;
see §5.1), not with a Windows power API.

### 2.3 Listing: one enumeration pass, shaped on the reading thread

**[code]** in `crates/glint-win/src/files/scan.rs` and
`crates/glint-core/src/fsx/win.rs`:

- `FindFirstFileExW` with `FindExInfoBasic` (no 8.3 names) and
  `FIND_FIRST_EX_LARGE_FETCH` fills one `WIN32_FIND_DATAW` per entry:
  name, attributes, logical size, last-write time in a single pass. The
  code comment claims 20–35% over `std::fs::read_dir` **[vendor-ish:
  comment, unmeasured here]**.
- Entries are built immediately (`Entry { name, attrs, size, modified,
  dir }`, folder size 0 at this stage) — there is **no second per-file
  stat** for the common columns. Sorting (natural order, folders first)
  happens in Rust, and `list_folder` shapes rows *on the thread that read
  them* via a closure, "so a big folder costs one trip between threads"
  **[code]** (`crates/glint-core/src/fsx/listing.rs`).
- The view draws only visible rows (virtual list), and the status bar
  reports elapsed time: *"read in 0.3 ms · shown in 6.3 ms"* **[docs]**.

Contrast with Cajonera today **[code]** (`crates/cajonera-core/src/fs/`):
`listing.rs` emits name-first batches from `fs::read_dir` (kind from
`DirEntry::file_type()`, which on Linux is usually free from the dirent),
then a **second parallel metadata pass** calls
`fs::symlink_metadata` per entry for size/mtime/MIME, flushing mid-walk
once a bounded queue fills. That matches the spec
(`docs/architecture.md` §14.1 "stream names first… then fill metadata in a
parallel pass"; `docs/features.md` §2.6 batches of 200 / 50 ms), and the
implementation status calls large-directory support *Partial*.

The Linux asymmetry matters: `getdents` returns name + type + inode, never
size or mtime, so "Glint's one pass" has **no direct Linux equivalent**.
The transferable principles are: (1) shape rows on the worker, pay one
crossing; (2) keep the metadata pass bounded, cancellable and flushing
mid-walk (already Cajonera's design); (3) surface per-listing elapsed time
in the status bar (see §5). Whether a batched `statx` pass beats per-file
`symlink_metadata` on the Pavilion is a measurement question (§7), not
something Glint's Win32 numbers can answer.

### 2.4 Read-ahead: "it answers before you ask"

Two distinct mechanisms, both **[code]**:

- **Keyboard rest (80 ms).** `crates/glint-views/src/components/read_ahead.rs`:
  when focus rests on a folder for 80 ms, `prefetch_folder` reads it;
  moving the keyboard drops the task and cancels the wait. Holding an arrow
  key down therefore reads nothing on the way through.
- **Pointer rest.** `rest_on_row` / `hover_folder_row`
  (`crates/glint-views/src/components/file_list/press.rs`) start an
  "aware" probe while the pointer rests; the row then says what the folder
  holds (*"10 files · 8.7 MB"*, with a make-up band) via a peek card. The
  exact pointer delay lives in the aware/peek code paths and was not
  pinned down here **[not verified for the ms value]**; the mechanism and
  its cancellation on pointer-move are in code.

Opening a read-ahead folder then only has to draw it **[vendor timing, §4]**.
Cajonera has no read-ahead today: navigation starts a fresh generation-bound
listing (§6.3 of the architecture), which is correct but always cold.
This is the single cheapest high-value transfer (§5, §7 prototype 1).

A related vendor claim — *"a click or a key is drawn the moment it is
handled, not at the display's next refresh"* **[docs]** — is backed in code
by immediate `cx.notify()` on press handling, but GPUI's frame semantics
are not Rune's; whether Rune's poll loop (Cajonera drains events with a
4 ms frame budget, architecture §6.2) can promise the same is
**[not verified]** and needs a Pavilion frame-latency measurement (§7).

### 2.5 Search: one box, three engines, honest fallback

**[code]** (`crates/glint-core/src/find/`, `text_search.rs`,
`docs/instant-search.md`):

- **Index first, where it covers.** `find/index.rs` asks the service over a
  named pipe; the service answers which roots it covered and streams hits.
  Roots it did not cover — network shares, FAT/exFAT, junctioned folders,
  `.gitignore`-respecting searches — are handed to fd automatically, and
  the status bar says who answered (*"index · 18 found in 7.7 ms"* /
  *"fd · 304 found in 8.09 s"*) **[docs]**.
- **fd translation layer.** `find/fd.rs` turns Glint's query model
  (words, globs, `ext:`/`size:`/`dm:`/`file:`/`folder:` filters) into
  fd argv, including documented quirks: fd's `--size` counts files only
  (so `folder: size:>1kb` is unsatisfiable and answered with nothing),
  full-path terms become regexes because fd globs do not cross `\`.
  External-tool filters are lossy; Glint encodes the losses explicitly.
- **Content search on Enter.** Typing filters names; Enter adds ripgrep's
  JSON output, streamed in batches, each hit file stat'ed once so it is a
  row like any other, with matched lines under it **[code][docs]**.
  Document text (PDF/Office/OpenDocument/EPUB) is extracted by Glint's own
  worker *processes* (≤4 at a time, 1 GB / 30 s per document, ≤256 MB
  session cache, nothing written to disk); picture OCR uses Windows'
  built-in OCR **[docs]**.
- **Close matches.** When the index finds nothing, it retries with bounded
  typos (one edit from 4 letters, two from 8, transposition = one edit,
  first letter preserved) and labels the results *fuzzy* **[docs]**.
  fd has no such pass **[docs]**.

Cajonera today **[docs]**: §6 specifies on-demand filename search only —
current-directory filter while typing, recursive `ignore`/`walkdir` walk
on Enter/subfolders, 10,000-result cap with a visible banner, hidden rules,
no index. Content search is explicitly later (`docs/architecture.md`
§8.2 plans `grep-searcher` + `regex` in-process; `docs/features.md` §13
lists content search out of v1 and in the later list). Glint validates the
*shape* (typed-name filter → Enter deepens to contents, streamed, capped,
engine named in the status bar) while showing that delegating name search
to an external binary costs a translation layer with edge-case losses.

### 2.6 Instant search service (`glint-index`): the part not to copy

**[code][docs]** (`crates/glint-index/`, `docs/instant-search.md`) — an
opt-in, elevated Windows service, off by default:

- Reads each fixed NTFS volume's **Master File Table** raw, in 8 MB
  sequential chunks parsed in parallel; one pass yields every name (hard
  links included), parent folder, size, mtime and attributes. Then follows
  the **USN journal** (polled every 250 ms), re-reading touched file
  records via `FSCTL_GET_NTFS_FILE_RECORD` so creates/renames/moves/
  resizes/deletes converge even if records are seen late or often.
- Memory layout is the Everything trick: 24 bytes per record + 16 per name,
  names interned in one UTF-8 arena (duplicate names share text), lowercase
  copy only for non-ASCII names. Snapshots per volume saved after indexing,
  every 30 minutes if changed, and on stop; restart = load snapshot + short
  journal replay. ReFS volumes are indexed by folder walk + journal
  (untested on a real ReFS volume, by its own docs **[not verified]**).
- Answers over `\\.\pipe\ProtectedPrefix\Administrators\glint-index-v1`:
  only SYSTEM, administrators and accounts that opted in; remote clients
  refused; 32 connections; hard caps on request size, result count
  (500,000), drives per search (64). The service runs as LocalSystem with
  all privileges stripped except three, from `Program Files`, and
  self-updates only to signed, newer builds.
- **Documented exposure:** the index knows every file name/size/date on
  indexed drives *including files the asking account cannot open*, plus
  30 days of rename/move/delete history and growth marks. Glint's own
  security model states this plainly and tells shared-PC users not to
  enable it **[docs]**. That is precisely the failure mode Cajonera's
  §8.3 rejects: *"a stale index is worse than no index"* and maintenance
  against external change, permissions and removals.
- Folder sizes and the disk-usage map are index queries: per-folder totals
  maintained along each changed file's folder chain; maps walk subfolders
  biggest-first and stop descending once an item is too small to draw.
  Marks (next section) are also read in the same MFT pass.

There is no Linux counterpart to copy: ext4/btrfs have no user-readable
equivalent of a raw MFT+USN feed, and Cajonera has no daemon by design.
A Linux "instant everything" would need fanotify + a persistent SQLite
catalog (Spacedrive's model, already assessed in
`docs/research/file-managers.md`) — a different product decision, out of
v1 scope, and listed under *indexed search services* deferred in
`docs/features.md` §13.

### 2.7 Folder sizes and disk-usage map

- **Sizes in the list** **[code]** (`sizes.rs`): index totals when the
  service covers the folder; otherwise the bundled pdu engine runs in a
  worker *copy of Glint.exe* (own-argv worker mode) and returns a JSON
  tree. A bar behind each size shows its share of the biggest folder.
  Archives size from their in-memory entry tree **[docs]**.
- **Disk usage map** **[docs]**: squarified treemap, six levels, 20,000
  biggest items, colored by type / age / *growth* (growth needs the index's
  daily marks — 40 exact snapshots — so it only exists with the service).
  Without the service, pdu measures and the map fills in progressively.

Cajonera today: folder total size exists only as an async computation in
the Properties dialog (`docs/features.md` §4.16); the status bar
explicitly does not compute recursive folder sizes (§2.5). Any adoption
must therefore be a spec change plus a cost decision: a parallel walk of a
large tree is real I/O, and on a laptop it competes with the listing itself.

### 2.8 Preview and Quick Look

**[docs]**, breadth is large: side preview pane (`Alt+P`) and full-size
Quick Look on `Space` that grows out of the item's row/tile, arrow keys
walk the underlying list, `Ctrl+F` searches inside the preview, `Ctrl+G`
goes to a line. Renderers: syntax-highlighted text/code, images (EXIF,
HEIC/AVIF/JPEG XL/RAW via Windows codecs, PSD composites), PDF at screen
resolution with selectable text + OCR fallback, Markdown (formatted, no
fetched web images), JSON/YAML/TOML as trees with jaq filters, hex view,
CSV/TSV/JSONL and Excel/OpenDocument tables (`calamine`), Word/PowerPoint
text extraction, media metadata/waveforms, and Windows' own
`IPreviewHandler`s out-of-process. Heavy readers run in bounded worker
processes (1 GB / 10–30 s) **[docs]**.

Cajonera today (`docs/features.md` §7, implementation *Partial*): F11
docked panel, 220–600 px; image ≤100 MiB, UTF-8 text ≤1 MiB (first 64 KiB
shown, selectable), metadata cards for video/audio/PDF/office/archives.
Rich previews are later (§13). Two conflicts to note: **Space already
means "toggle selection"** in Cajonera (`docs/shortcuts.md`, §3), so
Glint's Space-for-Quick-Look cannot be adopted without a keymap decision;
and Cajonera's design lists "quick-look overlay" as P1/P2 out-of-v1
(`docs/design.md` §12 implementation map). The worker-process limits
pattern, however, is directly applicable when rich previews arrive.

### 2.9 Marks: label, tags, comment "kept in the file"

**[code][docs]** (`docs/marks.md`, `crates/glint-core/src/marks/`,
`tags.rs`): three marks per item — one named-color **label**, free-form
**tags**, free-text **comment** (≤64 KB). Storage is a three-home cascade,
first home that works wins:

1. NTFS/ReFS **named streams** `file:glint.label` (≤256 B),
   `glint.tags` (one per line, ≤4 KB), `glint.comment` — plain text,
   scriptable from PowerShell, dates restored after writing, small marks
   ride inside the MFT record so the index reads them in its first pass.
2. **`.glint-marks`** — a hidden JSON-Lines sidecar in the same folder
   (≤4 MB / 100k lines read; names with `\`, `/`, `..` refused).
3. A **per-PC ledger** when neither is writable.

Marks follow renames/moves/copies made by Windows' file engine, can be
imported/exported to XYplorer's `tag.dat`, and are searchable
(`label:`/`tag:`/`comment:`/`has:`). Glint's own docs flag untested
corners: real XYplorer files, exFAT drives, NAS shares **[docs]**.

Linux equivalent candidates, none identical to ADS:

- **xattr** `user.cajonera.label/tags/comment`: survives rename/move on
  the same filesystem, is the freedesktop/native place (GNOME metadata,
  Dolphin's Baloo tags are indexed, not xattr), but is stripped by many
  copy paths (tar without `--xattrs`, zip, FAT/exFAT sticks, some sync
  tools) and unsupported on some filesystems/shares. Comments up to 64 KB
  fit the usual xattr limits, but per-attribute limits vary.
- **Sidecar file**: travels everywhere a folder copy goes, at the cost
  Cajonera's design already rejects for Finder — `docs/design.md` §11
  *"Avoid: `.DS_Store`-style hidden metadata files"*.
- **App ledger keyed by path/inode**: simplest, but breaks on move between
  machines and duplicates the index problem in miniature (§2.6).

Tags of any kind are out of Cajonera v1 (`docs/features.md` §13) and
appear only in the later list. If adopted later, indexes must respect the
warning Glint documents for its own service: searchable comments leak
content-equivalent information to anyone who can query (§2.6).

### 2.10 Batch rename, basket, undo

- **Batch rename** **[code]** (`batch_rename.rs`, 802 lines): find/replace
  (regex too), pattern tokens `{name} {ext} {n}/{nn}/{nnn} {date} {parent}`
  plus file-derived `{taken} {camera} {artist} {album} {title} {track}
  {label} {tags}`, case transforms, and *by example* (type one new name,
  the rest follow). Execution is **two-phase atomic**: every item is staged
  through a deterministic sibling temporary name, then moved to its final
  name with a no-replace move; swaps, numbered chains and case-only
  renames work, and any failure rolls the whole batch back. The result
  carries inverse pairs as `undo_ops`. Validation is Windows-name
  specific (reserved devices, trailing dot/space…).
- **Basket** **[docs]**: `Ctrl+Shift+B` collects items from any folder
  into a persistent tray; `Alt+B` opens its drawer (thumbnails, sizes,
  remove/clear, batch rename, compare, zip, move/copy here, drag the whole
  basket out). No Cajonera equivalent; the internal clipboard is per-window.
- **Undo** **[docs]**: file operations go through `IFileOperation`, so
  delete/move/copy undo rides Windows' own stacks, layered with Glint's
  inverse operations (`Ctrl+Z` steps back rename, batch rename, marks
  edits, paste-as-file, compress/extract…). Cajonera *specifies* undo
  (`docs/features.md` §4.14, 20-entry session journal) but the
  implementation status marks it **pending** — that gap is independent of
  Glint and worth closing on its own terms before borrowing undo *features*.

### 2.11 Explorer integration, tabs/panes, archives, tools

- **Explorer integration** **[docs]** (`docs/explorer-integration.md`):
  opt-in HKCU shell verbs (*Open in Glint*, `explore` verb as default for
  folders, Win+E reassignment), single-instance handoff by named mutex +
  `WM_COPYDATA` to the running window's hidden message window, and a
  5-second stand-in hidden window so `SHOpenFolderAndSelectItems`
  ("Show in folder") still lands the selection. Cajonera's Linux analogue
  already exists in spec (`docs/architecture.md` §12.1): `.desktop`
  `MimeType=inode/directory`, explicit-consent `xdg-mime default`,
  KDE component chooser respected, "no system-wide changes ever without
  authorization". The *principle* (opt-in only, never hijack silently)
  transfers; every mechanism is Windows-only. Plasma has no Win+E-style
  registration Cajonera should want.
- **Tabs/panes** **[docs]**: each *pane* has its own tab rail (tabs drag
  between panes, to the other half, middle-click opens behind);
  `Ctrl+Shift+D` toggles dual pane. Cajonera's model differs (window tab
  strip; split is per-tab, `docs/features.md` §8) — Glint's pane-tabs are
  a restructure, not an adoption. Named workspaces (saved tabs+panes+
  scroll) exist in both spirits; Cajonera session restore is *Partial*
  (no geometry/preview state yet).
- **Archives as folders** **[docs]**: zip/7z/RAR/cab/tar.* opened by
  reading only the entry list once and keeping the tree in memory;
  read-only inside, zip-slip/bomb defenses, per-file extraction on
  preview/open. Cajonera: out of v1 (§13), first in the later list along
  with batch rename. The read-list-once/serve-from-memory shape is the
  transferable pattern; the format code is not.
- **Assorted** **[docs]**: command palette (`Ctrl+K`, typo-tolerant),
  hop mode (`Alt+J` letters on every target), per-folder view memory
  (columns/sort/grid per folder), folder head with kind chips + filter,
  flat view (whole tree as one list), compare panes/files with sync,
  cleanup finder (developer junk, empty dirs, temp files, big files),
  disk X-Ray checksums, Time Machine from shadow copies + USN journal.
  Of these, Cajonera v1 already has or specifies the *later-list* versions
  of batch rename, content search and tags; compare/cleanup/hop/palette/
  per-folder memory are genuinely new candidate ideas, in that rough
  order of value-for-cost. All Windows-evidence items (signer badges,
  Zone.Identifier origin, in-use-by detection, OneDrive states, Mica
  window) are **[docs]**-only here and platform-bound regardless.

## 3. Feature inventory (grouped)

| Group | Glint feature | Evidence | Present in Cajonera v1 spec? |
| --- | --- | --- | --- |
| Browsing | One-pass listing, natural sort, virtualized rows | [code] | Yes (streamed batches + 2nd metadata pass) |
| Browsing | Read-ahead on pointer/keyboard rest, cancellable | [code] | No |
| Browsing | Per-folder head: counts, kind chips/filter, kind share band | [docs] | No (status bar counts only) |
| Browsing | Per-folder view memory (sort/columns/grid), kind defaults | [docs] | No |
| Browsing | Columns view, Gallery, Recent (Windows Recent Items) | [docs] | No (Gallery/columns later/out) |
| Browsing | Folder sizes in list, relative-size bar | [code] | No — explicitly not in status bar (§2.5) |
| Browsing | Live refresh, freeze order during writes | [docs] | Partial (watcher + re-list; no freeze) |
| Menu/dock | Fact card menu (origin, signer, duplicates, in-use…) | [docs] | No (Properties dialog instead) |
| Menu/dock | Type-to-filter menu incl. submenus; own commands | [docs] | No |
| Menu/dock | Selection in words (lines/pages/duration/inside-files) | [docs] | Partial (count + byte size) |
| Menu/dock | Basket drawer (collect across folders) | [docs] | No |
| Tabs/panes | Per-pane tabs, drag between panes, dual pane | [docs] | Tabs + per-tab split (different model) |
| Tabs/panes | Compare panes/files, sync, named workspaces | [docs] | Partial session; no compare/workspaces |
| Search | Typed filter → Enter deepens (names + contents, one list) | [code] | Partial (filter + recursive names; contents later) |
| Search | fd fallback with engine named in status bar | [code] | Own walker instead |
| Search | Content search via ripgrep; doc text via worker processes | [code][docs] | Later (grep-searcher planned) |
| Search | Filters `ext:/size:/dm:/taken:/camera:/artist:`…, plain-words parsing | [code][docs] | No (substring only) |
| Search | Instant index service (MFT+USN), fuzzy close matches | [code] | **Rejected by spec (§6/§8.3)** |
| Search | Quick search global hotkey over all drives | [docs] | No (needs index for value) |
| Marks | Label/tags/comment in ADS, sidecar, ledger; XYplorer import | [code][docs] | Out of v1 (§13) |
| Space | Disk usage treemap (type/age/growth colors) | [docs] | No |
| Space | Cleanup finder, recent-changes, moved/deleted history | [docs] | No |
| Preview | Quick Look (Space) + pane; hex, tables, office, OCR, jq | [docs] | Partial panel; rich later; Space taken |
| Archives | Browse archives/images as folders, read-only, in-memory tree | [docs] | Out of v1 (§13) |
| Ops | File ops via `IFileOperation`; multi-step undo | [docs] | Own engine; undo spec'd, pending impl |
| Ops | Batch rename (pattern/example, atomic, undoable) | [code] | Out of v1; later list |
| Platform | Explorer verbs, Win+E, single-instance handoff | [docs] | .desktop/mimeapps analogue spec'd |
| Platform | Efficiency-mode probe lanes, caps, 40 ms menu budget | [code][docs] | Pools exist; no probe lane |

## 4. Performance claims and evidence level

Glint's numbers are unusually well-instrumented for a vendor table:
`Glint.exe bench` times the shipping code paths (enumeration vs sort vs
both, name search, typo search, folder sizes) stage by stage
(`crates/glint-core/src/bench.rs` **[code]**); `npm run bench` adds
10-launch startup timing and a synthetic 100k-file window drive-test
(`scripts/bench.mjs` **[code]**); `glint-index bench/search` measures
the service directly **[docs]**. The README table discloses: Intel Core
Ultra 7 265K, NVMe, Windows 11, release build, median of 5 (7 for starts),
**files already in the OS cache** **[vendor]**. Status-bar timings shown
to users come from the same in-app clocks.

| Claim | Source engine | Level |
| --- | --- | --- |
| System32 (5,097) on screen in 12 ms; 100k files in 47 ms; 11 ms if read ahead | One-pass enumeration + draw | [vendor] method disclosed, not reproduced; warm cache |
| Start to window with System32: 231 ms (155 ms of it Windows loading the display driver, on its own thread) | Startup | [vendor]; driver cost is Windows-side **[docs]** |
| `C:\Windows` folder sizes (56 GB) in 0.4 ms; map of all C: in 53 ms | Instant index (0.02–0.05 ms in-service per `docs/instant-search.md`) | [vendor] with index on; without it, pdu measures in seconds (same doc: 4.9 s for `C:\Windows` subfolders) |
| `kernel32.dll` over 3 drives / ~3M names in 7.7 ms; `*.dll` subtree (5,015) in 36 ms | Index | [vendor]; same query via fd over a 219 GB home: 8.09 s **[docs]** |
| Content search `DriverVer` in 81 MB of INF files: 39 ms | ripgrep | [vendor] |
| 1,200-photo grid: open 9.3 ms; thumbnails 71 ms from Windows cache / 242 ms generated (30 on screen) | Shell thumbnail cache | [vendor]; pipeline itself is Windows-only |
| Zip of 50k files lists in 57 ms (47 ms reading the central directory) | Archive entry list | [vendor] |
| Index build: 2.3–2.5 s for 2.9M MFT records; restart 0.25 s; ~168–296 MB RAM for C: | Service | [vendor] measured table in `docs/instant-search.md`; contradicts Cajonera's no-daemon posture regardless |
| `FindFirstFileExW`+LARGE_FETCH 20–35% faster than `read_dir` | Enumeration | [vendor] code comment only |
| pdu 14–30% faster than dust (inherited engine choice) | Sizing | [vendor] |

**Reading for Cajonera:** treat every figure as a *Windows-on-a-fast-desktop,
warm-cache* claim with a reproducible harness, useful as a method template
(Cajonera's `scripts/measure.sh` / `docs/performance.md` already follow
the same disclose-machine-and-method rule) and useless as a Pavilion
prediction. Two claims deserve explicit skepticism beyond the usual
caveats: cold-cache and cold-start behaviour are not in the table at all,
and the mailbox-sized wins (0.4 ms folder sizes, 53 ms full-drive map)
exist only with the elevated index service that Cajonera's spec rejects.

## 5. Mapping to Cajonera: Adopt / Adapt / Avoid / Reject

| Glint idea | Verdict | Rationale | Cajonera doc affected |
| --- | --- | --- | --- |
| Keyboard-rest read-ahead (80 ms, drop-to-cancel) + pointer-rest peek with counts | **Adopt** (pattern) | Cheapest perceived-speed win found; cancellable single-entry prefetch fits generation model; no index, no daemon. Pointer hover must not fight marquee/drag states. | `features.md` §2.6 (loading), §3 (focus); `architecture.md` §6.3 |
| Separate low-priority probe lane with item caps + wait budget (menu-card facts) | **Adopt** (pattern) | Lane separation is toolkit-agnostic; Linux version = dedicated capped pool in `cajonera-core`, ≤200 items, bounded wait (Rune's shared task pool has no priority knob at the pinned rev and Linux has no EcoQoS; OS-level nice would need a safe wrapper dependency Cajonera does not have today — both crates `#![forbid(unsafe_code)]`). Facts themselves are a later menu feature. | `architecture.md` §6.1–6.2 |
| Status bar says elapsed + engine + coverage (*"read 0.3 ms · shown 6.3 ms"*, *"fd · 304 in 8.09 s"*, stopped-at-cap) | **Adopt** | Near-zero cost, aligns with existing honesty rules (cap banner §6, skipped-folder count). Needs the listing/search workers to report timings. | `features.md` §2.5, §6; `architecture.md` §14.2 |
| Worker-side row shaping (one thread-crossing per listing) | **Adopt** (already half-present) | Cajonera batches already shape in core; ensure no per-entry UI-thread work sneaks back when read-ahead lands. | `architecture.md` §5.5, §14.1 |
| Two-phase batch rename: stage via sibling temps, no-replace finals, whole-batch rollback, inverse-pair undo | **Adapt** (later feature) | Algorithm is platform-free; validation and rename-at-what-cost are Linux-specific (`renameat2(RENAME_NOREPLACE)` ladder exists in Strata's model; Cajonera engine has journal/conflicts). Depends on undo landing first. | `features.md` §13 later list, §4.14; `architecture.md` §7 |
| Folder sizes in the list | **Adapt, cautiously** | On-demand cancellable parallel walk (pdu/dua-style), results fill in after first paint, placeholder while unknown, never for huge trees above a budget without asking. **Not** index-backed. Changes an explicit current rule, so it needs a spec decision first. | `features.md` §2.5 (currently "not computed"), §4.16; `architecture.md` §14.1 |
| Content search streamed into the same result list, Enter-triggered, capped | **Adapt** (later) | Shape endorsed by existing plan; engine choice open: in-process `grep-searcher` (already planned, no binary to bundle) vs spawning system `rg`. Glint's fd/rg translation losses argue for the crate unless measurements say otherwise. | `features.md` §6, §13; `architecture.md` §8.2 |
| Name search via external fd | **Avoid** | Cajonera's own `ignore` walker matches spec and avoids filter-translation losses + a bundled binary to pin, update and sandbox. Borrow only the *coverage honesty* (say what was skipped and why). | `features.md` §6; `architecture.md` §8.2 |
| Fuzzy close-match fallback when a name search is empty | **Adapt** (small) | Cheap to add over an in-memory name set for the *filtered current folder*; over a whole recursive walk it needs its own budget. Glint's edit rules (≥4 letters, first letter kept) are a sane starting spec. | `features.md` §6 |
| Quick Look overlay on Space | **Adapt with a different key, later** | Space is taken (toggle selection). Overlay is already P1/P2 in design; if built, reuse §7's caps/debounce/stale-discard rules and the worker-process limits for rich previews. | `features.md` §7, §13; `design.md` §5.19, §12; `shortcuts.md` |
| Disk-usage treemap | **Adapt** (post-v1 tool) | Data source = the on-demand sizing walk with biggest-first pruning (stop descending below draw threshold — Glint index map **[docs]**). Growth coloring needs history the walk doesn't keep; drop it or recompute-vs-mark. Rune treemap is custom-view work. | new `features.md` later item; `design.md` §12 |
| Marks (label/tags/comment) | **Adapt** (post-v1, xattr-first) | Linux home = `user.cajonera.*` xattr; accept/document stripping by copy tools and FAT/exFAT loss rather than shipping a hidden sidecar (design §11 forbids the `.DS_Store` pattern). Search-by-comment is a privacy decision, not a default. | `features.md` §13 later list; `design.md` §11 |
| Basket (cross-folder collection drawer) | **Adapt** (low priority) | Useful with batch rename/compare; strictly after undo. State must survive navigation but not masquerade as clipboard. | `features.md` §4 later |
| Per-folder view memory; folder head kind-chips; flat view | **Adapt** (later, cheap-ish) | Head chips = filter over existing listing model. Per-folder memory needs a bounded store (Glint keeps it untracked here **[not verified]** for growth). Fallbacks must not resurrect paths that no longer exist. | `features.md` §2.1–2.3; `architecture.md` §11.3 |
| Instant-search service (raw MFT/USN, elevated, snapshots) | **Reject for v1** | Directly contradicts §6 "no permanent index", §8.3 rationale, §10.7 daemon avoidance; documented cross-account name/history exposure; no Linux raw-FS feed to copy. Revisit only as a deliberate post-v1 product decision (and then Spacedrive-style catalog, reviewed fresh). | `features.md` §6, §13; `architecture.md` §8.3, §12 |
| Bundling pinned rg/fd binaries | **Avoid** | Supply-chain + update + per-arch packaging burden on Linux; Arch packaging prefers system deps or crates. Glint's pinning discipline is the minimum bar, not a reason to start. | `architecture.md` §12.1; `packaging/arch/PKGBUILD` |
| ADS streams as the marks home (literal) | **Reject literal; see xattr row** | NTFS-only semantics (dates move on write, FAT has none). The *cascade with documented fallbacks* is the lesson, not the stream. | `docs`/marks design if adopted |
| Self-updating elevated service; auto-installing side tools | **Avoid** | Explicit-confirmation posture (`architecture.md` §12.1 default-FM rule) and no updaters in spec. One-click tool installs would need their own trust story. | `architecture.md` §12 |
| Win+E / explore-verb hijack; menu-entry registration by installer | **Reject mechanisms; keep principle** | Opt-in-only is already Cajonera law for `inode/directory`. Plasma-side equivalents (global shortcuts, service menus) are invasive and KDE-version-specific; verify on target before any of it. | `architecture.md` §12.1; `design.md` §10.6 |
| `IFileOperation`, shell thumbnails/previews, OLE, `WM_COPYDATA`, Mica/taskbar, Windows OCR/codecs | **Reject** | Windows-only by construction; Cajonera has its own ops engine, thumbnail pipeline (§9) and Rune previews. | `architecture.md` §7, §9, §12.2 |
| GPUI views/kit code (195k lines), vendored GPUI patches | **Reject** | Wrong toolkit; Cajonera pins one Rune rev (§16). Reuse is algorithmic, MIT-attributed, reimplemented in `cajonera-core` modules. | `architecture.md` §2, §16 |

Net: **adopt two patterns now** (read-ahead, probe lane + honest status),
**adapt four later features** (batch rename after undo, on-demand folder
sizes, content search, disk-usage map), keep the index/daemon and all
Windows mechanisms out. §5.1 below records how each of these fares on
Rune/Linux specifically, against the pinned Rune revision.

### 5.1 Applicability to Cajonera on Rune/Linux (verified 2026-12-18)

This subsection is the durable Rune/Linux verdict behind §5. It was
checked against Cajonera's real code and the pinned Rune revision
`45c195d24a0bd86f388a9f17d3a4446b45262c8f` (`Cargo.toml`
[workspace.dependencies]; same rev in every `[patch.crates-io]` entry
and in `crates/cajonera/Cargo.toml` for `rune-kit`).

**Verdict in one sentence: yes, Glint's patterns transfer to
Cajonera on Rune/Linux; its code and its numbers do not.** §5's
"Adopt" rows mean *adopt the pattern*; the implementation below is
adapted to Rune and Linux in every case. Today only the primitives
exist — **no Glint pattern is implemented yet** (no read-ahead, no
probe lane, no honest elapsed/engine status reporting, no batch
rename, no folder-size column). §2 describes Glint; this subsection
records what survives the port and what does not.

| Glint pattern | On Rune/Linux | Evidence and adaptation |
| --- | --- | --- |
| Read-ahead on keyboard/pointer rest (§2.4) | **Transfers, adapted** — prototype candidate 1 | Pinned Rune ships `Latest<T>` (debounce + sequence discard) and `task::spawn_after` (`crates/rune-core/src/latest.rs:105`, `task.rs:176`); Cajonera already wakes itself with `tx.wake_after` in poll (`crates/cajonera/src/poll.rs:59`, drain budget 4 ms) and cancels stale work with `TaskGuard` + generation in core (`crates/cajonera-core/src/fs/cancel.rs`, `core/listing.rs`). Missing: rest/hover tracking outside a drag (today `hovered` exists only as drag state, `crates/cajonera/src/views/files/mod.rs` `DragState`) and a single-entry cache invalidated by watcher events (`UiEvent::DirChanged` already exists in `crates/cajonera-core/src/events.rs`). Linux cost per folder is `read_dir` + `symlink_metadata` per entry: cheap warm on ext4/btrfs, expensive cold or on network storage — mitigated because v1 has no remote locations. |
| Separate probing lane with caps + wait budget (§2.2) | **Transfers, adapted** | Cajonera already runs its own bounded core pools (listing 2–4 threads, thumbnails 1–3; `crates/cajonera-core/src/core/mod.rs:74-75`). Rune's shared task pool exposes no priority knob at the pinned rev and Linux has no EcoQoS, so the safe equivalent is an own bounded pool in `cajonera-core` with item caps and timeouts — **not** a "nice'd pool" (see the corrected §5 rationale). |
| Honest status bar: elapsed + answering engine (§2.3, §2.5) | **Transfers, adapted (minor)** | Today `StatusView` (`crates/cajonera/src/views/status.rs:42`) has no elapsed/engine fields, and `UiEvent::ListingDone` / `SearchDone` (`events.rs:393,422`) carry no timing — only `OpOutcome.elapsed` exists (`events.rs:201`). The fix is small: add timing fields to the events and the view. The delivery wiring already exists (`AppSpec::poll` in `poll.rs`). |
| Two-phase batch rename (§2.10) | **Transfers, adapted (post-v1)** | The staging/rollback algorithm is portable. Blocker: undo is specified but not implemented (`docs/features.md` §4.14), and core has no `renameat2(RENAME_NOREPLACE)` today (the syscall appears only in research docs, e.g. `docs/research/strata-deep-dive.md`). Needs a syscall prototype before any adoption. |
| Folder sizes in the list; disk-usage map (§2.7) | **Transfers only with a spec change** | Only as on-demand, cancellable walks that never block first paint. Today a sequential `count_tree` exists for Properties (`crates/cajonera-core/src/fsops/mod.rs:697`; `docs/features.md` §4.16); a list column needs a bounded parallel walk and contradicts §2.5 ("folder sizes are not computed recursively for the status bar", `features.md:231`). The treemap has no widget in the Rune implementation map (`docs/design.md` §12) — it would be a custom canvas view, at higher cost. |
| Immediate draw "on press" (§2.4) | **Does not transfer** | GPUI semantics are not Rune's: Cajonera drains events under a 4 ms frame budget (`poll.rs` `DRAIN_BUDGET`), and Wayland/KWin commits per frame. Whether CSD behaves on the target Wayland session is still unverified there. No "drawn when handled" promise can be made (§7 prototype 6 measures it). |
| Persistent index / elevated service (§2.6) | **Does not transfer** | Rejected by spec: `docs/features.md` §6 ("No permanent index. No background daemon"), `docs/architecture.md` §8.3, `docs/design.md` §10.7. There is no Linux raw-MFT/USN equivalent to copy. |
| Bundled `fd`/`rg` binaries (§2.5) | **Does not transfer** | Cajonera's own `ignore` walker matches spec; bundling pinned binaries adds supply-chain and per-arch packaging burden (see §5). Content search, when it lands, is planned in-process (`architecture.md` §8.2). |
| NTFS ADS as the marks home, literal (§2.9) | **Does not transfer** | Linux precedent in Cajonera is already `user.*` xattr on copy (`copy_xattrs`, `crates/cajonera-core/src/fsops/copy.rs:504`). |
| `Space` for Quick Look (§2.8) | **Does not transfer** | `Space` already means "toggle selection" (`docs/shortcuts.md`, `features.md` §3). Any future overlay needs a different key and its own spec decision (§5 Quick Look row). |

**Real vs specified (do not conflate).** In Cajonera code today:
`task::spawn_reply`/`Reply` (e.g. `crates/cajonera/src/startup.rs:85`,
`preview.rs:110`), `AppSpec::poll` with `tx.wake_after`
(`crates/cajonera/src/main.rs:23`, `poll.rs`), `TaskGuard` +
generation in core, `virtual_rows_version` +
`virtual_rows_append_only` (`views/files/{details,list,grid}.rs`),
and the `rune-kit` `Table`. In the pinned Rune revision but **not
used anywhere in Cajonera code**: `Latest<T>`, `task::spawn_after`,
`task::serve` (`task.rs:192`), `Tracked<T>` and `Live<T>`
(`tracked.rs:89`, `live.rs:190`) — `Latest` + `spawn_after` are
the natural vehicle for read-ahead debounce/cancellation. Those same
APIs appear in `docs/design.md` §12 as available building blocks;
that map grounds capability, it is not a usage claim.

**Principal risk.** The Linux cost of speculative walks competing
with first paint, cold, on the Pavilion. A warm ext4/btrfs folder is
cheap to read ahead; a cold one is not, and folder-size walks are
the expensive case. Hence the ordering below, and the rule that
sizes never block.

**Recommended prototype order** (details in §7):

1. Read-ahead (§7.1): rest tracking + `Latest`/`spawn_after`
   debounce + single-entry cache invalidated on `DirChanged`.
2. Honest status bar timing (§5): small, lands alongside read-ahead;
   proves the event-field + `StatusView` change.
3. Separate bounded probe lane in core backing both, with caps/timeout.
4. Metadata-pass cost measurement (§7.2) to size the cold read-ahead
   cost before any tuning.
5. Input-to-paint latency (§7.6) before promising anything about
   immediate draw.
6. Post-v1 only: `renameat2(RENAME_NOREPLACE)` syscall prototype
   before batch rename; folder-size list column only after a §2.5
   spec amendment, never blocking first paint.

**Open questions.** Hover/rest tracking outside drags (new state;
today hover exists only during drag); single-entry cache shape and
watcher invalidation granularity; CSD verification on the target
Wayland/KWin session; the `renameat2` prototype (which safe syscall
wrapper, fallback ladder); and every timing above on the Pavilion
per `docs/performance.md` — Glint's figures are Windows vendor
numbers (§4), not predictions.

## 6. Risks

- **Scope gravity.** Glint is 0.23.0 and still absorbing whole product
  areas (archives, compare, cleanup, time machine). Copying its *feature
  list* into Cajonera's later list wholesale would break the bounded-v1
  discipline in `docs/features.md` §13; §5 above is deliberately short.
- **Performance transference.** All headline numbers are warm-cache,
  high-end-desktop, Windows-with-NTFS. Pavilion reality (cold page cache,
  Iris Xe frame costs, 2P+8E hybrid scheduling without EcoQoS) can invert
  the ranking of techniques — e.g. read-ahead helps more, folder-size
  walks hurt more. Every adopted pattern needs its §7 prototype measured
  there, via `scripts/measure.sh --check` discipline.
- **Index-shaped answers.** Folder sizes, growth maps, instant global
  search and searchable comments all become *easy* once a daemon index
  exists — and each quietly imports staleness, cross-account disclosure
  and a maintenance obligation. Glint documents the disclosure honestly
  (§2.6); Cajonera's spec pre-rejects the trade (§8.3). Do not let
  "just sizes" smuggle the daemon in.
- **Hidden metadata files.** The `.glint-marks` sidecar is well-built
  (caps, name validation, write-whole) and still conflicts with
  `docs/design.md` §11's Finder row. If marks ever ship, the sidecar
  needs an explicit design exception, not a quiet adoption.
- **Keybinding collision.** Space-for-Quick-Look is beloved on macOS/
  Windows and taken in Cajonera for toggle-selection
  (`docs/shortcuts.md`). Changing it is a spec decision with a11y
  consequences (design §11 Finder row already balances this).
- **External-binary drift.** Glint works around fd's filter semantics in
  code (§2.5); a Cajonera dependency on system `rg`/`fd` would inherit
  version variance across Arch/KDE installs instead.
- **Doc lag at the source.** Glint's `docs/features.md` describes 0.17
  while the binary is 0.23.0; two of its own surfaces (ReFS indexing,
  XYplorer import) are marked untried. Treat Glint docs as vendor
  statements to spot-check in code — as was done here — not as ground
  truth for the row above them in any comparison table.

## 7. Open questions and cheap Pavilion prototypes

All measurements on the Pavilion (Arch + KDE Plasma + Wayland), recorded
with machine/build/method per `docs/performance.md`. None has been run
yet; listed in suggested order.

1. **Read-ahead prototype.** 80 ms keyboard-rest (and a pointer-rest
   variant) prefetch into a single-entry cancellable cache keyed by
   generation; invalidate on watcher events for that path. Measure:
   Enter-to-first-row on a 100k-entry fixture, cold vs warm, with/without
   prefetch; watch for wasted reads while arrow-key scrolling. Cost: days.
2. **Metadata-pass cost.** On the same fixture, time name-first batches
   vs the parallel `symlink_metadata` pass vs a batched `statx` variant;
   find where the 1k/10k/100k knees are. Decides whether any "one-pass"
   Linux restructuring is worth it. Cost: a core micro-benchmark.
3. **On-demand folder sizes.** Prototype the §4.16 Properties walker as a
   list-column filler (rayon parallel walk, same-dir sizes only first,
   then recursive totals), with a time/entry budget and cancellation.
   Measure I/O interference: listing latency and frame times *while* a
   1M-file tree is being sized nearby. Decides the §2.5 spec question.
4. **Content-search engine A/B.** Time system `rg --json` (if present)
   vs a `grep-searcher` prototype over a 50k-file fixture tree: first
   hit, streaming rate, cancellation latency, CPU on the E-cores.
   Decides §8.2's later-feature engine before any bundling question.
5. **Marks travel test.** Write `user.cajonera.*` xattrs on ext4, then
   move/copy via `mv`, `cp -a`, `rsync -a`, tar, zip, and to a FAT
   stick; record what survives. Decides xattr-only vs xattr+ledger, and
   quantifies the "kept in the file" promise on Linux. Cost: an afternoon.
6. **Input-to-paint latency.** With Rune traces on the Pavilion, measure
   keypress/click → presented frame for selection changes in a 100k
   listing, vs Glint's "drawn when handled" claim. Decides whether the
   4 ms poll budget needs an immediate-invalidation path. Cost: tracing
   only, no code.
7. **Quick Look spike (only if §5's key question is settled).** Overlay
   reusing the §7 preview builders, arrows walking the hidden list, Esc
   restoring focus exactly. Measure focus-trap/a11y cost in Rune at the
   pinned rev before committing to a binding change.

Open product questions for the author: Is a folder-size column worth a
spec amendment to §2.5, given its I/O cost on the target? Do tags/marks
belong before or after archive browsing in the later list? Is there any
post-v1 appetite for an opt-in index service, knowing §8.3's rationale —
and if so, under what disclosure rules?

## 8. Method and sources

Primary read of Glint at commit `5a1bf17`: `README.md`,
`docs/features.md`, `docs/instant-search.md`, `docs/marks.md`,
`docs/explorer-integration.md`, `docs/architecture/threads.md`,
`docs/architecture/ui.md`, `docs/gpui/VENDOR.md`, `Cargo.toml`,
`package.json`; code in `crates/glint-win/src/files/scan.rs`,
`crates/glint-core/src/fsx/{win,listing}.rs`, `sizes.rs`,
`find/{fd,index}.rs`, `text_search.rs`, `batch_rename.rs`,
`tags.rs`, `crates/glint-index/src/` (layout), `bench.rs`,
`scripts/bench.mjs`, `crates/glint-views/src/components/read_ahead.rs`
and `file_list/press.rs`, `crates/glint-core/src/aware/pool.rs`.
No Glint code was built or run on this machine; no benchmark was
reproduced. Cajonera state was read from `docs/features.md` (including
its 2026-12-12 implementation-status table), `docs/architecture.md`,
`docs/design.md` §10–§12, `docs/performance.md`, and
`crates/cajonera-core/src/fs/`. Engram was consulted per project
instructions: an explicit `project=cajonera` search returned "unknown
project" (the store has no such project), and an auto-detected search
found no prior Glint memory. After §5.1 was written, a handoff summary
of the verdict was saved to Engram (project auto-detected from this
repo's git remote). Website <https://glint.rafd.tech/> was not separately
scraped; its claims duplicate the README **[vendor]**.

Glint is MIT: any future algorithm-level reuse in Cajonera must carry
attribution to Shadi Sadi / the Glint contributors. This note itself
modifies no Cajonera behaviour; adoption of any §5 row requires its own
spec change in the documents listed there.
