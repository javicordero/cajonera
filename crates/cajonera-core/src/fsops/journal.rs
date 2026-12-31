//! Per-job JSONL journal.
//!
//! The caller supplies the state directory (never `$HOME` hardcoded). Each job appends to
//! `<state>/journal/op-<id>.jsonl`, one record per line, flushed as it goes so a crash
//! leaves a readable tail. Journal failures never abort an operation.
//!
//! Reading the journals back ([`Journal::recover`]) is how the next launch reports an
//! interrupted operation and offers cleanup of leftover temporary files. Recovery never
//! repairs automatically and never deletes anything that could be the only copy of user
//! data.
//!
//! # Sessions
//!
//! Operation ids restart in a new process, so the same `op-<id>.jsonl` file can hold
//! several sessions appended by different launches. A session starts at a `start` record
//! and ends at an `end` record; records after an `end` never leak into the next session and
//! a missing `end` only marks *its* session interrupted. A line truncated by a crash is
//! ignored (the rest of the file is still read).
//!
//! # Recovery API (the UI worker wires this at startup)
//!
//! ```ignore
//! // io::Result<JournalRecovery>; only directory-level IO fails, a corrupt file is skipped.
//! let recovery = Journal::recover(&state_dir)?;
//! // Seed the operation id counter before dispatching anything: ids are never reused.
//! let next_id = recovery.next_op_id();              // recovery.max_op_id + 1
//! // Report each op to the user: interrupted ones, and finished ones that left files.
//! for op in recovery.interrupted() { /* op.id, op.kind, op.sources, op.destination, ... */ }
//! // Ask for confirmation with the exact list, then delete only safe staging temps.
//! let doomed = recovery.cleanup_candidates();
//! let removed = recovery.cleanup_leftovers();       // idempotent; returns how many went
//! // After handling a reported op, drop its journal (removes every session in the file).
//! Journal::clear(&state_dir, op.id)?;
//! ```
//!
//! [`JournalRecovery::cleanup_leftovers`] only removes `.cajonera-*.tmp` staging paths
//! recorded as temps: `.bak` backups and pending rename temps are never touched because
//! they may hold the only copy of user data.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::events::{Destination, FsOpRequest, OpKind, OpOutcome};
use crate::ids::OpId;

/// One journal line.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum JournalRecord {
    Start {
        id: u64,
        kind: String,
        sources: Vec<String>,
        destination: Option<String>,
        #[serde(default)]
        files_total: Option<u64>,
        #[serde(default)]
        bytes_total: Option<u64>,
        // u64: serde_json cannot deserialize u128.
        at_unix_ms: u64,
    },
    TempFile {
        path: String,
    },
    TempRemoved {
        path: String,
    },
    /// A case-only rename moved the entry to `temp` and has not reached `target` yet.
    /// Recovery reports it but never deletes `temp`: it may be the only copy.
    RenameTemp {
        source: String,
        temp: String,
        target: String,
    },
    TrashPointer {
        original: String,
        trash_id: String,
        time_deleted: i64,
    },
    RestorePointer {
        original: String,
    },
    End {
        status: String,
        files_done: u64,
        bytes_done: u64,
        errors: u32,
        elapsed_ms: u64,
    },
}

impl JournalRecord {
    pub fn start(
        id: OpId,
        kind: &OpKind,
        request: &FsOpRequest,
        files_total: Option<u64>,
        bytes_total: Option<u64>,
    ) -> Self {
        let destination = match &request.destination {
            Destination::IntoDir(dir) => Some(dir.display().to_string()),
            Destination::Replace(path) => Some(path.display().to_string()),
            Destination::Targets(targets) => targets.first().map(|p| p.display().to_string()),
        };
        Self::Start {
            id: id.0,
            kind: format!("{kind:?}"),
            sources: request
                .sources
                .iter()
                .map(|source| source.display().to_string())
                .collect(),
            destination,
            files_total,
            bytes_total,
            at_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis() as u64)
                .unwrap_or_default(),
        }
    }

    pub fn end(outcome: &OpOutcome) -> Self {
        Self::End {
            status: format!("{:?}", outcome.status),
            files_done: outcome.files_done,
            bytes_done: outcome.bytes_done,
            errors: outcome.errors.len() as u32,
            elapsed_ms: outcome.elapsed.as_millis() as u64,
        }
    }
}

