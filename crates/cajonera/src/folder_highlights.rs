//! Bounded off-thread folder highlight sampler for Icons view hover previews.
//!
//! Hovering a folder tile in Icons view (`IconSize >= 64` px) waits for a short
//! dwell ([`HOVER_DWELL`]), then runs a non-recursive bounded directory scan on
//! a background thread (`rune::task::spawn_reply`) to pick up to 3 decodable
//! image or video files. Those paths are routed through the existing `cajonera-core::thumb`
//! pipeline (`ThumbClass::Px128`), and decoded pixels are kept in a small per-pane
//! LRU cache keyed by `(dir_path, mtime, show_hidden)`.
//!
//! Moving the pointer away immediately cancels the active [`CancelToken`] and
//! drops any stale worker replies. The Rune UI thread never touches the filesystem.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use cajonera_core::thumb::{DEFAULT_MAX_SOURCE_BYTES, is_video_path};
use cajonera_core::{CancelToken, Command, Generation, PaneId, ThumbClass, ViewMode};
use rune::{Pixels, Tx};

use crate::state::AppState;
use crate::views::files::FilesHost;

/// Pointer rest duration before opening a folder highlight and scanning.
pub const HOVER_DWELL: Duration = Duration::from_millis(150);
/// Minimum icon size (in logical px) for folder hover highlights (matches `IconSize::MIN`).
pub const MIN_ICON_SIZE: f32 = 48.0;
/// Maximum directory entries inspected during one non-recursive scan.
pub const MAX_SCAN_ENTRIES: usize = 128;
/// Maximum preview images surfaced per folder.
pub const MAX_HIGHLIGHTS: usize = 3;
/// Maximum cached folders kept per pane.
pub const PER_PANE_LRU_CAPACITY: usize = 32;
/// Hard cap on tracked pending thumbnail requests.
const PENDING_THUMB_CAP: usize = 128;

/// Cache key for one folder's sampled highlights.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct HighlightKey {
    /// Directory path.
    pub dir: PathBuf,
    /// Directory mtime as known from the listing metadata.
    pub mtime: Option<SystemTime>,
    /// Whether hidden files were included when sampling.
    pub show_hidden: bool,
}

/// Cached highlight state for one folder.
#[derive(Clone, Default)]
pub struct HighlightEntry {
    /// Up to [`MAX_HIGHLIGHTS`] sampled image paths, in deterministic order.
    pub paths: Vec<PathBuf>,
    /// Decoded RGBA pixels for each path that has finished thumbnailing.
    pub thumbs: HashMap<PathBuf, Pixels>,
    /// Paths already queued with `Command::ThumbPath`.
    pub requested: HashSet<PathBuf>,
}

impl HighlightEntry {
    /// Ready preview pixels in sampled order (at most [`MAX_HIGHLIGHTS`]).
    pub fn ready_pixels(&self) -> Vec<Pixels> {
        self.paths
            .iter()
            .filter_map(|p| self.thumbs.get(p).cloned())
            .take(MAX_HIGHLIGHTS)
            .collect()
    }
}

/// Small per-pane LRU cache of folder highlights.
#[derive(Default)]
pub struct PaneHighlightCache {
    order: VecDeque<HighlightKey>,
    map: HashMap<HighlightKey, HighlightEntry>,
}

impl PaneHighlightCache {
    /// Looks up a cached folder entry without mutating LRU order (for view renders).
    pub fn get(&self, key: &HighlightKey) -> Option<&HighlightEntry> {
        self.map.get(key)
    }

    /// Looks up a cached folder entry mutably and promotes it to most-recently used.
    pub fn get_mut(&mut self, key: &HighlightKey) -> Option<&mut HighlightEntry> {
        if self.map.contains_key(key) {
            self.touch(key);
            self.map.get_mut(key)
        } else {
            None
        }
    }

    /// Inserts or replaces an entry, evicting the oldest entry if over capacity.
    pub fn insert(&mut self, key: HighlightKey, entry: HighlightEntry) {
        if self.map.contains_key(&key) {
            self.touch(&key);
        } else {
            self.order.push_back(key.clone());
        }
        self.map.insert(key, entry);
        while self.order.len() > PER_PANE_LRU_CAPACITY {
            if let Some(evicted) = self.order.pop_front() {
                self.map.remove(&evicted);
            }
        }
    }

