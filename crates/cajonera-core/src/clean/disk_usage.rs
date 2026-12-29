//! Recursive disk usage scanner, compact arena tree, and Treemap/Sunburst layouts.
//!
//! - Parallel over a few dedicated threads, cancellable through [`CancelToken`], with
//!   throttled [`DiskUsageProgress`].
//! - Stays on one filesystem: other devices on Unix, and on Windows drives mounted in a folder,
//!   which are reparse points that read as links. Links and junctions are never followed.
//! - Names of one file (hard links) count once, on Windows from 64 KiB up.
//! - Files kept only in the cloud are left out, and nothing is opened that could download them.
//! - Trashed paths are taken out of the tree in place ([`DiskUsageTree::remove_paths`]).

use std::cmp::Reverse;
use std::collections::HashSet;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use rayon::prelude::*;

use crate::ids::CancelToken;

/// Default share threshold (1%) below which siblings are grouped into a "Small items" node.
pub const DEFAULT_SMALL_THRESHOLD: f64 = 0.01;
/// Normalized radius of the clickable center circle in the Sunburst chart.
pub const SUNBURST_CENTER_R: f32 = 0.28;
/// Default number of concentric rings rendered in the Sunburst chart.
pub const SUNBURST_MAX_DEPTH: usize = 3;

/// Folders nested deeper than this are reported as unreadable instead of overflowing the stack.
const MAX_SCAN_DEPTH: usize = 128;
/// Files listed one by one per folder. The chart shows at most a hundred (1% each); the rest
/// of the margin is for the ones that grow past the threshold as others are trashed.
const MAX_FILES_PER_DIR: usize = 256;
/// Windows tells the names of one file apart only by opening it, which takes most of a scan.
/// Smaller files are counted once per name.
#[cfg(not(unix))]
const MIN_HARDLINK_CHECK: u64 = 64 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(80);
/// Narrowest Sunburst arc (radians) drawn on its own; thinner siblings are grouped.
const MIN_SUNBURST_ARC: f32 = 0.02;

/// Index of a node inside [`DiskUsageTree`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct DiskUsageNodeId(pub usize);

/// Kind of node in the disk usage tree.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum DiskUsageNodeKind {
    Directory,
    File,
    /// Aggregated bucket of small items under the threshold.
    SmallItems {
        count: u64,
    },
}

/// One node in the compact disk usage tree. Its path is [`DiskUsageTree::path`]: a drive has
/// millions of nodes, and most of each path would be repeated.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiskUsageNode {
    pub parent: Option<DiskUsageNodeId>,
    /// File name, the full path for the root, empty for [`DiskUsageNodeKind::SmallItems`].
    pub name: OsString,
    pub kind: DiskUsageNodeKind,
    pub bytes: u64,
    pub file_count: u64,
    /// Direct children sorted descending by `bytes`.
    pub children: Vec<DiskUsageNodeId>,
}

/// Compact arena-backed disk usage tree rooted at a scanned folder or drive.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiskUsageTree {
    pub root: DiskUsageNodeId,
    pub nodes: Vec<DiskUsageNode>,
    pub total_bytes: u64,
    pub total_files: u64,
    /// Folders below the root.
    pub total_dirs: u64,
    pub unreadable: u64,
    pub cloud_only_skipped: u64,
    pub hardlinks_skipped: u64,
}

/// One item prepared for display in the Treemap, Sunburst, or heaviest-items list.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayItem {
    /// `None` when this item is a synthetic grouped bucket of small siblings.
    pub node_id: Option<DiskUsageNodeId>,
    pub name: String,
    pub kind: DiskUsageNodeKind,
    pub bytes: u64,
    pub file_count: u64,
    /// Share of the focused folder's bytes (`0.0..=1.0`).
    pub share: f64,
    /// Palette group index inherited by descendants in the Sunburst view.
    pub color_index: usize,
}

/// Positioned rectangle in a squarified Treemap.
#[derive(Clone, Debug, PartialEq)]
pub struct TreemapRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub item: DisplayItem,
}

/// Concentric ring arc in a Sunburst chart.
///
/// Angles start at `0.0` at 12 o'clock (top) and increase clockwise up to `TAU`.
#[derive(Clone, Debug, PartialEq)]
pub struct SunburstArc {
    /// 1-based ring depth from the focused folder.
    pub depth: usize,
    pub start_angle: f32,
    pub end_angle: f32,
    /// Normalized inner radius (`0.0..=1.0`).
    pub inner_r: f32,
    /// Normalized outer radius (`0.0..=1.0`).
    pub outer_r: f32,
    pub item: DisplayItem,
}

/// Result of polar hit-testing a point `(x, y)` on a Sunburst chart.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SunburstHit {
    Center,
    Arc(usize),
    None,
}

/// Streaming progress emitted while scanning a folder or volume.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiskUsageProgress {
    pub files_scanned: u64,
    pub dirs_scanned: u64,
    pub bytes_scanned: u64,
    pub current_path: PathBuf,
}

/// Terminal outcome of [`scan_disk_usage`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DiskUsageOutcome {
    Completed(DiskUsageTree),
    Cancelled,
    Unreadable,
}

