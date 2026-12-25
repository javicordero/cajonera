//! The check between choosing copies and sending them to the Trash.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use file_id::FileId;
use rayon::prelude::*;

use crate::events::{Destination, FsOpRequest, OpKind, OpOptions};

use super::read::{self, ReadError, Stamp};
use super::scan::Throttle;
use super::{DuplicateProgress, DuplicateSet, on_reader_pool};

/// The copies of one set the user wants to give up.
#[derive(Clone, Debug)]
pub struct DuplicateChoice {
    pub set: DuplicateSet,
    pub chosen: HashSet<PathBuf>,
}

/// Why a set was left alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DuplicateRefusal {
    /// Every copy was chosen.
    NoCopyLeft,
    /// A chosen copy, or every remaining one, vanished, changed or cannot be read.
    Changed,
}

/// The result of [`check_duplicates`]. Its request is the only way to act on it, so copies
/// that were not checked cannot be sent to the Trash by mistake.
#[derive(Clone, Debug, Default)]
pub struct DuplicateCheck {
    approved: Vec<PathBuf>,
    /// Set ids left alone.
    pub refused: Vec<(String, DuplicateRefusal)>,
    /// Stopped by the user: nothing was approved.
    pub cancelled: bool,
}

impl DuplicateCheck {
    /// A check that did not finish: nothing is approved.
    pub fn stopped() -> Self {
        Self {
            cancelled: true,
            ..Self::default()
        }
    }

    /// One ordinary Trash operation for every approved copy.
    pub fn trash_request(self) -> Option<FsOpRequest> {
        (!self.approved.is_empty()).then(|| FsOpRequest {
            sources: self.approved,
            destination: Destination::IntoDir(PathBuf::new()),
            kind: OpKind::Trash,
            options: OpOptions::default(),
        })
    }
}

/// Read every chosen copy and one remaining copy of each set again. A set is approved only
/// when all of them still hold the content the search found and the remaining copy is a
/// different file from the chosen ones.
pub fn check_duplicates(
    choices: &[DuplicateChoice],
    stop: &(dyn Fn() -> bool + Sync),
    progress: &(dyn Fn(DuplicateProgress) + Sync),
) -> DuplicateCheck {
    let checker = Checker {
        stop,
        progress: &Throttle::new(progress),
        done: AtomicU64::new(0),
        total: choices.iter().map(|c| c.chosen.len() as u64).sum(),
        given_up: choices
            .iter()
            .flat_map(|choice| choice.chosen.iter().map(PathBuf::as_path))
            .collect(),
    };
    let checked: Vec<Result<Approved<'_>, ReadError>> = on_reader_pool(|| {
        choices
            .par_iter()
            .filter(|choice| !choice.chosen.is_empty())
            .map(|choice| checker.set(choice))
            .collect()
    });

    let mut check = DuplicateCheck::default();
    let choices = choices.iter().filter(|choice| !choice.chosen.is_empty());
    for (choice, result) in choices.zip(checked) {
        // Reading many sets takes a while: look once more at the ones read first.
        let refusal = match result {
            Err(ReadError::Cancelled) => break,
            _ if stop() => break,
            _ if keeps_nothing(choice) => DuplicateRefusal::NoCopyLeft,
            Ok(files) if files.unchanged() => {
                check
                    .approved
                    .extend(files.chosen.iter().map(|(path, _)| path.to_path_buf()));
                continue;
            }
            _ => DuplicateRefusal::Changed,
        };
        check.refused.push((choice.set.id.clone(), refusal));
    }
    if stop() {
        return DuplicateCheck::stopped();
    }
    check
}

fn keeps_nothing(choice: &DuplicateChoice) -> bool {
    choice
        .set
        .copies
        .iter()
        .all(|copy| choice.chosen.contains(&copy.path))
}

/// Files that passed, with what they looked like when they were read.
struct Approved<'a> {
    chosen: Vec<(&'a Path, Stamp)>,
    remaining: (&'a Path, Stamp),
}

impl Approved<'_> {
    fn unchanged(&self) -> bool {
        self.chosen
            .iter()
            .chain([&self.remaining])
            .all(|(path, stamp)| read::stamp(path).is_ok_and(|now| now == *stamp))
    }
}

struct Checker<'a> {
    stop: &'a (dyn Fn() -> bool + Sync),
    progress: &'a Throttle<'a>,
    done: AtomicU64,
    total: u64,
    /// Every chosen path, whichever choice it came in: none of them vouches for another.
    given_up: HashSet<&'a Path>,
}

impl Checker<'_> {
    fn set<'c>(&self, choice: &'c DuplicateChoice) -> Result<Approved<'c>, ReadError> {
        let set = &choice.set;
        let (chosen, remaining): (Vec<&Path>, Vec<&Path>) = set
            .copies
            .iter()
            .map(|copy| copy.path.as_path())
            .partition(|path| choice.chosen.contains(*path));
        // A chosen path that is not a copy of this set has nothing that vouches for it.
        if remaining.is_empty() || chosen.len() != choice.chosen.len() {
            return Err(ReadError::Unusable);
        }
        let chosen_files: HashSet<FileId> = chosen
            .iter()
            .map(|path| self.identity(path))
            .collect::<Result<_, _>>()?;

        let mut kept = None;
        for path in remaining {
            if self.given_up.contains(path) {
                continue;
            }
            // Another name of a chosen file is not a second copy.
            if self
                .identity(path)
                .is_ok_and(|id| !chosen_files.contains(&id))
            {
                match self.same_content(set, path) {
                    Ok(stamp) => {
                        kept = Some((path, stamp));
                        break;
                    }
                    Err(ReadError::Cancelled) => return Err(ReadError::Cancelled),
                    Err(_) => {}
                }
            }
        }
        let remaining = kept.ok_or(ReadError::Unusable)?;

        let mut checked = Vec::with_capacity(chosen.len());
        for path in chosen {
            checked.push((path, self.same_content(set, path)?));
            let done = self.done.fetch_add(1, Ordering::Relaxed) + 1;
            self.report(done);
        }
        Ok(Approved {
            chosen: checked,
            remaining,
        })
    }

    fn identity(&self, path: &Path) -> Result<FileId, ReadError> {
        read::stamp(path)?;
        Ok(file_id::get_file_id(path)?)
    }

    fn same_content(&self, set: &DuplicateSet, path: &Path) -> Result<Stamp, ReadError> {
        let on_bytes = |_| self.report(self.done.load(Ordering::Relaxed));
        let reading = read::digest(path, None, self.stop, &on_bytes)?;
        if reading.stamp.size == set.size && reading.digest == set.digest {
            Ok(reading.stamp)
        } else {
            Err(ReadError::Unusable)
        }
    }

    fn report(&self, done: u64) {
        self.progress.send(|| DuplicateProgress::Checking {
            done,
            total: self.total,
        });
    }
}
