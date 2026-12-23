//! Heavy-items review scanner (read-only discovery for manual user inspection).
//!
//! Unlike the safe cache allowlist, heavy items are NEVER pre-selected or removed
//! automatically. This scanner highlights two high-impact categories:
//! 1. Large files (>= `min_file_bytes`, default 100 MiB) in the user's Downloads folder.
//! 2. Stale build directories (`target/` next to `Cargo.toml`, `node_modules/` next
//!    to `package.json`) that have not been modified for at least `stale_days` (default 30).
//!
//! Results stream immediately as they are discovered (Downloads first, then project
//! subtrees in parallel via `rayon`). Symlinks are never followed and cancellation
//! is checked on every entry.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use parking_lot::Mutex;
use rayon::prelude::*;

use crate::clean::CleanScanOutcome;
use crate::ids::CancelToken;

/// Default minimum age (days) before a `target/` or `node_modules/` directory is flagged as stale.
pub const DEFAULT_STALE_DAYS: u64 = 30;
/// Default minimum file size (100 MiB) for large files in Downloads.
pub const DEFAULT_MIN_FILE_BYTES: u64 = 100 * 1024 * 1024;
/// Maximum directory depth when looking for project build directories under Home.
const MAX_PROJECT_DEPTH: usize = 4;
/// Maximum directory depth when scanning Downloads for large files.
const MAX_DOWNLOADS_DEPTH: usize = 2;
/// Maximum number of heavy items streamed to the UI.
const MAX_HEAVY_ITEMS: usize = 50;

/// What kind of heavy item was discovered for manual review.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum HeavyItemKind {
    /// Inactive Rust `target/` directory alongside a `Cargo.toml`.
    RustTarget,
    /// Inactive `node_modules/` directory alongside a `package.json`.
    NodeModules,
    /// Large file in the user's Downloads folder.
    LargeDownload,
}

impl HeavyItemKind {
    pub const fn badge_key(self) -> &'static str {
        match self {
            Self::RustTarget => "clean.heavy.kind.rust_target",
            Self::NodeModules => "clean.heavy.kind.node_modules",
            Self::LargeDownload => "clean.heavy.kind.large_download",
        }
    }

    pub const fn description_key(self) -> &'static str {
        match self {
            Self::RustTarget => "clean.heavy.desc.rust_target",
            Self::NodeModules => "clean.heavy.desc.node_modules",
            Self::LargeDownload => "clean.heavy.desc.large_download",
        }
    }
}

/// One heavy item surfaced for explicit manual review.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HeavyItem {
    pub id: String,
    pub kind: HeavyItemKind,
    /// Display name (project folder name for build dirs, or file name for downloads).
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub item_count: u64,
    pub age_days: u64,
}

/// Injectable options for [`scan_heavy_items`] (tests pass temp directories).
#[derive(Clone, Debug)]
pub struct HeavyScanOptions {
    /// Root directories to search for stale `target/` and `node_modules/` project folders.
    pub project_roots: Vec<PathBuf>,
    /// Downloads directory to scan for large files.
    pub downloads_dir: Option<PathBuf>,
    /// Minimum age in days for stale build folders.
    pub stale_days: u64,
    /// Minimum size in bytes for large files in Downloads.
    pub min_file_bytes: u64,
    /// Reference "now" timestamp (injectable for deterministic tests).
    pub now: SystemTime,
}

impl HeavyScanOptions {
    /// Discover the current user's Home and Downloads roots.
    pub fn discover() -> Self {
        let user_dirs = crate::platform::UserDirs::discover();
        let project_roots = user_dirs.home.into_iter().collect();
        Self {
            project_roots,
            downloads_dir: user_dirs.downloads,
            stale_days: DEFAULT_STALE_DAYS,
            min_file_bytes: DEFAULT_MIN_FILE_BYTES,
            now: SystemTime::now(),
        }
    }
}

struct EmitState<'a, FItem> {
    on_item: Mutex<&'a mut FItem>,
    emitted: AtomicUsize,
    total_bytes: AtomicU64,
    total_items: AtomicU64,
    errors: AtomicU32,
}

