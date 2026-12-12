# QA review: core `nav`, `session`, `watch`, `config`

Date: 2026-12-11
Reviewer: QA subagent (read-only)
Scope: `crates/cajonera-core/src/nav/**` (W2), `session/**` (W2), `watch/**` (W4),
`config/**` (W7), against `docs/architecture.md` (§4.3, §10, §11),
`docs/features.md` (§1, §2.6, §9, §10) and `docs/research/rust-crates.md` (§5, §13).

## Verdict

**Changes requested.** The nav and session histories are well tested and the config
layer is careful, but two things block approval: `watch` and `config` are not declared in
`lib.rs` (so none of that code or its tests is compiled by the workspace), and the watcher
silently loses debounced event batches when its internal queue is full. The session
restore also accepts split trees deeper than the v1 two-pane invariant.

## Checks run (read-only)

- `cargo test -p cajonera-core` -> 103 passed, 0 failed.
- `cargo test -p cajonera-core nav::` -> 21 passed.
- `cargo test -p cajonera-core session::` -> 26 passed.
- `cargo test -p cajonera-core watch::` / `config::` -> 0 tests run: neither module is
  declared in `lib.rs`, so the 103-test binary contains no watch/config tests.
- `rustfmt --edition 2024 --check` over all 16 nav/session/watch/config files: clean except
  the five `watch` files.
- No source file was modified; this review is the only file written.

## Findings

| # | Severity | Location | Problem | Fix |
|---|----------|----------|---------|-----|
| 1 | High | `crates/cajonera-core/src/lib.rs:10-17` | `watch` and `config` are not declared (`pub mod ...`), so all of W4/W7 is dead code for the compiler and their tests never run. If this is pending concurrent work, it still must land before the wave gate. | Add `pub mod config;` and `pub mod watch;` (owner W0/orchestrator) and keep them in the module list. |
| 2 | Medium | `crates/cajonera-core/src/watch/mod.rs:177-181` | When the bounded debounce queue is full, the handler drops the whole batch with `let _ = try_send(...)`; the comment claims "the consumer will rescan on overflow", but no Overflow/Rescan is ever emitted, so the model silently desynchronizes. | Record the drop (e.g. an `AtomicBool`) and have the worker emit `FsEvent::Rescan`, or make the debounce hand-off lossless while keeping the output channel bounded. |
| 3 | Medium | `crates/cajonera-core/src/watch/mod.rs:481-502` | Backend errors add the path to the polling schedule but never remove it from `self.watched`; `watch_path` early-returns while `watched` contains it (`:407-410`), so the path is never re-watched after an error. | Remove the path from `watched` when a backend error invalidates it (and retry on the next `ReplaceScope`). |
| 4 | Medium | `crates/cajonera-core/src/watch/mod.rs:460-478` | Events are normalized and delivered without re-validating metadata, although architecture §10.2 and research §5 require `metadata()` re-validation (deleted paths are common). `RenameMode::Any` with one path is guessed as `Modified` (`normalize.rs:31-36`). | Stat each path before emitting (missing Created/Modified -> Removed or drop), or document and enforce that the consumer must re-validate. |
| 5 | Medium | `crates/cajonera-core/src/session/snapshot.rs:295-333` | Restore accepts arbitrarily nested split trees and never enforces `MAX_PANES_PER_TAB` (2). A hand-edited/corrupt session yields tabs with 3+ panes, breaking the v1 invariant (and `split_active` then always returns `PaneLimit`). | Validate the restored tree (`pane_count`) and collapse/reject extra panes with a `RestoreIssue`. |
| 6 | Low | `crates/cajonera-core/src/session/store.rs:75` | `FileSessionStore::save` uses plain `fs::write` (non-atomic), contradicting architecture §11.3 / features §9, and duplicates `config::SessionStore`, which is atomic. The `SessionStore` trait's claim that "the config module can substitute its atomic store" is false: `config::SessionStore` does not implement it. | Delete the duplicate store or delegate its save to `config::atomic_write`; implement the trait for the atomic store if the trait stays. |
| 7 | Low | `crates/cajonera-core/src/session/store.rs:85-107` vs `config/mod.rs:99-107` | Two session path resolvers disagree on Windows: `default_session_path` uses `%APPDATA%`, `Paths::session_file` uses `state_dir` (`%LOCALAPPDATA%` on Windows). | Keep one source of truth (`config::Paths`). |
| 8 | Low | `crates/cajonera-core/src/session/snapshot.rs:166` | Restore always calls `sanitize_geometry(..., None)`, so the window is never clamped to the visible screen as features §9 / architecture §11.3 require; the UI must re-sanitize. With a screen, negative `x`/`y` (monitor left of primary) are forced to 0. | Accept the screen size in restore (or document that the UI must call `sanitize_geometry` again) and clamp against the monitor union. |
| 9 | Low | `crates/cajonera-core/src/watch/mod.rs:286-290` | Control commands use a blocking `send` from the caller (UI) thread on a bounded channel; a slow watcher (e.g. `debouncer.watch` on a network mount) can stall the UI. | Use `try_send` with a typed "busy" error, or reserve capacity for control commands. |
| 10 | Low | `crates/cajonera-core/src/watch/mod.rs:278-283` | `shutdown` cancels the caller-supplied `CancelToken` (an `Arc<AtomicBool>` shared by clone); dropping the watcher can cancel unrelated work using the same token. | Own the token inside the watcher, or document that it must be exclusive. |
| 11 | Low | `crates/cajonera-core/src/watch/mod.rs:407-410`, `filter.rs:103-142` | Watch paths and suppression roots are never normalized (`..`, trailing separators, relative spellings); containment can silently fail even though Windows case/verbatim prefixes are handled. | Normalize both sides at the API boundary (`nav::normalize_path`). |
| 12 | Low | `crates/cajonera-core/src/watch/*.rs` | `rustfmt --check` fails on all five watch files (long lines, missing trailing newline). `cargo fmt --check` currently ignores them because they are undeclared. | Run `cargo fmt` once they are wired in. |
| 13 | Low | `crates/cajonera-core/src/session/workspace.rs:427-437` | `navigate_active_pane` changes `dir.path` but keeps the old `entries`, `by_path` and `generation`; a stale listing batch for the old generation can still be applied to the new path. | Clear the directory model or supersede the generation here (needs a `GenerationSource`). |
| 14 | Low | `crates/cajonera-core/src/session/snapshot.rs:249-260` | If Home does not exist, `home_outcome` returns a workspace with zero tabs; callers likely assume at least one tab. | Fall back to the filesystem root (or nearest existing dir) and report it. |