impl DiskUsageTree {
    /// Tree of `files` (path below `root`, with `/`, and size), for previews and tests.
    pub fn from_files<'a>(
        root: impl Into<OsString>,
        files: impl IntoIterator<Item = (&'a str, u64)>,
    ) -> Self {
        let folder = |parent, name| DiskUsageNode {
            parent,
            name,
            kind: DiskUsageNodeKind::Directory,
            bytes: 0,
            file_count: 0,
            children: Vec::new(),
        };
        let mut tree = Self {
            root: DiskUsageNodeId(0),
            nodes: vec![folder(None, root.into())],
            total_bytes: 0,
            total_files: 0,
            total_dirs: 0,
            unreadable: 0,
            cloud_only_skipped: 0,
            hardlinks_skipped: 0,
        };
        for (path, bytes) in files {
            let mut id = tree.root;
            for name in path.split('/') {
                let known = tree.nodes[id.0].children.iter().copied();
                let known = known
                    .into_iter()
                    .find(|child| tree.nodes[child.0].name == name);
                id = known.unwrap_or_else(|| {
                    let child = DiskUsageNodeId(tree.nodes.len());
                    tree.nodes.push(folder(Some(id), name.into()));
                    tree.nodes[id.0].children.push(child);
                    child
                });
            }
            tree.nodes[id.0].kind = DiskUsageNodeKind::File;
            for id in tree.ancestors(id) {
                tree.nodes[id.0].bytes += bytes;
                tree.nodes[id.0].file_count += 1;
            }
            tree.total_bytes += bytes;
            tree.total_files += 1;
        }
        for index in 0..tree.nodes.len() {
            tree.sort_children(DiskUsageNodeId(index));
        }
        tree.total_dirs = tree.count_dirs(tree.root) - 1;
        tree
    }

    /// Look up a node by its arena id.
    pub fn node(&self, id: DiskUsageNodeId) -> Option<&DiskUsageNode> {
        self.nodes.get(id.0)
    }

    /// Full path of `id`. The bucket of small items has its folder's path.
    pub fn path(&self, id: DiskUsageNodeId) -> PathBuf {
        self.ancestors(id)
            .into_iter()
            .filter_map(|id| self.node(id))
            .filter(|node| !node.name.is_empty())
            .map(|node| &node.name)
            .collect()
    }

    /// Name to show for `id`: a drive root keeps its whole path.
    pub fn display_name(&self, id: DiskUsageNodeId) -> String {
        self.node(id)
            .map(|node| display_name(Path::new(&node.name)))
            .unwrap_or_default()
    }

    /// Ancestor chain from the root (or from a removed node) down to `id`, inclusive.
    pub fn ancestors(&self, id: DiskUsageNodeId) -> Vec<DiskUsageNodeId> {
        // Parents are always stored before their children, so this ends.
        let mut chain: Vec<_> =
            std::iter::successors(Some(id), |id| self.node(*id).and_then(|n| n.parent)).collect();
        chain.reverse();
        chain
    }

    /// Whether `id` still hangs from the root, that is, it was not trashed.
    pub fn is_attached(&self, id: DiskUsageNodeId) -> bool {
        self.ancestors(id).first() == Some(&self.root)
    }

    /// Find the file or folder at `path`.
    pub fn find_by_path(&self, path: &Path) -> Option<DiskUsageNodeId> {
        let relative = path.strip_prefix(&self.node(self.root)?.name).ok()?;
        relative
            .components()
            .try_fold(self.root, |folder, component| {
                let Component::Normal(name) = component else {
                    return None;
                };
                let children = &self.node(folder)?.children;
                children
                    .iter()
                    .copied()
                    .find(|id| self.node(*id).is_some_and(|node| node.name == name))
            })
    }

    /// Return the children of `id` sorted descending by `bytes`, grouping items whose share
    /// of `id`'s bytes is strictly below `threshold` into a single `SmallItems` entry.
    pub fn compact_children(&self, id: DiskUsageNodeId, threshold: f64) -> Vec<DisplayItem> {
        let Some(parent) = self.node(id) else {
            return Vec::new();
        };
        let total = parent.bytes;
        if total == 0 || parent.children.is_empty() {
            return Vec::new();
        }
        let threshold = threshold.clamp(0.0, 0.5);
        let mut kept = Vec::new();
        let mut small_bytes = 0u64;
        let mut small_files = 0u64;
        let mut small_count = 0u64;
        let mut small_single: Option<DiskUsageNodeId> = None;

        for &child_id in &parent.children {
            let Some(child) = self.node(child_id) else {
                continue;
            };
            if child.bytes == 0 {
                continue;
            }
            match child.kind {
                DiskUsageNodeKind::SmallItems { count } => {
                    small_bytes = small_bytes.saturating_add(child.bytes);
                    small_files = small_files.saturating_add(child.file_count);
                    small_count = small_count.saturating_add(count);
                    small_single = None;
                }
                DiskUsageNodeKind::Directory | DiskUsageNodeKind::File => {
                    let share = child.bytes as f64 / total as f64;
                    if share >= threshold || kept.is_empty() {
                        let color_index = kept.len();
                        kept.push(self.display_item(child_id, child, share, color_index));
                    } else {
                        if small_count == 0 {
                            small_single = Some(child_id);
                        } else {
                            small_single = None;
                        }
                        small_bytes = small_bytes.saturating_add(child.bytes);
                        small_files = small_files.saturating_add(child.file_count);
                        small_count = small_count.saturating_add(1);
                    }
                }
            }
        }

        if small_bytes > 0 {
            let share = small_bytes as f64 / total as f64;
            let color_index = kept.len();
            if let Some((id, only)) = small_single.and_then(|id| Some((id, self.node(id)?))) {
                // Only one small real item: show it directly instead of wrapping a 1-item group.
                kept.push(self.display_item(id, only, share, color_index));
            } else {
                kept.push(DisplayItem {
                    node_id: None,
                    name: String::new(),
                    kind: DiskUsageNodeKind::SmallItems { count: small_count },
                    bytes: small_bytes,
                    file_count: small_files,
                    share,
                    color_index,
                });
            }
        }

        kept
    }

