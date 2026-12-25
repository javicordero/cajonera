//! Free Up Space (Smart Clean): curated allowlist of safe-to-clear cache/temp targets,
//! cancellable symlink-safe scanner, and fsops-backed cleanup.
//!
//! Rules enforced here:
//! - Only curated cache/temp/trash locations are ever scanned; user documents are never touched.
//! - Symlinks are never followed (neither at a target root nor inside its directory tree).
//! - Cancellation is cooperative and checked before every target and every directory entry.
//! - Cleanup runs through [`crate::fsops`] with progress and cancellation; nothing is destroyed
//!   without an explicit [`CleanPolicy`] / [`CleanMode`].

pub mod duplicates;
pub mod heavy;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use parking_lot::Mutex;
use rayon::prelude::*;

use crate::events::{Destination, FsOpRequest, OpKind, OpOptions, OpOutcome};
use crate::fsops::{self, OpContext};
use crate::ids::CancelToken;

pub use duplicates::{
    DuplicateCheck, DuplicateChoice, DuplicateCopy, DuplicateOptions, DuplicateOutcome,
    DuplicateProgress, DuplicateRefusal, DuplicateSet, DuplicateSummary, KeepRule,
    MAX_DUPLICATE_SETS, check_duplicates, scan_duplicates,
};
pub use heavy::{HeavyItem, HeavyItemKind, HeavyScanOptions, scan_heavy_items};

/// Maximum directory recursion depth when scanning a cache tree.
const MAX_SCAN_DEPTH: usize = 64;

/// High-level grouping shown in the Free Up Space view.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum CleanCategory {
    Thumbnails,
    AppCaches,
    DeveloperCaches,
    Temp,
    Trash,
}

impl CleanCategory {
    /// Localization key for the category heading.
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Thumbnails => "clean.category.thumbnails",
            Self::AppCaches => "clean.category.app_caches",
            Self::DeveloperCaches => "clean.category.developer_caches",
            Self::Temp => "clean.category.temp",
            Self::Trash => "clean.category.trash",
        }
    }
}

/// Specific allowlisted target kind, carrying localization keys for its title and
/// safety explanation (what it is and why it is safe to clear).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum CleanTargetKind {
    CajoneraThumbnails,
    SystemThumbnails,
    FirefoxCache,
    ChromeCache,
    ChromiumCache,
    EdgeCache,
    BraveCache,
    VivaldiCache,
    MesaShaderCache,
    FontconfigCache,
    ParuCache,
    YayCache,
    CargoRegistryCache,
    NpmCache,
    PnpmCache,
    YarnCache,
    PipCache,
    UvCache,
    GoModCache,
    GradleCache,
    SystemTemp,
    Trash,
    Custom,
}

impl CleanTargetKind {
    /// Localization key for the item's display name.
    pub const fn title_key(self) -> &'static str {
        match self {
            Self::CajoneraThumbnails => "clean.target.cajonera_thumbnails.title",
            Self::SystemThumbnails => "clean.target.system_thumbnails.title",
            Self::FirefoxCache => "clean.target.firefox_cache.title",
            Self::ChromeCache => "clean.target.chrome_cache.title",
            Self::ChromiumCache => "clean.target.chromium_cache.title",
            Self::EdgeCache => "clean.target.edge_cache.title",
            Self::BraveCache => "clean.target.brave_cache.title",
            Self::VivaldiCache => "clean.target.vivaldi_cache.title",
            Self::MesaShaderCache => "clean.target.mesa_shader_cache.title",
            Self::FontconfigCache => "clean.target.fontconfig_cache.title",
            Self::ParuCache => "clean.target.paru_cache.title",
            Self::YayCache => "clean.target.yay_cache.title",
            Self::CargoRegistryCache => "clean.target.cargo_cache.title",
            Self::NpmCache => "clean.target.npm_cache.title",
            Self::PnpmCache => "clean.target.pnpm_cache.title",
            Self::YarnCache => "clean.target.yarn_cache.title",
            Self::PipCache => "clean.target.pip_cache.title",
            Self::UvCache => "clean.target.uv_cache.title",
            Self::GoModCache => "clean.target.go_cache.title",
            Self::GradleCache => "clean.target.gradle_cache.title",
            Self::SystemTemp => "clean.target.system_temp.title",
            Self::Trash => "clean.target.trash.title",
            Self::Custom => "clean.target.custom.title",
        }
    }

    /// Localization key explaining what this target is and why it is safe to clear.
    pub const fn description_key(self) -> &'static str {
        match self {
            Self::CajoneraThumbnails => "clean.target.cajonera_thumbnails.desc",
            Self::SystemThumbnails => "clean.target.system_thumbnails.desc",
            Self::FirefoxCache => "clean.target.firefox_cache.desc",
            Self::ChromeCache => "clean.target.chrome_cache.desc",
            Self::ChromiumCache => "clean.target.chromium_cache.desc",
            Self::EdgeCache => "clean.target.edge_cache.desc",
            Self::BraveCache => "clean.target.brave_cache.desc",
            Self::VivaldiCache => "clean.target.vivaldi_cache.desc",
            Self::MesaShaderCache => "clean.target.mesa_shader_cache.desc",
            Self::FontconfigCache => "clean.target.fontconfig_cache.desc",
            Self::ParuCache => "clean.target.paru_cache.desc",
            Self::YayCache => "clean.target.yay_cache.desc",
            Self::CargoRegistryCache => "clean.target.cargo_cache.desc",
            Self::NpmCache => "clean.target.npm_cache.desc",
            Self::PnpmCache => "clean.target.pnpm_cache.desc",
            Self::YarnCache => "clean.target.yarn_cache.desc",
            Self::PipCache => "clean.target.pip_cache.desc",
            Self::UvCache => "clean.target.uv_cache.desc",
            Self::GoModCache => "clean.target.go_cache.desc",
            Self::GradleCache => "clean.target.gradle_cache.desc",
            Self::SystemTemp => "clean.target.system_temp.desc",
            Self::Trash => "clean.target.trash.desc",
            Self::Custom => "clean.target.custom.desc",
        }
    }
}