impl<'a, FItem: FnMut(HeavyItem)> EmitState<'a, FItem> {
    fn new(on_item: &'a mut FItem) -> Self {
        Self {
            on_item: Mutex::new(on_item),
            emitted: AtomicUsize::new(0),
            total_bytes: AtomicU64::new(0),
            total_items: AtomicU64::new(0),
            errors: AtomicU32::new(0),
        }
    }

    fn is_full(&self) -> bool {
        self.emitted.load(Ordering::Relaxed) >= MAX_HEAVY_ITEMS
    }

    fn emit(&self, item: HeavyItem) {
        if self.emitted.fetch_add(1, Ordering::Relaxed) >= MAX_HEAVY_ITEMS {
            return;
        }
        self.total_bytes.fetch_add(item.bytes, Ordering::Relaxed);
        self.total_items
            .fetch_add(item.item_count, Ordering::Relaxed);
        (self.on_item.lock())(item);
    }

    fn record_error(&self) {
        self.errors.fetch_add(1, Ordering::Relaxed);
    }
}

/// Scan for large downloads and stale build directories without following symlinks.
///
/// Streams discovered items live via `on_item` (Downloads first, then project subtrees
/// in parallel) and returns [`CleanScanOutcome`].
pub fn scan_heavy_items<FItem>(
    options: &HeavyScanOptions,
    cancel: &CancelToken,
    mut on_item: FItem,
) -> CleanScanOutcome
where
    FItem: FnMut(HeavyItem) + Send,
{
    if cancel.is_cancelled() {
        return CleanScanOutcome::Cancelled;
    }

    let state = EmitState::new(&mut on_item);

    // 1. Scan Downloads FIRST and stream large files immediately (takes milliseconds).
    if let Some(downloads) = &options.downloads_dir
        && !scan_large_downloads(downloads, options, cancel, &state)
    {
        return CleanScanOutcome::Cancelled;
    }

    // 2. Scan project roots in parallel across top-level subdirectories.
    let mut subtrees: Vec<(PathBuf, usize)> = Vec::new();
    for root in &options.project_roots {
        if cancel.is_cancelled() || state.is_full() {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(root) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(root) else {
            state.record_error();
            continue;
        };
        for entry in entries.flatten() {
            if cancel.is_cancelled() || state.is_full() {
                break;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() || !ft.is_dir() {
                continue;
            }
            let name_os = entry.file_name();
            let name = name_os.to_string_lossy();
            if should_skip_dir(&name) {
                continue;
            }
            let path = entry.path();
            if let Some(kind) = detect_build_dir(root, &name) {
                let modified = entry.metadata().ok().and_then(|m| m.modified().ok());
                inspect_build_dir(&path, kind, modified, options, cancel, &state);
                continue;
            }
            if name == "node_modules" {
                continue;
            }
            subtrees.push((path, 1));
        }
    }

    subtrees.par_iter().for_each(|(subtree, depth)| {
        if cancel.is_cancelled() || state.is_full() {
            return;
        }
        scan_stale_build_subtree(subtree, *depth, options, cancel, &state);
    });

    if cancel.is_cancelled() {
        return CleanScanOutcome::Cancelled;
    }

    CleanScanOutcome::Completed {
        total_bytes: state.total_bytes.load(Ordering::Relaxed),
        total_items: state.total_items.load(Ordering::Relaxed),
        errors: state.errors.load(Ordering::Relaxed),
    }
}

fn scan_large_downloads<FItem: FnMut(HeavyItem)>(
    root: &Path,
    options: &HeavyScanOptions,
    cancel: &CancelToken,
    state: &EmitState<'_, FItem>,
) -> bool {
    let Ok(meta) = fs::symlink_metadata(root) else {
        return true;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return true;
    }

    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if cancel.is_cancelled() {
            return false;
        }
        if state.is_full() {
            return true;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            state.record_error();
            continue;
        };
        for entry in entries.flatten() {
            if cancel.is_cancelled() {
                return false;
            }
            if state.is_full() {
                return true;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if depth + 1 < MAX_DOWNLOADS_DEPTH {
                    stack.push((entry.path(), depth + 1));
                }
            } else if ft.is_file()
                && let Ok(entry_meta) = entry.metadata()
                && entry_meta.len() >= options.min_file_bytes
            {
                let path = entry.path();
                let age_days = age_in_days(entry_meta.modified().ok(), options.now);
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                state.emit(HeavyItem {
                    id: format!("heavy:dl:{}", path.display()),
                    kind: HeavyItemKind::LargeDownload,
                    name,
                    path,
                    bytes: entry_meta.len(),
                    item_count: 1,
                    age_days,
                });
            }
        }
    }
    true
}

fn scan_stale_build_subtree<FItem: FnMut(HeavyItem)>(
    root: &Path,
    start_depth: usize,
    options: &HeavyScanOptions,
    cancel: &CancelToken,
    state: &EmitState<'_, FItem>,
) {
    let mut stack = vec![(root.to_path_buf(), start_depth)];
    while let Some((dir, depth)) = stack.pop() {
        if cancel.is_cancelled() || state.is_full() {
            return;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            state.record_error();
            continue;
        };

        for entry in entries.flatten() {
            if cancel.is_cancelled() || state.is_full() {
                return;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() || !ft.is_dir() {
                continue;
            }

            let name_os = entry.file_name();
            let name = name_os.to_string_lossy();

            if should_skip_dir(&name) {
                continue;
            }

            let path = entry.path();
            if let Some(kind) = detect_build_dir(&dir, &name) {
                let modified = entry.metadata().ok().and_then(|m| m.modified().ok());
                inspect_build_dir(&path, kind, modified, options, cancel, state);
                continue;
            }
            if name == "node_modules" {
                continue;
            }

            if depth + 1 < MAX_PROJECT_DEPTH {
                stack.push((path, depth + 1));
            }
        }
    }
}

fn detect_build_dir(parent: &Path, name: &str) -> Option<HeavyItemKind> {
    if name == "target" && parent.join("Cargo.toml").is_file() {
        Some(HeavyItemKind::RustTarget)
    } else if name == "node_modules" && parent.join("package.json").is_file() {
        Some(HeavyItemKind::NodeModules)
    } else {
        None
    }
}

fn inspect_build_dir<FItem: FnMut(HeavyItem)>(
    path: &Path,
    kind: HeavyItemKind,
    modified: Option<SystemTime>,
    options: &HeavyScanOptions,
    cancel: &CancelToken,
    state: &EmitState<'_, FItem>,
) {
    let age_days = age_in_days(modified, options.now);
    if age_days < options.stale_days {
        return;
    }
    let Some(stats) = super::scan_directory(path, cancel) else {
        return;
    };
    if stats.bytes == 0 {
        return;
    }
    let project_name = path
        .parent()
        .and_then(|p| p.file_name())
        .or_else(|| path.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let display = match kind {
        HeavyItemKind::RustTarget => format!("{project_name}/target"),
        HeavyItemKind::NodeModules => format!("{project_name}/node_modules"),
        HeavyItemKind::LargeDownload => project_name,
    };
    state.emit(HeavyItem {
        id: format!("heavy:build:{}", path.display()),
        kind,
        name: display,
        path: path.to_path_buf(),
        bytes: stats.bytes,
        item_count: stats.item_count,
        age_days,
    });
}

fn should_skip_dir(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name,
            "AppData"
                | "Application Data"
                | "Local Settings"
                | "Library"
                | "Windows"
                | "Program Files"
                | "Program Files (x86)"
                | "ProgramData"
                | "$Recycle.Bin"
                | "System Volume Information"
                | "OneDrive"
                | "Downloads"
                | "Pictures"
                | "Videos"
                | "Music"
                | "Saved Games"
                | "Favorites"
                | "Links"
                | "Contacts"
                | "Searches"
                | "3D Objects"
                | "IntelGraphicsProfiles"
                | "Tracing"
                | "scoop"
                | "miniconda3"
                | "anaconda3"
                | "venv"
                | "dist"
                | "build"
                | "out"
                | "vendor"
                | "__pycache__"
        )
}

fn age_in_days(modified: Option<SystemTime>, now: SystemTime) -> u64 {
    let Some(modified) = modified else {
        return 0;
    };
    now.duration_since(modified)
        .unwrap_or(Duration::ZERO)
        .as_secs()
        / 86_400
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn finds_large_downloads_and_stale_build_dirs_only() {
        let root = tempdir().unwrap();
        let downloads = root.path().join("Downloads");
        let projects = root.path().join("Projects");
        let rust_proj = projects.join("old-crate");
        let node_proj = projects.join("old-web");

        fs::create_dir_all(&downloads).unwrap();
        fs::create_dir_all(rust_proj.join("target").join("debug")).unwrap();
        fs::create_dir_all(node_proj.join("node_modules").join("pkg")).unwrap();

        fs::write(downloads.join("small.txt"), vec![0u8; 64]).unwrap();
        fs::write(downloads.join("big.iso"), vec![1u8; 2048]).unwrap();
        fs::write(rust_proj.join("Cargo.toml"), b"[package]\nname = \"x\"\n").unwrap();
        fs::write(
            rust_proj.join("target").join("debug").join("bin"),
            vec![2u8; 4096],
        )
        .unwrap();
        fs::write(node_proj.join("package.json"), b"{}").unwrap();
        fs::write(
            node_proj.join("node_modules").join("pkg").join("index.js"),
            vec![3u8; 1024],
        )
        .unwrap();

        // Simulate "now" being 45 days in the future so the build dirs count as stale.
        let future_now = SystemTime::now() + Duration::from_secs(45 * 86_400);
        let opts = HeavyScanOptions {
            project_roots: vec![projects.clone()],
            downloads_dir: Some(downloads.clone()),
            stale_days: 30,
            min_file_bytes: 1024,
            now: future_now,
        };

        let mut items = Vec::new();
        let outcome = scan_heavy_items(&opts, &CancelToken::default(), |item| items.push(item));
        assert!(matches!(outcome, CleanScanOutcome::Completed { .. }));
        assert_eq!(items.len(), 3);
        items.sort_by_key(|item| std::cmp::Reverse(item.bytes));
        assert_eq!(items[0].kind, HeavyItemKind::RustTarget);
        assert_eq!(items[0].bytes, 4096);
        assert_eq!(items[1].kind, HeavyItemKind::LargeDownload);
        assert_eq!(items[1].bytes, 2048);
        assert_eq!(items[2].kind, HeavyItemKind::NodeModules);
        assert_eq!(items[2].bytes, 1024);

        // Fresh build dirs (age 0 < stale_days 30) are NOT flagged.
        let fresh_opts = HeavyScanOptions {
            now: SystemTime::now(),
            ..opts
        };
        let mut fresh_items = Vec::new();
        scan_heavy_items(&fresh_opts, &CancelToken::default(), |item| {
            fresh_items.push(item)
        });
        assert_eq!(fresh_items.len(), 1);
        assert_eq!(fresh_items[0].kind, HeavyItemKind::LargeDownload);
    }

    #[test]
    fn heavy_scan_honors_cancellation() {
        let root = tempdir().unwrap();
        let downloads = root.path().join("Downloads");
        fs::create_dir_all(&downloads).unwrap();
        fs::write(downloads.join("big.bin"), vec![1u8; 2048]).unwrap();

        let cancel = CancelToken::default();
        cancel.cancel();
        let opts = HeavyScanOptions {
            project_roots: vec![],
            downloads_dir: Some(downloads),
            stale_days: 30,
            min_file_bytes: 1024,
            now: SystemTime::now(),
        };
        let mut items = Vec::new();
        let outcome = scan_heavy_items(&opts, &cancel, |item| items.push(item));
        assert_eq!(outcome, CleanScanOutcome::Cancelled);
        assert!(items.is_empty());
    }
}
