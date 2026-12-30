//! Conflict resolution: the resolver interface the UI implements, the policy resolver and
//! automatic unique naming.

use std::collections::{HashSet, VecDeque};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};

use crate::events::{
    ConflictBatchDecision, ConflictDecision, ConflictMetadata, ConflictPolicy, OpConflict,
    OpConflictBatch, OpKind,
};
use crate::ids::{CancelToken, OpId};
use crate::model::EntryKind;

use super::{PlanPair, kind_of};

/// The answer to one conflict: what to do and whether it applies to the rest of the job.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConflictAnswer {
    pub decision: ConflictDecision,
    pub apply_to_all: bool,
}

impl ConflictAnswer {
    pub fn once(decision: ConflictDecision) -> Self {
        Self {
            decision,
            apply_to_all: false,
        }
    }

    pub fn always(decision: ConflictDecision) -> Self {
        Self {
            decision,
            apply_to_all: true,
        }
    }
}

/// Caller-provided bridge to the conflict dialog.
///
/// Implementations must return `Cancel` when the operation is cancelled while waiting.
/// The engine only calls this when the policy is `Ask` and no "apply to all" decision is
/// active, and it never overwrites without the returned decision.
pub trait ConflictResolver {
    fn decide(&mut self, conflict: &OpConflict, cancel: &CancelToken) -> ConflictAnswer;

    /// Called before transferring files when pre-scan detects destination conflicts
    /// under `ConflictPolicy::Ask`. Defaults to reviewing conflicts one by one.
    fn decide_batch(
        &mut self,
        batch: &OpConflictBatch,
        cancel: &CancelToken,
    ) -> ConflictBatchDecision {
        let _ = (batch, cancel);
        ConflictBatchDecision::ReviewOneByOne
    }
}

/// Answers conflicts from a fixed policy, without asking anyone.
pub struct PolicyResolver {
    pub policy: ConflictPolicy,
}

impl PolicyResolver {
    pub fn new(policy: ConflictPolicy) -> Self {
        Self { policy }
    }
}

impl ConflictResolver for PolicyResolver {
    fn decide(&mut self, _conflict: &OpConflict, _cancel: &CancelToken) -> ConflictAnswer {
        let decision = match self.policy {
            ConflictPolicy::Ask => ConflictDecision::Cancel,
            ConflictPolicy::Overwrite => ConflictDecision::Overwrite,
            ConflictPolicy::Skip => ConflictDecision::Skip,
            ConflictPolicy::Rename => ConflictDecision::Rename,
            ConflictPolicy::KeepBoth => ConflictDecision::KeepBoth,
            ConflictPolicy::Merge => ConflictDecision::Merge,
            ConflictPolicy::NewerOnly => ConflictDecision::NewerOnly,
            ConflictPolicy::RenameExisting => ConflictDecision::RenameExisting,
        };
        ConflictAnswer::once(decision)
    }
}

/// Answers conflicts from a script; useful in tests. Exhausted scripts cancel.
#[derive(Default)]
pub struct ScriptedResolver {
    answers: VecDeque<ConflictAnswer>,
    pub asked: Vec<OpConflict>,
    pub apply_to_all: bool,
    pub batch_decision: Option<ConflictBatchDecision>,
    pub batch_asked: Vec<OpConflictBatch>,
}

impl ScriptedResolver {
    pub fn new(decisions: impl IntoIterator<Item = ConflictDecision>) -> Self {
        Self {
            answers: decisions.into_iter().map(ConflictAnswer::once).collect(),
            asked: Vec::new(),
            apply_to_all: false,
            batch_decision: None,
            batch_asked: Vec::new(),
        }
    }

    pub fn with_apply_to_all(mut self, apply: bool) -> Self {
        self.apply_to_all = apply;
        self
    }

    pub fn with_batch_decision(mut self, decision: ConflictBatchDecision) -> Self {
        self.batch_decision = Some(decision);
        self
    }
}

impl ConflictResolver for ScriptedResolver {
    fn decide(&mut self, conflict: &OpConflict, _cancel: &CancelToken) -> ConflictAnswer {
        self.asked.push(conflict.clone());
        let mut answer = self.answers.pop_front().unwrap_or(ConflictAnswer {
            decision: ConflictDecision::Cancel,
            apply_to_all: false,
        });
        if self.apply_to_all {
            answer.apply_to_all = true;
        }
        answer
    }

    fn decide_batch(
        &mut self,
        batch: &OpConflictBatch,
        cancel: &CancelToken,
    ) -> ConflictBatchDecision {
        if cancel.is_cancelled() {
            return ConflictBatchDecision::Cancel;
        }
        self.batch_asked.push(batch.clone());
        self.batch_decision
            .unwrap_or(ConflictBatchDecision::ReviewOneByOne)
    }
}

/// Resolver backed by channels: the engine sends the conflict to the UI and blocks,
/// cancellably, for the answer.
pub struct ChannelResolver {
    pub conflicts: Sender<OpConflict>,
    pub decisions: Receiver<ConflictAnswer>,
    pub poll_interval: Duration,
}

