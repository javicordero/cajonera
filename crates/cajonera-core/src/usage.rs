//! What is opened most and most recently, so the search across the PC shows it first.
//!
//! Each path has one number, its *weight*: every use adds 1, and all of it halves every
//! [`HALF_LIFE`]. Frequent and recent therefore count together, and what is no longer used
//! fades and is forgotten without anything having to run.
//!
//! `usage.json` in the state directory holds it, bounded and written atomically. It never
//! leaves this computer.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::atomic_write;
use crate::folder_views::{Moves, fold, normalize};
use crate::tags::same_recent_path;

/// Files and folders kept at most. Past this, the one with the least weight goes.
pub const MAX_USED: usize = 1000;
/// The time after which a use counts half.
pub const HALF_LIFE: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// Below this an entry is forgotten: twelve weeks after something was opened once.
const FORGOTTEN: f64 = 1.0 / 64.0;
/// A valid file is far smaller than this; anything larger is not read into memory.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
const SCHEMA: u32 = 1;

/// One file or folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Used {
    /// Normalized absolute path.
    path: String,
    folder: bool,
    /// The weight at `last`.
    weight: f64,
    /// Seconds since the Unix epoch of the last use.
    last: u64,
}

impl Used {
    fn weight(&self, now: u64) -> f64 {
        let age = now.saturating_sub(self.last) as f64;
        self.weight * (-age / HALF_LIFE.as_secs_f64()).exp2()
    }
}

/// The files and folders opened from Cajonera, in no particular order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageLog {
    items: Vec<Used>,
}

#[derive(Serialize)]
struct FileOut<'a> {
    schema: u32,
    items: &'a [Used],
}

#[derive(Deserialize)]
struct FileIn {
    schema: u32,
    items: Vec<Used>,
}

/// Seconds since the Unix epoch.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

impl UsageLog {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Every path with its weight at `now`.
    pub fn weights(&self, now: u64) -> impl Iterator<Item = (&Path, f64)> {
        self.items
            .iter()
            .map(move |item| (Path::new(&item.path), item.weight(now)))
    }

    /// Count one use of `path`. Returns `false`, changing nothing, for a path that cannot
    /// be stored: a relative one or one that is not valid Unicode.
    pub fn record(&mut self, path: &Path, folder: bool, now: u64) -> bool {
        let Some(path) = normalize(path).and_then(|path| path.to_str().map(str::to_owned)) else {
            return false;
        };
        let before = self.position(&path).map(|at| self.items.swap_remove(at));
        self.items.retain(|item| item.weight(now) >= FORGOTTEN);
        while self.items.len() >= MAX_USED {
            let least = (0..self.items.len()).min_by(|a, b| {
                let [a, b] = [a, b].map(|at| self.items[*at].weight(now));
                a.total_cmp(&b)
            });
            self.items.swap_remove(least.unwrap_or_default());
        }
        self.items.push(Used {
            path,
            folder,
            weight: before.map_or(0.0, |item| item.weight(now)) + 1.0,
            last: now,
        });
        true
    }

    fn position(&self, path: &str) -> Option<usize> {
        let path = Path::new(path);
        self.items
            .iter()
            .position(|item| same_recent_path(Path::new(&item.path), path))
    }

    /// Forget one path. Returns whether it was there.
    pub fn forget(&mut self, path: &Path) -> bool {
        let at = normalize(path).and_then(|path| self.position(path.to_str()?));
        at.map(|at| self.items.swap_remove(at)).is_some()
    }

    /// Forget every folder, or everything that is not one. Returns whether there was any.
    pub fn forget_all(&mut self, folders: bool) -> bool {
        let before = self.len();
        self.items.retain(|item| item.folder != folders);
        self.len() != before
    }

    /// Forget everything. Returns whether there was anything.
    pub fn clear(&mut self) -> bool {
        !std::mem::take(&mut self.items).is_empty()
    }

    /// Follow what was renamed or moved, together with what is inside. It replaces whatever
    /// had its new path. Returns whether anything changed.
    pub fn relocate(&mut self, moves: &[(PathBuf, PathBuf)]) -> bool {
        if self.is_empty() {
            return false;
        }
        let moves = Moves::new(moves);
        let (mut moved, mut kept) = (Vec::new(), Vec::new());
        for item in std::mem::take(&mut self.items) {
            match moves.target(&item.path) {
                Some(path) => moved.push(Used { path, ..item }),
                None => kept.push(item),
            }
        }
        let targets: std::collections::HashSet<String> =
            moved.iter().map(|item| fold(&item.path)).collect();
        kept.retain(|item| !targets.contains(&fold(&item.path)));
        kept.append(&mut moved);
        self.items = kept;
        !targets.is_empty()
    }

