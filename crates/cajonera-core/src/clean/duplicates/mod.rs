//! Find duplicates: files with identical content under one folder.
//!
//! Rules enforced here, whatever the UI does:
//! - Only identical bytes count. Files are grouped by size, then by a hash of their first
//!   block, then by a hash of the whole content; names and dates never decide.
//! - Symlinks, other mounted drives, hidden entries, system folders and empty files are
//!   skipped. Several names (hard links) of one file count once.
//! - Files kept only in the cloud are never opened, so a search downloads nothing.
//! - Nothing goes to the Trash without [`check_duplicates`], which reads the chosen copies
//!   and one remaining copy again and refuses any set that would lose its last copy.

mod check;
mod read;
mod scan;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub use check::{DuplicateCheck, DuplicateChoice, DuplicateRefusal, check_duplicates};
pub use scan::scan_duplicates;

/// Most sets kept by one search; the ones that free the most space win.
pub const MAX_DUPLICATE_SETS: usize = 500;
/// Most files one search looks at.
const MAX_FILES: usize = 500_000;

/// SHA-256 of the whole content.
type Digest = [u8; 32];

/// Limits of one search.
#[derive(Clone, Copy, Debug)]
pub struct DuplicateOptions {
    pub max_files: usize,
    pub max_sets: usize,
}

impl Default for DuplicateOptions {
    fn default() -> Self {
        Self {
            max_files: MAX_FILES,
            max_sets: MAX_DUPLICATE_SETS,
        }
    }
}

/// One copy, as the search saw it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DuplicateCopy {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    /// Other names (hard links) of this same file: while they exist, removing this one
    /// frees nothing.
    pub other_names: u64,
}

/// Files with the same content, ordered by path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DuplicateSet {
    /// Stable while the content is the same.
    pub id: String,
    /// Size of each copy.
    pub size: u64,
    pub copies: Vec<DuplicateCopy>,
    digest: Digest,
}

impl DuplicateSet {
    pub fn new(size: u64, digest: Digest, mut copies: Vec<DuplicateCopy>) -> Self {
        copies.sort_by(|a, b| a.path.cmp(&b.path));
        Self {
            id: digest[..16].iter().map(|b| format!("{b:02x}")).collect(),
            size,
            copies,
            digest,
        }
    }

    /// The most space this set can free while one copy remains.
    pub fn reclaimable(&self) -> u64 {
        let single = self.copies.iter().filter(|c| c.other_names == 0).count();
        // A copy with other names is the one to keep: it would not free anything.
        let removable = single.min(self.copies.len().saturating_sub(1));
        self.size.saturating_mul(removable as u64)
    }

    /// Paths to give up so that `keep` holds. Never every copy, and empty when the rule
    /// says nothing about this set.
    pub fn choose(&self, keep: &KeepRule) -> Vec<PathBuf> {
        let stays: Vec<&Path> = match keep {
            KeepRule::Oldest | KeepRule::Newest => {
                let mut dated = Vec::with_capacity(self.copies.len());
                for copy in &self.copies {
                    let Some(modified) = copy.modified else {
                        return Vec::new();
                    };
                    dated.push((modified, copy.path.as_path()));
                }
                // Copies sharing the date: the first path wins in both rules.
                let kept = match keep {
                    KeepRule::Oldest => dated.iter().min_by_key(|(modified, _)| *modified),
                    _ => dated.iter().rev().max_by_key(|(modified, _)| *modified),
                };
                kept.map(|(_, path)| *path).into_iter().collect()
            }
            KeepRule::InFolder(folder) => self
                .copies
                .iter()
                .map(|copy| copy.path.as_path())
                .filter(|path| path.starts_with(folder))
                .collect(),
            KeepRule::Only(path) => self
                .copies
                .iter()
                .map(|copy| copy.path.as_path())
                .filter(|copy| copy == path)
                .collect(),
        };
        if stays.is_empty() {
            return Vec::new();
        }
        self.copies
            .iter()
            .filter(|copy| copy.other_names == 0 && !stays.contains(&copy.path.as_path()))
            .map(|copy| copy.path.clone())
            .collect()
    }
}

/// Which copy of a set stays when the others are chosen in one step.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum KeepRule {
    /// The one modified first.
    Oldest,
    /// The one modified last.
    Newest,
    /// Every copy inside this folder; sets without one there are left untouched.
    InFolder(PathBuf),
    /// This one copy.
    Only(PathBuf),
}

/// Coalesced progress of a search or of the check before the Trash.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DuplicateProgress {
    /// Walking the folder.
    Listing { files: u64 },
    /// Reading files that share their size with another one.
    Comparing { done: u64, total: u64, bytes: u64 },
    /// Reading the chosen copies again.
    Checking { done: u64, total: u64 },
}

/// How a search ended.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DuplicateOutcome {
    #[default]
    Completed,
    /// What was found until then is valid.
    Cancelled,
    /// The folder itself could not be read.
    FolderUnreadable,
}

/// Totals of one search, including what it left out.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DuplicateSummary {
    pub outcome: DuplicateOutcome,
    /// Files looked at.
    pub files: u64,
    /// Files or folders that could not be read, or that changed while being read.
    pub unreadable: u64,
    /// Files or folders kept only in the cloud.
    pub cloud_only: u64,
    /// There are more sets than the search keeps.
    pub more_sets: bool,
    /// The folder has more files than the search looks at.
    pub more_files: bool,
}

/// Run `work` on a few dedicated threads: reading whole files must not take over the
/// shared pool, which also fills folder listings.
fn on_reader_pool<R: Send>(work: impl FnOnce() -> R + Send) -> R {
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get() / 2)
        .clamp(1, 4);
    match rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|index| format!("cajonera-duplicates-{index}"))
        .build()
    {
        Ok(pool) => pool.install(work),
        Err(error) => {
            tracing::warn!(%error, "could not start the duplicate readers");
            work()
        }
    }
}
