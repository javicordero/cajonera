//! Which programs keep an entry open, asked only after an operation has failed.
//!
//! [`suspect`] picks the failures worth asking about and [`find`] looks for the programs.
//! `find` blocks for up to [`MAX_WAIT`], so it belongs on a worker. It only reads: no program
//! is ever closed from here.
//!
//! macOS has no answer yet, so nothing is a suspect there and the failure keeps its text.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crossbeam_channel::RecvTimeoutError;

use crate::events::{FsError, OpError, OpKind, StepAction};
use crate::ids::CancelToken;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as system;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as system;
#[cfg(not(any(windows, target_os = "linux")))]
mod system {
    pub(super) fn search(
        _: &[super::Suspect],
        _: &super::Budget,
        _: impl FnMut(usize, Option<super::InUse>),
    ) {
    }
}

/// How long one search may take, whatever it was asked.
pub const MAX_WAIT: Duration = Duration::from_secs(6);
/// Failures looked into per operation; the summary does not list more either.
pub const MAX_SUSPECTS: usize = 50;
/// Entries looked at inside one folder.
#[cfg_attr(not(windows), allow(dead_code))]
const MAX_ENTRIES: usize = 20_000;
/// How often a search notices that it was cancelled.
const POLL: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HolderKind {
    App,
    /// It runs without a window.
    Background,
    Service,
}

/// A program using an entry. Several processes of the same program count once.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Holder {
    pub name: String,
    pub kind: HolderKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unknown {
    /// No program has it open now.
    Nobody,
    /// It is open in a process of another user or of the system.
    NoAccess,
    /// It is on a network drive: whoever has it open may be on another computer.
    Network,
    /// The search ran out of time or of entries to look at.
    Limit,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InUse {
    By {
        /// The entry they have open, which may be inside the one that failed.
        path: PathBuf,
        holders: Vec<Holder>,
    },
    Unknown(Unknown),
}

/// A failure that a program with the entry open may explain.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Suspect {
    /// The entry that failed first, then the others its step touched.
    pub paths: Vec<PathBuf>,
    /// Folder the step writes into: when it is not writable, nobody else is to blame.
    pub into: Option<PathBuf>,
    /// The system said that the entry is in use. Otherwise it only denied the access, and
    /// there is an answer only if a program explains it.
    pub certain: bool,
    /// Whatever is open inside counts, as when a disk is unmounted.
    pub whole_disk: bool,
}

impl Suspect {
    /// A disk that could not be unmounted.
    pub fn disk(mount_point: PathBuf) -> Self {
        Self {
            paths: vec![mount_point],
            into: None,
            certain: true,
            whole_disk: true,
        }
    }
}

/// What to ask about one failed entry, or `None` when no program can be the reason.
pub fn suspect(kind: Option<OpKind>, failure: &OpError) -> Option<Suspect> {
    if !cfg!(any(windows, target_os = "linux")) {
        return None;
    }
    let certain = match &failure.error {
        FsError::Busy { .. } => true,
        // Windows denies the access, instead of saying that it is in use, to a folder with
        // something open inside and to a program that is running.
        FsError::PermissionDenied { .. } => {
            let changes = matches!(
                kind,
                Some(OpKind::Move | OpKind::Rename | OpKind::Trash | OpKind::Delete)
            );
            let replaces = failure
                .step
                .as_ref()
                .is_some_and(|step| step.action == StepAction::Replace);
            if !cfg!(windows) || !(changes || replaces) {
                return None;
            }
            false
        }
        _ => return None,
    };
    let mut paths = vec![failure.path.clone()];
    let mut into = None;
    if let Some(step) = &failure.step {
        paths.push(step.source.clone());
        if step.action != StepAction::RemoveSource {
            paths.push(step.target.clone());
            into = step.target.parent().map(Path::to_path_buf);
        }
    }
    let mut unique: Vec<PathBuf> = Vec::new();
    for path in paths {
        if path.is_absolute() && !unique.contains(&path) {
            unique.push(path);
        }
    }
    (!unique.is_empty()).then_some(Suspect {
        paths: unique,
        into,
        certain,
        whole_disk: false,
    })
}

/// Look for the programs behind each suspect, in the same order. `None` means that no
/// program explains the failure.
///
/// The search runs on a thread of its own that is left behind when time is up, because a
/// system call on a disk that stopped answering cannot be interrupted.
pub fn find(suspects: Vec<Suspect>, cancel: &CancelToken) -> Vec<Option<InUse>> {
    find_within(suspects, cancel, MAX_WAIT)
}

fn find_within(
    mut suspects: Vec<Suspect>,
    cancel: &CancelToken,
    wait: Duration,
) -> Vec<Option<InUse>> {
    let mut answers: Vec<Option<InUse>> = suspects
        .iter()
        .map(|suspect| suspect.certain.then_some(InUse::Unknown(Unknown::Limit)))
        .collect();
    suspects.truncate(MAX_SUSPECTS);
    let budget = Budget {
        deadline: Instant::now() + wait,
        stop: CancelToken::default(),
    };
    let (stop, deadline) = (budget.stop.clone(), budget.deadline);
    let (send, receive) = crossbeam_channel::unbounded();
    let spawned = std::thread::Builder::new()
        .name("cajonera-in-use".to_owned())
        .spawn(move || {
            system::search(&suspects, &budget, |index, answer| {
                let _ = send.send((index, answer));
            });
        });
    if spawned.is_err() {
        return answers;
    }
    while !cancel.is_cancelled() {
        let left = deadline.saturating_duration_since(Instant::now());
        match receive.recv_timeout(left.min(POLL)) {
            Ok((index, answer)) => answers[index] = answer,
            Err(RecvTimeoutError::Timeout) if !left.is_zero() => {}
            Err(_) => break,
        }
    }
    stop.cancel();
    answers
}

/// What limits a search.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
struct Budget {
    deadline: Instant,
    stop: CancelToken,
}

#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
impl Budget {
    fn spent(&self) -> bool {
        self.stop.is_cancelled() || Instant::now() >= self.deadline
    }
}

/// Add a program unless it is already listed.
#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn add_holder(holders: &mut Vec<Holder>, holder: Holder) {
    if !holders.contains(&holder) {
        holders.push(holder);
    }
}

#[cfg(test)]
mod tests;