    /// Removes any cached entries for `dir`.
    pub fn invalidate_dir(&mut self, dir: &Path) {
        self.order.retain(|k| k.dir != dir);
        self.map.retain(|k, _| k.dir != dir);
    }

    /// Drops every cached entry in this pane.
    pub fn clear(&mut self) {
        self.order.clear();
        self.map.clear();
    }

    fn touch(&mut self, key: &HighlightKey) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
            self.order.push_back(key.clone());
        }
    }
}

/// Active hover candidate in a pane's Icons view.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HoverTarget {
    pub pane: PaneId,
    pub key: HighlightKey,
}

struct PendingScan {
    target: HoverTarget,
    reply: rune::task::Reply<Vec<PathBuf>>,
}

struct PendingThumb {
    pane: PaneId,
    key: HighlightKey,
    image_path: PathBuf,
}

/// App-level state for folder hover highlights.
#[derive(Default)]
pub struct FolderHighlights {
    hovered: Option<HoverTarget>,
    dwell_due: Option<Instant>,
    dwell_passed: bool,
    needs_animate: bool,
    cancel: CancelToken,
    pending_scan: Option<PendingScan>,
    pending_thumbs: HashMap<Generation, PendingThumb>,
    caches: HashMap<PaneId, PaneHighlightCache>,
}

impl Drop for FolderHighlights {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl FolderHighlights {
    /// Updates the hovered folder target. Moving to a different folder or leaving
    /// cancels any in-flight scan immediately.
    pub fn set_hover(&mut self, target: Option<HoverTarget>, now: Instant) -> bool {
        if self.hovered == target {
            return false;
        }
        self.cancel.cancel();
        self.pending_scan = None;
        self.hovered = target;
        self.dwell_passed = false;
        self.dwell_due = self.hovered.as_ref().map(|_| now + HOVER_DWELL);
        true
    }

    /// Clears hover if it matches `pane` and `dir`.
    pub fn clear_hover_if(&mut self, pane: PaneId, dir: &Path) -> bool {
        if self
            .hovered
            .as_ref()
            .is_some_and(|h| h.pane == pane && h.key.dir == dir)
        {
            self.set_hover(None, Instant::now())
        } else {
            false
        }
    }

    /// Clears any active hover (e.g. when a drag starts, mode changes, or pane switches).
    pub fn clear_hover(&mut self) -> bool {
        self.set_hover(None, Instant::now())
    }

    /// Whether `dir` in `pane` is currently in its open-hover state (dwell passed).
    pub fn is_open(&self, pane: PaneId, dir: &Path) -> bool {
        self.dwell_passed
            && self
                .hovered
                .as_ref()
                .is_some_and(|h| h.pane == pane && h.key.dir == dir)
    }

    /// Decoded highlight thumbnails ready to fan out for `(pane, dir, mtime, show_hidden)`.
    pub fn pixels_for(
        &self,
        pane: PaneId,
        dir: &Path,
        mtime: Option<SystemTime>,
        show_hidden: bool,
    ) -> Vec<Pixels> {
        let Some(cache) = self.caches.get(&pane) else {
            return Vec::new();
        };
        let key = HighlightKey {
            dir: dir.to_path_buf(),
            mtime,
            show_hidden,
        };
        if let Some(entry) = cache.get(&key) {
            return entry.ready_pixels();
        }
        // If hover began before metadata filled `entry.modified`, reuse the
        // `mtime: None` entry so decoded cards still show on the first hover.
        if mtime.is_some() {
            let fallback = HighlightKey {
                dir: dir.to_path_buf(),
                mtime: None,
                show_hidden,
            };
            if let Some(entry) = cache.get(&fallback) {
                return entry.ready_pixels();
            }
        }
        Vec::new()
    }

    /// Invalidates cached highlights for one pane (on F5 reload, suspend, or overflow).
    pub fn invalidate_pane(&mut self, pane: PaneId) {
        if let Some(cache) = self.caches.get_mut(&pane) {
            cache.clear();
        }
        self.pending_thumbs.retain(|_, p| p.pane != pane);
        if self.hovered.as_ref().is_some_and(|h| h.pane == pane) {
            self.cancel.cancel();
            self.pending_scan = None;
        }
    }

    /// Invalidates cached highlights for a specific directory (and its parent) in a pane
    /// when watcher `DirChanged` reports a change.
    pub fn invalidate_path(&mut self, pane: PaneId, changed_path: &Path) {
        if let Some(cache) = self.caches.get_mut(&pane) {
            cache.invalidate_dir(changed_path);
            if let Some(parent) = changed_path.parent() {
                cache.invalidate_dir(parent);
            }
        }
        self.pending_thumbs.retain(|_, p| {
            p.pane != pane
                || (p.key.dir != changed_path && Some(p.key.dir.as_path()) != changed_path.parent())
        });
    }