    fn display_item(
        &self,
        id: DiskUsageNodeId,
        node: &DiskUsageNode,
        share: f64,
        color_index: usize,
    ) -> DisplayItem {
        DisplayItem {
            node_id: Some(id),
            name: self.display_name(id),
            kind: node.kind,
            bytes: node.bytes,
            file_count: node.file_count,
            share,
            color_index,
        }
    }

    /// Take a trashed file or folder out of the tree and its totals, without a new scan.
    ///
    /// Returns the freed bytes, or `None` if `path` is the root or is not listed.
    pub fn remove_path(&mut self, path: &Path) -> Option<u64> {
        let target = self.find_by_path(path)?;
        let node = &self.nodes[target.0];
        let (parent, bytes, files) = (node.parent?, node.bytes, node.file_count);
        let dirs = self.count_dirs(target);

        self.nodes[target.0].parent = None;
        self.nodes[parent.0].children.retain(|id| *id != target);
        // From the parent up: each folder sorts children that are already up to date.
        for id in self.ancestors(parent).into_iter().rev() {
            let ancestor = &mut self.nodes[id.0];
            ancestor.bytes = ancestor.bytes.saturating_sub(bytes);
            ancestor.file_count = ancestor.file_count.saturating_sub(files);
            self.sort_children(id);
        }

        self.total_bytes = self.total_bytes.saturating_sub(bytes);
        self.total_files = self.total_files.saturating_sub(files);
        self.total_dirs = self.total_dirs.saturating_sub(dirs);
        Some(bytes)
    }

    /// Folders in the subtree of `id`, itself included.
    fn count_dirs(&self, id: DiskUsageNodeId) -> u64 {
        let mut pending = vec![id];
        let mut dirs = 0;
        while let Some(node) = pending.pop().and_then(|id| self.node(id)) {
            dirs += u64::from(node.kind == DiskUsageNodeKind::Directory);
            pending.extend(&node.children);
        }
        dirs
    }

    /// Remove multiple trashed paths in-place, returning total freed bytes.
    pub fn remove_paths(&mut self, paths: &[PathBuf]) -> u64 {
        let mut freed = 0u64;
        for path in paths {
            if let Some(bytes) = self.remove_path(path) {
                freed = freed.saturating_add(bytes);
            }
        }
        freed
    }

    fn sort_children(&mut self, parent_id: DiskUsageNodeId) {
        let Some(mut children) = self
            .nodes
            .get_mut(parent_id.0)
            .map(|n| std::mem::take(&mut n.children))
        else {
            return;
        };
        children.sort_by_key(|&id| {
            let bytes = self.nodes.get(id.0).map_or(0, |n| n.bytes);
            Reverse(bytes)
        });
        if let Some(parent) = self.nodes.get_mut(parent_id.0) {
            parent.children = children;
        }
    }
}

// ---------------------------------------------------------------------------
// Multi-threaded recursive scanner
// ---------------------------------------------------------------------------

#[cfg(unix)]
type HardlinkKey = (u64, u64);

#[cfg(not(unix))]
type HardlinkKey = file_id::FileId;

struct ScanContext<'a, FProg> {
    device: u64,
    cancel: &'a CancelToken,
    files_scanned: AtomicU64,
    dirs_scanned: AtomicU64,
    bytes_scanned: AtomicU64,
    unreadable: AtomicU64,
    cloud_only_skipped: AtomicU64,
    hardlinks_skipped: AtomicU64,
    seen_hardlinks: Mutex<HashSet<HardlinkKey>>,
    progress_gate: Mutex<(Option<Instant>, &'a mut FProg)>,
}

impl<'a, FProg: FnMut(DiskUsageProgress)> ScanContext<'a, FProg> {
    fn maybe_report(&self, current_path: &Path) {
        // Another thread is reporting: its numbers are as good as these.
        let Some(mut gate) = self.progress_gate.try_lock() else {
            return;
        };
        let now = Instant::now();
        if gate
            .0
            .is_none_or(|last| now.duration_since(last) >= PROGRESS_INTERVAL)
        {
            gate.0 = Some(now);
            (gate.1)(DiskUsageProgress {
                files_scanned: self.files_scanned.load(Ordering::Relaxed),
                dirs_scanned: self.dirs_scanned.load(Ordering::Relaxed),
                bytes_scanned: self.bytes_scanned.load(Ordering::Relaxed),
                current_path: current_path.to_path_buf(),
            });
        }
    }

    fn record_hardlink_if_duplicate(&self, entry: &fs::DirEntry, meta: &Metadata) -> bool {
        #[cfg(unix)]
        {
            let _ = entry;
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() <= 1 {
                return false;
            }
            let key = (meta.dev(), meta.ino());
            let mut seen = self.seen_hardlinks.lock();
            if !seen.insert(key) {
                self.hardlinks_skipped.fetch_add(1, Ordering::Relaxed);
                return true;
            }
            false
        }
        #[cfg(not(unix))]
        {
            if meta.len() < MIN_HARDLINK_CHECK {
                return false;
            }
            let Ok(id) = file_id::get_file_id(entry.path()) else {
                return false;
            };
            let mut seen = self.seen_hardlinks.lock();
            if !seen.insert(id) {
                self.hardlinks_skipped.fetch_add(1, Ordering::Relaxed);
                return true;
            }
            false
        }
    }
}

/// Intermediate recursive tree node built in parallel before flattening into the arena.
struct RawNode {
    name: OsString,
    kind: DiskUsageNodeKind,
    bytes: u64,
    file_count: u64,
    children: Vec<RawNode>,
}

