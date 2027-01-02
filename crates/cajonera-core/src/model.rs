//! Plain data types shared by the Rune shell and the core workers.
//!
//! Nothing here performs IO, spawns threads or depends on Rune: it is the inspectable
//! state that both sides exchange.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::events::FsError;
use crate::folder_views::{FolderLook, ViewOrigin};
use crate::ids::Generation;
use crate::nav::Location;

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

#[derive(Clone, Eq, PartialEq, Hash)]
struct InternKey(Arc<Box<str>>);

impl std::borrow::Borrow<str> for InternKey {
    fn borrow(&self) -> &str {
        &self.0
    }
}

/// Bounded string interner for high-repetition metadata strings (MIME types,
/// freedesktop icon names) shared across thousands of [`FileEntry`] and `SortTable`
/// records. Backed by a thin `Arc<Box<str>>` (8 bytes on 64-bit) so `SharedStr`
/// and `Option<MimeInfo>` stay half as wide as fat `Arc<str>` pointers.
pub fn intern_str(s: &str) -> Arc<Box<str>> {
    const MAX_INTERNED: usize = 4096;
    if s.is_empty() {
        static EMPTY: OnceLock<Arc<Box<str>>> = OnceLock::new();
        return Arc::clone(EMPTY.get_or_init(|| Arc::new(Box::<str>::from(""))));
    }
    static TABLE: OnceLock<RwLock<HashSet<InternKey>>> = OnceLock::new();
    let table = TABLE.get_or_init(|| RwLock::new(HashSet::new()));
    if let Some(existing) = table.read().get(s) {
        return Arc::clone(&existing.0);
    }
    let mut guard = table.write();
    if let Some(existing) = guard.get(s) {
        return Arc::clone(&existing.0);
    }
    let arc: Arc<Box<str>> = Arc::new(Box::<str>::from(s));
    if guard.len() < MAX_INTERNED {
        guard.insert(InternKey(Arc::clone(&arc)));
    }
    arc
}

/// Immutable, interned UTF-8 string backed by a thin `Arc<Box<str>>` (8 bytes on 64-bit).
///
/// Cloning is an atomic refcount increment with zero heap allocations, and
/// `Deref<Target = str>` + `PartialEq<&str>` keep call sites ergonomic.
#[derive(Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct SharedStr(Arc<Box<str>>);