    /// Routes a `UiEvent::ThumbReady` reply if it belongs to a folder highlight request.
    pub fn accept_thumb(
        &mut self,
        generation: Generation,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) -> bool {
        let Some(pending) = self.pending_thumbs.remove(&generation) else {
            return false;
        };
        if width == 0 || height == 0 || rgba.len() != (width as usize) * (height as usize) * 4 {
            return false;
        }
        let pixels = Pixels::from_rgba(width, height, rgba);
        let cache = self.caches.entry(pending.pane).or_default();
        if let Some(entry) = cache.get_mut(&pending.key)
            && entry.paths.contains(&pending.image_path)
        {
            entry.thumbs.insert(pending.image_path, pixels);
            self.needs_animate = true;
            return true;
        }
        false
    }

    /// Inserts pre-built pixels directly into the cache (for scenes and headless UI tests).
    pub(crate) fn insert_scene_pixels(
        &mut self,
        pane: PaneId,
        key: HighlightKey,
        pixels: Vec<(PathBuf, Pixels)>,
    ) {
        let paths = pixels.iter().map(|(p, _)| p.clone()).collect();
        let thumbs = pixels.into_iter().collect();
        self.caches.entry(pane).or_default().insert(
            key,
            HighlightEntry {
                paths,
                thumbs,
                requested: HashSet::new(),
            },
        );
    }