/// Run the scan on its own threads: it must not hold the shared pool, which also fills folder
/// listings.
fn on_scan_pool<R: Send>(work: impl FnOnce() -> R + Send) -> R {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get() / 2)
        .clamp(1, 8);
    match rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|index| format!("cajonera-disk-usage-{index}"))
        // Nested folders recurse, and a waiting thread runs other folders on the same stack.
        .stack_size(16 * 1024 * 1024)
        .build()
    {
        Ok(pool) => pool.install(work),
        Err(error) => {
            tracing::warn!(%error, "could not start the disk usage threads");
            work()
        }
    }
}

/// Recursively scan `root` on the same filesystem without following symlinks/junctions or
/// hydrating Windows cloud-only files.
///
/// Progress is streamed via `on_progress` (throttled ~80ms) and cancellation is checked
/// cooperatively via `cancel`.
pub fn scan_disk_usage<FProg>(
    root: &Path,
    cancel: &CancelToken,
    mut on_progress: FProg,
) -> DiskUsageOutcome
where
    FProg: FnMut(DiskUsageProgress) + Send,
{
    if cancel.is_cancelled() {
        return DiskUsageOutcome::Cancelled;
    }

    // The root itself may be a symlinked folder the user explicitly asked to inspect;
    // nothing below it will be followed.
    let root_meta = match fs::metadata(root) {
        Ok(meta) if meta.is_dir() => meta,
        _ => return DiskUsageOutcome::Unreadable,
    };

    // Verify the root can actually be read before launching parallel work.
    if fs::read_dir(root).is_err() {
        return DiskUsageOutcome::Unreadable;
    }

    let ctx = ScanContext {
        device: device_id(&root_meta),
        cancel,
        files_scanned: AtomicU64::new(0),
        dirs_scanned: AtomicU64::new(0),
        bytes_scanned: AtomicU64::new(0),
        unreadable: AtomicU64::new(0),
        cloud_only_skipped: AtomicU64::new(0),
        hardlinks_skipped: AtomicU64::new(0),
        seen_hardlinks: Mutex::new(HashSet::new()),
        progress_gate: Mutex::new((None, &mut on_progress)),
    };

    let name = root.as_os_str().to_owned();
    let Some(raw_root) = on_scan_pool(|| scan_dir_raw(root, name, 0, &ctx)) else {
        return DiskUsageOutcome::Cancelled;
    };

    if cancel.is_cancelled() {
        return DiskUsageOutcome::Cancelled;
    }

    let mut nodes = Vec::new();
    let root_id = flatten_raw(raw_root, None, &mut nodes);
    let total_bytes = nodes[root_id.0].bytes;
    let total_files = ctx.files_scanned.load(Ordering::Relaxed);
    let total_dirs = ctx.dirs_scanned.load(Ordering::Relaxed).saturating_sub(1);

    DiskUsageOutcome::Completed(DiskUsageTree {
        root: root_id,
        nodes,
        total_bytes,
        total_files,
        total_dirs,
        unreadable: ctx.unreadable.load(Ordering::Relaxed),
        cloud_only_skipped: ctx.cloud_only_skipped.load(Ordering::Relaxed),
        hardlinks_skipped: ctx.hardlinks_skipped.load(Ordering::Relaxed),
    })
}

fn scan_dir_raw<FProg: FnMut(DiskUsageProgress) + Send>(
    dir: &Path,
    name: OsString,
    depth: usize,
    ctx: &ScanContext<'_, FProg>,
) -> Option<RawNode> {
    if ctx.cancel.is_cancelled() {
        return None;
    }

    ctx.dirs_scanned.fetch_add(1, Ordering::Relaxed);
    ctx.maybe_report(dir);

    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => {
            ctx.unreadable.fetch_add(1, Ordering::Relaxed);
            return Some(RawNode {
                name,
                kind: DiskUsageNodeKind::Directory,
                bytes: 0,
                file_count: 0,
                children: Vec::new(),
            });
        }
    };

    let mut subdirs: Vec<OsString> = Vec::new();
    let mut files: Vec<RawNode> = Vec::new();
    let mut own_bytes = 0u64;
    let mut own_files = 0u64;

    for entry in entries {
        if ctx.cancel.is_cancelled() {
            return None;
        }
        let Ok(entry) = entry else {
            ctx.unreadable.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        let Ok(meta) = entry.metadata() else {
            ctx.unreadable.fetch_add(1, Ordering::Relaxed);
            continue;
        };
        // On Windows this also covers junctions and drives mounted in a folder, but not the
        // folders of a sync client, which are reparse points too.
        if meta.is_symlink() || device_id(&meta) != ctx.device {
            continue;
        }
        if crate::platform::is_online_only(&meta) {
            ctx.cloud_only_skipped.fetch_add(1, Ordering::Relaxed);
            continue;
        }

        if meta.is_dir() {
            if depth + 1 < MAX_SCAN_DEPTH {
                subdirs.push(entry.file_name());
            } else {
                ctx.unreadable.fetch_add(1, Ordering::Relaxed);
            }
        } else if meta.is_file() {
            if ctx.record_hardlink_if_duplicate(&entry, &meta) {
                continue;
            }
            let size = file_size(&meta);
            own_bytes = own_bytes.saturating_add(size);
            own_files = own_files.saturating_add(1);
            ctx.files_scanned.fetch_add(1, Ordering::Relaxed);
            ctx.bytes_scanned.fetch_add(size, Ordering::Relaxed);
            files.push(RawNode {
                name: entry.file_name(),
                kind: DiskUsageNodeKind::File,
                bytes: size,
                file_count: 1,
                children: Vec::new(),
            });
        }
    }

    // Compact huge flat directories so we retain the largest files and roll the tail into
    // a single `SmallItems` node.
    if files.len() > MAX_FILES_PER_DIR {
        files.sort_by_key(|f| Reverse(f.bytes));
        let tail = files.split_off(MAX_FILES_PER_DIR);
        let tail_count = tail.len() as u64;
        let tail_bytes = tail.iter().fold(0u64, |acc, f| acc.saturating_add(f.bytes));
        if tail_bytes > 0 {
            files.push(RawNode {
                name: OsString::new(),
                kind: DiskUsageNodeKind::SmallItems { count: tail_count },
                bytes: tail_bytes,
                file_count: tail_count,
                children: Vec::new(),
            });
        }
    }

    let child_dirs: Vec<RawNode> = subdirs
        .into_par_iter()
        .map(|name| scan_dir_raw(&dir.join(&name), name, depth + 1, ctx))
        .collect::<Option<_>>()?;

    let mut total_bytes = own_bytes;
    let mut total_files = own_files;
    let mut children = Vec::with_capacity(files.len() + child_dirs.len());
    children.extend(files);
    for sub in child_dirs {
        total_bytes = total_bytes.saturating_add(sub.bytes);
        total_files = total_files.saturating_add(sub.file_count);
        children.push(sub);
    }
    children.sort_by_key(|c| Reverse(c.bytes));

    Some(RawNode {
        name,
        kind: DiskUsageNodeKind::Directory,
        bytes: total_bytes,
        file_count: total_files,
        children,
    })
}

