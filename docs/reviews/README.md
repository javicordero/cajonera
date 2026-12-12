# Reviews

Historical QA and feasibility reviews from the v1 implementation rounds (2026-12-11). They are kept as written for the record: they describe the tree at the time of each review, not the current state. Do not treat their findings as open bugs without checking the current tree; do not rewrite them.

| Review | Scope | Verdict at the time |
|---|---|---|
| [core-fs-search.md](core-fs-search.md) | `cajonera-core` `fs/` and `search/` | Approve with changes: one major (`/run` pruning hides udisks2 media) and several minors. |
| [core-nav-watch-config.md](core-nav-watch-config.md) | `cajonera-core` `nav/`, `session/`, `watch/`, `config/` | Changes requested: `watch`/`config` were not yet declared in `lib.rs` and the watcher could drop batches. The modules are declared now. |
| [docs-consistency.md](docs-consistency.md) | Cross-consistency of architecture, design, features, shortcuts, i18n and research | 60 conflicts (6 blockers, 21 majors, 33 minors) between the planning documents. Some were resolved later in the docs; others remain open decisions. |
| [rune-feasibility.md](rune-feasibility.md) | Rune APIs assumed by the architecture/design, checked against the pinned rev `45c195d` | 52 claims: 49 confirmed, 3 different (icon grid method, no shortcut registry, window API), 0 missing. |

Current status of the product lives in [../features.md](../features.md) and [../architecture.md](../architecture.md).