impl ChannelResolver {
    pub fn new(conflicts: Sender<OpConflict>, decisions: Receiver<ConflictAnswer>) -> Self {
        Self {
            conflicts,
            decisions,
            poll_interval: Duration::from_millis(50),
        }
    }
}

impl ConflictResolver for ChannelResolver {
    fn decide(&mut self, conflict: &OpConflict, cancel: &CancelToken) -> ConflictAnswer {
        if cancel.is_cancelled() {
            return ConflictAnswer::once(ConflictDecision::Cancel);
        }
        // A plain send would block forever on a full channel, with no way to notice a
        // cancel; poll with a timeout instead.
        loop {
            match self
                .conflicts
                .send_timeout(conflict.clone(), self.poll_interval)
            {
                Ok(()) => break,
                Err(crossbeam_channel::SendTimeoutError::Timeout(_)) => {
                    if cancel.is_cancelled() {
                        return ConflictAnswer::once(ConflictDecision::Cancel);
                    }
                }
                Err(crossbeam_channel::SendTimeoutError::Disconnected(_)) => {
                    return ConflictAnswer::once(ConflictDecision::Cancel);
                }
            }
        }
        loop {
            match self.decisions.recv_timeout(self.poll_interval) {
                Ok(answer) => return answer,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    if cancel.is_cancelled() {
                        return ConflictAnswer::once(ConflictDecision::Cancel);
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    return ConflictAnswer::once(ConflictDecision::Cancel);
                }
            }
        }
    }
}

/// Maximum number of conflicts collected during a pre-scan so huge overlapping trees
/// stay bounded in memory.
pub const MAX_PRESCAN_CONFLICTS: usize = 1_000;

/// Pre-scan `pairs` for destination conflicts before starting a copy or move.
///
/// Respects cancellation at every entry, never follows symlinks, breaks directory loops
/// via `(dev, ino)` file IDs, and ignores same-inode pairs (copy auto-suffixes, move is a
/// no-op).
pub fn prescan_conflicts(
    id: OpId,
    kind: OpKind,
    pairs: &[PlanPair],
    cancel: &CancelToken,
) -> OpConflictBatch {
    let mut conflicts = Vec::new();
    let mut truncated = false;
    let mut visited = HashSet::new();

    #[cfg(windows)]
    let existing_in_dst: Option<HashSet<String>> = if pairs.len() > 16 {
        pairs[0].target.parent().and_then(|dst| {
            if pairs.iter().all(|p| p.target.parent() == Some(dst)) {
                cajonera_winshare::fast_fs::read_dir(dst)
                    .ok()
                    .map(|entries| {
                        entries
                            .into_iter()
                            .map(|e| e.name.to_string_lossy().to_lowercase())
                            .collect()
                    })
            } else {
                None
            }
        })
    } else {
        None
    };

    for pair in pairs {
        if cancel.is_cancelled() || truncated {
            break;
        }
        #[cfg(windows)]
        if let Some(ref existing) = existing_in_dst
            && let Some(name) = pair.target.file_name()
            && !existing.contains(&name.to_string_lossy().to_lowercase())
        {
            continue;
        }
        prescan_pair(
            id,
            &pair.source,
            &pair.target,
            cancel,
            &mut visited,
            &mut conflicts,
            &mut truncated,
        );
    }

    OpConflictBatch {
        id,
        kind,
        conflicts,
        truncated,
    }
}

fn prescan_pair(
    id: OpId,
    source: &Path,
    target: &Path,
    cancel: &CancelToken,
    visited: &mut HashSet<file_id::FileId>,
    conflicts: &mut Vec<OpConflict>,
    truncated: &mut bool,
) {
    if cancel.is_cancelled() || *truncated {
        return;
    }
    let Ok(target_meta) = fs::symlink_metadata(target) else {
        return;
    };
    let Ok(source_meta) = fs::symlink_metadata(source) else {
        return;
    };
    if same_file::is_same_file(source, target).unwrap_or(false) {
        return;
    }

    let source_kind = kind_of(&source_meta);
    let destination_kind = kind_of(&target_meta);

    if conflicts.len() >= MAX_PRESCAN_CONFLICTS {
        *truncated = true;
        return;
    }
    conflicts.push(OpConflict {
        id,
        source: source.to_path_buf(),
        destination: target.to_path_buf(),
        kind: source_kind,
        metadata: ConflictMetadata {
            source_kind: Some(source_kind),
            source_size: Some(source_meta.len()),
            source_modified: source_meta.modified().ok(),
            destination_kind: Some(destination_kind),
            destination_size: Some(target_meta.len()),
            destination_modified: target_meta.modified().ok(),
        },
    });

    if source_kind == EntryKind::Dir && destination_kind == EntryKind::Dir {
        let visited_id = file_id::get_file_id(source).ok();
        if let Some(fid) = visited_id
            && !visited.insert(fid)
        {
            return;
        }
        if let Ok(entries) = fs::read_dir(source) {
            for entry in entries.flatten() {
                if cancel.is_cancelled() || *truncated {
                    break;
                }
                let child_source = entry.path();
                let child_target = target.join(entry.file_name());
                prescan_pair(
                    id,
                    &child_source,
                    &child_target,
                    cancel,
                    visited,
                    conflicts,
                    truncated,
                );
            }
        }
        if let Some(fid) = visited_id {
            visited.remove(&fid);
        }
    }
}