/// How an item is cleaned under Cajonera's safety policy ("nothing is destroyed without a policy").
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CleanPolicy {
    /// Reversible: moves directory contents to the OS Trash via `fsops`.
    MoveToTrash,
    /// Irreversible: permanently deletes contents via `fsops` after explicit confirmation.
    PermanentDelete,
    /// Irreversible: empties the OS Trash after explicit confirmation.
    EmptyTrash,
}

/// Cleanup mode requested for non-Trash cache/temp targets.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CleanMode {
    /// Reversible default: move target children to Trash via `fsops`.
    #[default]
    MoveToTrash,
    /// Irreversible: permanently delete target children via `fsops` (requires confirmation).
    PermanentDelete,
}

/// One candidate target in the curated allowlist.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CleanTarget {
    pub id: String,
    pub category: CleanCategory,
    pub kind: CleanTargetKind,
    pub path: PathBuf,
    pub policy: CleanPolicy,
    pub is_trash: bool,
}

/// One scanned reclaimable item reported to the UI.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CleanItem {
    pub id: String,
    pub category: CleanCategory,
    pub kind: CleanTargetKind,
    pub path: PathBuf,
    pub bytes: u64,
    pub item_count: u64,
    pub policy: CleanPolicy,
    /// True when some subdirectories could not be read due to permissions or depth limits.
    pub partial: bool,
}

impl CleanItem {
    /// Localization key for this item's display name.
    pub const fn title_key(&self) -> &'static str {
        self.kind.title_key()
    }

    /// Localization key for this item's safety explanation.
    pub const fn description_key(&self) -> &'static str {
        self.kind.description_key()
    }

    /// Whether cleaning this item is irreversible (requires explicit confirmation).
    pub const fn is_irreversible(&self) -> bool {
        matches!(
            self.policy,
            CleanPolicy::PermanentDelete | CleanPolicy::EmptyTrash
        )
    }
}

/// Streaming progress update emitted while scanning targets.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CleanScanProgress {
    pub scanned_targets: usize,
    pub total_targets: usize,
    pub current_kind: CleanTargetKind,
    pub current_path: PathBuf,
}

/// Terminal outcome of a clean scan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CleanScanOutcome {
    Completed {
        total_bytes: u64,
        total_items: u64,
        errors: u32,
    },
    Cancelled,
}