    /// Forces the dwell state open immediately (for scenes and headless UI tests).
    pub(crate) fn open_for_scene(&mut self, target: HoverTarget) {
        self.hovered = Some(target);
        self.dwell_due = None;
        self.dwell_passed = true;
    }
}

/// Handles a hover enter/leave event from a folder tile in Icons view.
pub fn on_tile_hover(state: &mut AppState, path: &Path, inside: bool, tx: &mut Tx) {
    let Some(pane) = state.active_pane_id() else {
        return;
    };
    if !inside {
        if state.folder_highlights.clear_hover_if(pane, path) {
            tx.animated();
        }
        return;
    }
    if state.search.is_some() || state.drag.is_active() || state.folder_icons.contains_key(path) {
        return;
    }
    let Some(files) = state.files.get(&pane) else {
        return;
    };
    if files.mode() != ViewMode::Grid || files.files().grid.icon_size.px() < MIN_ICON_SIZE {
        return;
    }
    let mtime = files
        .entries()
        .iter()
        .find(|e| e.path == path && e.kind.is_dir())
        .map(|e| e.modified)
        .unwrap_or(None);
    let target = HoverTarget {
        pane,
        key: HighlightKey {
            dir: path.to_path_buf(),
            mtime,
            show_hidden: state.show_hidden,
        },
    };
    if state
        .folder_highlights
        .set_hover(Some(target), Instant::now())
    {
        // Rune already enforced `HOVER_DWELL` via `hover_delays`, so open
        // immediately and start the bounded off-thread scan.
        state.folder_highlights.dwell_due = None;
        state.folder_highlights.dwell_passed = true;
        tx.animated();
        start_or_refresh_scan(state);
    }
}

fn start_or_refresh_scan(state: &mut AppState) {
    let Some(target) = state.folder_highlights.hovered.clone() else {
        return;
    };
    let cached = state
        .folder_highlights
        .caches
        .get(&target.pane)
        .and_then(|c| c.get(&target.key))
        .is_some();
    if cached {
        queue_missing_thumbs(state, &target);
        return;
    }
    state.folder_highlights.cancel = CancelToken::default();
    let cancel = state.folder_highlights.cancel.clone();
    let dir = target.key.dir.clone();
    let show_hidden = target.key.show_hidden;
    if let Ok(reply) = rune::task::spawn_reply("folder-highlights", state.wake.clone(), move || {
        sample_folder_images(&dir, show_hidden, &cancel)
    }) {
        state.folder_highlights.pending_scan = Some(PendingScan { target, reply });
    }
}

/// Advances hover dwell timers, drains off-thread folder scans, and queues
/// `Command::ThumbPath` (`ThumbClass::Px128`) requests for sampled image paths.
pub fn poll(state: &mut AppState, tx: &mut Tx) -> bool {
    let mut changed = false;
    let mut animated = std::mem::take(&mut state.folder_highlights.needs_animate);

    // Clear hover if the context is no longer eligible (drag started, left Icons
    // view, shrank icon size below 64px, search opened, or window hidden).
    let eligible = tx.window_visible()
        && state.search.is_none()
        && !state.drag.is_active()
        && state.active_pane_id().is_some_and(|pane| {
            state.files.get(&pane).is_some_and(|f| {
                f.mode() == ViewMode::Grid && f.files().grid.icon_size.px() >= MIN_ICON_SIZE
            })
        });
    if !eligible {
        if state.folder_highlights.clear_hover() {
            tx.animated();
            return true;
        }
        return false;
    }

    // Drain any finished off-thread scan reply.
    if let Some(mut pending) = state.folder_highlights.pending_scan.take() {
        if let Some(result) = pending.reply.take() {
            let still_current = state
                .folder_highlights
                .hovered
                .as_ref()
                .is_some_and(|h| *h == pending.target);
            if still_current && let Ok(paths) = result {
                let entry = HighlightEntry {
                    paths,
                    thumbs: HashMap::new(),
                    requested: HashSet::new(),
                };
                state
                    .folder_highlights
                    .caches
                    .entry(pending.target.pane)
                    .or_default()
                    .insert(pending.target.key.clone(), entry);
                queue_missing_thumbs(state, &pending.target);
                changed = true;
                animated = true;
            }
        } else {
            state.folder_highlights.pending_scan = Some(pending);
        }
    }

    // Check dwell timer (used when `set_hover` is driven directly without `hover_delays`).
    let now = Instant::now();
    if let Some(due) = state.folder_highlights.dwell_due {
        if now < due {
            tx.wake_after(due - now);
        } else {
            state.folder_highlights.dwell_due = None;
            state.folder_highlights.dwell_passed = true;
            changed = true;
            animated = true;
            start_or_refresh_scan(state);
        }
    }

    if animated {
        tx.animated();
    }
    changed
}

fn queue_missing_thumbs(state: &mut AppState, target: &HoverTarget) {
    let to_request: Vec<PathBuf> = {
        let Some(cache) = state.folder_highlights.caches.get_mut(&target.pane) else {
            return;
        };
        let Some(entry) = cache.get_mut(&target.key) else {
            return;
        };
        let mut wanted = Vec::new();
        for path in &entry.paths {
            if !entry.thumbs.contains_key(path) && !entry.requested.contains(path) {
                wanted.push(path.clone());
            }
        }
        for path in &wanted {
            entry.requested.insert(path.clone());
        }
        wanted
    };

    if to_request.is_empty() {
        return;
    }

    if state.folder_highlights.pending_thumbs.len() >= PENDING_THUMB_CAP {
        state.folder_highlights.pending_thumbs.clear();
    }

    for image_path in to_request {
        let generation = state.generations.next();
        state.folder_highlights.pending_thumbs.insert(
            generation,
            PendingThumb {
                pane: target.pane,
                key: target.key.clone(),
                image_path: image_path.clone(),
            },
        );
        state.send(Command::ThumbPath {
            source: image_path,
            class: ThumbClass::Px128,
            generation,
        });
    }
}

/// Whether `path` has an image file extension supported by `cajonera-core::thumb`.
pub fn is_supported_image_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg"
    )
}

/// Non-recursive bounded scan of `dir` for up to [`MAX_HIGHLIGHTS`] image or video files.
///
/// Never follows symlinks (neither `dir` itself nor its entries), respects `show_hidden`,
/// enforces the local-filesystem guard, and caps work at [`MAX_SCAN_ENTRIES`].
pub fn sample_folder_images(dir: &Path, show_hidden: bool, cancel: &CancelToken) -> Vec<PathBuf> {
    if cancel.is_cancelled() || !dir.is_absolute() || !is_local_filesystem(dir) {
        return Vec::new();
    }
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return Vec::new();
    };
    if !meta.file_type().is_dir() {
        return Vec::new();
    }
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut candidates: Vec<(OsString, PathBuf)> = Vec::new();

    for (scanned, item) in read_dir.enumerate() {
        if cancel.is_cancelled() || scanned >= MAX_SCAN_ENTRIES {
            break;
        }
        let Ok(entry) = item else {
            continue;
        };
        let name = entry.file_name();
        if !show_hidden && cajonera_core::fs::is_hidden_name(&name) {
            continue;
        }
        // DirEntry::file_type() never follows symlinks.
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let path = entry.path();
        let video = is_video_path(&path);
        if !video && !is_supported_image_ext(&path) {
            continue;
        }
        let Ok(file_meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let len = file_meta.len();
        if len == 0 || (!video && len > DEFAULT_MAX_SOURCE_BYTES) {
            continue;
        }
        candidates.push((name, path));
    }

    if cancel.is_cancelled() {
        return Vec::new();
    }

    candidates.sort_by(|a, b| {
        cajonera_core::fs::natural_cmp_ci(a.0.as_encoded_bytes(), b.0.as_encoded_bytes())
            .then_with(|| a.0.cmp(&b.0))
    });
    candidates
        .into_iter()
        .take(MAX_HIGHLIGHTS)
        .map(|(_, path)| path)
        .collect()
}

