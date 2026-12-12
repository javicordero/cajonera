# QA review - core fs listing/sort and search

**Scope:** `crates/cajonera-core/src/fs/**` (W1) and `crates/cajonera-core/src/search/**` (W5).
**Checked against:** `docs/architecture.md` §3.1, §4.2, §6.2, §8, §14; `docs/features.md` §2.2, §2.3, §2.6, §6; `docs/research/rust-crates.md` §4, §8.
**Mode:** read-only review. No source file was modified.

## Verdict

**Approve with changes.** No blockers. The code is well structured, panic-free on untrusted input and genuinely test-driven. One major functional bug (recursive search silently skips everything under `/run`, which is where udisks2 mounts removable media) and a set of minors around cancellation-aware sending, ignored sort options, discarded metadata errors and per-keystroke allocations.

## Evidence

- `cargo test -p cajonera-core search::` -> 23 passed, 0 failed.
- `fs` is not declared in `lib.rs` at review time, so its tests do not run in the crate. Sources were copied to a temporary crate (outside the repo) wired with `model`/`ids`/`events`: 25 passed, 0 failed. Unix-only tests (permission denied, broken symlinks) were skipped on this Windows host and must be verified in Linux CI.
- `cargo clippy -p cajonera-core --all-targets`: no warnings in `search`. With `fs` wired in the temp crate: one warning (`fs/metadata.rs:34`).

## Findings

