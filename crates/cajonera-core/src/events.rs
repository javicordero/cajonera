//! The complete command/event contract between the Rune shell and the core workers.
//!
//! The UI sends Command values; workers answer with UiEvent values tagged with the ids and
//! generations needed to drop stale results.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use crate::clean::{
    CleanItem, CleanMode, CleanScanOutcome, CleanScanProgress, DiskUsageOutcome, DiskUsageProgress,
    DuplicateCheck, DuplicateChoice, DuplicateProgress, DuplicateSet, DuplicateSummary, HeavyItem,
};
use crate::ids::{CleanScanId, Generation, OpId, PaneId, SearchId};
use crate::model::{
    DirStats, EntryExtra, EntryId, EntryKind, FileEntry, MetaState, MimeInfo, SortSpec,
};
use crate::search::{GlobalIndexStatus, GlobalSearchQuery, GlobalSearchResult};
use crate::undo::{UndoDirection, UndoHistory, UndoOutcome, UndoStepId};

/// Typed filesystem error. Clones preserve the kind and message of the underlying IO error.
#[derive(Debug, thiserror::Error)]
pub enum FsError {
    #[error("permission denied: {path}")]
    PermissionDenied { path: PathBuf },
    #[error("not found: {path}")]
    NotFound { path: PathBuf },
    #[error("not a directory: {path}")]
    NotADirectory { path: PathBuf },
    #[error("read-only filesystem: {path}")]
    ReadOnly { path: PathBuf },
    #[error("no space left on device")]
    NoSpace,
    #[error("file is busy or locked: {path}")]
    Busy { path: PathBuf },
    #[error("name too long: {path}")]
    NameTooLong { path: PathBuf },
    /// The user finished the operation while it waited for this device.
    #[error("{device} is not connected: {path}")]
    Disconnected { path: PathBuf, device: String },
    /// An archive needs a password, or the one given did not open it.
    #[error("password required: {path}")]
    PasswordRequired { path: PathBuf },
    /// The place is in a locked Secret Folder, which only encryption writes to.
    #[error("Secret Folders are read-only: {path}")]
    SecretFolder { path: PathBuf },
    #[error("{}", format_io_error(path, source))]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn format_io_error(path: &std::path::Path, source: &std::io::Error) -> String {
    if path.as_os_str().is_empty() {
        format!("I/O error: {source}")
    } else {
        format!("I/O error at {}: {source}", path.display())
    }
}

impl Clone for FsError {
    fn clone(&self) -> Self {
        match self {
            FsError::PermissionDenied { path } => FsError::PermissionDenied { path: path.clone() },
            FsError::NotFound { path } => FsError::NotFound { path: path.clone() },
            FsError::NotADirectory { path } => FsError::NotADirectory { path: path.clone() },
            FsError::ReadOnly { path } => FsError::ReadOnly { path: path.clone() },
            FsError::NoSpace => FsError::NoSpace,
            FsError::Busy { path } => FsError::Busy { path: path.clone() },
            FsError::NameTooLong { path } => FsError::NameTooLong { path: path.clone() },
            FsError::Disconnected { path, device } => FsError::Disconnected {
                path: path.clone(),
                device: device.clone(),
            },
            FsError::PasswordRequired { path } => FsError::PasswordRequired { path: path.clone() },
            FsError::SecretFolder { path } => FsError::SecretFolder { path: path.clone() },
            FsError::Io { path, source } => FsError::Io {
                path: path.clone(),
                source: std::io::Error::new(source.kind(), source.to_string()),
            },
        }
    }
}

/// One filesystem change reported by the watcher.
#[derive(Clone, Debug)]
pub enum FsEvent {
    Created(PathBuf),
    Removed(PathBuf),
    Modified(PathBuf),
    Renamed {
        from: PathBuf,
        to: PathBuf,
    },
    /// The watcher lost events: the directory must be listed again.
    Overflow,
    Rescan,
}

/// Metadata filled in after the initial listing.
#[derive(Clone, Debug)]
pub struct MetaUpdate {
    pub readonly: bool,
    pub id: EntryId,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub mime: Option<MimeInfo>,
    pub icon: Option<crate::model::SharedStr>,
    pub meta: MetaState,
    pub extra: Option<Box<EntryExtra>>,
}

