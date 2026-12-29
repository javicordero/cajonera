//! Filename search: in-listing filtering and recursive on-demand search.
//!
//! Two modes, per the architecture:
//!
//! - **In-listing filter** (`NameMatcher` + `filter_entries`): a pure, in-memory
//!   ranking pass over the current listing. No IO, cheap enough to run per keystroke.
//! - **Recursive search** (`SearchJob`): walks a root without following the
//!   symlinks found below it, skips unreadable directories (counted, never fatal)
//!   and streams ranked
//!   `SearchBatch` values over a channel with a hard result cap and cooperative
//!   cancellation.
//!
//! This module is framework-free: it uses the shared contracts in `crate::events`
//! and `crate::ids`, never Rune. The dedicated search thread is owned by `core`.

mod filter;
pub mod global;
mod matcher;
mod walk;

pub use filter::{FilterHit, filter_entries, rank_matches};
pub use global::{
    DEFAULT_GLOBAL_LIMIT, GlobalFilter, GlobalHit, GlobalIndex, GlobalIndexStatus,
    GlobalSearchQuery, GlobalSearchResult, IndexChanges, IndexRoots, IndexStore, IndexUpdate,
    Tier as IndexTier,
};
pub use matcher::{MatchTier, NameMatcher, match_score};
pub use walk::{
    BATCH_SIZE, DEFAULT_MAX_RESULTS, MAX_BATCH_SIZE, SearchBatch, SearchHandle, SearchJob,
    SearchMatch, SearchOptions, SearchSummary, run_search,
};