impl SharedStr {
    pub fn new(s: &str) -> Self {
        Self(intern_str(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for SharedStr {
    fn default() -> Self {
        Self::new("")
    }
}

impl std::ops::Deref for SharedStr {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for SharedStr {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::borrow::Borrow<str> for SharedStr {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SharedStr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::fmt::Debug for SharedStr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&*self.0, f)
    }
}

impl From<&str> for SharedStr {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

impl From<String> for SharedStr {
    fn from(s: String) -> Self {
        Self::new(&s)
    }
}

impl PartialEq<str> for SharedStr {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for SharedStr {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for SharedStr {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other.as_str()
    }
}

#[derive(Clone, Debug)]
pub struct MimeInfo {
    pub mime: SharedStr,
    pub source: MimeSource,
}

/// Shared, immutable parent directory path backed by a thin `Arc<Box<Path>>`
/// (8 bytes on 64-bit). All entries from a directory listing share one instance
/// so 100k+ listings never duplicate the parent path string in the heap.
#[derive(Clone, Eq, PartialEq, Hash, Debug)]
pub struct SharedPath(Arc<Box<Path>>);

impl SharedPath {
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self(Arc::new(path.as_ref().to_path_buf().into_boxed_path()))
    }

    #[inline]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl std::ops::Deref for SharedPath {
    type Target = Path;

    #[inline]
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for SharedPath {
    #[inline]
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

/// Extended entry metadata populated during the metadata pass: creation time,
/// last access time, Unix permissions, owner, and group. Stored behind
/// `Option<Box<...>>` so [`FileEntry`] stays within 96 bytes on 64-bit targets.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EntryExtra {
    pub created: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    /// Unix permission mode bits (`mode & 0o7777`); `None` where unavailable (e.g. Windows).
    pub permissions: Option<u32>,
    /// Resolved owner name (or numeric uid) on Unix; `None` where unavailable.
    pub owner: Option<SharedStr>,
    /// Resolved group name (or numeric gid) on Unix; `None` where unavailable.
    pub group: Option<SharedStr>,
}

impl EntryExtra {
    /// Returns `true` when every field is `None`.
    pub fn is_empty(&self) -> bool {
        self.created.is_none()
            && self.accessed.is_none()
            && self.permissions.is_none()
            && self.owner.is_none()
            && self.group.is_none()
    }
}

#[derive(Clone, Debug)]
pub struct FileEntry {
    pub id: EntryId,
    /// Shared parent directory (`None` only for bare/root paths with no parent).
    pub parent: Option<SharedPath>,
    /// File name only (`Box<OsStr>`, zero parent-directory duplication).
    pub name: Box<OsStr>,
    pub kind: EntryKind,
    pub hidden: bool,
    pub readonly: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub mime: Option<MimeInfo>,
    /// Freedesktop icon name.
    pub icon: SharedStr,
    pub meta: MetaState,
    /// Optional extended metadata (created/accessed times, permissions, owner, group).
    pub extra: Option<Box<EntryExtra>>,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::size_of::<SharedStr>() == 8);
    assert!(std::mem::size_of::<SharedPath>() == 8);
    assert!(std::mem::size_of::<Option<SharedPath>>() == 8);
    assert!(std::mem::size_of::<Option<MimeInfo>>() <= 16);
    assert!(std::mem::size_of::<FileEntry>() <= 96);
};

impl FileEntry {
    /// Splits a full path into `(Option<SharedPath>, Box<OsStr>)` for tests or
    /// standalone entries. Directory listings should construct one [`SharedPath`]
    /// per folder and clone it across all entries.
    pub fn split_path(path: &Path) -> (Option<SharedPath>, Box<OsStr>) {
        if let Some(name) = path.file_name() {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(SharedPath::new);
            (parent, name.into())
        } else {
            (None, path.as_os_str().into())
        }
    }

    /// Replaces this entry's path (splitting into parent + name).
    pub fn set_path(&mut self, path: &Path) {
        let (parent, name) = Self::split_path(path);
        self.parent = parent;
        self.name = name;
    }

    /// Never lossy: file name slice with zero allocation.
    #[inline]
    pub fn name(&self) -> &OsStr {
        &self.name
    }

    /// Parent directory slice, if any (O(1), zero allocation).
    #[inline]
    pub fn parent_path(&self) -> Option<&Path> {
        self.parent.as_deref()
    }

    /// Materializes the full path (`parent.join(&name)`). Call only for visible
    /// rows, selected items, or actions — never across an entire 100k listing.
    pub fn path(&self) -> PathBuf {
        match &self.parent {
            Some(parent) => parent.as_path().join(&*self.name),
            None => PathBuf::from(&*self.name),
        }
    }

    /// Allocation-free full-path equality check.
    #[inline]
    pub fn path_eq(&self, other: &Path) -> bool {
        match &self.parent {
            Some(parent) => {
                other.file_name() == Some(&*self.name) && other.parent() == Some(parent.as_path())
            }
            None => other.as_os_str() == &*self.name,
        }
    }

    /// User-facing name: invalid UTF-8 is replaced for display only, never for IO.
    #[inline]
    pub fn display_name(&self) -> std::borrow::Cow<'_, str> {
        self.name.to_string_lossy()
    }

    /// File extension from `name`, matching `Path::extension` (dotfiles without a second
    /// dot have no extension).
    #[inline]
    pub fn extension(&self) -> Option<&OsStr> {
        Path::new(&*self.name).extension()
    }

    /// Creation time when reported by the filesystem.
    #[inline]
    pub fn created(&self) -> Option<SystemTime> {
        self.extra.as_ref().and_then(|e| e.created)
    }

    /// Last access time when reported by the filesystem.
    #[inline]
    pub fn accessed(&self) -> Option<SystemTime> {
        self.extra.as_ref().and_then(|e| e.accessed)
    }

    /// Unix permission mode bits (`0o7777`) when reported by the platform.
    #[inline]
    pub fn permissions(&self) -> Option<u32> {
        self.extra.as_ref().and_then(|e| e.permissions)
    }

    /// Resolved owner name (or numeric uid) on Unix.
    #[inline]
    pub fn owner(&self) -> Option<&str> {
        self.extra.as_ref().and_then(|e| e.owner.as_deref())
    }

    /// Resolved group name (or numeric gid) on Unix.
    #[inline]
    pub fn group(&self) -> Option<&str> {
        self.extra.as_ref().and_then(|e| e.group.as_deref())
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
    Extension,
    Created,
    Accessed,
    Permissions,
    Owner,
    Group,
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

/// The listing of a pane. Which folder it lists is `PaneState::nav.current`.
#[derive(Clone, Debug)]
pub struct DirectoryModel {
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
    pub current: Location,
    pub back: Vec<Location>,
    pub forward: Vec<Location>,
}

impl NavigationState {
    pub fn new(current: impl Into<Location>) -> Self {
        Self {
            current: current.into(),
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
    /// The view on screen, which may be the one saved for the folder.
    pub view: ViewMode,
    pub folder_view: PaneFolderView,
    /// Keyboard cursor; selection itself lives in the UI widgets.
    pub cursor: Option<EntryId>,
}

/// How a pane got the view on screen, and the normal view it goes back to.
#[derive(Clone, Debug, Default)]
pub struct PaneFolderView {
    pub origin: ViewOrigin,
    /// The saved view in use. `None` while the pane shows its normal view.
    pub applied: Option<FolderLook>,
    /// The normal view when the pane entered this folder.
    pub normal: Option<FolderLook>,
}

impl PaneState {
    /// View and sort of the pane outside folders with a saved view. Session restore and
    /// new panes use these, so a saved view never leaks out of its folder.
    pub fn normal_view(&self) -> (ViewMode, SortSpec) {
        match (&self.folder_view.applied, &self.folder_view.normal) {
            (Some(_), Some(normal)) => (normal.mode, normal.sort),
            _ => (self.view, self.dir.sort),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Debug)]
pub struct TabState {
    pub id: crate::ids::TabId,
    pub title: String,
    pub pane: PaneState,
}

#[derive(Clone, Debug)]
pub struct PaneGroup {
    pub id: crate::ids::GroupId,
    pub tabs: Vec<TabState>,
    pub active_tab: usize,
}

impl PaneGroup {
    pub fn active_tab(&self) -> Option<&TabState> {
        self.tabs.get(self.active_tab)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut TabState> {
        self.tabs.get_mut(self.active_tab)
    }

    pub fn active_pane(&self) -> Option<&PaneState> {
        self.active_tab().map(|tab| &tab.pane)
    }

    pub fn active_pane_mut(&mut self) -> Option<&mut PaneState> {
        self.active_tab_mut().map(|tab| &mut tab.pane)
    }

    pub fn active_pane_id(&self) -> Option<crate::ids::PaneId> {
        self.active_pane().map(|pane| pane.id)
    }
}

#[derive(Clone, Debug)]
pub enum PaneNode {
    Leaf(Box<PaneGroup>),
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

/// A window's frame while it is not maximized, in physical pixels: the outer position and
/// the content size. Zero sizes mean it was never captured.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    /// Physical pixels per point when it was captured; zero in older sessions.
    #[serde(default)]
    pub scale: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SidebarSnapshot {
    pub width: f32,
    pub visible: bool,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

/// Another explorer in the same process, stored alongside the first layout.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WindowSnapshot {
    pub window: WindowGeometry,
    pub sidebar: SidebarSnapshot,
    pub layout: GroupSnapshot,
    pub active_group: usize,
}

impl From<WindowSnapshot> for SessionSnapshot {
    fn from(other: WindowSnapshot) -> Self {
        Self {
            window: other.window,
            sidebar: other.sidebar,
            layout: Some(other.layout),
            active_group: other.active_group,
            ..Self::default()
        }
    }
}

/// Serializable session state. It stores paths, view/sort and split ratios, never entries.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionSnapshot {
    /// Schema version; currently 2 (v1 files are migrated on load).
    pub schema: u32,
    pub window: WindowGeometry,
    pub sidebar: SidebarSnapshot,
    /// v2: split tree of pane groups, each holding its own tab strip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<GroupSnapshot>,
    /// v2: depth-first index of the focused pane group.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub active_group: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<WindowSnapshot>,
    /// Legacy v1 fields, only read when migrating a schema-1 file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tabs: Vec<TabSnapshot>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub active_tab: usize,
}

impl SessionSnapshot {
    pub const SCHEMA: u32 = 2;
}

impl Default for SessionSnapshot {
    fn default() -> Self {
        Self {
            schema: Self::SCHEMA,
            windows: Vec::new(),
            window: WindowGeometry::default(),
            sidebar: SidebarSnapshot::default(),
            layout: None,
            active_group: 0,
            tabs: Vec::new(),
            active_tab: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TabLeafSnapshot {
    pub title: String,
    pub pane: PaneLeafSnapshot,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaneGroupSnapshot {
    pub tabs: Vec<TabLeafSnapshot>,
    pub active_tab: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum GroupSnapshot {
    Leaf(PaneGroupSnapshot),
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: Box<GroupSnapshot>,
        second: Box<GroupSnapshot>,
    },
}

/// Legacy v1 tab snapshot (kept for migrating schema-1 session files).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TabSnapshot {
    pub title: String,
    pub root: PaneSnapshot,
    /// Index of the active leaf in depth-first order.
    pub active_pane: usize,
}

/// Legacy v1 pane tree snapshot (kept for migrating schema-1 session files).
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
    /// Empty when `home` is set.
    pub path: PathBuf,
    /// The pane shows the home page. Absent in older files, and only written when set.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub home: bool,
    pub view: ViewMode,
    pub sort: SortSpec,
    pub show_hidden: bool,
}