/// Guards against scanning network/remote mounts on hover.
#[cfg(target_os = "linux")]
fn is_local_filesystem(path: &Path) -> bool {
    let Ok(mounts) = std::fs::read_to_string("/proc/self/mountinfo") else {
        return false;
    };
    local_mount(path, &mounts)
}

#[cfg(target_os = "linux")]
fn local_mount(path: &Path, mounts: &str) -> bool {
    cajonera_core::mounts::mountinfo::parse(mounts)
        .into_iter()
        .filter(|m| path.starts_with(&m.mount_point))
        .max_by_key(|m| m.mount_point.as_os_str().len())
        .is_some_and(|m| {
            matches!(
                m.fs_type.as_str(),
                "ext4" | "xfs" | "btrfs" | "tmpfs" | "f2fs"
            )
        })
}

#[cfg(windows)]
fn is_local_filesystem(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    !matches!(
        path.components().next(),
        Some(Component::Prefix(prefix))
            if matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    )
}

#[cfg(not(any(target_os = "linux", windows)))]
fn is_local_filesystem(path: &Path) -> bool {
    path.is_absolute()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn sampler_picks_up_to_three_images_in_natural_order_and_respects_hidden() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("photo10.png"), b"pngdata").unwrap();
        std::fs::write(dir.path().join("photo2.jpg"), b"jpgdata").unwrap();
        std::fs::write(dir.path().join("photo1.webp"), b"webpdata").unwrap();
        std::fs::write(dir.path().join("photo3.svg"), b"<svg/>").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"text").unwrap();
        std::fs::write(dir.path().join(".secret.png"), b"hidden").unwrap();
        std::fs::write(dir.path().join("empty.png"), b"").unwrap();
        std::fs::create_dir(dir.path().join("nested")).unwrap();
        std::fs::write(dir.path().join("nested").join("deep.png"), b"nested").unwrap();

        let cancel = CancelToken::default();
        let picks = sample_folder_images(dir.path(), false, &cancel);
        let names: Vec<_> = picks
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["photo1.webp", "photo2.jpg", "photo3.svg"]);

        let with_hidden = sample_folder_images(dir.path(), true, &cancel);
        let hidden_names: Vec<_> = with_hidden
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(hidden_names[0], ".secret.png");
        assert_eq!(hidden_names.len(), 3);
    }

    #[test]
    fn sampler_respects_cancellation() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("a.png"), b"png").unwrap();
        let cancel = CancelToken::default();
        cancel.cancel();
        assert!(sample_folder_images(dir.path(), false, &cancel).is_empty());
    }

    #[test]
    fn sampler_caps_scanned_entries() {
        let dir = tempdir().unwrap();
        for i in 0..(MAX_SCAN_ENTRIES + 40) {
            std::fs::write(dir.path().join(format!("img_{i:04}.png")), b"x").unwrap();
        }
        let cancel = CancelToken::default();
        let picks = sample_folder_images(dir.path(), false, &cancel);
        assert_eq!(picks.len(), MAX_HIGHLIGHTS);
    }

    #[test]
    fn hover_change_cancels_previous_token_and_resets_dwell() {
        let mut hl = FolderHighlights::default();
        let now = Instant::now();
        let t1 = HoverTarget {
            pane: PaneId(1),
            key: HighlightKey {
                dir: PathBuf::from("/a"),
                mtime: None,
                show_hidden: false,
            },
        };
        let t2 = HoverTarget {
            pane: PaneId(1),
            key: HighlightKey {
                dir: PathBuf::from("/b"),
                mtime: None,
                show_hidden: false,
            },
        };

        assert!(hl.set_hover(Some(t1.clone()), now));
        assert_eq!(hl.dwell_due, Some(now + HOVER_DWELL));
        hl.cancel = CancelToken::default();
        let token1 = hl.cancel.clone();

        // Switching folders cancels the old token and restarts dwell.
        assert!(hl.set_hover(Some(t2), now + Duration::from_millis(50)));
        assert!(token1.is_cancelled());
        assert_eq!(
            hl.dwell_due,
            Some(now + Duration::from_millis(50) + HOVER_DWELL)
        );

        // Leaving clears dwell and cancels active token.
        hl.cancel = CancelToken::default();
        let token2 = hl.cancel.clone();
        assert!(hl.set_hover(None, now + Duration::from_millis(80)));
        assert!(token2.is_cancelled());
        assert!(hl.dwell_due.is_none());
    }

    #[test]
    fn lru_cache_evicts_oldest_and_invalidates_by_dir() {
        let mut cache = PaneHighlightCache::default();
        for i in 0..(PER_PANE_LRU_CAPACITY + 5) {
            let key = HighlightKey {
                dir: PathBuf::from(format!("/dir/{i}")),
                mtime: None,
                show_hidden: false,
            };
            cache.insert(key, HighlightEntry::default());
        }
        assert_eq!(cache.map.len(), PER_PANE_LRU_CAPACITY);
        assert!(
            cache
                .get(&HighlightKey {
                    dir: PathBuf::from("/dir/0"),
                    mtime: None,
                    show_hidden: false,
                })
                .is_none(),
            "oldest entry must be evicted"
        );
        let newest = HighlightKey {
            dir: PathBuf::from(format!("/dir/{}", PER_PANE_LRU_CAPACITY + 4)),
            mtime: None,
            show_hidden: false,
        };
        assert!(cache.get(&newest).is_some());
        cache.invalidate_dir(&newest.dir);
        assert!(cache.get(&newest).is_none());
    }

    #[test]
    fn accept_thumb_decodes_and_invalidate_path_clears_target_and_parent() {
        let mut hl = FolderHighlights::default();
        let pane = PaneId(3);
        let dir = PathBuf::from("/photos/vacation");
        let img = dir.join("beach.png");
        let other_dir = PathBuf::from("/photos/work");
        let key = HighlightKey {
            dir: dir.clone(),
            mtime: None,
            show_hidden: false,
        };
        let other_key = HighlightKey {
            dir: other_dir.clone(),
            mtime: None,
            show_hidden: false,
        };
        let cache = hl.caches.entry(pane).or_default();
        cache.insert(
            key.clone(),
            HighlightEntry {
                paths: vec![img.clone()],
                thumbs: HashMap::new(),
                requested: HashSet::from([img.clone()]),
            },
        );
        cache.insert(
            other_key.clone(),
            HighlightEntry {
                paths: vec![other_dir.join("chart.png")],
                thumbs: HashMap::new(),
                requested: HashSet::new(),
            },
        );
        hl.pending_thumbs.insert(
            Generation(42),
            PendingThumb {
                pane,
                key: key.clone(),
                image_path: img.clone(),
            },
        );

        assert!(!hl.accept_thumb(Generation(99), 1, 1, vec![255, 0, 0, 255]));
        assert!(hl.accept_thumb(Generation(42), 1, 1, vec![255, 0, 0, 255]));
        assert!(hl.needs_animate);
        assert_eq!(hl.pixels_for(pane, &dir, None, false).len(), 1);

        // Changing a file inside `dir` invalidates `dir` (parent) without touching `other_dir`.
        hl.invalidate_path(pane, &img);
        assert!(hl.pixels_for(pane, &dir, None, false).is_empty());
        assert!(hl.caches.get(&pane).unwrap().get(&other_key).is_some());
    }

    #[cfg(windows)]
    #[test]
    fn unc_network_paths_are_rejected_on_windows() {
        assert!(!is_local_filesystem(Path::new(r"\\server\share\photos")));
        assert!(is_local_filesystem(Path::new(r"C:\Users\test\Pictures")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn remote_mounts_are_rejected_on_linux() {
        let mounts = "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n2 1 0:7 / /mnt/nas rw - nfs host:/nas rw";
        assert!(local_mount(Path::new("/home/user/Pictures"), mounts));
        assert!(!local_mount(Path::new("/mnt/nas/photos"), mounts));
    }
}
