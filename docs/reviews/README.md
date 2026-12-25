# Reviews

Historical QA reviews from the v1 implementation rounds (2026-12-11). They are kept as written for the record: they describe the tree at the time of each review, not the current state. Do not treat their findings as open bugs without checking the current tree; do not rewrite them.

| Review | Scope | Verdict at the time |
|---|---|---|
| [core-fs-search.md](core-fs-search.md) | `cajonera-core` `fs/` and `search/` | Approve with changes: one major (`/run` pruning hides udisks2 media) and several minors. |
| [core-nav-watch-config.md](core-nav-watch-config.md) | `cajonera-core` `nav/`, `session/`, `watch/`, `config/` | Changes requested: `watch`/`config` were not yet declared in `lib.rs` and the watcher could drop batches. The modules are declared now. |

Current status of the product lives in [../features.md](../features.md) and [../architecture.md](../architecture.md).