/// A case-only rename that may have been interrupted between its two renames.
#[derive(Clone, Debug)]
pub struct PendingRename {
    pub source: PathBuf,
    pub temp: PathBuf,
    pub target: PathBuf,
}

/// One operation read back from its journal: either unfinished (the process died) or
/// finished with temporary files it could not remove.
#[derive(Clone, Debug)]
pub struct RecoveredOp {
    pub id: OpId,
    /// True when this operation's own journal has an end record: it ran to completion.
    /// A missing end in a later session never marks an earlier session unfinished.
    pub finished: bool,
    pub kind: String,
    pub sources: Vec<PathBuf>,
    pub destination: Option<PathBuf>,
    pub files_total: Option<u64>,
    pub bytes_total: Option<u64>,
    pub started_at_unix_ms: u64,
    /// Temporary paths recorded by the operation that still exist on disk.
    pub leftover_temps: Vec<PathBuf>,
    /// Interrupted case-only renames whose temporary path still exists.
    pub pending_renames: Vec<PendingRename>,
}

/// Everything a previous session left behind, read from the journal directory.
#[derive(Clone, Debug, Default)]
pub struct JournalRecovery {
    pub ops: Vec<RecoveredOp>,
    /// Highest operation id seen in the journal directory (start records and file names).
    /// Seed the next launch's counter with [`Self::next_op_id`] so ids are never reused.
    pub max_op_id: u64,
}

impl JournalRecovery {
    /// Whether there is nothing to report. `max_op_id` is still meaningful when this is
    /// true: a settled journal is pruned but its id must not be reused.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// First operation id the new process may allocate. `max_op_id` is 0 with no journals.
    pub fn next_op_id(&self) -> u64 {
        self.max_op_id.saturating_add(1)
    }

    /// Operations that never wrote an end record: the process died or was killed.
    pub fn interrupted(&self) -> impl Iterator<Item = &RecoveredOp> {
        self.ops.iter().filter(|op| !op.finished)
    }

    /// Paths [`Self::cleanup_leftovers`] would delete, for the UI to confirm first.
    ///
    /// Only engine staging temps are listed: names `.cajonera-*.tmp` that are not
    /// rename temps, that still exist, and that no pending rename depends on.
    /// `.bak` backups never match and are never listed.
    pub fn cleanup_candidates(&self) -> Vec<PathBuf> {
        let mut candidates = Vec::new();
        for op in &self.ops {
            for path in &op.leftover_temps {
                if !is_safe_temp(path) {
                    continue;
                }
                if op.pending_renames.iter().any(|rename| &rename.temp == path) {
                    continue;
                }
                if fs::symlink_metadata(path).is_ok() {
                    candidates.push(path.clone());
                }
            }
        }
        candidates.sort();
        candidates.dedup();
        candidates
    }

    /// Delete the recorded temporary files of recovered operations.
    ///
    /// Only names this engine creates for disposable staging (`.cajonera-*.tmp`, never
    /// `.bak` and never a pending rename temp) are touched. Pending rename temporaries
    /// and backups are never deleted because they may hold the only copy of user data.
    /// Returns how many entries were removed; calling it again removes nothing more.
    pub fn cleanup_leftovers(&self) -> usize {
        let mut removed = 0;
        for path in self.cleanup_candidates() {
            // Re-check the name: the report may have crossed the confirmation dialog.
            if !is_safe_temp(&path) {
                continue;
            }
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {
                    if fs::remove_dir_all(&path).is_ok() {
                        removed += 1;
                    }
                }
                Ok(_) => {
                    if super::remove_file_force(&path).is_ok() {
                        removed += 1;
                    }
                }
                Err(_) => {}
            }
        }
        removed
    }
}

/// Only names the engine uses for disposable staging data. `.bak` backups end in `.bak`
/// and rename temps start with `.cajonera-rename-`; both are excluded on purpose.
fn is_safe_temp(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    name.starts_with(".cajonera-")
        && !name.starts_with(".cajonera-rename-")
        && name.ends_with(".tmp")
}