fn flatten_raw(
    raw: RawNode,
    parent: Option<DiskUsageNodeId>,
    out: &mut Vec<DiskUsageNode>,
) -> DiskUsageNodeId {
    let id = DiskUsageNodeId(out.len());
    out.push(DiskUsageNode {
        parent,
        name: raw.name,
        kind: raw.kind,
        bytes: raw.bytes,
        file_count: raw.file_count,
        children: Vec::with_capacity(raw.children.len()),
    });
    let mut child_ids = Vec::with_capacity(raw.children.len());
    for child in raw.children {
        child_ids.push(flatten_raw(child, Some(id), out));
    }
    out[id.0].children = child_ids;
    id
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(unix)]
fn device_id(meta: &Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::dev(meta)
}

/// Windows drives mounted in a folder are reparse points, already skipped as links.
#[cfg(not(unix))]
fn device_id(_meta: &Metadata) -> u64 {
    0
}

/// Space a file takes. Holes in a sparse file, and files a Mac keeps only in iCloud, have a
/// length but no blocks.
#[cfg(unix)]
fn file_size(meta: &Metadata) -> u64 {
    let blocks = std::os::unix::fs::MetadataExt::blocks(meta);
    meta.len().min(blocks.saturating_mul(512))
}

#[cfg(not(unix))]
fn file_size(meta: &Metadata) -> u64 {
    meta.len()
}

// ---------------------------------------------------------------------------
// Squarified Treemap layout (Bruls, Huizing, van Wijk)
// ---------------------------------------------------------------------------

/// Compute a squarified Treemap layout for the compacted children of `focus` inside a
/// rectangle of size `width × height`.
pub fn layout_treemap(
    tree: &DiskUsageTree,
    focus: DiskUsageNodeId,
    width: f32,
    height: f32,
    threshold: f64,
) -> Vec<TreemapRect> {
    if width <= 0.0 || height <= 0.0 {
        return Vec::new();
    }
    let items = tree.compact_children(focus, threshold);
    let total_bytes: u64 = items
        .iter()
        .fold(0u64, |acc, item| acc.saturating_add(item.bytes));
    if items.is_empty() || total_bytes == 0 {
        return Vec::new();
    }

    let total_area = (width as f64) * (height as f64);
    let areas: Vec<f64> = items
        .iter()
        .map(|item| (item.bytes as f64 / total_bytes as f64) * total_area)
        .collect();

    let mut out = Vec::with_capacity(items.len());
    let mut rx = 0.0f64;
    let mut ry = 0.0f64;
    let mut rw = width as f64;
    let mut rh = height as f64;

    let mut idx = 0usize;
    while idx < items.len() {
        let short_side = rw.min(rh).max(1e-6);
        let mut row_end = idx + 1;
        let mut row_sum = areas[idx];
        let mut best_worst = worst_aspect(&areas[idx..row_end], row_sum, short_side);

        while row_end < items.len() {
            let candidate_sum = row_sum + areas[row_end];
            let candidate_worst = worst_aspect(&areas[idx..=row_end], candidate_sum, short_side);
            if candidate_worst <= best_worst {
                row_sum = candidate_sum;
                best_worst = candidate_worst;
                row_end += 1;
            } else {
                break;
            }
        }

        // Lay out items[idx..row_end] along the shorter side of the remaining rectangle.
        if rw >= rh {
            let strip_w = (row_sum / rh.max(1e-6)).min(rw);
            let mut cy = ry;
            for (i, item) in items[idx..row_end].iter().enumerate() {
                let h = if i + 1 == row_end - idx {
                    (ry + rh - cy).max(0.0)
                } else {
                    (areas[idx + i] / strip_w.max(1e-6)).max(0.0)
                };
                out.push(TreemapRect {
                    x: rx as f32,
                    y: cy as f32,
                    w: strip_w as f32,
                    h: h as f32,
                    item: item.clone(),
                });
                cy += h;
            }
            rx += strip_w;
            rw = (rw - strip_w).max(0.0);
        } else {
            let strip_h = (row_sum / rw.max(1e-6)).min(rh);
            let mut cx = rx;
            for (i, item) in items[idx..row_end].iter().enumerate() {
                let w = if i + 1 == row_end - idx {
                    (rx + rw - cx).max(0.0)
                } else {
                    (areas[idx + i] / strip_h.max(1e-6)).max(0.0)
                };
                out.push(TreemapRect {
                    x: cx as f32,
                    y: ry as f32,
                    w: w as f32,
                    h: strip_h as f32,
                    item: item.clone(),
                });
                cx += w;
            }
            ry += strip_h;
            rh = (rh - strip_h).max(0.0);
        }

        idx = row_end;
    }

    out
}

