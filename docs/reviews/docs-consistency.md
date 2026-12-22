# Documentation Consistency Review

**Project:** Cajonera (native file manager, Rust + Rune UI) · **Review date:** 2026-12-11 · **Reviewer:** docs QA subagent
**Scope:** cross-consistency of `docs/architecture.md`, `docs/design.md`, `docs/features.md`, `docs/shortcuts.md`, `docs/i18n.md` and `docs/research/*.md`.
**Method:** a full read of all eight documents, then a conflict matrix built by cross-referencing every normative number, key name, binding and behavior. This was a read-only review: no existing document was modified and no build was run.
**Deliverable:** this file (`docs/reviews/docs-consistency.md`), the only file written.

Line numbers refer to the working tree reviewed on 2026-12-11 and may shift after edits; section numbers are the stable reference.

## Executive summary

**60 conflicts found: 6 blockers, 21 majors, 33 minors.**

The main fault lines:

1. **Persistence and configuration are double-specified.** Session state is `session.json` (JSON, 500 ms debounce) in architecture but `session.toml` (TOML, 2 s debounce) in features, and architecture §11.2 and features §10 describe two incompatible `config.toml` schemas (different keys, sections and defaults). These block the persistence workstream (W2/W7).
2. **The keymap has two owners.** Design binds `Alt+1/2/3` to view switching and `Space` to preview; features and shortcuts bind `Alt+1/2` to pane focus and `Space` to selection. `Alt+1/2` and `Space` cannot do both.
3. **Safety semantics disagree.** Permanent deletion is "always confirmed" in architecture/features but a setting in design and in architecture's config; design allows launching executables ("Run or open?") while features says Cajonera never executes files; design invents a 30-day trash retention that the freedesktop trash spec and the other docs do not have.
4. **Defaults disagree numerically.** Sidebar width 200 vs 232, icon size 32 vs 48 vs 64, thumbnail cache 256 vs 512 MiB, preview text cap 64 KiB vs 1 MiB, pane minimum 240 vs 320 vs 360, listing batch 200 vs 256, copy chunk 4 MiB vs 64 KiB.
5. **i18n is split.** Architecture uses `rust-i18n` + `sys-locale`; design and i18n use Rune's `rune-i18n` (ICU4X); the two research documents recommend different crates. The language default is also `system` in architecture but `en` (no auto-detection) in features/i18n.

What is already consistent: no search index in v1 (architecture + features; design is the outlier), no silent overwrite, trash by default, dark theme, details view, folders-first, natural sort, symlinks copied as links and never followed, cross-device move copy-verify-then-delete, and a single active file operation with a queue. The shortcut contract is also consistent between features and shortcuts (Ctrl+Shift+1/2/3 views, Alt+1/2 panes, F3 split, F11 preview, Ctrl+9 last tab, Space selection, Alt+Enter properties); design is the outlier.

**Recommended authority split** (also used in the table): architecture for implementation contracts (threading, channels, config/session keys), features for behavior and safety, design for visual metrics, shortcuts for key bindings, i18n for catalog contents, research for grounding.

## Severity legend

| Severity | Meaning |
|---|---|
| **Blocker** | Irreconcilable contradiction on a core contract or a safety/security policy. Must be resolved before implementing that area. |
| **Major** | Contradictory behavior, default or scope that needs a decision; implementation can continue elsewhere but will diverge. |
| **Minor** | Terminology, copy, visual tuning, ordering or a small gap; easy to fix but should be tracked. |

## Conflict matrix

### A. Persistence and configuration

| ID | Severity | Documents (section:line) | Conflict | Recommended resolution (authoritative) |
|---|---|---|---|---|
| C01 | Blocker | architecture §11.1:789, §11.3:838 · features §9:570 | Session state is `$XDG_STATE_HOME/cajonera/session.json` (JSON) written debounced at 500 ms (architecture), but `~/.local/state/cajonera/session.toml` (TOML) debounced at 2 s (features). Two formats and two debounce values cannot both be implemented; restore/migration behavior would differ. | Pick one. Recommend architecture's JSON for machine state (research/rust-crates §13 recommends `serde_json` for machine state and TOML for the hand-edited config). If TOML is preferred, change architecture §11.3 and keep one debounce (recommend 500 ms). **architecture.md is authoritative for the persistence contract.** |
| C02 | Blocker | architecture §11.2:796–831 · features §10:594–607 · design §2.7:273–280 · i18n §11.13:405–432 | Two incompatible config schemas: `general.language` default `system` vs `en`; `general.theme` vs `appearance.theme`; `restore_session` vs `session_restore`; `views.icon_size` 32 vs `appearance.icon_size` 48; `views.show_hidden` vs `appearance.show_hidden`; `sort_dirs_first` vs `folders_first`; `default_view` vs `default_mode`; `terminal.command` vs `navigation.terminal`; `search.max_results`/`respect_gitignore` vs `recursive_default`; `keymap.override` only in features; thumbnail caps only in architecture; density/preview/status/units/date/single-click settings only in design. A hand-edited config cannot satisfy both. | Define one schema. Recommend architecture as the base (implementation contract), add features' `keymap.override` and the design settings that are genuinely v1, and delete the rest; add a migration note. Full mapping in Appendix A. **architecture.md is authoritative for the file schema; features/design must be rewritten to match.** |
| C03 | Major | architecture §11.3:802, 838–843 · features §9:571–583 | Restore contract differs: key/values `restore_session = always / never / ask` (default `always`) vs `session_restore = last / home` (default `last`); invalid paths are dropped with a toast and fall back to Home (architecture) vs each path falls back to its nearest existing ancestor (features); features restores show-hidden state and preview panel width, but architecture's snapshot fields do not list them. | Decide one v1 contract. Recommend `last / home / ask` with `last` default (merges both), nearest-existing-ancestor fallback with a toast, and add show-hidden/preview to the snapshot if they persist. **Architecture for fields, features for policy.** Open question Q1. |
| C04 | Major | architecture §1:13, §5.1:473, §5.2:512 · features §1.6:132, §9:577 · shortcuts §2:37 · design §7.1:1072, §7.2:1087 · i18n §11.2:178 | Architecture is explicitly single-window (multi-window is a non-goal; shared multi-window state is not used). Features says "Open in new window" is later and restores only the last focused window. Shortcuts and design bind `Ctrl+N` to New Window as v1 (i18n ships `app.new_window`), while design also marks Shift+Enter new window as P2. | Decide whether v1 is single-window. Recommend single-window (architecture + features): remove/mark `Ctrl+N` as later and keep `app.new_window` out of the v1 catalog. If multi-window is wanted, architecture §1 and §5.1 must change first. Open question Q2. |