/// Append-only JSONL journal for one operation.
pub struct Journal {
    file: BufWriter<File>,
    path: PathBuf,
    /// Set after the first write error: keeping on would only repeat the warning (and
    /// could interleave records with a half-written line).
    failed: bool,
}

impl Journal {
    /// Create (or append to) the journal of `id` under `<state_dir>/journal/`.
    ///
    /// Appending is deliberate: ids restart with the process, so a reused id must not
    /// destroy the evidence of an earlier interrupted session. Recovery splits the file
    /// into sessions.
    pub fn open(state_dir: &Path, id: OpId) -> io::Result<Self> {
        let directory = state_dir.join("journal");
        fs::create_dir_all(&directory)?;
        let path = directory.join(format!("op-{}.jsonl", id.0));
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(Self {
            file: BufWriter::new(file),
            path,
            failed: false,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn record(&mut self, record: &JournalRecord) {
        if self.failed {
            return;
        }
        // Serialize first so a serialization error cannot leave a half-written line.
        let line = match serde_json::to_string(record) {
            Ok(line) => line,
            Err(error) => {
                tracing::warn!(
                    %error,
                    path = %self.path.display(),
                    "could not serialize a journal record; it was skipped"
                );
                return;
            }
        };
        // One write for the record and its newline: a failure can truncate the tail, but
        // never leaves a line without terminator followed by the next record.
        let mut bytes = line.into_bytes();
        bytes.push(b'\n');
        if let Err(error) = self.file.write_all(&bytes).and_then(|()| self.file.flush()) {
            self.failed = true;
            tracing::warn!(
                %error,
                path = %self.path.display(),
                "could not write the operation journal; journaling is disabled for this operation"
            );
        }
    }

    pub fn temp_file(&mut self, path: &Path) {
        self.record(&JournalRecord::TempFile {
            path: path.display().to_string(),
        });
    }

    pub fn temp_removed(&mut self, path: &Path) {
        self.record(&JournalRecord::TempRemoved {
            path: path.display().to_string(),
        });
    }

    pub fn rename_temp(&mut self, source: &Path, temp: &Path, target: &Path) {
        self.record(&JournalRecord::RenameTemp {
            source: source.display().to_string(),
            temp: temp.display().to_string(),
            target: target.display().to_string(),
        });
    }

    pub fn trash_pointer(
        &mut self,
        original: &Path,
        trash_id: &std::ffi::OsStr,
        time_deleted: i64,
    ) {
        self.record(&JournalRecord::TrashPointer {
            original: original.display().to_string(),
            trash_id: trash_id.to_string_lossy().into_owned(),
            time_deleted,
        });
    }

    pub fn restore_pointer(&mut self, original: &Path) {
        self.record(&JournalRecord::RestorePointer {
            original: original.display().to_string(),
        });
    }

    /// Read every journal under `<state_dir>/journal/` and report unfinished operations.
    ///
    /// A missing directory is an empty recovery. Crash-truncated lines are ignored and
    /// each file is parsed per session, so an id reused by a later launch never mixes
    /// with the earlier one. Unreadable files are logged and skipped; only a directory
    /// level IO error is returned. Finished operations that left nothing behind are
    /// pruned from the directory.
    pub fn recover(state_dir: &Path) -> io::Result<JournalRecovery> {
        let directory = state_dir.join("journal");
        let mut recovery = JournalRecovery::default();
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(recovery),
            Err(error) => return Err(error),
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| is_journal_file(path))
            .collect();
        paths.sort();
        for path in paths {
            if let Some(id) = journal_file_id(&path) {
                recovery.max_op_id = recovery.max_op_id.max(id);
            }
            match read_sessions(&path) {
                Ok(sessions) => {
                    let parsed = !sessions.is_empty();
                    let mut reportable = false;
                    for op in sessions {
                        recovery.max_op_id = recovery.max_op_id.max(op.id.0);
                        if !op.finished
                            || !op.leftover_temps.is_empty()
                            || !op.pending_renames.is_empty()
                        {
                            reportable = true;
                            recovery.ops.push(op);
                        }
                    }
                    // Nothing to report: drop the file so the journal directory does not
                    // grow with every completed operation. Unparsed files are kept.
                    if parsed && !reportable {
                        match fs::remove_file(&path) {
                            Ok(()) => {}
                            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                            Err(error) => tracing::debug!(
                                %error,
                                path = %path.display(),
                                "could not prune a settled journal"
                            ),
                        }
                    }
                }
                Err(error) => tracing::warn!(
                    %error,
                    path = %path.display(),
                    "could not read an operation journal; it was skipped"
                ),
            }
        }
        Ok(recovery)
    }

    /// Remove the journal of an operation once its interruption has been reported.
    ///
    /// This deletes every session stored in `op-<id>.jsonl`.
    pub fn clear(state_dir: &Path, id: OpId) -> io::Result<()> {
        let path = state_dir.join("journal").join(format!("op-{}.jsonl", id.0));
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Drop this operation's journal when it finished and left nothing to recover.
    ///
    /// Called by the operations worker after `run`; a journal is kept when the operation
    /// is unfinished, when a recorded temp or pending rename still exists, or when the
    /// file cannot be read, because recovery must still be able to report it.
    pub fn discard_if_settled(self) -> io::Result<()> {
        let path = self.path.clone();
        // Close the handle first: Windows refuses to delete an open file.
        drop(self);
        let sessions = match read_sessions(&path) {
            Ok(sessions) => sessions,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let settled = sessions
            .iter()
            .all(|op| op.finished && op.leftover_temps.is_empty() && op.pending_renames.is_empty());
        if !settled {
            return Ok(());
        }
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

fn is_journal_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.starts_with("op-") && name.ends_with(".jsonl"))
        .unwrap_or(false)
}

fn journal_file_id(path: &Path) -> Option<u64> {
    let name = path.file_name()?.to_str()?;
    name.strip_prefix("op-")?
        .strip_suffix(".jsonl")?
        .parse()
        .ok()
}

/// Parse one journal file into its sessions, in file order.
///
/// A session begins at `start`. Records that fail to parse (a crash can truncate the
/// last line) are skipped, and records after a session's `end` are ignored so sessions
/// never share temp bookkeeping.
fn read_sessions(path: &Path) -> io::Result<Vec<RecoveredOp>> {
    let bytes = fs::read(path)?;
    // Lossy on purpose: a crash can cut a multi-byte character in half and that must not
    // hide the rest of the file.
    let text = String::from_utf8_lossy(&bytes);
    let mut ops: Vec<RecoveredOp> = Vec::new();
    // Parallel to `ops`: temp paths and renames of each session, never shared.
    let mut temps: Vec<BTreeSet<PathBuf>> = Vec::new();
    let mut renames: Vec<Vec<PendingRename>> = Vec::new();

    for line in text.lines() {
        let Ok(record) = serde_json::from_str::<JournalRecord>(line) else {
            continue; // a crash can truncate the last line
        };
        match record {
            JournalRecord::Start {
                id,
                kind,
                sources,
                destination,
                files_total,
                bytes_total,
                at_unix_ms,
            } => {
                ops.push(RecoveredOp {
                    id: OpId(id),
                    finished: false,
                    kind,
                    sources: sources.into_iter().map(PathBuf::from).collect(),
                    destination: destination.map(PathBuf::from),
                    files_total,
                    bytes_total,
                    started_at_unix_ms: at_unix_ms,
                    leftover_temps: Vec::new(),
                    pending_renames: Vec::new(),
                });
                temps.push(BTreeSet::new());
                renames.push(Vec::new());
            }
            record => {
                let Some(index) = ops.len().checked_sub(1) else {
                    continue; // records before any start are not attributable to an op
                };
                if ops[index].finished {
                    continue; // records after end belong to no running session
                }
                match record {
                    JournalRecord::TempFile { path } => {
                        temps[index].insert(PathBuf::from(path));
                    }
                    JournalRecord::TempRemoved { path } => {
                        temps[index].remove(Path::new(&path));
                    }
                    JournalRecord::RenameTemp {
                        source,
                        temp,
                        target,
                    } => {
                        let rename = PendingRename {
                            source: PathBuf::from(source),
                            temp: PathBuf::from(temp),
                            target: PathBuf::from(target),
                        };
                        if !renames[index]
                            .iter()
                            .any(|known| known.temp == rename.temp && known.target == rename.target)
                        {
                            renames[index].push(rename);
                        }
                    }
                    JournalRecord::End { .. } => ops[index].finished = true,
                    JournalRecord::TrashPointer { .. } | JournalRecord::RestorePointer { .. } => {}
                    JournalRecord::Start { .. } => {} // handled by the outer match
                }
            }
        }
    }

    for (index, op) in ops.iter_mut().enumerate() {
        op.leftover_temps = std::mem::take(&mut temps[index])
            .into_iter()
            .filter(|path| {
                fs::symlink_metadata(path).is_ok()
                    || path.parent().is_some_and(|dir| fs::metadata(dir).is_err())
            })
            .collect();
        op.pending_renames = std::mem::take(&mut renames[index])
            .into_iter()
            .filter(|rename| fs::symlink_metadata(&rename.temp).is_ok())
            .collect();
    }
    Ok(ops)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{OpOptions, OpStatus};
    use std::time::Duration;

    fn sample_request() -> FsOpRequest {
        FsOpRequest {
            sources: vec![PathBuf::from("a.txt")],
            destination: Destination::IntoDir(PathBuf::from("dest")),
            kind: OpKind::Copy,
            options: OpOptions::default(),
        }
    }

    fn outcome(id: u64) -> OpOutcome {
        OpOutcome {
            id: OpId(id),
            status: OpStatus::Completed,
            files_done: 1,
            bytes_done: 3,
            errors: Vec::new(),
            elapsed: Duration::from_millis(4),
        }
    }

    fn start(id: u64) -> JournalRecord {
        let request = sample_request();
        JournalRecord::start(OpId(id), &request.kind, &request, Some(1), Some(3))
    }

    #[test]
    fn writes_jsonl_start_and_end() {
        let dir = tempfile::tempdir().unwrap();
        let request = sample_request();
        {
            let mut journal = Journal::open(dir.path(), OpId(7)).unwrap();
            journal.record(&JournalRecord::start(
                OpId(7),
                &request.kind,
                &request,
                Some(1),
                Some(3),
            ));
            journal.temp_file(Path::new("dest/.cajonera-7-abc.tmp"));
            journal.record(&JournalRecord::end(&outcome(7)));
        }
        let text = fs::read_to_string(dir.path().join("journal").join("op-7.jsonl")).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("\"event\":\"start\""));
        assert!(lines[1].contains("temp_file"));
        assert!(lines[2].contains("\"event\":\"end\""));
    }

    #[test]
    fn recovery_reports_unfinished_ops_and_cleans_only_tmp() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state");
        let leftover = root.path().join(".cajonera-7-abc.tmp");
        fs::write(&leftover, b"partial").unwrap();
        let backup = root.path().join(".cajonera-7-def.bak");
        fs::write(&backup, b"old target").unwrap();
        let request = sample_request();
        {
            let mut journal = Journal::open(&state, OpId(7)).unwrap();
            journal.record(&JournalRecord::start(
                OpId(7),
                &request.kind,
                &request,
                Some(3),
                Some(10),
            ));
            journal.temp_file(&leftover);
            journal.temp_file(&backup);
        }

        let recovery = Journal::recover(&state).unwrap();
        assert_eq!(recovery.ops.len(), 1);
        assert_eq!(recovery.interrupted().count(), 1);
        let op = &recovery.ops[0];
        assert_eq!(op.id, OpId(7));
        assert_eq!(op.files_total, Some(3));
        assert_eq!(op.destination.as_deref(), Some(Path::new("dest")));
        assert_eq!(op.leftover_temps.len(), 2);

        assert_eq!(recovery.cleanup_leftovers(), 1);
        assert!(!leftover.exists(), ".tmp leftovers are removed");
        assert!(backup.exists(), ".bak backups may hold the only copy");

        Journal::clear(&state, OpId(7)).unwrap();
        assert!(Journal::recover(&state).unwrap().is_empty());
    }

    #[test]
    fn recovery_ignores_finished_ops() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state");
        {
            let mut journal = Journal::open(&state, OpId(8)).unwrap();
            journal.record(&start(8));
            journal.record(&JournalRecord::end(&outcome(8)));
        }
        assert!(Journal::recover(&state).unwrap().is_empty());
        // A settled journal is pruned instead of accumulating forever.
        assert!(!state.join("journal/op-8.jsonl").exists());
    }

    #[test]
    fn recovery_keeps_interrupted_case_renames() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state");
        let source = root.path().join("case.txt");
        let temp = root.path().join(".cajonera-rename-abc.tmp");
        let target = root.path().join("CASE.txt");
        fs::write(&temp, b"case").unwrap();
        let request = FsOpRequest {
            sources: vec![source.clone()],
            destination: Destination::Replace(target.clone()),
            kind: OpKind::Rename,
            options: OpOptions::default(),
        };
        {
            let mut journal = Journal::open(&state, OpId(9)).unwrap();
            journal.record(&JournalRecord::start(
                OpId(9),
                &request.kind,
                &request,
                Some(1),
                Some(4),
            ));
            journal.rename_temp(&source, &temp, &target);
        }
        let recovery = Journal::recover(&state).unwrap();
        assert_eq!(recovery.ops.len(), 1);
        let op = &recovery.ops[0];
        assert_eq!(op.pending_renames.len(), 1);
        assert_eq!(op.pending_renames[0].temp, temp);
        // The temp of a case rename may be the only copy: cleanup must leave it alone.
        assert_eq!(recovery.cleanup_leftovers(), 0);
        assert!(temp.exists());
    }