fn worst_aspect(row: &[f64], sum: f64, short_side: f64) -> f64 {
    if row.is_empty() || sum <= 0.0 || short_side <= 0.0 {
        return f64::INFINITY;
    }
    let mut min_a = f64::INFINITY;
    let mut max_a = 0.0f64;
    for &a in row {
        if a > 0.0 {
            min_a = min_a.min(a);
            max_a = max_a.max(a);
        }
    }
    if min_a == f64::INFINITY || max_a <= 0.0 {
        return f64::INFINITY;
    }
    let s2 = sum * sum;
    let w2 = short_side * short_side;
    ((w2 * max_a) / s2).max(s2 / (w2 * min_a))
}

// ---------------------------------------------------------------------------
// Sunburst layout & polar hit testing
// ---------------------------------------------------------------------------

/// Compute concentric Sunburst ring arcs for `focus` up to `max_depth` levels.
pub fn layout_sunburst(
    tree: &DiskUsageTree,
    focus: DiskUsageNodeId,
    max_depth: usize,
    threshold: f64,
) -> Vec<SunburstArc> {
    if max_depth == 0 {
        return Vec::new();
    }
    let Some(root) = tree.node(focus) else {
        return Vec::new();
    };
    if root.bytes == 0 {
        return Vec::new();
    }

    let layout = SunburstLayout {
        tree,
        total: root.bytes,
        max_depth,
        threshold,
    };
    let mut arcs = Vec::new();
    layout.ring(focus, 1, (0.0, TAU), None, &mut arcs);
    arcs
}

struct SunburstLayout<'a> {
    tree: &'a DiskUsageTree,
    /// Bytes of the focused folder.
    total: u64,
    max_depth: usize,
    threshold: f64,
}

impl SunburstLayout<'_> {
    /// Lay out the children of `node_id` in ring `depth`, between two angles.
    fn ring(
        &self,
        node_id: DiskUsageNodeId,
        depth: usize,
        (start, end): (f32, f32),
        inherited_color: Option<usize>,
        out: &mut Vec<SunburstArc>,
    ) {
        let span = end - start;
        let narrow = f64::from(MIN_SUNBURST_ARC / span);
        let items = self
            .tree
            .compact_children(node_id, self.threshold.max(narrow));
        let bytes: u64 = items.iter().map(|item| item.bytes).sum();
        let thickness = (1.0 - SUNBURST_CENTER_R) / self.max_depth as f32;
        let inner_r = SUNBURST_CENTER_R + (depth - 1) as f32 * thickness;
        let count = items.len();
        let mut cursor = start;

        for (index, mut item) in items.into_iter().enumerate() {
            let arc_end = if index + 1 == count {
                end
            } else {
                (cursor + span * (item.bytes as f64 / bytes as f64) as f32).min(end)
            };
            item.share = item.bytes as f64 / self.total as f64;
            item.color_index = inherited_color.unwrap_or(item.color_index);
            let color = item.color_index;
            let folder = item
                .node_id
                .filter(|_| item.kind == DiskUsageNodeKind::Directory);
            out.push(SunburstArc {
                depth,
                start_angle: cursor,
                end_angle: arc_end,
                inner_r,
                outer_r: inner_r + thickness,
                item,
            });
            if let Some(folder) = folder
                && depth < self.max_depth
                && arc_end - cursor >= MIN_SUNBURST_ARC * 2.0
            {
                self.ring(folder, depth + 1, (cursor, arc_end), Some(color), out);
            }
            cursor = arc_end;
        }
    }
}

