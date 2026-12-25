//! Directory listing, metadata fill, sorting and statistics (architecture §3.1 `fs`).
//!
//! - [`listing::stream_directory`] walks one directory level and emits name-first entry
//!   batches immediately, then fills metadata in a parallel second pass.
//! - [`sort::sort_order`] is pure and returns an order vector of [`EntryId`]s for the UI;
//!   the caller runs it on a worker thread.
//! - Every long loop checks a [`Task`] (cancellation token + generation) so stale
//!   navigations stop early.
//! - Names stay as `OsString` end to end; only `display_name()` is lossy.

pub mod cancel;
pub mod entry;
pub mod listing;
pub mod metadata;
pub mod sort;
pub mod stats;

pub use cancel::{Task, TaskGuard};
pub use entry::{EntryError, io_error, is_hidden_name, kind_of};
pub use listing::{
    ENTRY_BATCH, ListingEvent, ListingOptions, ListingOutcome, META_BATCH, stream_directory,
};
pub use metadata::{MetaBatch, MetaRef, extension_mime, fill_batch, fill_entry, fill_metadata};
pub use sort::{
    SortEntry, name_cmp, natural_cmp_ci, sort_entries_checked, sort_order, sort_order_checked,
};
pub use stats::stats_of;