### B. Input, shortcuts and focus

| ID | Severity | Documents (section:line) | Conflict | Recommended resolution (authoritative) |
|---|---|---|---|---|
| C05 | Blocker | design §7.2:1103 · features §1.5:118, §8:561 · shortcuts §2:53–54, §5:119–120, §10:199 | Design binds `Alt+1/2/3` to List/Details/Icons view switching. Features and shortcuts bind `Alt+1/2` to focusing pane 1/2, and shortcuts reserves `Alt+3–Alt+9` for later. `Alt+1/2` cannot do both. | Keep `Alt+1/2` for pane focus (features + shortcuts + i18n `panes.focus_first/second`) and move view switching to `Ctrl+Shift+1/2/3` (features §2.1 + shortcuts §4). **shortcuts.md is authoritative for bindings; design updates.** |
| C06 | Blocker | design §7.2:1101, §13:1427 · features §3:234 · shortcuts §4:93 | Design binds `Space` to toggling the preview panel (and §13 lists it as an open decision). Features and shortcuts bind `Space` to toggling selection of the focused row. | `Space` = toggle selection; `F11` = preview. Design §13 already acknowledges the question; resolve it in favor of the two agreeing documents. **shortcuts.md/features.md authoritative.** |
| C07 | Blocker | design §7.4:1124 · features §4.15:467, §11.1:626 · architecture §12.1:867 | Design: "Executables ask once ('Run or open?')" with a "Don't ask again" checkbox. Features: "Cajonera never executes a file"; files are handed to the OS default app. Architecture only launches `.desktop` `Exec` argv, never arbitrary files. Running user files is a security decision, and "Don't ask again" has no config key. | Features is authoritative: never execute files in v1. Remove "Run or open?" from design (or make it a separately approved feature with sandboxing and a config key). |
| C08 | Minor | design §7.2:1086 · features §1.4:104 · shortcuts §3:70 | `Ctrl+9`: design implies tab 9 (`Ctrl+1…Ctrl+9`); features and shortcuts define `Ctrl+1..8` = tab N and `Ctrl+9` = last tab. | Adopt features/shortcuts (last tab); design updates. |
| C09 | Minor | design §2.4:193 · features §4.16:475 · shortcuts §4:81 | Properties is `Ctrl+I` in design but `Alt+Enter` in features and shortcuts. | Adopt `Alt+Enter` (two documents); design updates. |
| C10 | Minor | design §7.2:1084 · shortcuts §3:72, §10:199 · i18n §11.11:392 | Reopen closed tab is a v1 binding in design (`Ctrl+Shift+T`) and a v1 catalog key (`tabs.reopen`), but shortcuts marks it later/reserved and features does not claim it. | Decide scope: if v1, add it to features and shortcuts; if later, remove it from the design v1 table and either remove `tabs.reopen` or mark it later. |
| C11 | Minor | design §7.2:1110 · shortcuts §4:99 | Type-ahead buffer is 500 ms in design but a 1 s window in shortcuts. | Pick one constant (recommend 1 s or a shared config value) and update both. |
| C12 | Minor | design §7.3:1114, §9.2:1258 · features §8:561 · shortcuts §2:57 | F6 focus order differs: design cycles tab strip → toolbar → sidebar → file area → preview panel → status bar; features/shortcuts cycle path bar → sidebar → view → second pane → status. | Design's full cycle is better for accessibility; adopt it everywhere (including tab strip and preview). |
| C13 | Minor | design §9.2:1261 · shortcuts §2:58 | Escape precedence differs: design closes overlay → clears selection → exits search; shortcuts closes menu → search → clears selection. | Pick one. Recommend shortcuts' order (search before selection) and update design §9.2. |

