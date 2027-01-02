//! Cajonera core: UI-free services and the contracts shared with the Rune shell.
//!
//! This crate never depends on Rune, a GPU or a window. It owns the data model (model),
//! identity and cancellation (ids), the command/event contract (events) and the worker
//! runtime handle (core), plus the UI-free services behind them: filesystem access
//! (fs, fsops, watch), search (search), thumbnails (thumb), MIME classification (mime),
//! configuration and state (config), desktop/mount/terminal integration (desktop,
//! mounts, terminal) and the OS boundary (platform).

#![forbid(unsafe_code)]

pub mod archive;
mod batch;
pub mod bookmarks;
pub mod clean;
pub mod config;
pub mod core;
pub mod custom_actions;
pub mod desktop;
pub mod events;
pub mod folder_sizes;
pub mod folder_views;
pub mod fs;
pub mod fsops;
pub mod ids;
pub mod in_use;
pub mod kdeconnect;
pub mod mime;
pub mod model;
pub mod mounts;
pub mod nav;
pub mod network;
pub mod path_format;
pub mod picker;
pub mod platform;
pub mod preview;
pub mod properties;
pub mod search;
pub mod secret;
pub mod session;
pub mod tags;
pub mod terminal;
pub mod thumb;
pub mod undo;
pub mod usage;
pub mod watch;
pub mod worker_pool;

pub use core::{Config, CoreError, CoreHandle, Wake};
pub use events::*;
pub use ids::{
    CancelToken, CleanScanId, Generation, GenerationSource, GroupId, OpId, PaneId, SearchId, TabId,
};
pub use model::*;
pub use search::{
    GlobalFilter, GlobalHit, GlobalIndexStatus, GlobalSearchQuery, GlobalSearchResult,
};
pub use undo::{
    UndoDirection, UndoHistory, UndoOutcome, UndoProblem, UndoRefusal, UndoStepId, UndoStepView,
};