    #[test]
    fn recovery_splits_sessions_of_one_file() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state");
        let old_temp = root.path().join(".cajonera-5-old.tmp");
        let new_temp = root.path().join(".cajonera-5-new.tmp");
        fs::write(&old_temp, b"old").unwrap();
        fs::write(&new_temp, b"new").unwrap();

        // First launch: id 5 ran to completion but left a staging file behind.
        {
            let mut journal = Journal::open(&state, OpId(5)).unwrap();
            journal.record(&start(5));
            journal.temp_file(&old_temp);
            journal.record(&JournalRecord::end(&outcome(5)));
        }
        // Second launch: the counter restarted, id 5 is reused and the process dies.
        {
            let mut journal = Journal::open(&state, OpId(5)).unwrap();
            journal.record(&start(5));
            // A record of the new session must never alter the earlier session's temps.
            journal.temp_removed(&old_temp);
            journal.temp_file(&new_temp);
        }

        let recovery = Journal::recover(&state).unwrap();
        assert_eq!(recovery.ops.len(), 2);
        let finished = recovery.ops.iter().find(|op| op.finished).unwrap();
        assert_eq!(finished.leftover_temps, vec![old_temp.clone()]);
        let interrupted: Vec<_> = recovery.interrupted().collect();
        assert_eq!(
            interrupted.len(),
            1,
            "the earlier end must not close the later session"
        );
        assert_eq!(interrupted[0].leftover_temps, vec![new_temp.clone()]);
    }

    #[test]
    fn recovery_tolerates_truncated_lines() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state");
        fs::create_dir_all(state.join("journal")).unwrap();

        let mut text = serde_json::to_string(&start(3)).unwrap();
        text.push('\n');
        text.push_str(&serde_json::to_string(&JournalRecord::end(&outcome(3))).unwrap());
        text.push('\n');
        // Crash while writing the next record: no newline, half a JSON object.
        text.push_str("{\"event\":\"temp_file\",\"path\":\"C:\\\\partial");
        fs::write(state.join("journal/op-3.jsonl"), text).unwrap();

        // The start itself is truncated: the id still comes from the file name.
        fs::write(
            state.join("journal/op-50.jsonl"),
            "{\"event\":\"start\",\"id\":50,\"kind\":\"Co",
        )
        .unwrap();

        let recovery = Journal::recover(&state).unwrap();
        assert!(recovery.ops.is_empty(), "the truncated tail is ignored");
        assert_eq!(recovery.max_op_id, 50);
        assert_eq!(recovery.next_op_id(), 51);
        // The settled file was pruned; the unreadable one is kept for inspection.
        assert!(!state.join("journal/op-3.jsonl").exists());
        assert!(state.join("journal/op-50.jsonl").exists());
    }

    #[test]
    fn recovery_reports_the_highest_operation_id() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state");
        {
            let mut journal = Journal::open(&state, OpId(3)).unwrap();
            journal.record(&start(3)); // interrupted, no end
        }
        {
            let mut journal = Journal::open(&state, OpId(42)).unwrap();
            journal.record(&start(42));
            journal.record(&JournalRecord::end(&outcome(42)));
        }

        let recovery = Journal::recover(&state).unwrap();
        assert_eq!(recovery.max_op_id, 42);
        assert_eq!(recovery.next_op_id(), 43);
        assert_eq!(recovery.interrupted().count(), 1);
        assert!(!state.join("journal/op-42.jsonl").exists());
    }

    #[test]
    fn cleanup_is_safe_and_idempotent() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state");
        let staging = root.path().join(".cajonera-7-a.tmp");
        fs::write(&staging, b"partial copy").unwrap();
        let dir_staging = root.path().join(".cajonera-7-dir.tmp");
        fs::create_dir(&dir_staging).unwrap();
        fs::write(dir_staging.join("file"), b"staged").unwrap();
        let backup = root.path().join(".cajonera-7-b.bak");
        fs::write(&backup, b"old target").unwrap();
        let rename_temp = root.path().join(".cajonera-rename-x.tmp");
        fs::write(&rename_temp, b"only copy").unwrap();
        let user_file = root.path().join("notes.txt");
        fs::write(&user_file, b"mine").unwrap();

        {
            let mut journal = Journal::open(&state, OpId(7)).unwrap();
            journal.record(&start(7));
            journal.temp_file(&staging);
            journal.temp_file(&dir_staging);
            journal.temp_file(&backup);
            // Even if a rename temp is recorded as a temp, the pending rename protects it.
            journal.temp_file(&rename_temp);
            journal.rename_temp(Path::new("case.txt"), &rename_temp, Path::new("CASE.txt"));
            // A user file recorded by mistake must not match the staging pattern.
            journal.temp_file(&user_file);
        }

        let recovery = Journal::recover(&state).unwrap();
        assert_eq!(
            recovery.cleanup_candidates(),
            vec![staging.clone(), dir_staging.clone()]
        );
        assert_eq!(recovery.cleanup_leftovers(), 2);
        assert!(!staging.exists());
        assert!(!dir_staging.exists());
        assert!(backup.exists(), ".bak may hold the only copy of the target");
        assert!(
            rename_temp.exists(),
            "a pending rename temp may be the only copy"
        );
        assert!(user_file.exists(), "unrelated user files are never touched");

        // Idempotent: nothing is left to delete on a second run.
        assert_eq!(recovery.cleanup_leftovers(), 0);
        assert!(recovery.cleanup_candidates().is_empty());
    }

    #[test]
    fn discard_if_settled_keeps_unfinished_and_leftover_journals() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join("state");
        {
            let mut journal = Journal::open(&state, OpId(1)).unwrap();
            journal.record(&start(1));
            journal.record(&JournalRecord::end(&outcome(1)));
        }
        Journal::open(&state, OpId(1))
            .unwrap()
            .discard_if_settled()
            .unwrap();
        assert!(!state.join("journal/op-1.jsonl").exists());

        {
            let mut journal = Journal::open(&state, OpId(2)).unwrap();
            journal.record(&start(2));
        }
        Journal::open(&state, OpId(2))
            .unwrap()
            .discard_if_settled()
            .unwrap();
        assert!(state.join("journal/op-2.jsonl").exists());

        let leftover = root.path().join(".cajonera-3-a.tmp");
        fs::write(&leftover, b"partial").unwrap();
        {
            let mut journal = Journal::open(&state, OpId(3)).unwrap();
            journal.record(&start(3));
            journal.temp_file(&leftover);
            journal.record(&JournalRecord::end(&outcome(3)));
        }
        Journal::open(&state, OpId(3))
            .unwrap()
            .discard_if_settled()
            .unwrap();
        assert!(
            state.join("journal/op-3.jsonl").exists(),
            "a finished op that left a temp behind is still recovery material"
        );
    }

    #[test]
    fn recovery_without_a_journal_directory_is_empty() {
        let root = tempfile::tempdir().unwrap();
        let recovery = Journal::recover(&root.path().join("missing")).unwrap();
        assert!(recovery.is_empty());
        assert_eq!(recovery.max_op_id, 0);
        assert_eq!(recovery.next_op_id(), 1);
    }
}