/// Naming styles for automatic conflict-free names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NameStyle {
    /// `name (2).ext`, `name (3).ext`… (Rename decision).
    Numbered,
    /// `name (copy).ext`, `name (copy 2).ext`… (Keep both, duplicate).
    Copy,
}

/// First free name in `dir` for `name` following `style`.
///
/// Directories are never split on dots; files use the last extension
/// (`report.tar.gz` -> `report.tar (copy).gz`).
pub fn unique_name(dir: &Path, name: &OsStr, style: NameStyle, is_dir: bool) -> PathBuf {
    let path = Path::new(name);
    let (stem, extension) = if is_dir {
        (path.as_os_str(), None)
    } else {
        (
            path.file_stem().unwrap_or(name),
            path.extension().map(|ext| ext.to_os_string()),
        )
    };

    let mut counter: u32 = 0;
    loop {
        let suffix = match (style, counter) {
            (NameStyle::Numbered, 0) => " (2)".to_owned(),
            (NameStyle::Numbered, n) => format!(" ({})", n + 2),
            (NameStyle::Copy, 0) => " (copy)".to_owned(),
            (NameStyle::Copy, n) => format!(" (copy {})", n + 1),
        };
        let mut candidate = stem.to_os_string();
        candidate.push(&suffix);
        if let Some(extension) = &extension {
            candidate.push(".");
            candidate.push(extension);
        }
        let candidate_path = dir.join(&candidate);
        if std::fs::symlink_metadata(&candidate_path).is_err() {
            return candidate_path;
        }
        counter = counter.saturating_add(1);
        if counter > 10_000 {
            return candidate_path;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn unique_name_splits_last_extension() {
        let dir = tempfile::tempdir().unwrap();
        let name = OsStr::new("report.tar.gz");
        let first = unique_name(dir.path(), name, NameStyle::Copy, false);
        assert_eq!(
            first.file_name().unwrap(),
            OsStr::new("report.tar (copy).gz")
        );
        std::fs::write(&first, b"x").unwrap();
        let second = unique_name(dir.path(), name, NameStyle::Copy, false);
        assert_eq!(
            second.file_name().unwrap(),
            OsStr::new("report.tar (copy 2).gz")
        );
    }

    #[test]
    fn unique_name_numbered_and_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let numbered = unique_name(dir.path(), OsStr::new("a.txt"), NameStyle::Numbered, false);
        assert_eq!(numbered.file_name().unwrap(), OsStr::new("a (2).txt"));
        let directory = unique_name(dir.path(), OsStr::new("folder.txt"), NameStyle::Copy, true);
        assert_eq!(
            directory.file_name().unwrap(),
            OsStr::new("folder.txt (copy)")
        );
    }

    #[test]
    fn channel_resolver_notices_cancel_with_a_full_channel() {
        let (conflict_tx, _conflict_rx) = crossbeam_channel::bounded(1);
        // Fill the channel so the next send would block.
        conflict_tx
            .send(crate::events::OpConflict {
                id: crate::ids::OpId(1),
                source: PathBuf::from("a"),
                destination: PathBuf::from("b"),
                kind: crate::model::EntryKind::File,
                metadata: crate::events::ConflictMetadata::default(),
            })
            .unwrap();
        let (_decision_tx, decision_rx) = crossbeam_channel::bounded(1);
        let mut resolver = ChannelResolver {
            conflicts: conflict_tx,
            decisions: decision_rx,
            poll_interval: Duration::from_millis(5),
        };
        let cancel = CancelToken::default();
        let canceller = cancel.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            canceller.cancel();
        });
        let conflict = crate::events::OpConflict {
            id: crate::ids::OpId(2),
            source: PathBuf::from("c"),
            destination: PathBuf::from("d"),
            kind: crate::model::EntryKind::File,
            metadata: crate::events::ConflictMetadata::default(),
        };
        let answer = resolver.decide(&conflict, &cancel);
        handle.join().unwrap();
        assert_eq!(answer.decision, ConflictDecision::Cancel);
    }

    #[test]
    fn unique_name_skips_existing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a (copy).txt"), b"x").unwrap();
        std::fs::write(dir.path().join("a (copy 2).txt"), b"x").unwrap();
        let next = unique_name(dir.path(), OsStr::new("a.txt"), NameStyle::Copy, false);
        assert_eq!(next.file_name().unwrap(), OsStr::new("a (copy 3).txt"));
    }

    proptest! {
        #[test]
        fn split_and_rejoin_keeps_stem_and_extension(stem in "[a-zA-Z0-9_]{1,12}", ext in "[a-z]{1,5}") {
            let name = format!("{stem}.{ext}");
            let path = Path::new(&name);
            let mut rebuilt = path.file_stem().unwrap().to_os_string();
            rebuilt.push(".");
            rebuilt.push(path.extension().unwrap());
            prop_assert_eq!(rebuilt, std::ffi::OsString::from(name));
        }
    }
}