    /// Read the file. A missing or unreadable one is an empty log.
    pub fn load(path: &Path) -> Self {
        match Self::read(path) {
            Ok(log) => log,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    tracing::warn!(path = %path.display(), %error, "could not read the usage log");
                }
                Self::default()
            }
        }
    }

    fn read(path: &Path) -> io::Result<Self> {
        if std::fs::metadata(path)?.len() > MAX_FILE_BYTES {
            return Err(io::Error::other("the file is too large"));
        }
        let file: FileIn = serde_json::from_slice(&std::fs::read(path)?)?;
        if file.schema != SCHEMA {
            return Err(io::Error::other(format!(
                "unsupported schema {}",
                file.schema
            )));
        }
        let mut items = file.items;
        // A number edited by hand must not outweigh everything else for good.
        items.retain(|item| item.weight > 0.0 && item.weight <= 1e6);
        items.truncate(MAX_USED);
        Ok(Self { items })
    }

    /// Replace the file atomically.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let mut bytes = serde_json::to_vec_pretty(&FileOut {
            schema: SCHEMA,
            items: &self.items,
        })
        .map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        atomic_write(path, &bytes).map_err(|error| format!("{}: {error}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60;
    const NOW: u64 = 1_800_000_000;

    fn at(path: &str) -> PathBuf {
        let root = if cfg!(windows) { r"C:\ana" } else { "/ana" };
        path.split('/')
            .fold(PathBuf::from(root), |dir, name| dir.join(name))
    }

    /// Names by weight, the heaviest first.
    fn order(log: &UsageLog, now: u64) -> Vec<String> {
        let mut items: Vec<_> = log.weights(now).collect();
        items.sort_by(|a, b| b.1.total_cmp(&a.1));
        let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
        items.into_iter().map(|(path, _)| name(path)).collect()
    }

    #[test]
    fn frequent_and_recent_uses_add_up_and_fade() {
        let mut log = UsageLog::default();
        for day in 0..10 {
            log.record(&at("daily.txt"), false, NOW + day * DAY);
        }
        let now = NOW + 10 * DAY;
        log.record(&at("today.txt"), false, now);
        assert_eq!(order(&log, now), ["daily.txt", "today.txt"]);
        // Months later, what is used now wins over what was used a lot.
        let later = now + 90 * DAY;
        log.record(&at("today.txt"), false, later);
        assert_eq!(order(&log, later), ["today.txt", "daily.txt"]);

        let weight = |log: &UsageLog, now| log.weights(now).next().unwrap().1;
        let mut once = UsageLog::default();
        once.record(&at("once.txt"), false, NOW);
        assert_eq!(weight(&once, NOW), 1.0);
        assert_eq!(weight(&once, NOW + HALF_LIFE.as_secs()), 0.5);
        // A clock that went back never makes anything heavier.
        assert_eq!(weight(&once, NOW - DAY), 1.0);
    }

    #[test]
    fn what_is_no_longer_used_is_forgotten() {
        let mut log = UsageLog::default();
        log.record(&at("once.txt"), false, NOW);
        log.record(&at("other.txt"), false, NOW + 83 * DAY);
        assert_eq!(log.len(), 2);
        log.record(&at("other.txt"), false, NOW + 85 * DAY);
        assert_eq!(order(&log, NOW + 85 * DAY), ["other.txt"]);
    }

    #[test]
    fn the_log_is_bounded_and_the_least_used_goes_first() {
        let mut log = UsageLog::default();
        for _ in 0..3 {
            log.record(&at("habit.txt"), false, NOW);
        }
        for i in 0..MAX_USED as u64 + 20 {
            assert!(log.record(&at(&format!("{i}.txt")), false, NOW + i));
        }
        assert_eq!(log.len(), MAX_USED);
        let names = order(&log, NOW + 5000);
        assert_eq!(names[0], "habit.txt");
        assert!(!names.contains(&"0.txt".to_owned()));
        assert!(names.contains(&format!("{}.txt", MAX_USED + 19)));
        assert!(!log.record(Path::new("relative.txt"), false, NOW));
    }

    #[test]
    fn renames_and_moves_keep_the_history_of_what_is_inside() {
        let mut log = UsageLog::default();
        for (path, folder) in [
            ("Work", true),
            ("Work/plan.md", false),
            ("Work old/plan.md", false),
            ("Done/plan.md", false),
        ] {
            log.record(&at(path), folder, NOW);
        }
        log.record(&at("Work/plan.md"), false, NOW);
        assert!(log.relocate(&[(at("Work"), at("Done"))]));
        let weight = |path: &str| {
            let path = at(path);
            let mut weights = log.weights(NOW);
            weights
                .find(|(known, _)| *known == path)
                .map(|(_, weight)| weight)
        };
        assert_eq!(weight("Done"), Some(1.0));
        assert_eq!(weight("Done/plan.md"), Some(2.0), "it replaced the other");
        assert_eq!(weight("Work old/plan.md"), Some(1.0));
        assert_eq!(weight("Work/plan.md"), None);
        assert_eq!(log.len(), 3);
        assert!(!log.clone().relocate(&[(at("Music"), at("Songs"))]));
    }

    #[test]
    fn one_kind_one_path_or_everything_can_be_forgotten() {
        let mut log = UsageLog::default();
        for (path, folder) in [("a.txt", false), ("b.txt", false), ("Work", true)] {
            log.record(&at(path), folder, NOW);
        }
        assert!(log.forget(&at("a.txt")) && !log.forget(&at("a.txt")));
        assert!(log.forget_all(false) && !log.forget_all(false));
        assert_eq!(order(&log, NOW), ["Work"]);
        assert!(log.clear() && !log.clear());
    }

    #[cfg(windows)]
    #[test]
    fn letter_case_does_not_split_the_history_on_windows() {
        let mut log = UsageLog::default();
        log.record(&at("Plan.md"), false, NOW);
        log.record(&at("plan.MD"), false, NOW);
        assert_eq!(log.len(), 1);
    }

    #[test]
    fn the_log_survives_a_restart_and_a_broken_file_is_an_empty_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state").join("usage.json");
        assert!(UsageLog::load(&path).is_empty());
        let mut log = UsageLog::default();
        log.record(&at("plan.md"), false, NOW);
        log.record(&at("Work"), true, NOW);
        log.save(&path).unwrap();
        assert_eq!(UsageLog::load(&path), log);
        let entries = std::fs::read_dir(path.parent().unwrap()).unwrap();
        assert_eq!(entries.count(), 1, "no temporary file is left");
        for text in ["{", "[]", r#"{"schema":9,"items":[]}"#] {
            std::fs::write(&path, text).unwrap();
            assert!(UsageLog::load(&path).is_empty(), "{text}");
        }
    }
}
