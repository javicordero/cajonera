//! Plain data types shared by the Rune shell and the core workers.
//!
//! Nothing here performs IO, spawns threads or depends on Rune: it is the inspectable
//! state that both sides exchange.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use crate::events::FsError;
use crate::ids::Generation;

/// Stable per-listing entry identifier (index-backed, never a path hash).
pub type EntryId = u32;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
    Other,
}

impl EntryKind {
    pub fn is_dir(self) -> bool {
        matches!(self, EntryKind::Dir)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MetaState {
    Pending,
    Ready,
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MimeSource {
    Extension,
    Magic,
    SharedMimeInfo,
}

#[derive(Clone, Debug)]
pub struct MimeInfo {
    pub mime: String,
    pub source: MimeSource,
}

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub id: EntryId,
    pub path: PathBuf,
    /// Never lossy: display goes through display_name().
    pub name: OsString,
    pub kind: EntryKind,
    pub hidden: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub mime: Option<MimeInfo>,
    /// Freedesktop icon name.
    pub icon: String,
    pub meta: MetaState,
}

impl FileEntry {
    /// User-facing name: invalid UTF-8 is replaced for display only, never for IO.
    pub fn display_name(&self) -> std::borrow::Cow<'_, str> {
        self.name.to_string_lossy()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ListingState {
    Loading,
    Streaming,
    Complete,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum SortBy {
    #[default]
    Name,
    Size,
    Type,
    Modified,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SortSpec {
    pub by: SortBy,
    pub dirs_first: bool,
    pub natural: bool,
    pub reverse: bool,
}

impl Default for SortSpec {
    fn default() -> Self {
        Self {
            by: SortBy::Name,
            dirs_first: true,
            natural: true,
            reverse: false,
        }
    }
}

/// Statistics for this directory level only; never a recursive walk.
#[derive(Clone, Copy, Debug, Default)]
pub struct DirStats {
    /// All direct entries, including hidden ones, had readable metadata.
    pub complete_bytes: bool,
    pub entries: u64,
    pub files: u64,
    pub dirs: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug)]
pub struct DirectoryModel {
    pub path: PathBuf,
    pub generation: Generation,
    pub state: ListingState,
    pub entries: Vec<FileEntry>,
    pub by_path: HashMap<PathBuf, EntryId>,
    pub sort: SortSpec,
    pub show_hidden: bool,
    pub stats: DirStats,
    pub error: Option<FsError>,
}

#[derive(Clone, Debug)]
pub struct NavigationState {
    pub current: PathBuf,
    pub back: Vec<PathBuf>,
    pub forward: Vec<PathBuf>,
}

impl NavigationState {
    pub fn new(current: PathBuf) -> Self {
        Self {
            current,
            back: Vec::new(),
            forward: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum ViewMode {
    #[default]
    Details,
    List,
    Grid,
    Photos,
    Columns,
}

#[derive(Clone, Debug)]
pub struct PaneState {
    pub id: crate::ids::PaneId,
    pub nav: NavigationState,
    pub dir: DirectoryModel,
    pub view: ViewMode,
    /// Keyboard cursor; selection itself lives in the UI widgets.
    pub cursor: Option<EntryId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Debug)]
pub enum PaneNode {
    Leaf(Box<PaneState>),
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

#[derive(Clone, Debug)]
pub struct TabState {
    pub id: crate::ids::TabId,
    pub title: String,
    pub root: PaneNode,
    pub active_pane: crate::ids::PaneId,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SidebarSnapshot {
    pub width: f32,
    pub visible: bool,
}

/// Serializable session state. It stores paths, view/sort and split ratios, never entries.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionSnapshot {
    /// Schema version; currently 1.
    pub schema: u32,
    pub window: WindowGeometry,
    pub sidebar: SidebarSnapshot,
    pub tabs: Vec<TabSnapshot>,
    pub active_tab: usize,
}

impl SessionSnapshot {
    pub const SCHEMA: u32 = 1;
}

impl Default for SessionSnapshot {
    fn default() -> Self {
        Self {
            schema: Self::SCHEMA,
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            tabs: Vec::new(),
            active_tab: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TabSnapshot {
    pub title: String,
    pub root: PaneSnapshot,
    /// Index of the active leaf in depth-first order.
    pub active_pane: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum PaneSnapshot {
    Leaf(PaneLeafSnapshot),
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: Box<PaneSnapshot>,
        second: Box<PaneSnapshot>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaneLeafSnapshot {
    pub path: PathBuf,
    pub view: ViewMode,
    pub sort: SortSpec,
    pub show_hidden: bool,
}