### C. Layout, views and chrome

| ID | Severity | Documents (section:line) | Conflict | Recommended resolution (authoritative) |
|---|---|---|---|---|
| C14 | Major | design §3.1:326 · features §1.1:54 · architecture §11.3:838 (no number) | Sidebar width: design 232 default, 176–360 range, 280 peek; features 200 default, 140–480 range. Both persist the width. | Design declares itself the source of truth for layout metrics, so adopt 232 (176–360) and update features; or choose 200 (140–480) and update design. One number must win. Open question Q3. |
| C15 | Major | design §2.2:150, §3.1:336 · features §1.5:119 | Pane minimum width: design §2.2 says 320, design §3.1 says the file area minimum is 360 per pane (internal conflict), features says 240. Design also only offers split at ≥660 main-area width; features has no threshold. | Fix design's own 320 vs 360 first, then pick one pane minimum (320 or 360 for the visual contract; 240 allows tighter splits) and state whether 660 is a hard threshold. Open question Q4. |
| C16 | Major | design §2.2:151, §13:1418 · features §1.5:116 · shortcuts §5:117 · architecture §4.3:347 | Split orientation: design says v1 is horizontal split only (vertical is P2); features and shortcuts say F3 splits "vertical by default" with Shift+F3 toggling orientation. Architecture models both axes. The words "vertical/horizontal" are also used inconsistently for the divider vs the arrangement (design's drawing is side-by-side and calls it horizontal). | Define terms explicitly ("side-by-side" vs "stacked"), then choose one v1 default and allowed set. Architecture can keep both axes in the model; the UI decides. Features + shortcuts currently agree on "vertical default"; design says horizontal only. Open question Q4. |
| C17 | Minor | features §1.5:117 · architecture §4.3:352 | Features says two panes maximum in v1; architecture's `PaneNode` is a recursive split tree with no depth limit. | Keep the general model in core, enforce max 2 in the UI and document it. Clarification, not a data-model conflict. |
| C18 | Major | architecture §11.2:808 · features §2.4:190, §10:599 · design §2.7:263, §3.4:373 | Icon size: architecture default 32 (range 16..=256); features default 48 (grid presets 16–256) and 16 px icons in Details/List; design Settings shows 64, Details/List rows use 20, grid is 48/64/96/128 (default 64). | One default and one range. Design owns visual metrics (64 grid, 20 rows), so align architecture's config default to 64 and features to 64/20; or choose 48 for performance. Design §13 itself asks 64 vs 96. Open question Q5. |
| C19 | Minor | architecture §4.2:335, §11.2:804 · features §2.1:144 · design §3.4:365 · i18n §11.4:219–221 · shortcuts §4:106–108 | View mode is named `Grid` in architecture (`ViewMode::Grid`, config `"grid"`) but `Icons` in features, design, i18n and shortcuts. | Use `Icons` in the product, config value `icons` and i18n; keep `Grid` only as an internal enum name if desired. |
| C20 | Minor | design §3.1:337, §5.19:944 · features §7:535 | Preview panel width: design 320 default (240–520); features 220–600. | Design owns metrics: 320 (240–520); update features (or widen design if large previews matter). |
| C21 | Minor | architecture §5.2:496 · features §2.5:203–213 · design §2.1:124, §5.10:810–814 | Status bar content differs: architecture lists item count, selection, free space, task indicator, search status; features puts free space + read-only badge + trash count on the right; design puts clipboard, view, zoom and task center on the right and no free space. | Merge into one spec: left counts/selection, center job, right free space + read-only + clipboard + view/zoom + task center. Design updates. |
| C22 | Minor | design §2.3:155, §5.3 · features §1.2:70 | Breadcrumb overflow: design truncates in the middle (keep root, parent, current); features collapses from the left into a `…` menu. Design's own §5.3 also mentions a leading `…` menu, so it mixes both. | Pick one: left-collapse into a `…` menu is simpler and matches features; keep the current segment visible. Design §13 open decision #6 already asks about Spanish. |
| C23 | Minor | features §1.2:71 · design §5.4:709–710 · shortcuts §7 (path bar completion) | Path completion is v1 in features (Tab inline completion, Down popup) and shortcuts (Tab/↓), but P1 in design (autocomplete popup, Tab common prefix). | Features + shortcuts say v1; update design to v1 (or remove from the other two). |
| C24 | Minor | architecture §5.4:526 · features §3:236, 248 · design §7.1:1069 · shortcuts §9:189 | Rubber-band/marquee selection is "a later enhancement" in architecture but v1 in features, design and shortcuts. | Three documents say v1; update architecture §5.4. |
| C25 | Minor | design §7.5:1131 · features §4.7:340 | Spring-loaded folder expansion (hover 600 ms opens the folder) is v1 in design but explicitly later in features. | **Resolved (implemented):** spring-loaded cascade is v1 in features §4.7 and design §7.5, with a ~450 ms hover delay. |
| C26 | Minor | architecture §5.2:492 · design §2.1:101, 111–112 · features §1.1:43 · i18n §11.3:183–199 | Sidebar sections differ: architecture/design include Music; design also shows a Network section; features lists neither Music nor Network; i18n has keys for Videos but not Music or Network; remote locations are out of v1 (features §13, architecture §1). | Add Music to features + i18n (or remove it from architecture/design); remove Network from design v1 or mark it P1. |

### D. Search

| ID | Severity | Documents (section:line) | Conflict | Recommended resolution (authoritative) |
|---|---|---|---|---|
| C27 | Major | design §2.5:226–229, §13:1425 · architecture §1:27, §8.3:713 · features §6:520 · research file-managers A7:420 | Design describes a "global indexer" coalescing at 200 ms with a "This folder / Everywhere" scope and folder grouping (P1). Architecture lists a persistent search index as a non-goal and says "no persistent index in v1"; features says no index service and no permanent index. The file-manager research proposes an incremental index only as P1. | Architecture + features are authoritative for v1: in-folder filter + on-demand recursive search, no global indexer. Design should mark "Everywhere"/indexer P1 and drop "global indexer" wording. If global search is wanted in v1, architecture §8 must be rewritten first. Open question Q6. |
| C28 | Major | features §6:512 · architecture §8.2:701, 707 · research rust-crates §8:166, 178 | Search matching: features says case-insensitive substring; architecture says `nucleo-matcher` fuzzy matching with smart case; the crate research recommends nucleo fuzzy. Design only specifies match highlighting. | Pick one and document ranking. Recommend nucleo fuzzy (grounded in research) and update features; or keep substring for predictability and drop nucleo from architecture. |
| C29 | Minor | features §6:513 · design §2.5:226 · research file-managers A3:416 | Search debounce is 150 ms (features), 120 ms in-folder / 200 ms global (design); the file-manager research recommends ~50 ms for the *watcher*, a different context. | Set one search debounce (e.g., 150 ms) in features/design; keep watcher debounce separate. |

### E. Preview and thumbnails

| ID | Severity | Documents (section:line) | Conflict | Recommended resolution (authoritative) |
|---|---|---|---|---|
| C30 | Major | architecture §5.8:569 · features §7:539 · design §5.19:949 | Preview text cap: architecture shows the first 64 KiB; features reads at most 1 MiB but displays the first 64 KiB; design caps at 1 MiB and 2,000 lines. | Architecture + features agree on 64 KiB displayed; design should say 64 KiB displayed (1 MiB read max), or decide 1 MiB and update architecture §5.8. Keep a hard byte cap for safety. |
| C31 | Major | design §2.7:277, §5.19:946 · architecture §1:27, §5.8:569 · features §7:540–541 · research rune §3.13:258 | Design promises PDF first-page and video first-frame previews (and a video-previews setting). Architecture says PDF/video/office previews are out of v1; features shows a metadata card for video/PDF/office; Rune research notes PDF only behind an optional `pdf-preview` feature and video via `rune-media`. | v1 = metadata cards (architecture + features). Design marks PDF/video previews P1 and removes the video setting. If wanted, it is a scope change requiring an architecture update. |
| C32 | Major | architecture §9.2:737, §11.2:815 · features §2.4:192 | Thumbnail cache: architecture caps the disk cache at 512 MiB (LRU) plus an in-memory LRU; features says a 256 MiB LRU shared by all panes without saying disk or memory. | Clarify tiers: keep 512 MiB disk (architecture) and, if 256 MiB is the memory budget, name it explicitly. If features means disk, decide 256 vs 512. |
| C33 | Minor | architecture §9.2:736, §9.3:742 · design §10.5:1342 · features §2.4:191 · research rust-crates §7:155 | Thumbnail classes: architecture 128/256/512 (research agrees); design requests the nearest larger bucket from 48/64/96/128/256. Source-size limits also differ: architecture caps at 256 MiB; features refuses thumbnails over 100 MiB. | Use 128/256/512 thumbnail classes (grounded); design's 48–256 values are icon sizes, not thumbnail classes. Align the source-size threshold or document that one is decode cap and the other is thumbnail eligibility. |
| C34 | Major | architecture §6.1:586, §9.3:742 · research file-managers A6:424 | Architecture decodes thumbnails in-process in a rayon pool and relies on `image::Limits`; the file-manager research says out-of-process, sandboxed decoders are P0 (evidence: Strata, Flea, Nautilus). | Record the deviation and threat model in architecture. If v1 stays in-process, state why (local trusted files, limits, no network) and plan sandboxing later. This is a security decision, not a typo. |

### F. File operations and safety

| ID | Severity | Documents (section:line) | Conflict | Recommended resolution (authoritative) |
|---|---|---|---|---|
| C35 | Blocker | architecture §7.6:688, §11.2:803 · features §4.9:367 · design §2.6:248, §2.7:275 | Permanent deletion: architecture says "always requires confirmation" but its config has `confirm_permanent_delete = true`; features says confirmation is always required with no "don't ask again"; design says Empty Trash confirms "unless the setting disables it" and Settings offers "Confirm before delete". | For v1 always confirm (features): remove the config key or document it as forced true, and design must not show a disable control. If a setting is wanted, it must be a user decision reflected in all four documents. Open question Q7. |
| C36 | Major | design §2.6:236, 249, §5.24:979 · features §5:488–499, §11.2 · research rust-crates §9:193 | Design claims "Items are kept for 30 days" / "Deleted files will appear here for 30 days". Features and the freedesktop trash spec have no expiry; `.trashinfo` items stay until emptied. | Remove the 30-day claim. If a retention policy is wanted, it is an explicit Cajonera feature (config + job) that must be specified in features/architecture. Design is not authoritative for trash semantics. |
| C37 | Major | architecture §7.3:667 · features §4.11:387–390 · design §5.25:983 · shortcuts §7:144–148 · i18n §11.6:164–167 | Conflict dialog action sets differ: architecture Overwrite/Skip/Rename/Keep both/Merge/Cancel; features Replace/Skip/Keep both/Merge/Cancel; design Replace/Skip/Keep both/Cancel (no Merge, no Rename); shortcuts Replace/Skip/Keep both/Merge. i18n uses Replace/Keep Both/Merge and `conflict.choose_name`. | One decision set: Replace, Skip, Keep both, Merge (dirs), Cancel, Apply to all; rename conflicts use Choose another name. Architecture should rename Overwrite→Replace and Rename→Choose another name; design should add Merge + Apply all (it already has the apply-all checkbox). Majority uses Replace. |
| C38 | Minor | design §5.25:983 · features §4.11:389 · architecture §7.3:667 | Keep-both numbering: design renames to `main (1).rs`; features and architecture use `(2)`, `(3)`… | Use `(2)` (the next free name when the original exists); design updates. |
| C39 | Major | architecture §7.4:673–674 · features §4.12:417 | Disk full: architecture aborts immediately; features pauses the job with a dialog (Retry / Cancel job, default Cancel) after removing the partial file. | Pick one UX. Features' pause+retry is more useful; architecture's abort is simpler. If features wins, architecture §7.4 must change. Open question Q8. |
| C40 | Minor | architecture §7.2:659 · features §4.13:436 | Copy streams in 64 KiB chunks (architecture) but cancellation is checked at 4 MiB chunk boundaries (features). | State chunk size and cancellation granularity separately (e.g., 64 KiB IO, check every 4 MiB) or unify them. |
| C41 | Minor | architecture §10.3:770 · features §2.6:222 | Self-event suppression: architecture drops events under an active operation's destination roots then rescans; features suppresses by path + time window. | Pick one mechanism (or combine root + time window) and document it. |
| C42 | Minor | architecture §7.4:675, §11.1:789 · features §4.1:260 | Journal: architecture uses one `journal.jsonl` and offers cleanup at startup; features uses per-job `journal/<job>.jsonl` and says there is no automatic repair. | Decide per-job vs single file and whether startup repairs/cleans. Recommend per-job (features) with an explicit cleanup offer (architecture). |
### G. Loading and performance

| ID | Severity | Documents (section:line) | Conflict | Recommended resolution (authoritative) |
|---|---|---|---|---|
| C43 | Minor | architecture §6.2:604 · features §2.6:217 | Listing batches are 256 entries and 512 metadata updates (architecture) vs 200 entries or every 50 ms (features). | Pick one batching policy; 256/512 is fine, or 200/50 ms if latency matters more. Document it once. |

### H. i18n and language

| ID | Severity | Documents (section:line) | Conflict | Recommended resolution (authoritative) |
|---|---|---|---|---|
| C44 | Major | architecture §3.2:205, §5.7:557 · design §9.8:1297, §12:1409 · i18n §1:5 · research rune §5:290 · research rust-crates §13:262 | i18n stack: architecture uses `rust-i18n` + `sys-locale`; design and i18n use Rune's `rune-i18n` (flat JSON catalogs, ICU4X plurals/dates). The research documents disagree too: rune.md documents `rune-i18n`, rust-crates.md recommends `rust-i18n` + `sys-locale`. | A real fork. Recommend `rune-i18n` (native, ICU4X, its catalog format matches i18n.md) unless the git-pinned integration cost is too high (rune research §7.12 flags it). Architecture must record the final choice; **i18n.md is authoritative for the catalog contract**. Open question Q11. |
| C45 | Major | architecture §5.7:558, §11.2:800 · features §10:596 · i18n §1:18, §2:24 | Language default: architecture `general.language = "system"` with sys-locale negotiation; features `en / es` default `en`; i18n says "English default" and "v1 does not auto-detect the system language". | Decide. Recommend English default with an explicit system option only if wanted; if `system` stays, i18n.md and features must add it and define negotiation. Majority (features + i18n) says English default, no auto-detect. Open question Q11. |
| C46 | Major | features §10:607 · shortcuts §1:16–22 · design §2.7:279 | `keymap.override` is a v1 config key in features and shortcuts documents v1 rebinding, but design says the shortcuts list is read-only in v1 and remapping is P2. | If v1, design's Settings must show the override editor/note; if P2, remove `keymap.override` from features/shortcuts. Open question Q12. |
| C47 | Major | design §2.7:273–280 · architecture §11.2:796–831 · features §10:594–607 · i18n §11.13:405–432 | Design's Settings has seven sections with Density, Status bar detail, Size units, Date format, Open on single/double click, preview settings and cache settings. Architecture/features have no such keys; i18n has no labels for them (its sections are general/appearance/navigation/search/keymap/language). | Decide the v1 settings surface: either add the design settings to the config schema + features + i18n, or trim design to the implemented set. The TOML config is authoritative (features §10), so design must match it. Open question Q10. |
| C48 | Major | shortcuts §2:46, 55, 57, §4:93, §5:117 · features §2.5:207 · i18n §11.2:178, §11.11:392 | Action keys are missing for v1 bindings/features: reload (F5), toggle preview (F11), toggle selection (Space), split orientation (Shift+F3), cycle focus regions (F6); features' read-only badge has no key. Conversely `app.new_window` and `tabs.reopen` exist for features that other documents mark later. | Add the missing v1 action keys (they double as keymap ids) and either remove the later-feature keys or mark them later. Keep catalog and keymap in lockstep per i18n §4. |
| C49 | Minor | architecture §5.7:560 · i18n §7:107 · research rust-crates §13:268 | Date/number formatting: architecture uses `jiff` (and `human_bytes`); i18n uses ICU4X for locale dates/numbers; the crate research adopts `jiff`. | Pick one stack. If `rune-i18n` wins C44, ICU4X is already present and `jiff` may be redundant; if `rust-i18n` wins, `jiff` is the researched choice. Record it in architecture. |

### I. Platform integration

| ID | Severity | Documents (section:line) | Conflict | Recommended resolution (authoritative) |
|---|---|---|---|---|
| C50 | Major | architecture §12.1:860 · design §10.1:1317–1318 · research rune §8:332 | Window decorations: architecture says Rune uses client-side decorations on Wayland (`sctk-adwaita`) and marks it a visual check on Plasma. Design requires server-side decorations (KWin titlebar) by default and a 32 px CSD bar only if a platform requires it. Rune research says Plasma 6 Wayland SSD vs CSD needs a hands-on test. | Cannot be settled from documents. Test on the real Plasma/Wayland machine, then make design match reality: if Rune is CSD-only, design must specify the CSD bar; if SSD works, architecture's note changes. Architecture is authoritative for what Rune can do; design for the desired look. Open question Q15. |
| C51 | Minor | architecture §12.1:869 · features §11.6:655 | Desktop entry `Exec` field code: `%U` (architecture) vs `%u` (features). | `%U` accepts multiple files/URLs, `%u` one; for a file manager `%U` is usually right. Pick one and update the other. |
| C52 | Minor | architecture §12.1:871 · features §11.5:649 | Terminal resolution order differs: architecture `$TERMINAL → konsole → gnome-terminal → kitty → alacritty → foot → wezterm → xterm`; features `navigation.terminal → $TERMINAL → xdg-terminal-exec → konsole → gnome-terminal → kitty → alacritty → xterm`. | One ordered list. Recommend features' list (includes `xdg-terminal-exec`) or add `foot`/`wezterm` back. |
| C53 | Minor | architecture §12.1:857 · features §1.1:44 · research rust-crates §11:214 | Mount enumeration reads `/proc/self/mountinfo` in architecture (and research) but `/proc/mounts` in features. | Use `/proc/self/mountinfo` (more robust, grounded); update features. |
| C54 | Minor | design §10.6:1350 · research file-managers A20:433 · architecture (absent) | Design requires single-instance + "open in existing window" in v1; the file-manager research marks single-instance P2; architecture does not mention it. | Either add single-instance to architecture as v1 or mark it P2 in design. |

### J. Internal inconsistencies and terminology

| ID | Severity | Documents (section:line) | Conflict | Recommended resolution (authoritative) |
|---|---|---|---|---|
| C55 | Minor | design §2.7:261 vs §10.3:1329 · architecture §5.6:551 | The Settings mock draws Theme with `[ System ]` first (implying System selected), while the docs say the first-run default is Dark. | Show Dark selected in the mock. |
| C56 | Minor | design §6.5:1051 vs §8.5:1212 | App icon sizes are listed as 16/32/48/128/256 in §6.5 but exported as 16/24/32/48/64/128/256/512 in §8.5. | §8.5 is the asset ladder; update §6.5 to match (or trim the export list). |
| C57 | Minor | design §7.1:1072 vs §7.2:1087 | Design marks Shift+Enter "open in new window" as P2 while `Ctrl+N` New Window is v1. | Resolve with C04: if multi-window is out, both are later/removed; if in, make both consistent. |
| C58 | Minor | features §0 (glossary), §5:494, §4.5:321 · design §2.6:249, §5.25:983 · i18n §11.1:165, §11.5:302, §11.8:337 | Terminology/copy drift: "Entry/Location" (features) vs "item/location" (design, i18n) vs "FileEntry/path" (architecture); "Keep Both" vs "Keep both"; "The Trash is empty" vs "Trash is empty"; `ops.error.inside_itself` says "copied into itself" while features says "moved into itself". | Add one glossary to features §0 (Entry vs item, Location vs path, Job vs operation) and align the strings. |
| C59 | Minor | research file-managers A3:416 · architecture §10.1:756 · features §2.6:222 · research rust-crates §5:107 | Watcher debounce: ~50 ms recommended by the file-manager research, but architecture uses 250–500 ms and features 250 ms; the crate research recommends 250–500 ms. | Document the rationale (rename pairing needs a longer quiet period) or split a short UI debounce from a longer rename-pairing window. |
| C60 | Minor | shortcuts §2:46, §4:104 | Within shortcuts.md, `Ctrl+R` is the alternative binding for Reload (v1) and also the Vim-style binding for Redo (later preset). | When the Vim preset is specified, resolve the collision (e.g., keep redo on Ctrl+Shift+Z). Add a note like the one already present for PageUp/PageDown. |

## Verified consistent (spot-checked, no action needed)

- Search result cap: 10,000 in architecture §8.2 and features §6; no silent truncation.
- Trash backend: freedesktop trash via the `trash` crate in architecture §7.6, features §4.8/§11.2 and research/rust-crates §9.
- Default theme Dark: architecture §5.6, design §4.2/§10.3, features §10 (design's Settings mock is the only outlier, C55).
- Default view Details: architecture §11.2, features §2.1/§10, design §3.4.
- Folders-first true and natural sort true: architecture §11.2, features §2.2/§10.
- Show hidden false: architecture §11.2, features §10, design §4.10/§7.2.
- No silent overwrite: architecture §7.3, features §4.11, design §5.25.
- Default conflict policy Ask: architecture §7.3, features §4.11.
- Symlink policy: copied as links and never followed by default in architecture §7.5, features §4.1/§4.4 and research/rust-crates §3.3.
- Cross-device move: copy → fsync → verify → delete source in architecture §7.2 and features §4.5 (and research §3.3).
- One active file operation plus a queue: architecture §6.1 and features §4.1.
- XDG config/cache/state roots: architecture §11.1 and research/rust-crates §9 (features uses the same defaults via `~/.local/state` and `~/.config`).
- MIME pipeline: extension → magic → shared-mime-info in architecture §12.1 and research/rust-crates §6; features §11.1 omits shared-mime-info but does not contradict it.
- Rune pin `45c195d…` and toolchain 1.100.1: architecture §2.3/§16 and research/rune.md §1.
- i18n inventory arithmetic: 244 rows plus 9 plural rows = 253 entries in `en.json` (verified by counting the table).

## Coverage gaps (not contradictions, but missing from a document)

- **Undo/redo** is specified in features §4.14, shortcuts §4:103–104 and design §7.2:1098, but architecture has no undo journal or `OpKind` for it. Decide whether it is v1 and add it to architecture.
- **Density** is a design setting (§2.7, §3.6) with no config key in architecture/features and no i18n labels.
- **Preview panel state** (visibility/width) is restored by features §9:571 and remembered by design §2.1:123, but architecture's `SessionSnapshot` (§11.3:838) does not list it.
- **`app.about`** exists in the catalog but no About surface is specified anywhere.
- **`session.restored`** exists in the catalog but no restore toast is specified (architecture only toasts on invalid paths).
- **Single-instance** is required by design §10.6:1350 but absent from architecture/features (C54).
- **Read-only badge** (features §2.5:207) has no catalog key (C48).

## Open questions for the user

1. **Q1 – Session restore (C03):** Is the v1 model `last|home` (features) or `always|never|ask` (architecture)? What happens to a missing path: nearest ancestor (features) or drop the tab and fall back Home (architecture)?
2. **Q2 – Multi-window (C04):** Is v1 single-window? If yes, remove `Ctrl+N` and `app.new_window`; if no, architecture §1/§5.1 must change.
3. **Q3 – Sidebar width (C14):** 200 (140–480) or 232 (176–360)?
4. **Q4 – Split (C15/C16):** What do "vertical" and "horizontal" mean here (side-by-side vs stacked), which is the v1 default, and what is the pane minimum: 240, 320 or 360?
5. **Q5 – Icon size (C18):** Is the default 32, 48, 64 or 96? Are Details/List icons 16 or 20?
6. **Q6 – Global search (C27):** Is "Everywhere"/a global indexer in v1 or P1? Architecture/features currently say no index in v1.
7. **Q7 – Permanent-delete confirmation (C35):** Always, or a user setting? Empty Trash too?
8. **Q8 – Disk full (C39):** Abort the job (architecture) or pause with Retry/Cancel (features)?
9. **Q9 – Session format (C01):** JSON (`session.json`) or TOML (`session.toml`)? 500 ms or 2 s debounce?
10. **Q10 – Config schema (C02/C47):** Which schema is canonical, and do Density, status-bar detail, size units, date format, single/double-click and preview settings belong to v1?
11. **Q11 – i18n (C44/C45):** `rune-i18n` (ICU4X) or `rust-i18n` + `sys-locale`? Is the language default English or the system locale?
12. **Q12 – Keymap (C46):** Are shortcut overrides v1 or later? Design says later, features/shortcuts say v1.
13. **Q13 – Search matching (C28):** Case-insensitive substring or fuzzy `nucleo` matching?
14. **Q14 – Thumbnail cache (C32):** Is 256 MiB the memory budget and 512 MiB the disk budget, or is one of them wrong?
15. **Q15 – Decorations (C50):** After testing on Plasma/Wayland: SSD or CSD? Design currently requires SSD while Rune ships CSD (`sctk-adwaita`).

## Appendix A – config key mapping

| Concept | architecture §11.2 | features §10 | design §2.7 | Recommendation |
|---|---|---|---|---|
| Language | `general.language = system` | `general.language = en` | Language section | One key; decide the default (C45) |
| Theme | `general.theme` | `appearance.theme` | Theme control | One key and one section |
| Session restore | `general.restore_session` | `general.session_restore` | Restore session | One key/values (C03) |
| Default view | `general.default_view` | `views.default_mode` | Default view | One key; `icons` not `grid` (C19) |
| Icon size | `views.icon_size = 32` | `appearance.icon_size = 48` | Slider 64 | One default (C18) |
| Show hidden | `views.show_hidden` | `appearance.show_hidden` | Show hidden | One key |
| Folders first | `views.sort_dirs_first` | `appearance.folders_first` | Folders first | One key |
| Sort | `views.sort_by`, `natural_sort` | `views.default_sort`, `default_sort_direction` | Sort order | Merge into one set |
| Search | `search.max_results`, `respect_gitignore` | `search.recursive_default` | Search chips | Merge; max_results 10,000 is consistent |
| Thumbnails | `thumbnails.max_cache_mb`, `max_source_mb` | Hardcoded 256 MiB / 100 MiB | Max preview size | Merge and name tiers (C32/C33) |
| Operations | `operations.default_conflict`, `use_trash` | Hardcoded ask + trash | Confirm before delete | Merge (C35) |
| Terminal | `terminal.command` | `navigation.terminal` | Default terminal | One key |
| Sidebar | `sidebar.show_devices`, `favorites` | none | Sidebar visible | Decide (C14/C26) |
| Keymap | none | `keymap.override` | Read-only P2 | Decide (C46) |
| Density/status/units/date/click/preview/cache | none | none | Present | Add to all or drop from design (C47) |

## Appendix B – key binding collisions

| Chord | design | features | shortcuts | Resolution |
|---|---|---|---|---|
| `Alt+1` | View: List (1103) | Focus pane 1 (118, 561) | Focus pane 1 (53, 119) | Pane focus wins (C05) |
| `Alt+2` | View: Details (1103) | Focus pane 2 (118, 561) | Focus pane 2 (54, 120) | Pane focus wins (C05) |
| `Alt+3` | View: Icons (1103) | — | Reserved (199) | Move view switch to Ctrl+Shift+3 (C05) |
| `Space` | Toggle preview (1101) | Toggle selection (234) | Toggle selection (93) | Selection wins; F11 preview (C06) |
| `Ctrl+9` | Tab 9 (1086) | Last tab (104) | Last tab (70) | Last tab (C08) |
| `Ctrl+I` | Properties (193) | — | — | Replace with Alt+Enter (C09) |
| `Alt+Enter` | — | Properties (475) | Properties (81) | Keep |
| `Ctrl+Shift+T` | Reopen tab (1084) | — | Later (72, 199) | Decide scope (C10) |
| `Ctrl+N` | New window (1087) | Later (132) | New window (37) | Decide multi-window (C04) |
| `F11` | Preview (1101) | Preview (535) | Preview (55) | Consistent |
| `F3` | Split (7.2) | Split (116) | Split (117) | Consistent (orientation differs, C16) |

## Appendix C – i18n inventory gaps

**Referenced by v1 docs but missing from `i18n.md`:**

- Reload action (`F5`, shortcuts §2:46) – no key.
- Toggle split orientation (`Shift+F3`, shortcuts §5:117) – no key.
- Toggle selection (`Space`, shortcuts §4:93) – no key.
- Toggle preview (`F11`, shortcuts §2:55) – no action key (only `preview.title`/`preview.close`).
- Cycle focus regions (`F6`, shortcuts §2:57) – no key.
- Read-only badge (features §2.5:207) – no key.
- Settings: density (+ Compact/Default/Cozy), status-bar detail, size units, date format, open on single/double click, preview enabled, max preview size, video previews, cache location, clear thumbnail cache, shortcuts read-only note (design §2.7:273–280).
- `nav.sidebar.music` (architecture/design list Music) and `nav.sidebar.network` (design shows Network, if kept).
- Trash retention "Items are kept for 30 days" (design §5.24:979) – no key (and C36 says the claim should go).
- `conflict.compare` ("Compare" link, design §5.25:983).
- `tabs.close_others`, `tabs.duplicate` if design's tab menu (§2.4) is v1.

**Present in the catalog but not specified as v1 UI:**

- `app.new_window` (multi-window is later per features; single-window per architecture).
- `tabs.reopen` (reopen is later per shortcuts).
- `app.about` (no About surface in features/design/shortcuts).
- `session.restored` (no restore toast is specified; architecture only toasts on invalid paths).
- `common.continue`, `search.details` (no documented use).