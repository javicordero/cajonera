//! Navigation state: per-pane history stacks, path normalization and breadcrumbs.
//!
//! Pure Rust with no Rune dependency; only ancestor resolution touches the filesystem.

pub mod history;
pub mod location;
pub mod path;

pub use history::{HISTORY_LIMIT, HISTORY_MENU_LIMIT, History, HistoryEntry, SelectionSnapshot};
pub use location::Location;
pub use path::{
    Breadcrumb, breadcrumbs, display_path, expand_home, is_parent_of, nearest_existing_dir,
    normalize_path, same_location,
};