/// Build the platform-specific curated allowlist of safe-to-clear targets.
///
/// User documents, desktop, downloads, and home root are never included.
pub fn default_targets() -> Vec<CleanTarget> {
    let mut targets = Vec::new();
    let mut seen = HashSet::new();

    let mut push = |id: &str,
                    category: CleanCategory,
                    kind: CleanTargetKind,
                    path: PathBuf,
                    policy: CleanPolicy,
                    is_trash: bool| {
        if !is_trash && (path.as_os_str().is_empty() || path.parent().is_none()) {
            return;
        }
        if !is_trash && !seen.insert(path.clone()) {
            return;
        }
        targets.push(CleanTarget {
            id: id.to_owned(),
            category,
            kind,
            path,
            policy,
            is_trash,
        });
    };

    #[cfg(target_os = "linux")]
    {
        if let Ok(paths) = crate::config::Paths::discover() {
            push(
                "cajonera-thumbnails",
                CleanCategory::Thumbnails,
                CleanTargetKind::CajoneraThumbnails,
                paths.cache_dir().join(crate::thumb::CACHE_DIR_NAME),
                CleanPolicy::MoveToTrash,
                false,
            );
        }
        if let Some(cache_home) = crate::platform::cache_home() {
            push(
                "system-thumbnails",
                CleanCategory::Thumbnails,
                CleanTargetKind::SystemThumbnails,
                cache_home.join("thumbnails"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "firefox-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::FirefoxCache,
                cache_home.join("mozilla").join("firefox"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "chrome-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::ChromeCache,
                cache_home.join("google-chrome"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "chromium-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::ChromiumCache,
                cache_home.join("chromium"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "brave-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::BraveCache,
                cache_home.join("BraveSoftware"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "vivaldi-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::VivaldiCache,
                cache_home.join("vivaldi"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "mesa-shader-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::MesaShaderCache,
                cache_home.join("mesa_shader_cache"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "fontconfig-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::FontconfigCache,
                cache_home.join("fontconfig"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "pip-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::PipCache,
                cache_home.join("pip"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "uv-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::UvCache,
                cache_home.join("uv"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "pnpm-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::PnpmCache,
                cache_home.join("pnpm"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "yarn-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::YarnCache,
                cache_home.join("yarn"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "paru-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::ParuCache,
                cache_home.join("paru").join("clone"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "yay-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::YayCache,
                cache_home.join("yay"),
                CleanPolicy::MoveToTrash,
                false,
            );
        }
        if let Some(home) = crate::platform::home_dir() {
            push(
                "cargo-registry-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::CargoRegistryCache,
                home.join(".cargo").join("registry").join("cache"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "npm-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::NpmCache,
                home.join(".npm").join("_cacache"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "go-mod-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::GoModCache,
                home.join("go")
                    .join("pkg")
                    .join("mod")
                    .join("cache")
                    .join("download"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "gradle-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::GradleCache,
                home.join(".gradle").join("caches"),
                CleanPolicy::MoveToTrash,
                false,
            );
        }
        let trash_path = crate::platform::data_home()
            .map(|data| data.join("Trash").join("files"))
            .unwrap_or_default();
        push(
            "trash",
            CleanCategory::Trash,
            CleanTargetKind::Trash,
            trash_path,
            CleanPolicy::EmptyTrash,
            true,
        );
    }

    #[cfg(windows)]
    {
        if let Ok(paths) = crate::config::Paths::discover() {
            push(
                "cajonera-thumbnails",
                CleanCategory::Thumbnails,
                CleanTargetKind::CajoneraThumbnails,
                paths.cache_dir().join(crate::thumb::CACHE_DIR_NAME),
                CleanPolicy::MoveToTrash,
                false,
            );
        }
        let temp_dir = std::env::temp_dir();
        push(
            "system-temp",
            CleanCategory::Temp,
            CleanTargetKind::SystemTemp,
            temp_dir,
            CleanPolicy::MoveToTrash,
            false,
        );
        if let Some(local_app_data) = crate::platform::cache_home() {
            push(
                "chrome-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::ChromeCache,
                local_app_data
                    .join("Google")
                    .join("Chrome")
                    .join("User Data")
                    .join("Default")
                    .join("Cache")
                    .join("Cache_Data"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "edge-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::EdgeCache,
                local_app_data
                    .join("Microsoft")
                    .join("Edge")
                    .join("User Data")
                    .join("Default")
                    .join("Cache")
                    .join("Cache_Data"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "brave-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::BraveCache,
                local_app_data
                    .join("BraveSoftware")
                    .join("Brave-Browser")
                    .join("User Data")
                    .join("Default")
                    .join("Cache")
                    .join("Cache_Data"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "firefox-cache",
                CleanCategory::AppCaches,
                CleanTargetKind::FirefoxCache,
                local_app_data
                    .join("Mozilla")
                    .join("Firefox")
                    .join("Profiles"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "npm-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::NpmCache,
                local_app_data.join("npm-cache"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "pip-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::PipCache,
                local_app_data.join("pip").join("cache"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "uv-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::UvCache,
                local_app_data.join("uv").join("cache"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "yarn-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::YarnCache,
                local_app_data.join("Yarn").join("Cache"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "pnpm-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::PnpmCache,
                local_app_data.join("pnpm-cache"),
                CleanPolicy::MoveToTrash,
                false,
            );
        }
        if let Some(home) = crate::platform::home_dir() {
            push(
                "cargo-registry-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::CargoRegistryCache,
                home.join(".cargo").join("registry").join("cache"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "go-mod-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::GoModCache,
                home.join("go")
                    .join("pkg")
                    .join("mod")
                    .join("cache")
                    .join("download"),
                CleanPolicy::MoveToTrash,
                false,
            );
            push(
                "gradle-cache",
                CleanCategory::DeveloperCaches,
                CleanTargetKind::GradleCache,
                home.join(".gradle").join("caches"),
                CleanPolicy::MoveToTrash,
                false,
            );
        }
        push(
            "trash",
            CleanCategory::Trash,
            CleanTargetKind::Trash,
            PathBuf::new(),
            CleanPolicy::EmptyTrash,
            true,
        );
    }

    #[cfg(not(any(target_os = "linux", windows)))]
    {
        if let Ok(paths) = crate::config::Paths::discover() {
            push(
                "cajonera-thumbnails",
                CleanCategory::Thumbnails,
                CleanTargetKind::CajoneraThumbnails,
                paths.cache_dir().join(crate::thumb::CACHE_DIR_NAME),
                CleanPolicy::MoveToTrash,
                false,
            );
        }
    }

    targets
}

/// Scan the given allowlisted targets in parallel, streaming progress and non-empty items
/// via callbacks as soon as each target finishes.
///
/// Never follows symlinks and checks `cancel` between targets and directory entries.
pub fn scan_targets<FProg, FItem>(
    targets: &[CleanTarget],
    cancel: &CancelToken,
    mut on_progress: FProg,
    mut on_item: FItem,
) -> CleanScanOutcome
where
    FProg: FnMut(CleanScanProgress) + Send,
    FItem: FnMut(CleanItem) + Send,
{
    if cancel.is_cancelled() {
        return CleanScanOutcome::Cancelled;
    }

    let total_targets = targets.len();
    let scanned_count = AtomicUsize::new(0);
    let total_bytes = AtomicU64::new(0);
    let total_items = AtomicU64::new(0);
    let errors = AtomicU32::new(0);
    let on_progress = Mutex::new(&mut on_progress);
    let on_item = Mutex::new(&mut on_item);

    targets.par_iter().for_each(|target| {
        if cancel.is_cancelled() {
            return;
        }
        let idx = scanned_count.fetch_add(1, Ordering::Relaxed);
        (on_progress.lock())(CleanScanProgress {
            scanned_targets: idx,
            total_targets,
            current_kind: target.kind,
            current_path: target.path.clone(),
        });

        let scanned = if target.is_trash {
            scan_trash(&target.path, cancel)
        } else {
            scan_directory(&target.path, cancel)
        };

        let Some(stats) = scanned else {
            return;
        };
        if stats.errors > 0 {
            errors.fetch_add(stats.errors, Ordering::Relaxed);
        }
        if stats.item_count > 0 || stats.bytes > 0 {
            total_bytes.fetch_add(stats.bytes, Ordering::Relaxed);
            total_items.fetch_add(stats.item_count, Ordering::Relaxed);
            (on_item.lock())(CleanItem {
                id: target.id.clone(),
                category: target.category,
                kind: target.kind,
                path: target.path.clone(),
                bytes: stats.bytes,
                item_count: stats.item_count,
                policy: target.policy,
                partial: stats.partial,
            });
        }
    });

    if cancel.is_cancelled() {
        return CleanScanOutcome::Cancelled;
    }

    CleanScanOutcome::Completed {
        total_bytes: total_bytes.load(Ordering::Relaxed),
        total_items: total_items.load(Ordering::Relaxed),
        errors: errors.load(Ordering::Relaxed),
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ScanStats {
    pub(super) bytes: u64,
    pub(super) item_count: u64,
    pub(super) partial: bool,
    pub(super) errors: u32,
}

impl ScanStats {
    fn merge(&mut self, other: Self) {
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.item_count = self.item_count.saturating_add(other.item_count);
        self.partial |= other.partial;
        self.errors = self.errors.saturating_add(other.errors);
    }
}

/// Depth up to which `scan_directory` fans out subdirectories across Rayon threads.
const PARALLEL_FANOUT_DEPTH: usize = 2;

/// Walk `root` without following symlinks, using parallel subfolder fan-out near the top
/// of the tree so huge caches (100k+ files) saturate NVMe IOPS across CPU cores.
/// Returns `None` when cancelled.
pub(super) fn scan_directory(root: &Path, cancel: &CancelToken) -> Option<ScanStats> {
    if cancel.is_cancelled() {
        return None;
    }
    let meta = match fs::symlink_metadata(root) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Some(ScanStats::default()),
        Err(_) => {
            return Some(ScanStats {
                partial: true,
                errors: 1,
                ..ScanStats::default()
            });
        }
    };
    // Never follow a symlinked root directory.
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Some(ScanStats::default());
    }

    scan_dir_parallel(root, 0, cancel)
}

fn scan_dir_parallel(dir: &Path, depth: usize, cancel: &CancelToken) -> Option<ScanStats> {
    if cancel.is_cancelled() {
        return None;
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => {
            return Some(ScanStats {
                partial: true,
                errors: 1,
                ..ScanStats::default()
            });
        }
    };

    let mut stats = ScanStats::default();
    let mut subdirs: Vec<PathBuf> = Vec::new();

    for entry in entries {
        if cancel.is_cancelled() {
            return None;
        }
        let Ok(entry) = entry else {
            stats.partial = true;
            stats.errors = stats.errors.saturating_add(1);
            continue;
        };
        let Ok(ft) = entry.file_type() else {
            stats.partial = true;
            stats.errors = stats.errors.saturating_add(1);
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            if depth + 1 >= MAX_SCAN_DEPTH {
                stats.partial = true;
            } else {
                subdirs.push(entry.path());
            }
        } else if ft.is_file() {
            if let Ok(entry_meta) = entry.metadata() {
                stats.bytes = stats.bytes.saturating_add(entry_meta.len());
                stats.item_count = stats.item_count.saturating_add(1);
            } else {
                stats.partial = true;
                stats.errors = stats.errors.saturating_add(1);
            }
        }
    }

    if subdirs.is_empty() {
        return Some(stats);
    }

    let child_stats = if subdirs.len() >= 2 && depth < PARALLEL_FANOUT_DEPTH {
        subdirs
            .par_iter()
            .map(|sub| scan_dir_parallel(sub, depth + 1, cancel))
            .try_reduce(ScanStats::default, |mut acc, next| {
                acc.merge(next);
                Some(acc)
            })?
    } else {
        scan_dirs_iterative(subdirs, depth + 1, cancel)?
    };

    stats.merge(child_stats);
    Some(stats)
}

fn scan_dirs_iterative(
    initial: Vec<PathBuf>,
    initial_depth: usize,
    cancel: &CancelToken,
) -> Option<ScanStats> {
    let mut stats = ScanStats::default();
    let mut stack: Vec<(PathBuf, usize)> = initial
        .into_iter()
        .map(|path| (path, initial_depth))
        .collect();

    while let Some((dir, depth)) = stack.pop() {
        if cancel.is_cancelled() {
            return None;
        }
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) => {
                stats.partial = true;
                stats.errors = stats.errors.saturating_add(1);
                continue;
            }
        };

        for entry in entries {
            if cancel.is_cancelled() {
                return None;
            }
            let Ok(entry) = entry else {
                stats.partial = true;
                stats.errors = stats.errors.saturating_add(1);
                continue;
            };
            // `file_type()` reads cached dirent / WIN32_FIND_DATA without following symlinks.
            let Ok(ft) = entry.file_type() else {
                stats.partial = true;
                stats.errors = stats.errors.saturating_add(1);
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            if ft.is_dir() {
                if depth + 1 >= MAX_SCAN_DEPTH {
                    stats.partial = true;
                    continue;
                }
                stack.push((entry.path(), depth + 1));
            } else if ft.is_file() {
                if let Ok(entry_meta) = entry.metadata() {
                    stats.bytes = stats.bytes.saturating_add(entry_meta.len());
                    stats.item_count = stats.item_count.saturating_add(1);
                } else {
                    stats.partial = true;
                    stats.errors = stats.errors.saturating_add(1);
                }
            }
        }
    }

    Some(stats)
}

/// Summarize the native Trash / Recycle Bin without blocking indefinitely or following symlinks.
fn scan_trash(trash_files_dir: &Path, cancel: &CancelToken) -> Option<ScanStats> {
    if cancel.is_cancelled() {
        return None;
    }

    #[cfg(any(windows, target_os = "linux"))]
    {
        let items = match crate::fsops::bin::list() {
            Ok(items) => items,
            Err(_) => {
                return Some(ScanStats {
                    partial: true,
                    errors: 1,
                    ..ScanStats::default()
                });
            }
        };
        if items.is_empty() {
            return Some(ScanStats::default());
        }

        // On Linux, if `$XDG_DATA_HOME/Trash/files` exists, scanning it directly without
        // following symlinks gives an accurate byte total even for trashed folders.
        #[cfg(target_os = "linux")]
        if !trash_files_dir.as_os_str().is_empty() && trash_files_dir.is_dir() {
            let dir_stats = scan_directory(trash_files_dir, cancel)?;
            return Some(ScanStats {
                bytes: dir_stats.bytes,
                item_count: items.len() as u64,
                partial: dir_stats.partial,
                errors: dir_stats.errors,
            });
        }

        let _ = trash_files_dir;
        let mut stats = ScanStats {
            item_count: items.len() as u64,
            ..ScanStats::default()
        };
        for item in &items {
            if cancel.is_cancelled() {
                return None;
            }
            match ::trash::os_limited::metadata(item) {
                Ok(meta) => match meta.size {
                    ::trash::TrashItemSize::Bytes(b) => {
                        stats.bytes = stats.bytes.saturating_add(b);
                    }
                    ::trash::TrashItemSize::Entries(_) => {
                        stats.partial = true;
                    }
                },
                Err(_) => {
                    stats.partial = true;
                }
            }
        }
        Some(stats)
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = trash_files_dir;
        Some(ScanStats::default())
    }
}

/// Collect the direct non-symlink children inside each target directory so the container
/// directories themselves (such as `%TEMP%` or `~/.cache/thumbnails`) remain intact.
///
/// Never follows symlinks and honors `cancel`.
pub fn collect_clean_paths(targets: &[PathBuf], cancel: &CancelToken) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for dir in targets {
        if cancel.is_cancelled() {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(dir) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if cancel.is_cancelled() {
                break;
            }
            let path = entry.path();
            if let Ok(child_meta) = fs::symlink_metadata(&path)
                && !child_meta.file_type().is_symlink()
            {
                paths.push(path);
            }
        }
    }
    paths
}

/// Build an [`FsOpRequest`] for cleaning the collected paths according to `mode`.
pub fn build_fsop_request(sources: Vec<PathBuf>, mode: CleanMode) -> FsOpRequest {
    let kind = match mode {
        CleanMode::MoveToTrash => OpKind::Trash,
        CleanMode::PermanentDelete => OpKind::Delete,
    };
    FsOpRequest {
        sources,
        destination: Destination::IntoDir(PathBuf::new()),
        kind,
        options: OpOptions {
            follow_symlinks: false,
            ..OpOptions::default()
        },
    }
}

/// Execute cleanup for the given target directories through [`crate::fsops::run`].
///
/// Returns `None` when cancelled before execution or when no cleanable children exist.
pub fn run_clean_op(
    targets: &[PathBuf],
    mode: CleanMode,
    ctx: &mut OpContext<'_>,
) -> Option<OpOutcome> {
    let sources = collect_clean_paths(targets, &ctx.cancel);
    if ctx.cancel.is_cancelled() || sources.is_empty() {
        return None;
    }
    let request = build_fsop_request(sources, mode);
    Some(fsops::run(request, ctx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::OpStatus;
    use crate::fsops::{PolicyResolver, ProgressSink};
    use crate::ids::OpId;
    use tempfile::tempdir;

    struct NullProgress;
    impl ProgressSink for NullProgress {
        fn progress(&mut self, _progress: crate::events::OpProgress) {}
    }

    fn test_target(id: &str, path: PathBuf) -> CleanTarget {
        CleanTarget {
            id: id.to_owned(),
            category: CleanCategory::AppCaches,
            kind: CleanTargetKind::Custom,
            path,
            policy: CleanPolicy::MoveToTrash,
            is_trash: false,
        }
    }

    #[test]
    fn scans_temp_directories_accurately_and_skips_empty_targets() {
        let root = tempdir().unwrap();
        let cache_a = root.path().join("cache_a");
        let cache_empty = root.path().join("cache_empty");
        let cache_missing = root.path().join("does_not_exist");
        fs::create_dir_all(cache_a.join("nested")).unwrap();
        fs::create_dir_all(&cache_empty).unwrap();
        fs::write(cache_a.join("one.bin"), vec![0u8; 120]).unwrap();
        fs::write(cache_a.join("nested").join("two.bin"), vec![0u8; 80]).unwrap();

        let targets = vec![
            test_target("a", cache_a.clone()),
            test_target("empty", cache_empty),
            test_target("missing", cache_missing),
        ];

        let mut progress_count = 0;
        let mut items = Vec::new();
        let outcome = scan_targets(
            &targets,
            &CancelToken::default(),
            |_| progress_count += 1,
            |item| items.push(item),
        );

        assert_eq!(progress_count, 3);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "a");
        assert_eq!(items[0].bytes, 200);
        assert_eq!(items[0].item_count, 2);
        assert!(!items[0].partial);
        assert_eq!(
            outcome,
            CleanScanOutcome::Completed {
                total_bytes: 200,
                total_items: 2,
                errors: 0,
            }
        );
    }

    #[test]
    fn honors_cancel_token_immediately_and_mid_scan() {
        let root = tempdir().unwrap();
        let dir_a = root.path().join("a");
        let dir_b = root.path().join("b");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();
        fs::write(dir_a.join("f1"), vec![1u8; 50]).unwrap();
        fs::write(dir_b.join("f2"), vec![2u8; 50]).unwrap();

        // Pre-cancelled token returns Cancelled without scanning.
        let cancelled = CancelToken::default();
        cancelled.cancel();
        let mut items = Vec::new();
        let outcome = scan_targets(
            &[
                test_target("a", dir_a.clone()),
                test_target("b", dir_b.clone()),
            ],
            &cancelled,
            |_| {},
            |item| items.push(item),
        );
        assert_eq!(outcome, CleanScanOutcome::Cancelled);
        assert!(items.is_empty());

        // Cancel during a progress callback stops the scan with Cancelled.
        let mid_cancel = CancelToken::default();
        let outcome = scan_targets(
            &[test_target("a", dir_a), test_target("b", dir_b)],
            &mid_cancel,
            |prog| {
                if prog.scanned_targets == 0 {
                    mid_cancel.cancel();
                }
            },
            |_| {},
        );
        assert_eq!(outcome, CleanScanOutcome::Cancelled);
    }

    #[test]
    fn symlink_safety_never_follows_or_deletes_linked_targets() {
        let root = tempdir().unwrap();
        let outside = root.path().join("user_documents");
        let cache = root.path().join("cache");
        fs::create_dir_all(&outside).unwrap();
        fs::create_dir_all(&cache).unwrap();

        let secret = outside.join("important.txt");
        fs::write(&secret, vec![42u8; 1024]).unwrap();
        fs::write(cache.join("safe.tmp"), vec![7u8; 64]).unwrap();

        let link_dir = cache.join("link_to_docs");
        let link_file = cache.join("link_to_secret");

        #[cfg(unix)]
        let linked = {
            std::os::unix::fs::symlink(&outside, &link_dir).is_ok()
                && std::os::unix::fs::symlink(&secret, &link_file).is_ok()
        };
        #[cfg(windows)]
        let linked = {
            std::os::windows::fs::symlink_dir(&outside, &link_dir).is_ok()
                && std::os::windows::fs::symlink_file(&secret, &link_file).is_ok()
        };

        // Always verify root-level non-symlink behavior; when the OS permits symlink
        // creation (Unix, or Windows with Developer Mode / privilege), verify symlinks
        // are neither counted nor touched by cleanup.
        let mut items = Vec::new();
        let outcome = scan_targets(
            &[test_target("cache", cache.clone())],
            &CancelToken::default(),
            |_| {},
            |item| items.push(item),
        );
        assert_eq!(
            outcome,
            CleanScanOutcome::Completed {
                total_bytes: 64,
                total_items: 1,
                errors: 0,
            }
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].bytes, 64);
        assert_eq!(items[0].item_count, 1);

        let collected = collect_clean_paths(std::slice::from_ref(&cache), &CancelToken::default());
        assert_eq!(collected, vec![cache.join("safe.tmp")]);

        // Run permanent cleanup via fsops and ensure user_documents is completely untouched.
        let mut resolver = PolicyResolver::new(crate::events::ConflictPolicy::Skip);
        let mut progress = NullProgress;
        let mut ctx = OpContext::new(
            OpId(1),
            CancelToken::default(),
            &mut resolver,
            &mut progress,
        );
        let op = run_clean_op(
            std::slice::from_ref(&cache),
            CleanMode::PermanentDelete,
            &mut ctx,
        )
        .expect("clean op ran");
        assert_eq!(op.status, OpStatus::Completed);
        assert!(!cache.join("safe.tmp").exists(), "cache file was removed");
        assert!(cache.is_dir(), "cache container directory stays intact");
        assert!(secret.exists(), "outside document must never be touched");
        assert_eq!(fs::read(&secret).unwrap().len(), 1024);
        if linked {
            assert!(
                fs::symlink_metadata(&link_dir).is_ok(),
                "symlink inside cache was skipped, not followed"
            );
            assert!(fs::symlink_metadata(&link_file).is_ok());
        }
    }

    #[test]
    fn cleanup_through_fsops_removes_nested_files_and_keeps_container_dir() {
        let root = tempdir().unwrap();
        let cache = root.path().join("thumbs");
        fs::create_dir_all(cache.join("aa")).unwrap();
        fs::create_dir_all(cache.join("bb")).unwrap();
        fs::write(cache.join("aa").join("1.png"), b"png1").unwrap();
        fs::write(cache.join("bb").join("2.png"), b"png22").unwrap();

        let mut resolver = PolicyResolver::new(crate::events::ConflictPolicy::Skip);
        let mut progress = NullProgress;
        let mut ctx = OpContext::new(
            OpId(2),
            CancelToken::default(),
            &mut resolver,
            &mut progress,
        );
        let outcome = run_clean_op(
            std::slice::from_ref(&cache),
            CleanMode::PermanentDelete,
            &mut ctx,
        )
        .expect("cleanup should run");
        assert_eq!(outcome.status, OpStatus::Completed);
        assert!(outcome.errors.is_empty());
        assert!(cache.is_dir(), "container dir must remain");
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
    }

    #[test]
    fn default_targets_never_include_user_documents_or_home_root() {
        let targets = default_targets();
        let user_dirs = crate::platform::UserDirs::discover();
        for target in &targets {
            if target.is_trash {
                continue;
            }
            for forbidden in [
                user_dirs.home.as_deref(),
                user_dirs.documents.as_deref(),
                user_dirs.desktop.as_deref(),
                user_dirs.downloads.as_deref(),
                user_dirs.pictures.as_deref(),
                user_dirs.videos.as_deref(),
                user_dirs.music.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                assert_ne!(
                    target.path.as_path(),
                    forbidden,
                    "curated allowlist must never target user directory {}",
                    forbidden.display()
                );
            }
        }
    }

    #[test]
    fn core_handle_runs_clean_targets_via_fsops_and_reports_completion() {
        use crate::core::{Config, CoreHandle, Wake};
        use crate::events::{Command, UiEvent};
        use std::sync::Arc;
        use std::time::Duration;

        struct NoopWake;
        impl Wake for NoopWake {
            fn wake(&self) {}
        }

        let root = tempdir().unwrap();
        let cache = root.path().join("app_cache");
        fs::create_dir_all(&cache).unwrap();
        fs::write(cache.join("a.cache"), vec![1u8; 32]).unwrap();
        fs::write(cache.join("b.cache"), vec![2u8; 48]).unwrap();

        let mut core = CoreHandle::start(Config::default(), Arc::new(NoopWake)).unwrap();
        core.commands
            .send(Command::CleanTargets {
                id: OpId(99),
                targets: vec![cache.clone()],
                mode: CleanMode::PermanentDelete,
            })
            .unwrap();

        let mut finished = None;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if let Ok(event) = core.events.recv_timeout(Duration::from_millis(100))
                && let UiEvent::OpFinished(outcome) = event
                && outcome.id == OpId(99)
            {
                finished = Some(outcome);
                break;
            }
        }
        core.shutdown();

        let outcome = finished.expect("CoreHandle must emit OpFinished for CleanTargets");
        assert_eq!(outcome.status, OpStatus::Completed);
        assert!(outcome.errors.is_empty());
        assert!(cache.is_dir(), "cache directory container must remain");
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
    }

    #[test]
    #[ignore = "manual benchmark: run with --release -- --ignored --nocapture"]
    fn bench_clean_and_heavy_scans() {
        use std::time::{Duration, Instant, SystemTime};

        // 1. Real-world read-only scan timing (touches nothing, deletes nothing).
        let t0 = Instant::now();
        let mut cache_first = None;
        let mut cache_items = 0usize;
        let targets = default_targets();
        let cache_out = scan_targets(
            &targets,
            &CancelToken::default(),
            |_| {},
            |_| {
                if cache_first.is_none() {
                    cache_first = Some(t0.elapsed());
                }
                cache_items += 1;
            },
        );
        let cache_total = t0.elapsed();

        let t1 = Instant::now();
        let mut heavy_first = None;
        let mut heavy_items = 0usize;
        let heavy_opts = HeavyScanOptions::discover();
        let heavy_out = scan_heavy_items(&heavy_opts, &CancelToken::default(), |_| {
            if heavy_first.is_none() {
                heavy_first = Some(t1.elapsed());
            }
            heavy_items += 1;
        });
        let heavy_total = t1.elapsed();

        // 2. Synthetic 12,000-file fixture (deterministic).
        let root = tempdir().unwrap();
        let mut syn_targets = Vec::new();
        for c in 0..4 {
            let dir = root.path().join(format!("cache_{c}"));
            for sub in 0..30 {
                let s = dir.join(format!("d{sub}"));
                fs::create_dir_all(&s).unwrap();
                for f in 0..100 {
                    fs::write(s.join(format!("f{f}.bin")), b"0123456789abcdef").unwrap();
                }
            }
            syn_targets.push(test_target(&format!("c{c}"), dir));
        }
        let ts = Instant::now();
        let _ = scan_targets(&syn_targets, &CancelToken::default(), |_| {}, |_| {});
        let syn_cache_total = ts.elapsed();

        let projects = root.path().join("Projects");
        for p in 0..3 {
            let proj = projects.join(format!("proj_{p}"));
            fs::create_dir_all(proj.join("src").join("nested")).unwrap();
            fs::write(proj.join("Cargo.toml"), b"[package]\nname=\"p\"\n").unwrap();
            let target = proj.join("target");
            for sub in 0..20 {
                let s = target.join(format!("dep_{sub}"));
                fs::create_dir_all(&s).unwrap();
                for f in 0..50 {
                    fs::write(s.join(format!("o{f}.rlib")), b"0123456789abcdef").unwrap();
                }
            }
        }
        let th = Instant::now();
        let syn_heavy_opts = HeavyScanOptions {
            project_roots: vec![projects],
            downloads_dir: None,
            stale_days: 30,
            min_file_bytes: 1024,
            now: SystemTime::now() + Duration::from_secs(45 * 86_400),
        };
        let _ = scan_heavy_items(&syn_heavy_opts, &CancelToken::default(), |_| {});
        let syn_heavy_total = th.elapsed();

        println!(
            "BENCH_RESULT real_cache_ttfi_ms={:.2} real_cache_total_ms={:.2} real_cache_items={} ({cache_out:?})",
            cache_first.map_or(0.0, |d| d.as_secs_f64() * 1000.0),
            cache_total.as_secs_f64() * 1000.0,
            cache_items
        );
        println!(
            "BENCH_RESULT real_heavy_ttfi_ms={:.2} real_heavy_total_ms={:.2} real_heavy_items={} ({heavy_out:?})",
            heavy_first.map_or(0.0, |d| d.as_secs_f64() * 1000.0),
            heavy_total.as_secs_f64() * 1000.0,
            heavy_items
        );
        println!(
            "BENCH_RESULT syn_cache_12k_ms={:.2} syn_heavy_3k_ms={:.2}",
            syn_cache_total.as_secs_f64() * 1000.0,
            syn_heavy_total.as_secs_f64() * 1000.0
        );
    }
}