/// Hit-test a local point `(x, y)` inside a square Sunburst canvas of side `size`.
pub fn hit_test_sunburst(arcs: &[SunburstArc], x: f32, y: f32, size: f32) -> SunburstHit {
    if size <= 0.0 {
        return SunburstHit::None;
    }
    let half = size * 0.5;
    let radius = (half - 2.0).max(1.0);
    let dx = x - half;
    let dy = y - half;
    let r_norm = (dx * dx + dy * dy).sqrt() / radius;
    if r_norm > 1.0 {
        return SunburstHit::None;
    }
    if r_norm <= SUNBURST_CENTER_R {
        return SunburstHit::Center;
    }
    // Convert standard atan2 (0 = east, CCW/CW) to 0 = 12 o'clock (north), increasing clockwise.
    let angle = (dy.atan2(dx) + FRAC_PI_2).rem_euclid(TAU);
    for (index, arc) in arcs.iter().enumerate() {
        if r_norm >= arc.inner_r
            && r_norm <= arc.outer_r
            && angle >= arc.start_angle
            && angle <= arc.end_angle
        {
            return SunburstHit::Arc(index);
        }
    }
    SunburstHit::None
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn scan(root: &Path) -> DiskUsageTree {
        match scan_disk_usage(root, &CancelToken::default(), |_| {}) {
            DiskUsageOutcome::Completed(tree) => tree,
            other => panic!("expected completed scan, got {other:?}"),
        }
    }

    #[test]
    fn scans_nested_directories_and_sorts_largest_first() {
        let root = tempdir().unwrap();
        let big_dir = root.path().join("media");
        let small_dir = root.path().join("docs");
        fs::create_dir_all(&big_dir).unwrap();
        fs::create_dir_all(&small_dir).unwrap();
        fs::write(big_dir.join("movie.mkv"), vec![1u8; 8_000]).unwrap();
        fs::write(big_dir.join("clip.mp4"), vec![2u8; 2_000]).unwrap();
        fs::write(small_dir.join("readme.md"), vec![3u8; 1_000]).unwrap();
        fs::write(root.path().join("archive.tar"), vec![4u8; 4_000]).unwrap();

        let mut progress_calls = 0usize;
        let outcome = scan_disk_usage(root.path(), &CancelToken::default(), |_| {
            progress_calls += 1;
        });
        let DiskUsageOutcome::Completed(tree) = outcome else {
            panic!("expected Completed, got {outcome:?}");
        };

        assert!(progress_calls >= 1);
        assert_eq!(tree.total_bytes, 15_000);
        assert_eq!(tree.total_files, 4);
        assert_eq!(tree.total_dirs, 2);
        assert_eq!(tree.path(tree.root), root.path());

        let root_node = tree.node(tree.root).unwrap();
        assert_eq!(root_node.bytes, 15_000);
        assert_eq!(root_node.children.len(), 3);
        // Sorted descending: media (10_000), archive.tar (4_000), docs (1_000).
        let c0 = tree.node(root_node.children[0]).unwrap();
        let c1 = tree.node(root_node.children[1]).unwrap();
        let c2 = tree.node(root_node.children[2]).unwrap();
        assert_eq!(c0.name, "media");
        assert_eq!(tree.path(root_node.children[0]), big_dir);
        assert_eq!(c0.bytes, 10_000);
        assert_eq!(c1.name, "archive.tar");
        assert_eq!(c1.bytes, 4_000);
        assert_eq!(c2.name, "docs");
        assert_eq!(c2.bytes, 1_000);
    }

    #[test]
    fn honors_cancellation() {
        let root = tempdir().unwrap();
        fs::write(root.path().join("a.bin"), vec![0u8; 1024]).unwrap();

        let cancel = CancelToken::default();
        cancel.cancel();
        let outcome = scan_disk_usage(root.path(), &cancel, |_| {});
        assert_eq!(outcome, DiskUsageOutcome::Cancelled);
    }

    #[test]
    fn deduplicates_hard_links() {
        let root = tempdir().unwrap();
        let original = root.path().join("orig.bin");
        let linked = root.path().join("link.bin");
        fs::write(&original, vec![7u8; 65_536]).unwrap();
        if fs::hard_link(&original, &linked).is_err() {
            // Filesystem does not support hard links; skip gracefully.
            return;
        }

        let tree = scan(root.path());
        assert_eq!(tree.total_bytes, 65_536);
        assert_eq!(tree.hardlinks_skipped, 1);
    }

    #[test]
    fn groups_small_items_under_threshold() {
        let root = tempdir().unwrap();
        // Total = 10_000 + 50 + 40 + 30 = 10_120.
        // Each tiny file is < 0.5% (< 1% threshold), so all three collapse into one SmallItems bucket.
        fs::write(root.path().join("huge.bin"), vec![1u8; 10_000]).unwrap();
        fs::write(root.path().join("tiny1.txt"), vec![2u8; 50]).unwrap();
        fs::write(root.path().join("tiny2.txt"), vec![3u8; 40]).unwrap();
        fs::write(root.path().join("tiny3.txt"), vec![4u8; 30]).unwrap();

        let tree = scan(root.path());

        let items = tree.compact_children(tree.root, DEFAULT_SMALL_THRESHOLD);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "huge.bin");
        assert_eq!(items[0].bytes, 10_000);
        assert_eq!(items[1].kind, DiskUsageNodeKind::SmallItems { count: 3 });
        assert_eq!(items[1].bytes, 120);
        assert!(items[1].node_id.is_none());
    }

    #[test]
    fn remove_path_updates_ancestors_without_rescan() {
        let root = tempdir().unwrap();
        let sub = root.path().join("sub");
        fs::create_dir_all(&sub).unwrap();
        let target = sub.join("delete_me.bin");
        fs::write(&target, vec![1u8; 6_000]).unwrap();
        fs::write(sub.join("keep.bin"), vec![2u8; 2_000]).unwrap();
        fs::write(root.path().join("other.bin"), vec![3u8; 3_000]).unwrap();

        let mut tree = scan(root.path());
        assert_eq!(tree.total_bytes, 11_000);

        let freed = tree.remove_path(&target);
        assert_eq!(freed, Some(6_000));
        assert_eq!(tree.total_bytes, 5_000);
        assert_eq!(tree.total_files, 2);
        assert!(tree.find_by_path(&target).is_none());

        // Parent `sub` should now have 2_000 bytes and sort AFTER `other.bin` (3_000 bytes).
        let root_node = tree.node(tree.root).unwrap();
        let first = tree.node(root_node.children[0]).unwrap();
        let second = tree.node(root_node.children[1]).unwrap();
        assert_eq!(first.name, "other.bin");
        assert_eq!(second.name, "sub");
        assert_eq!(second.bytes, 2_000);
    }

    #[test]
    fn small_parts_do_not_flood_the_sunburst() {
        let names: Vec<String> = (0..90)
            .flat_map(|folder| (0..90).map(move |file| format!("{folder}/{file}")))
            .collect();
        let tree =
            DiskUsageTree::from_files("/demo", names.iter().map(|name| (name.as_str(), 1_000)));
        assert_eq!(
            (tree.total_files, tree.total_dirs, tree.total_bytes),
            (8_100, 90, 8_100_000)
        );
        let arcs = layout_sunburst(&tree, tree.root, SUNBURST_MAX_DEPTH, 0.01);
        assert!(arcs.len() < 700, "{} arcs", arcs.len());
        assert!(arcs.iter().all(|arc| arc.end_angle > arc.start_angle));
    }

    #[test]
    fn trashing_a_folder_forgets_everything_inside() {
        let root = tempdir().unwrap();
        let deep = root.path().join("sub").join("deep");
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("a.bin"), vec![1u8; 500]).unwrap();
        fs::write(root.path().join("b.bin"), vec![1u8; 100]).unwrap();
        let mut tree = scan(root.path());
        let inner = tree.find_by_path(&deep.join("a.bin")).unwrap();
        assert!(tree.is_attached(inner));

        assert_eq!(
            tree.remove_paths(&[
                root.path().join("sub"),
                deep.join("a.bin"),
                root.path().to_path_buf(),
                PathBuf::from("/elsewhere"),
            ]),
            500
        );
        assert!(!tree.is_attached(inner));
        assert!(tree.find_by_path(&deep).is_none());
        assert_eq!(
            (tree.total_bytes, tree.total_files, tree.total_dirs),
            (100, 1, 0)
        );
    }

    #[test]
    fn a_large_flat_folder_keeps_only_its_largest_files() {
        let root = tempdir().unwrap();
        for index in 0..MAX_FILES_PER_DIR + 40 {
            fs::write(root.path().join(format!("{index}")), vec![0u8; index + 1]).unwrap();
        }
        let tree = scan(root.path());
        let children = &tree.node(tree.root).unwrap().children;
        assert_eq!(children.len(), MAX_FILES_PER_DIR + 1);
        let bucket = children
            .iter()
            .filter_map(|id| tree.node(*id))
            .find(|node| matches!(node.kind, DiskUsageNodeKind::SmallItems { .. }))
            .unwrap();
        assert_eq!(bucket.kind, DiskUsageNodeKind::SmallItems { count: 40 });
        assert_eq!(bucket.bytes, (1..=40).sum::<u64>());
        assert_eq!(tree.total_files, MAX_FILES_PER_DIR as u64 + 40);
    }

    #[test]
    fn links_to_folders_are_not_followed() {
        let outside = tempdir().unwrap();
        fs::write(outside.path().join("big"), vec![0u8; 9_000]).unwrap();
        let root = tempdir().unwrap();
        fs::write(root.path().join("own"), vec![0u8; 10]).unwrap();
        let link = root.path().join("link");
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();
        // Junctions need no privilege and are how Windows mounts a drive inside a folder.
        #[cfg(windows)]
        assert!(
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(&link)
                .arg(outside.path())
                .output()
                .unwrap()
                .status
                .success()
        );
        assert!(link.join("big").exists());
        assert_eq!(scan(root.path()).total_bytes, 10);
    }

    #[test]
    fn treemap_layout_conserves_area_and_stays_in_bounds() {
        let root = tempdir().unwrap();
        fs::write(root.path().join("a.bin"), vec![0u8; 6_000]).unwrap();
        fs::write(root.path().join("b.bin"), vec![0u8; 3_000]).unwrap();
        fs::write(root.path().join("c.bin"), vec![0u8; 1_000]).unwrap();

        let tree = scan(root.path());

        let (w, h) = (400.0, 300.0);
        let rects = layout_treemap(&tree, tree.root, w, h, DEFAULT_SMALL_THRESHOLD);
        assert_eq!(rects.len(), 3);

        let mut area_sum = 0.0f32;
        for r in &rects {
            assert!(r.x >= -0.01 && r.y >= -0.01);
            assert!(r.x + r.w <= w + 0.1);
            assert!(r.y + r.h <= h + 0.1);
            assert!(r.w > 0.0 && r.h > 0.0);
            area_sum += r.w * r.h;
        }
        assert!((area_sum - w * h).abs() < 1.0, "area_sum={area_sum}");
    }

    #[test]
    fn sunburst_layout_and_hit_testing() {
        let root = tempdir().unwrap();
        let sub = root.path().join("folder");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("inner.bin"), vec![0u8; 5_000]).unwrap();
        fs::write(root.path().join("top.bin"), vec![0u8; 5_000]).unwrap();

        let tree = scan(root.path());

        let arcs = layout_sunburst(&tree, tree.root, 2, DEFAULT_SMALL_THRESHOLD);
        // Depth 1: folder (50%), top.bin (50%). Depth 2: inner.bin inside folder.
        let depth1: Vec<&SunburstArc> = arcs.iter().filter(|a| a.depth == 1).collect();
        let depth2: Vec<&SunburstArc> = arcs.iter().filter(|a| a.depth == 2).collect();
        assert_eq!(depth1.len(), 2);
        assert_eq!(depth2.len(), 1);
        let total_span: f32 = depth1.iter().map(|a| a.end_angle - a.start_angle).sum();
        assert!((total_span - TAU).abs() < 1e-3);

        // Shares are always of the focused folder, also in the outer rings.
        assert!((depth2[0].item.share - 0.5).abs() < 1e-9);

        // Center hit test.
        let size = 300.0;
        assert_eq!(
            hit_test_sunburst(&arcs, size * 0.5, size * 0.5, size),
            SunburstHit::Center
        );
        // Outside circle hit test.
        assert_eq!(hit_test_sunburst(&arcs, 0.0, 0.0, size), SunburstHit::None);
        // First ring right side (3 o'clock = PI/2 clockwise from 12 o'clock) hits first arc.
        let mid_r = (depth1[0].inner_r + depth1[0].outer_r) * 0.5 * (size * 0.5 - 2.0);
        assert!(matches!(
            hit_test_sunburst(&arcs, size * 0.5 + mid_r, size * 0.5, size),
            SunburstHit::Arc(_)
        ));
    }
}