## Conformance notes (docs vs code, informational)

- Session debounce: features §9 says 2 s, architecture §11.3 says 500 ms; the code follows
  features (`SESSION_DEBOUNCE = 2 s`). Update the architecture text.
- Session format: architecture §11.1/§11.3 say `session.json`; features §9 says
  `session.toml`; the code writes TOML. Features is followed; fix the architecture text.
- Watcher count: architecture §10.1 says "one notify watcher set per app"; the module is
  documented as one `WatcherService` per pane (`watch/mod.rs:1-8`). Confirm the intended
  scope with the orchestrator.
- Journal path: `config::Paths::journal_dir` returns a directory, while architecture §11.1
  mentions `journal.jsonl`; reconcile with W3 (`fsops::journal`).
- Duplicated vocabulary without conversion helpers: `session::SessionRestoreMode` vs
  `config::SessionRestore`, `config::DefaultView::Icons` vs `model::ViewMode::Grid`,
  `config::SortKey`/`SortDirection` vs `model::SortBy`/`SortSpec`. The UI will have to map
  them; a `From` impl in one place would prevent drift.
- Unknown config keys are preserved on save but never reported, although architecture
  §11.2 says they "warn". `merge_known` (`config/store.rs`) also replaces the whole
  `[keymap.override]` table, so non-string hand-written entries there are lost on save.
- `config::Paths::discover` falls back to relative `.config`/`.local`/`.cache` paths when no
  home can be resolved; writing there would pollute the working directory.

## Missing tests (concrete)

- nav: forward-stack trimming at the limit; `menu()` after going back; snapshot restored on
  Forward; `navigate` to the same path preserving the selection snapshot.
- session: nested split (>2 panes) on restore (would expose finding 5); restore when Home
  is missing; `active_pane` out of range is clamped; split with one invalid side collapses;
  Unicode/CRLF paths through the store; `DebouncedSave::cancel`; schema mismatch through
  `config::SessionStore::load`.
- watch: dropped batch on a full debounce queue; `watched` set after a backend error;
  suppression expiry mid-operation; rename into a guarded root; relative/`..` watch paths;
  shutdown while the output channel is full; polling fallback coalescing.
- config: unknown-key warning; save failure (parent is a file) leaves the old file intact;
  `[keymap.override]` with a non-string value survives save; negative `icon_size`;
  unreadable config file; `atomic_write` with an empty parent path.

## Positives

- nav: clean history semantics (forward truncation, 100-entry limit, selection snapshots
  moved in both directions), pure path helpers, good tests including root/up and pane
  isolation.
- session: snapshot never stores entries; restore recomputes titles and clamps indices;
  typed `RestoreIssue` messages; workspace tab/split/focus logic is correct and tested
  (close keeps the focused pane, move keeps the active tab active).
- watch: notify 9 + notify-debouncer-full 0.8 as researched; bounded channels; refresh
  throttle with injected clock and "Overflow wins"; suppression table is pure and tested;
  polling interval clamped; thread is joined on shutdown and in `Drop`.
- config: features §10 keys and defaults exactly; partial files, wrong types and invalid
  enums fall back with typed issues; unknown sections/keys survive save; atomic write with
  fsync + temp file; corrupt session yields a notice instead of an error; tests use
  tempdirs only.
- No panics or unwraps in production paths of the reviewed modules; no writes to real user
  paths in tests.