#[derive(Clone, Debug)]
pub enum Destination {
    IntoDir(PathBuf),
    Replace(PathBuf),
    /// Explicit per-source target paths (1-to-1 with `FsOpRequest::sources`), used by batch rename.
    Targets(Vec<PathBuf>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpKind {
    Copy,
    Move,
    Duplicate,
    Trash,
    Delete,
    RestoreTrash,
    Rename,
    CreateDir,
    CreateFile,
    ExtractArchive,
    CompressArchive,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictPolicy {
    Ask,
    Overwrite,
    Skip,
    Rename,
    KeepBoth,
    Merge,
    /// Overwrite only when the source is newer than the destination; merge folders file by file.
    NewerOnly,
    /// Move/rename the existing destination to `name (2).ext` so the source takes its place.
    RenameExisting,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictDecision {
    Overwrite,
    Skip,
    Rename,
    KeepBoth,
    Merge,
    /// Overwrite only when the source is newer than the destination; merge folders file by file.
    NewerOnly,
    /// Move/rename the existing destination to `name (2).ext` so the source takes its place.
    RenameExisting,
    Cancel,
}

/// Relative modification time of source vs destination in a conflict.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictAge {
    SourceNewer,
    SourceOlder,
    SameTime,
    Unknown,
}

/// Decision for a grouped pre-scan conflict batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConflictBatchDecision {
    /// Apply one decision to every conflict in the operation.
    ApplyAll(ConflictDecision),
    /// Ask the user one conflict at a time as they are encountered.
    ReviewOneByOne,
    /// Cancel the operation before transferring any files.
    Cancel,
}

#[derive(Clone, Copy, Debug)]
pub struct OpOptions {
    pub conflict: ConflictPolicy,
    /// Mode, mtime and xattrs where permitted.
    pub preserve_metadata: bool,
    /// False by default: symlinks are copied as symlinks.
    pub follow_symlinks: bool,
    /// Flush, re-read from disk and compare SHA-256 hashes after copying each file.
    pub verify_after_copy: bool,
    /// Resume a move across devices whose copies are already at the target: only what is
    /// left of each source is pending.
    pub finish_move: bool,
}

impl Default for OpOptions {
    fn default() -> Self {
        Self {
            conflict: ConflictPolicy::Ask,
            preserve_metadata: true,
            follow_symlinks: false,
            verify_after_copy: false,
            finish_move: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct FsOpRequest {
    pub sources: Vec<PathBuf>,
    pub destination: Destination,
    pub kind: OpKind,
    pub options: OpOptions,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpPhase {
    Planning,
    Running,
    Finalizing,
    Done,
}

#[derive(Clone, Debug)]
pub struct OpProgress {
    pub id: OpId,
    pub phase: OpPhase,
    pub files_done: u64,
    pub files_total: Option<u64>,
    pub bytes_done: u64,
    pub bytes_total: Option<u64>,
    pub current: PathBuf,
    pub errors: u32,
    /// Only measured while something is copied, extracted or compressed.
    pub pace: Pace,
}

/// How a transfer goes, already smoothed and rounded for the screen.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub struct Pace {
    /// `None` while nothing is being copied, as in a verification or a wait.
    pub bytes_per_second: Option<u64>,
    /// Entry rate for deletion, trash and restore. Zero means less than one per second.
    pub files_per_second: Option<u64>,
    /// `None` until the estimate is stable, and when the total is unknown. Five seconds
    /// stands for "a few".
    pub remaining: Option<Duration>,
}

#[derive(Clone, Debug, Default)]
pub struct ConflictMetadata {
    pub source_kind: Option<EntryKind>,
    pub source_size: Option<u64>,
    pub source_modified: Option<SystemTime>,
    pub destination_kind: Option<EntryKind>,
    pub destination_size: Option<u64>,
    pub destination_modified: Option<SystemTime>,
}

impl ConflictMetadata {
    /// Compare source and destination modification timestamps.
    pub fn age_comparison(&self) -> ConflictAge {
        match (self.source_modified, self.destination_modified) {
            (Some(src), Some(dst)) => match src.cmp(&dst) {
                std::cmp::Ordering::Greater => ConflictAge::SourceNewer,
                std::cmp::Ordering::Less => ConflictAge::SourceOlder,
                std::cmp::Ordering::Equal => ConflictAge::SameTime,
            },
            _ => ConflictAge::Unknown,
        }
    }
}

#[derive(Clone, Debug)]
pub struct OpConflict {
    pub id: OpId,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub kind: EntryKind,
    pub metadata: ConflictMetadata,
}

/// An operation stopped because a disk or a share went away. It goes on by itself when the
/// same one is back; meanwhile the operations behind it run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OpWaiting {
    pub id: OpId,
    /// Name of the disk or share.
    pub device: String,
    /// Drive root, share root or mount point it had.
    pub root: PathBuf,
    /// Something else is mounted in its place.
    pub another: bool,
}

/// Conflicts discovered during pre-scan before starting a copy or move.
#[derive(Clone, Debug)]
pub struct OpConflictBatch {
    pub id: OpId,
    pub kind: OpKind,
    pub conflicts: Vec<OpConflict>,
    /// True when the pre-scan hit its entry cap and additional conflicts may exist.
    pub truncated: bool,
}

#[derive(Clone, Debug)]
pub struct OpError {
    pub path: PathBuf,
    pub error: FsError,
    /// The step of a copy, move or rename that failed, so a retry repeats only that one.
    /// `None` when the operation stopped before its first step, and for other kinds.
    pub step: Option<FailedStep>,
}

impl OpError {
    pub fn new(path: PathBuf, error: FsError) -> Self {
        Self {
            path,
            error,
            step: None,
        }
    }
}

/// One failed step, with the final target name and what was already decided about it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct FailedStep {
    pub source: PathBuf,
    pub target: PathBuf,
    pub action: StepAction,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum StepAction {
    /// The target was free.
    Create,
    /// The user or the policy accepted replacing the target.
    Replace,
    /// The target folder exists and receives the contents.
    Merge,
    /// The operation created the target folder but could not read what goes inside.
    Fill,
    /// A move across devices left a complete, verified copy; only the source remains.
    RemoveSource,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpStatus {
    Completed,
    Cancelled,
    Failed,
}

#[derive(Clone, Debug)]
pub struct OpOutcome {
    pub id: OpId,
    pub status: OpStatus,
    pub files_done: u64,
    pub bytes_done: u64,
    pub errors: Vec<OpError>,
    pub elapsed: Duration,
}

#[derive(Clone, Debug)]
pub struct SearchQuery {
    pub text: String,
    pub smart_case: bool,
    pub respect_gitignore: bool,
    pub max_results: usize,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            smart_case: true,
            respect_gitignore: false,
            max_results: 10_000,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub hidden: bool,
    pub metadata: Option<MetaUpdate>,
    pub path: PathBuf,
    pub name: OsString,
    pub kind: EntryKind,
    /// Matcher score; higher is better.
    pub score: u32,
}

#[derive(Clone, Debug)]
pub enum SearchOutcome {
    Completed { errors: u32, capped: bool },
    Cancelled,
    Failed(FsError),
}

/// Opaque thumbnail cache key: identity + mtime + size + class + codec version, hashed.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct ThumbKey(pub u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ThumbClass {
    Px128,
    Px256,
    Px512,
}

impl ThumbClass {
    pub const fn long_edge(self) -> u32 {
        match self {
            ThumbClass::Px128 => 128,
            ThumbClass::Px256 => 256,
            ThumbClass::Px512 => 512,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    pub id: String,
    pub label: String,
    pub mount_point: PathBuf,
    pub fs_type: Option<String>,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    pub removable: bool,
    /// Filesystem UUID when the platform reports one (Linux `/dev/disk/by-uuid`).
    pub uuid: Option<String>,
    /// Backing device path (`/dev/...`) when the mount comes from one, or the share
    /// (`\\server\share`) a Windows drive letter is mapped to.
    pub source: Option<PathBuf>,
    /// Optional disk SMART health and temperature (Linux via udisks2).
    pub health: Option<crate::mounts::smart::DiskHealth>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub level: ToastLevel,
    pub message: String,
}

/// An application chosen in a Secret Folder's Open With chooser.
/// Carries only public identifiers (desktop id + MIME essence);
/// never paths to key material or passphrases.
#[derive(Clone, Debug)]
pub struct SecretAppChoice {
    pub desktop_id: String,
    pub mime: String,
    /// Also record it as the MIME type's default (mimeapps.list).
    pub set_default: bool,
}

/// A Secret Folder passphrase in transit. The `Debug` output is
/// redacted so the secret can never leak into logs or diagnostics
/// through the derived `Debug` on [`Command`], and the buffer is
/// zeroized when dropped.
#[derive(Clone)]
pub struct SecretPassword(pub String);

impl Drop for SecretPassword {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.0.zeroize();
    }
}

impl std::fmt::Debug for SecretPassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretPassword([REDACTED])")
    }
}

/// UI to core: every request is tagged so late results can be recognised and dropped.
#[derive(Clone, Debug)]
pub enum Command {
    ListDir {
        pane: PaneId,
        path: PathBuf,
        generation: Generation,
    },
    /// List a read-only directory inside an archive file (`inner` empty = archive root).
    ListArchive {
        pane: PaneId,
        archive: PathBuf,
        inner: PathBuf,
        generation: Generation,
    },
    /// List one original-name directory of a decrypted Secret Folder
    /// (`inner` empty = vault root). Requires a session for `pane`.
    ListSecret {
        pane: PaneId,
        root: PathBuf,
        inner: PathBuf,
        generation: Generation,
    },
    /// Unlock the Secret Folder at `root` into `pane`'s own session
    /// and confirm against the metadata database that it is a vault.
    SecretUnlock {
        pane: PaneId,
        root: PathBuf,
        password: SecretPassword,
    },
    /// End `pane`'s Secret Folder session and delete its cache.
    SecretLock {
        pane: PaneId,
    },
    /// First-time Cajonera encryption setup at the default key path.
    SecretSetup {
        password: SecretPassword,
    },
    /// Decrypt one vault file into the pane session's protected cache
    /// (integrity-verified) and, unless `preview`, open it externally:
    /// with the desktop default app, or with `app` when a specific
    /// application was chosen (Open With). The encrypted source path
    /// is never handed to an external application.
    SecretOpenEntry {
        pane: PaneId,
        root: PathBuf,
        original: PathBuf,
        preview: bool,
        app: Option<SecretAppChoice>,
        config_home: Option<PathBuf>,
    },
    /// Permanently encrypt `path` in place under a fresh unlock.
    SecretEncrypt {
        op: OpId,
        path: PathBuf,
        password: SecretPassword,
    },
    /// Recursive original-name search inside an unlocked Secret
    /// Folder (results carry synthetic vault paths, never disk paths
    /// of plaintext, and never enter the global index).
    SecretSearch {
        id: SearchId,
        pane: PaneId,
        root: PathBuf,
        query: String,
        generation: Generation,
    },
    /// Permanently decrypt `path`; live sessions on the vault lock first.
    SecretDecrypt {
        op: OpId,
        path: PathBuf,
        password: SecretPassword,
    },
    /// Watch (or stop watching, with an empty `path`) the directory a pane shows.
    /// Does not cancel or release an active listing.
    WatchDir {
        pane: PaneId,
        path: PathBuf,
    },
    /// Stop watching a pane, cancel any in-flight listing, and free its listing buffer.
    ReleasePane {
        pane: PaneId,
    },
    SortDir {
        pane: PaneId,
        generation: Generation,
        sort: SortSpec,
    },
    FsOp {
        id: OpId,
        request: FsOpRequest,
    },
    /// Save PNG bytes read from the clipboard into `directory` under a collision-free name
    /// (`<stem>.png`, `<stem>-2.png`, ...). Runs on the operations worker and records an
    /// undoable `CreateFile` step.
    SaveClipboardImage {
        id: OpId,
        directory: PathBuf,
        stem: String,
        png: Vec<u8>,
    },
    /// Retry failed permission-denied items through `pkexec` on Linux.
    AdminFsOp {
        id: OpId,
        request: crate::fsops::admin::AdminRequest,
    },
    /// Safely extract an archive (with zip-slip protection, conflicts, progress and cancel).
    ExtractArchive {
        id: OpId,
        request: crate::archive::ExtractRequest,
    },
    /// Compress files/folders into an archive with progress and cancel.
    CompressArchive {
        id: OpId,
        request: crate::archive::CompressRequest,
    },
    /// Extract a single file from an archive into the managed cache and open it with the OS default app.
    OpenArchiveEntry {
        archive: PathBuf,
        inner: PathBuf,
    },
    /// Undo or redo `step`, only if it is still the next one of its list. Runs in the
    /// operations queue under its own id and answers with UndoFinished.
    Undo {
        id: OpId,
        direction: UndoDirection,
        step: UndoStepId,
    },
    /// Drop one step from the undo history without touching any file.
    ForgetUndo {
        step: UndoStepId,
    },
    /// Open a file with the desktop default application. A link or shortcut to a folder
    /// answers with [`UiEvent::OpenFolder`] for `pane` instead, so it never ends in the
    /// system's file manager. The core runs it on a thread of its own: on Linux it does
    /// D-Bus round trips and spawns a child, which must never block the UI thread.
    OpenPath {
        pane: PaneId,
        path: PathBuf,
        /// Open only what leads to a folder, and launch nothing.
        folders_only: bool,
    },
    /// Reveal an absolute path in Finder, or show the system Trash.
    #[cfg(target_os = "macos")]
    Finder {
        reveal: Option<PathBuf>,
    },
    /// Open System Settings directly at Privacy & Security -> Full Disk Access.
    #[cfg(target_os = "macos")]
    OpenFullDiskAccessSettings,
    /// Register an operation's destination roots with the watcher so the events the
    /// operation itself causes are not re-listed. Sent again while the operation
    /// runs to refresh the suppression window.
    RegisterOpRoots {
        id: OpId,
        roots: Vec<PathBuf>,
    },
    /// Stop suppressing the operation's own events (one reconciling rescan follows
    /// when anything was suppressed).
    UnregisterOpRoots {
        id: OpId,
    },
    ResolveConflict {
        id: OpId,
        decision: ConflictDecision,
        apply_to_all: bool,
    },
    ResolveConflictBatch {
        id: OpId,
        decision: ConflictBatchDecision,
    },
    /// Answer a password prompt. `password` is `None` when the user cancelled.
    ResolveArchivePassword {
        wait: u64,
        password: Option<crate::archive::password::ArchivePassword>,
    },
    CancelOp {
        id: OpId,
    },
    /// Finish an operation that waits for a device instead of waiting any longer. What is
    /// pending is reported as failed, so it can be retried.
    FinishWaitingOp {
        id: OpId,
    },
    Search {
        id: SearchId,
        root: PathBuf,
        query: SearchQuery,
        generation: Generation,
    },
    CancelSearch {
        id: SearchId,
    },
    /// Ensure the PC-wide filename index is built (or rebuild it when `force_rebuild` is true).
    EnsureGlobalIndex {
        force_rebuild: bool,
    },
    /// Query the PC-wide filename index (latest generation wins).
    GlobalSearch {
        generation: Generation,
        query: GlobalSearchQuery,
    },
    /// Cancel any in-flight global search query (leaves background indexing warm).
    CancelGlobalSearch,
    /// Close Quick Open and release the index once a disk snapshot is available.
    CloseGlobalSearch,
    StartCleanScan {
        id: CleanScanId,
        generation: Generation,
    },
    CancelCleanScan {
        id: CleanScanId,
    },
    StartHeavyScan {
        id: CleanScanId,
        generation: Generation,
    },
    CancelHeavyScan {
        id: CleanScanId,
    },
    /// Look for files with identical content under `root`.
    StartDuplicateScan {
        id: CleanScanId,
        generation: Generation,
        root: PathBuf,
    },
    /// Read the chosen copies and one remaining copy per set again. The answer carries the
    /// Trash request; nothing is moved here.
    CheckDuplicates {
        id: CleanScanId,
        generation: Generation,
        choices: Vec<DuplicateChoice>,
    },
    /// Stop a duplicate search or check.
    CancelDuplicates {
        id: CleanScanId,
    },
    /// Recursively scan disk usage under `root` for the Disk Usage Map view.
    StartDiskUsageScan {
        id: CleanScanId,
        generation: Generation,
        root: PathBuf,
    },
    /// Stop an in-flight disk usage scan.
    CancelDiskUsageScan {
        id: CleanScanId,
    },
    /// Clean the contents of the selected cache/temp directories through `fsops`,
    /// collecting children off the UI thread with progress and cancellation.
    CleanTargets {
        id: OpId,
        targets: Vec<PathBuf>,
        mode: CleanMode,
    },
    Thumb {
        key: ThumbKey,
        source: PathBuf,
        class: ThumbClass,
        generation: Generation,
    },
    /// Thumbnail by path: the core stats the source off the UI thread and derives the
    /// cache key, so the UI never touches the filesystem.
    ThumbPath {
        source: PathBuf,
        class: ThumbClass,
        generation: Generation,
    },
    /// Cancel every queued thumbnail request older than `generation` (scroll jump,
    /// directory change or icon-size change).
    CancelThumbsBefore {
        generation: Generation,
    },
    RefreshVolumes,
    /// The window became visible or hidden; the watcher pauses its polling fallback
    /// while hidden and revalidates with one rescan when shown again.
    SetVisible {
        visible: bool,
    },
    /// Global hidden-files option for new listings.
    SetShowHidden {
        show_hidden: bool,
    },
    Shutdown,
}

/// Core to UI: owned results tagged with the ids and generations that produced them.
#[derive(Clone, Debug)]
pub enum UiEvent {
    ListingBatch {
        pane: PaneId,
        generation: Generation,
        entries: Vec<FileEntry>,
    },
    MetadataBatch {
        pane: PaneId,
        generation: Generation,
        updates: Vec<MetaUpdate>,
    },
    Sorted {
        pane: PaneId,
        generation: Generation,
        order: Vec<EntryId>,
    },
    ListingDone {
        pane: PaneId,
        generation: Generation,
        stats: DirStats,
    },
    ListingFailed {
        pane: PaneId,
        generation: Generation,
        error: FsError,
    },
    DirChanged {
        pane: PaneId,
        path: PathBuf,
        event: FsEvent,
    },
    /// What a [`Command::OpenPath`] asked for leads to this folder.
    OpenFolder {
        pane: PaneId,
        path: PathBuf,
    },
    OpProgress(OpProgress),
    OpConflict(OpConflict),
    OpConflictBatch(OpConflictBatch),
    /// An archive needs a password. The worker waits until [`Command::ResolveArchivePassword`].
    ArchivePassword(crate::archive::password::PasswordAsk),
    /// Nobody waits for the password of this prompt any longer.
    ArchivePasswordClosed {
        wait: u64,
    },
    /// An operation waits for a device, or what is in its place changed.
    OpWaiting(OpWaiting),
    /// It stopped waiting and goes on.
    OpResumed(OpId),
    OpFinished(OpOutcome),
    /// A pane's Secret Folder unlock succeeded; its session is live.
    SecretUnlocked {
        pane: PaneId,
    },
    /// Unlock failed (wrong passphrase or not a vault).
    SecretUnlockFailed {
        pane: PaneId,
        message: String,
    },
    /// A pane's Secret Folder session ended (lock, close, decrypt).
    SecretLocked {
        pane: PaneId,
        root: PathBuf,
    },
    /// First-time setup finished. `ok` distinguishes success text.
    SecretSetupDone {
        ok: bool,
        message: String,
    },
    /// A vault file was decrypted into the protected cache.
    SecretEntryReady {
        pane: PaneId,
        path: PathBuf,
        original: PathBuf,
        preview: bool,
    },
    /// Cache decryption or external opening failed.
    SecretEntryFailed {
        pane: PaneId,
        message: String,
    },
    /// Progress of a Secret Folder encrypt/decrypt operation.
    SecretOpProgress {
        op: OpId,
        current: u64,
        total: u64,
        path: PathBuf,
    },
    /// A vault was permanently decrypted; panes locked for it should
    /// refresh as ordinary folders.
    SecretVaultDecrypted {
        root: PathBuf,
    },
    /// A Secret Folder encrypt/decrypt operation ended. Partial
    /// success is reported as failure with the failed-file count.
    SecretOpFinished {
        op: OpId,
        path: PathBuf,
        encrypt: bool,
        success: bool,
        message: String,
    },
    /// A clipboard image (or similar generated file) was saved at `path` by operation `id`.
    /// Sent immediately before [`Self::OpFinished`].
    ClipboardImageSaved {
        id: OpId,
        path: PathBuf,
    },
    /// Result of a punctual elevated retry via `pkexec`.
    AdminOpFinished {
        id: OpId,
        result: Result<crate::fsops::admin::AdminResponse, crate::fsops::admin::AdminInvokeError>,
    },
    /// Folders an operation, an undo or a redo renamed or moved, as `(from, to)`. Sent
    /// before the event that ends it.
    FoldersMoved(Vec<(PathBuf, PathBuf)>),
    /// The same for files and links.
    FilesMoved(Vec<(PathBuf, PathBuf)>),
    /// The undo history changed. Sent before the OpFinished or UndoFinished that caused it.
    UndoHistory(UndoHistory),
    /// Ends a Command::Undo, instead of OpFinished.
    UndoFinished(UndoOutcome),
    ThumbReady {
        generation: Generation,
        key: ThumbKey,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        size: u32,
    },
    SearchBatch {
        id: SearchId,
        generation: Generation,
        hits: Vec<SearchHit>,
    },
    SearchDone {
        id: SearchId,
        generation: Generation,
        outcome: SearchOutcome,
    },
    GlobalIndexProgress(GlobalIndexStatus),
    GlobalSearchResults {
        generation: Generation,
        result: GlobalSearchResult,
    },
    CleanScanProgress {
        id: CleanScanId,
        generation: Generation,
        progress: CleanScanProgress,
    },
    CleanScanItem {
        id: CleanScanId,
        generation: Generation,
        item: CleanItem,
    },
    CleanScanDone {
        id: CleanScanId,
        generation: Generation,
        outcome: CleanScanOutcome,
    },
    HeavyScanItem {
        id: CleanScanId,
        generation: Generation,
        item: HeavyItem,
    },
    HeavyScanDone {
        id: CleanScanId,
        generation: Generation,
        outcome: CleanScanOutcome,
    },
    DuplicateProgress {
        id: CleanScanId,
        generation: Generation,
        progress: DuplicateProgress,
    },
    DuplicateSetFound {
        id: CleanScanId,
        generation: Generation,
        set: DuplicateSet,
    },
    DuplicateScanDone {
        id: CleanScanId,
        generation: Generation,
        summary: DuplicateSummary,
    },
    DuplicatesChecked {
        id: CleanScanId,
        generation: Generation,
        check: DuplicateCheck,
    },
    DiskUsageProgress {
        id: CleanScanId,
        generation: Generation,
        progress: DiskUsageProgress,
    },
    DiskUsageDone {
        id: CleanScanId,
        generation: Generation,
        outcome: DiskUsageOutcome,
    },
    VolumesChanged(Vec<Volume>),
    Toast(Toast),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fs_error_io_display_includes_source() {
        let with_path = FsError::Io {
            path: PathBuf::from("/tmp/data"),
            source: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "a folder cannot be copied or moved into itself",
            ),
        };
        assert_eq!(
            with_path.to_string(),
            "I/O error at /tmp/data: a folder cannot be copied or moved into itself"
        );
        assert_eq!(with_path.clone().to_string(), with_path.to_string());

        let without_path = FsError::Io {
            path: PathBuf::new(),
            source: std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "restore from trash is not available",
            ),
        };
        assert_eq!(
            without_path.to_string(),
            "I/O error: restore from trash is not available"
        );
    }
}