| # | Severity | Location | Problem | Suggested fix |
|---|---|---|---|---|
| F1 | **major** | `search/walk.rs:427-431` | `is_skipped_dir` prunes every path under `/run`, but udisks2 mounts removable media at `/run/media/<user>/<device>` and user runtime mounts live under `/run/user/<uid>`. A recursive search rooted at a USB stick (a first-class location in the sidebar) returns **zero** results because all descendants are filtered out. | Prune by mount type, not prefix: skip `/run` only when it is the tmpfs itself, or exempt `/run/media` and `/run/user`. Add a test with a root under a fake `/run/media` path. |
| F2 | minor | `search/walk.rs:362-369` | `flush` uses blocking `tx.send`. If the bounded channel is full and the receiver is alive but not draining, the search thread blocks and `SearchHandle::cancel` cannot stop it. Architecture §6.2 explicitly requires a `send_timeout` loop that checks cancellation for event channels. | Send with `send_timeout` in a loop that checks `job.is_cancelled()`, or `select!` between a cancel signal and the send. Regression test: bounded(1) channel, live receiver, cancel from another thread, assert the worker returns. |
| F3 | minor | `fs/sort.rs:96-111` | `SortSpec.natural` is never read; `name_cmp` always uses natural order. A caller setting `natural: false` silently gets natural order. | Branch in `compare`/`name_cmp`: natural when true, plain case-insensitive byte compare when false. Or remove the field from the shared model and document that name order is always natural (features §2.2). |
| F4 | minor | `fs/metadata.rs:41-47`, `fs/listing.rs:172-190` | Metadata `symlink_metadata` failures are discarded (`Err(_)`) and never reach `ListingOutcome.errors` or any counter. §2.6 requires per-entry permission errors to be collected and shown as a summary. The UI only sees `MetaState::Failed` with no path/error. | Carry a failure count or `EntryError` out of the metadata pass (e.g. add `errors: Vec<EntryError>` to `MetaUpdate`-adjacent outcome or return `Vec<Result<MetaUpdate, EntryError>>`), and surface it in `ListingOutcome`. |
| F5 | minor | `search/filter.rs:51-55` | `filter_entries` allocates an owned `Vec<String>` copy of every display name before ranking. On a 100k-entry listing this is 100k allocations + copies per keystroke, on top of the sort. | Rank directly over entries (`matcher.score(entry.display_name().as_ref())`) or make `rank_matches` accept `Cow<str>`/`&str` items so no intermediate vector is built. |
| F6 | minor | `search/matcher.rs:142,153,196` | For non-ASCII candidates the name is lowercased (and allocated) up to three times per score attempt (exact, prefix, find). Also `find` returns an offset into the lowercased string; Unicode expansion (e.g. `İ` -> `i` + combining dot) can yield a non-char-boundary, and `find_word_boundary` (line 168) then bails out instead of continuing to the next occurrence. No panic, but a missed word-boundary tier and wasted allocation. | Lowercase the candidate once per `score` call and reuse; on a non-boundary offset, continue scanning from the next original char boundary instead of returning `None`. Add a test with `İstanbul`. |
| F7 | minor | `search/walk.rs:366`; test `walk.rs:648-660` | Only each batch is sorted. Batches stream in walk order, so results are **not** globally ranked best-first as the `SearchBatch` doc claims; the ranking test uses 3 hits with the default 256 batch size, so it only exercises the single-batch case. | Either document "ranked within each batch; the UI merges by score" and test a multi-batch case, or buffer a bounded top-k before flushing. |
| F8 | minor | `search/walk.rs:346-357`, `walk.rs:139-151` | If the receiver is closed after a complete walk, the final `flush` failure sets `cancelled = true`, so `SearchDone` reports `Cancelled` instead of `Completed`. `outcome()` also returns `Cancelled` when both `capped` and `cancelled` are set, dropping the "results capped" banner. | Distinguish `receiver_closed` from user cancellation, or only set `cancelled` if the token was cancelled; let `capped` win over `cancelled` in `outcome()`. |
| F9 | minor | `crates/cajonera-core/src/lib.rs:10-17` | `pub mod fs;` is missing, so the whole fs module is unreachable and its tests never run in CI. (May be pending another workstream's wiring, but as reviewed it is dead code.) | Add the declaration and re-export the intended API. |
| F10 | nit | `fs/listing.rs:150-154` | `meta_refs` clones a `PathBuf` for every entry even when `fill_metadata` is false. | Push only when the metadata pass will run. |
| F11 | nit | `fs/metadata.rs:34` | Clippy: unnecessary closure with `bool::then`. | `(kind == EntryKind::File).then_some(metadata.len())`. |
| F12 | nit | `search/walk.rs:419-443` | `is_skipped_dir` is applied to files as well as directories, so a user file named `.Trash`, `.Trash-1000` or `share/Trash` disappears from search results. `is_hidden_name`/`kind_of` also duplicate `fs::entry` helpers. | Apply the skip only to directories (`entry.file_type().is_dir()`), and reuse `fs::entry::{is_hidden_name, kind_of}` or move them to `model`. |
| F13 | nit | `search/walk.rs:346-350` | `summary.hits` is incremented before a successful flush, so it counts found hits, not delivered ones (wrong when the receiver closes). | Increment after `flush` succeeds, or rename to `found` and add `delivered`. |
| F14 | nit | `fs/sort.rs:24-60` | Natural compare folds only ASCII case; non-ASCII names order by raw bytes ("ärger" sorts after "Zebra", "Ä" before "ä" only by byte value), while §2.2 says case-insensitive. It is documented as locale-neutral in code. | Document the ASCII-only fold explicitly, or add a Unicode-aware fold for valid UTF-8 names while keeping the lossless byte path for invalid ones. |

## Missing tests

fs:
- Sink returns `false` on the first entry batch: `outcome.cancelled == true` and no `Metadata` event is emitted.
- `fill_metadata = false`: no `Metadata` events and `stats.bytes == 0`.
- Metadata failure is recorded (delete a file between the entry pass and the metadata pass, or point at a path that vanishes) - currently only asserts `MetaState::Failed` for `fill_metadata` directly.
- Non-UTF-8 name round-trips unchanged (unix, `OsStr::from_bytes`).
- `sort_order` with `natural: false` (currently fails) and stability with equal keys under `reverse`.
- `sort_order_checked` returns `None` after `supersede` (generation change), not only after `cancel`.
- `TaskGuard`: `begin` after `cancel` stays cancelled.

search:
- Cancellation while `flush` is blocked on a full bounded channel with the receiver still alive (F2).
- Multi-batch ranking (batch_size 1-2, mixed-quality names) to pin the documented ordering (F7).
- `max_results` smaller than `batch_size`, and `max_results` exactly equal to the number of matches (capped flag semantics).
- Root is a file: matching, hidden flag, include/exclude.
- Exclude glob prunes a whole directory subtree.
- Symlinked root directory (unix): pin whether it is walked or not.
- `SearchSummary::outcome` for Completed/Cancelled/Failed/capped combinations (F8).
- Hidden directory with non-hidden children while `show_hidden = false`: children must not appear.
- `.ignore` file honored when `respect_gitignore = true`.
- `filter_entries` with a non-UTF-8 display name does not panic; equal-score ties keep input order.
- `NameMatcher` with `İ` expansion: no panic, and documents the expected tier (F6).

## Positives

- **fs:** name-first streaming then a parallel metadata pass; `OsString` end to end with lossy display only; `symlink_metadata` everywhere (symlinks never followed); per-entry errors do not abort the listing; generation + cancellation plumbed through listing, sort and metadata; sort is pure/stable with pending metadata last; no `unsafe`, no `unwrap`/`expect` in production paths; tests cover batching bounds, cancellation, hidden rules, Unicode names and (unix) permission errors and broken symlinks.
- **search:** tiered matcher with an allocation-free ASCII fast path, smart case and Unicode tests; walker never follows symlinks, is gitignore-opt-in, prunes trash/pseudo filesystems (the `/run` rule is over-broad, F1), supports include/exclude globs, caps exactly at `max_results`, streams batches and checks the cancel token per entry; meaningful tests for cap, batching, gitignore, globs, hidden files, cancellation and (unix) permissions, symlinks and non-UTF-8 names.
- **Architecture:** both modules are Rune-free, use `events.rs`/`model.rs` contracts instead of redefining them, contain no `unsafe`, and stay within their documented responsibilities (`fs` has no copy/move, `search` has no index).
