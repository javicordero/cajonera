//! Punctual administrator retry via `pkexec` on Linux.
//!
//! Cajonera never elevates its UI process or stores credentials. When a file operation
//! fails with `EACCES` / `EPERM` on Linux and `pkexec` is on `PATH`, the UI can offer to
//! retry only the failed items through a minimal, strictly validated helper mode of the
//! Cajonera binary (`pkexec <cajonera> --cajonera-admin-helper`).
//!
//! The helper receives a single JSON [`AdminRequest`] on stdin (no shell, no user paths
//! in argv), validates every operation and path, runs each atomic operation using the
//! core `fsops` engine (never following symlinks), and writes a structured
//! [`AdminResponse`] to stdout.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::events::{
    ConflictDecision, ConflictPolicy, Destination, FailedStep, FsError, FsOpRequest, OpConflict,
    OpError, OpKind, OpOptions, OpOutcome, OpProgress, OpStatus, StepAction,
};
use crate::ids::{CancelToken, OpId};
use crate::model::EntryKind;

use super::copy::copy_dir_metadata;
use super::{
    ConflictAnswer, ConflictResolver, OpContext, ProgressSink, kind_of_path, map_io,
    move_op::verify_copy, normalize_decision, run,
};

/// Internal CLI flag recognised by `main` before Rune or logging starts.
pub const HELPER_FLAG: &str = "--cajonera-admin-helper";
/// Wire protocol version between Cajonera and the elevated helper.
pub const PROTOCOL_VERSION: u32 = 1;
/// Hard cap on the number of atomic operations in one elevated batch.
pub const MAX_ITEMS: usize = 10_000;
/// Hard cap on stdin/stdout JSON payload size (32 MiB, enough for `MAX_ITEMS` long paths).
pub const MAX_PAYLOAD_BYTES: usize = 32 * 1024 * 1024;
/// More groups than this are not worth separate operations: only the elevated retry, which
/// takes any mix of steps in one batch, is offered.
const MAX_RETRY_GROUPS: usize = 32;
/// `pkexec` exit code when the user dismisses/cancels the polkit authentication dialog.
pub const PKEXEC_EXIT_CANCELLED: i32 = 126;
/// `pkexec` exit code when authorization fails or the target cannot be executed.
pub const PKEXEC_EXIT_NOT_AUTHORIZED: i32 = 127;

/// Batch of explicit, validated atomic filesystem operations sent to the elevated helper.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdminRequest {
    pub version: u32,
    pub items: Vec<AdminOp>,
}

/// What to do with a target that already exists. The helper cannot ask anyone: it only
/// replaces or merges what the user had already accepted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Existing {
    /// Leave it alone and report the item as failed.
    #[default]
    Keep,
    Replace,
    Merge,
    /// Merge into a folder the denied copy had just created, which then takes the
    /// permissions of its source.
    Fill,
}

impl From<StepAction> for Existing {
    fn from(action: StepAction) -> Self {
        match action {
            StepAction::Create | StepAction::RemoveSource => Self::Keep,
            StepAction::Replace => Self::Replace,
            StepAction::Merge => Self::Merge,
            StepAction::Fill => Self::Fill,
        }
    }
}

/// Paths on the wire: text when they are UTF-8, raw bytes for any other Unix name.
mod wire_path {
    use std::borrow::Cow;
    use std::path::{Path, PathBuf};

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Wire<'a> {
        Text(Cow<'a, str>),
        Bytes(Cow<'a, [u8]>),
    }

    pub fn serialize<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
        if let Some(text) = path.to_str() {
            return Wire::Text(text.into()).serialize(serializer);
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            Wire::Bytes(path.as_os_str().as_bytes().into()).serialize(serializer)
        }
        #[cfg(not(unix))]
        Err(serde::ser::Error::custom("path is not valid Unicode"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PathBuf, D::Error> {
        match Wire::deserialize(deserializer)? {
            Wire::Text(text) => Ok(PathBuf::from(text.into_owned())),
            #[cfg(unix)]
            Wire::Bytes(bytes) => {
                use std::os::unix::ffi::OsStringExt;
                Ok(std::ffi::OsString::from_vec(bytes.into_owned()).into())
            }
            #[cfg(not(unix))]
            Wire::Bytes(_) => Err(serde::de::Error::custom("path is not valid Unicode")),
        }
    }
}

/// One rename of a batch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenamePair {
    #[serde(with = "wire_path")]
    pub source: PathBuf,
    #[serde(with = "wire_path")]
    pub destination: PathBuf,
}

/// One atomic filesystem operation executed by the elevated helper without a shell.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum AdminOp {
    Copy {
        #[serde(with = "wire_path")]
        source: PathBuf,
        #[serde(with = "wire_path")]
        destination: PathBuf,
        existing: Existing,
        preserve_metadata: bool,
    },
    Move {
        #[serde(with = "wire_path")]
        source: PathBuf,
        #[serde(with = "wire_path")]
        destination: PathBuf,
        existing: Existing,
        preserve_metadata: bool,
    },
    /// Finish a move across devices whose copy is already in place: delete the source,
    /// but only while everything left in it still matches that copy.
    RemoveMoved {
        #[serde(with = "wire_path")]
        source: PathBuf,
        #[serde(with = "wire_path")]
        destination: PathBuf,
        preserve_metadata: bool,
    },
    Delete {
        #[serde(with = "wire_path")]
        path: PathBuf,
    },
    Rename {
        #[serde(with = "wire_path")]
        source: PathBuf,
        #[serde(with = "wire_path")]
        destination: PathBuf,
        existing: Existing,
    },
    /// Rename every entry or none, swaps and chains included.
    RenameBatch { pairs: Vec<RenamePair> },
    CreateDir {
        #[serde(with = "wire_path")]
        path: PathBuf,
    },
    CreateFile {
        #[serde(with = "wire_path")]
        path: PathBuf,
    },
    SetPermissions {
        #[serde(with = "wire_path")]
        path: PathBuf,
        mode: u32,
    },
}

impl AdminOp {
    /// Primary path reported for this operation in summaries and error items.
    pub fn primary_path(&self) -> &Path {
        match self {
            AdminOp::Copy { source, .. }
            | AdminOp::Move { source, .. }
            | AdminOp::RemoveMoved { source, .. }
            | AdminOp::Rename { source, .. } => source,
            AdminOp::Delete { path }
            | AdminOp::CreateDir { path }
            | AdminOp::CreateFile { path }
            | AdminOp::SetPermissions { path, .. } => path,
            AdminOp::RenameBatch { pairs } => pairs
                .first()
                .map_or(Path::new(""), |pair| pair.source.as_path()),
        }
    }

    /// Every entry this operation can add, remove or change.
    pub fn paths(&self) -> Vec<&Path> {
        match self {
            AdminOp::Copy {
                source,
                destination,
                ..
            }
            | AdminOp::Move {
                source,
                destination,
                ..
            }
            | AdminOp::RemoveMoved {
                source,
                destination,
                ..
            }
            | AdminOp::Rename {
                source,
                destination,
                ..
            } => vec![source, destination],
            AdminOp::RenameBatch { pairs } => pairs
                .iter()
                .flat_map(|pair| [pair.source.as_path(), pair.destination.as_path()])
                .collect(),
            AdminOp::Delete { .. }
            | AdminOp::CreateDir { .. }
            | AdminOp::CreateFile { .. }
            | AdminOp::SetPermissions { .. } => vec![self.primary_path()],
        }
    }

    /// Entries the user asked for with this operation.
    fn entries(&self) -> usize {
        match self {
            AdminOp::RenameBatch { pairs } => pairs.len(),
            _ => 1,
        }
    }

    /// Directories whose listings/thumbnails should be refreshed after this operation.
    pub fn affected_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        let mut push_parent = |path: &Path| {
            if let Some(parent) = path.parent()
                && !roots.iter().any(|existing| existing == parent)
            {
                roots.push(parent.to_path_buf());
            }
        };
        match self {
            AdminOp::Copy {
                source,
                destination,
                ..
            }
            | AdminOp::Move {
                source,
                destination,
                ..
            }
            | AdminOp::RemoveMoved {
                source,
                destination,
                ..
            }
            | AdminOp::Rename {
                source,
                destination,
                ..
            } => {
                push_parent(source);
                push_parent(destination);
            }
            AdminOp::Delete { path }
            | AdminOp::CreateDir { path }
            | AdminOp::CreateFile { path }
            | AdminOp::SetPermissions { path, .. } => {
                push_parent(path);
            }
            AdminOp::RenameBatch { pairs } => {
                for pair in pairs {
                    push_parent(&pair.source);
                    push_parent(&pair.destination);
                }
            }
        }
        roots
    }
}

/// Structured error category returned per item by the elevated helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdminErrorKind {
    PermissionDenied,
    NotFound,
    AlreadyExists,
    NotADirectory,
    ReadOnly,
    NoSpace,
    Busy,
    NameTooLong,
    InvalidInput,
    Unsupported,
    Other,
}

impl AdminErrorKind {
    fn from_fs_error(error: &FsError) -> Self {
        match error {
            FsError::PermissionDenied { .. } => Self::PermissionDenied,
            FsError::NotFound { .. } => Self::NotFound,
            FsError::NotADirectory { .. } => Self::NotADirectory,
            FsError::ReadOnly { .. } => Self::ReadOnly,
            FsError::NoSpace => Self::NoSpace,
            FsError::Busy { .. } => Self::Busy,
            FsError::NameTooLong { .. } => Self::NameTooLong,
            FsError::Disconnected { .. }
            | FsError::PasswordRequired { .. }
            | FsError::SecretFolder { .. } => Self::Other,
            FsError::Io { source, .. } => Self::from_io_error(source),
        }
    }

    fn from_io_error(error: &io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            io::ErrorKind::NotFound => Self::NotFound,
            io::ErrorKind::AlreadyExists => Self::AlreadyExists,
            io::ErrorKind::NotADirectory => Self::NotADirectory,
            io::ErrorKind::ReadOnlyFilesystem => Self::ReadOnly,
            io::ErrorKind::StorageFull => Self::NoSpace,
            io::ErrorKind::ResourceBusy | io::ErrorKind::ExecutableFileBusy => Self::Busy,
            io::ErrorKind::InvalidInput => Self::InvalidInput,
            io::ErrorKind::Unsupported => Self::Unsupported,
            _ => Self::Other,
        }
    }

    /// Reconstruct a typed [`FsError`] from the structured helper result.
    pub fn into_fs_error(self, path: PathBuf, message: Option<String>) -> FsError {
        match self {
            Self::PermissionDenied => FsError::PermissionDenied { path },
            Self::NotFound => FsError::NotFound { path },
            Self::NotADirectory => FsError::NotADirectory { path },
            Self::ReadOnly => FsError::ReadOnly { path },
            Self::NoSpace => FsError::NoSpace,
            Self::Busy => FsError::Busy { path },
            Self::NameTooLong => FsError::NameTooLong { path },
            Self::AlreadyExists => FsError::Io {
                path,
                source: io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    message.unwrap_or_else(|| "already exists".to_owned()),
                ),
            },
            Self::InvalidInput => FsError::Io {
                path,
                source: io::Error::new(
                    io::ErrorKind::InvalidInput,
                    message.unwrap_or_else(|| "invalid input".to_owned()),
                ),
            },
            Self::Unsupported => FsError::Io {
                path,
                source: io::Error::new(
                    io::ErrorKind::Unsupported,
                    message.unwrap_or_else(|| "unsupported".to_owned()),
                ),
            },
            Self::Other => FsError::Io {
                path,
                source: io::Error::other(message.unwrap_or_else(|| "operation failed".to_owned())),
            },
        }
    }
}

/// Per-item execution result returned by the elevated helper.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminItemResult {
    pub index: usize,
    #[serde(with = "wire_path")]
    pub path: PathBuf,
    pub ok: bool,
    /// Requested entries this operation covers.
    pub entries: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_kind: Option<AdminErrorKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

/// Structured response written by the elevated helper to stdout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminResponse {
    pub version: u32,
    pub results: Vec<AdminItemResult>,
}

/// Validation or framing error in the admin helper protocol.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AdminProtocolError {
    #[error("unsupported protocol version {0}")]
    UnsupportedVersion(u32),
    #[error("admin request contains no items")]
    EmptyRequest,
    #[error("admin request exceeds maximum of {MAX_ITEMS} items ({0})")]
    TooManyItems(usize),
    #[error("payload exceeds maximum size of {MAX_PAYLOAD_BYTES} bytes")]
    PayloadTooLarge,
    #[error("item {index}: {reason}")]
    InvalidItem { index: usize, reason: String },
    #[error("malformed JSON payload: {0}")]
    MalformedJson(String),
}

/// Failure when invoking `pkexec` or decoding its response.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AdminInvokeError {
    #[error("administrator retry via pkexec is only supported on Linux")]
    UnsupportedPlatform,
    #[error("pkexec is not available in PATH")]
    PkexecUnavailable,
    #[error("administrator authentication was cancelled")]
    Cancelled,
    #[error("administrator authentication failed: {detail}")]
    NotAuthorized { detail: String },
    #[error("invalid admin helper request or response: {0}")]
    Protocol(String),
    #[error("could not launch pkexec: {0}")]
    Spawn(String),
    #[error("admin helper failed (exit code {code:?}): {stderr}")]
    HelperFailed { code: Option<i32>, stderr: String },
}

/// A validated plan to retry only the permission-denied items of a failed operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminRetryPlan {
    pub request: AdminRequest,
    /// True when the original operation was Move to Trash and fell back to permanent
    /// deletion as administrator, which requires an explicit confirmation dialog first.
    pub requires_permanent_delete_confirm: bool,
    pub affected_paths: Vec<PathBuf>,
}

impl AdminRequest {
    pub fn new(items: Vec<AdminOp>) -> Self {
        Self {
            version: PROTOCOL_VERSION,
            items,
        }
    }

    /// Strictly validate protocol version, item count and every path before execution.
    pub fn validate(&self) -> Result<(), AdminProtocolError> {
        if self.version != PROTOCOL_VERSION {
            return Err(AdminProtocolError::UnsupportedVersion(self.version));
        }
        if self.items.is_empty() {
            return Err(AdminProtocolError::EmptyRequest);
        }
        let entries = self.items.iter().map(AdminOp::entries).sum();
        if self.items.len().max(entries) > MAX_ITEMS {
            return Err(AdminProtocolError::TooManyItems(entries));
        }
        for (index, item) in self.items.iter().enumerate() {
            validate_op(index, item)?;
        }
        Ok(())
    }

    /// All parent directories touched by this batch, deduplicated.
    pub fn affected_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        for item in &self.items {
            for root in item.affected_roots() {
                if !roots.iter().any(|existing| existing == &root) {
                    roots.push(root);
                }
            }
        }
        roots
    }
}

fn validate_path(index: usize, label: &str, path: &Path) -> Result<(), AdminProtocolError> {
    let raw = path.as_os_str();
    if raw.is_empty() {
        return Err(AdminProtocolError::InvalidItem {
            index,
            reason: format!("{label} path is empty"),
        });
    }
    if raw.to_string_lossy().contains('\0') {
        return Err(AdminProtocolError::InvalidItem {
            index,
            reason: format!("{label} path contains NUL byte"),
        });
    }
    if !path.is_absolute() {
        return Err(AdminProtocolError::InvalidItem {
            index,
            reason: format!("{label} path must be absolute"),
        });
    }
    if path.parent().is_none() {
        return Err(AdminProtocolError::InvalidItem {
            index,
            reason: format!("refusing to operate on filesystem root for {label}"),
        });
    }
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            return Err(AdminProtocolError::InvalidItem {
                index,
                reason: format!("{label} path must not contain parent '..' segments"),
            });
        }
    }
    Ok(())
}

fn validate_op(index: usize, op: &AdminOp) -> Result<(), AdminProtocolError> {
    match op {
        AdminOp::Copy {
            source,
            destination,
            ..
        }
        | AdminOp::Move {
            source,
            destination,
            ..
        }
        | AdminOp::RemoveMoved {
            source,
            destination,
            ..
        }
        | AdminOp::Rename {
            source,
            destination,
            ..
        } => {
            validate_path(index, "source", source)?;
            validate_path(index, "destination", destination)?;
            if source == destination {
                return Err(AdminProtocolError::InvalidItem {
                    index,
                    reason: "source and destination are identical".to_owned(),
                });
            }
            if destination.starts_with(source) {
                return Err(AdminProtocolError::InvalidItem {
                    index,
                    reason: "destination is inside source".to_owned(),
                });
            }
            Ok(())
        }
        AdminOp::RenameBatch { pairs } => {
            if pairs.is_empty() {
                return Err(AdminProtocolError::InvalidItem {
                    index,
                    reason: "the batch is empty".to_owned(),
                });
            }
            for pair in pairs {
                validate_path(index, "source", &pair.source)?;
                validate_path(index, "destination", &pair.destination)?;
            }
            Ok(())
        }
        AdminOp::Delete { path } | AdminOp::CreateDir { path } | AdminOp::CreateFile { path } => {
            validate_path(index, "target", path)
        }
        AdminOp::SetPermissions { path, mode } => {
            validate_path(index, "target", path)?;
            if *mode > 0o7777 {
                return Err(AdminProtocolError::InvalidItem {
                    index,
                    reason: format!("invalid POSIX permission mode 0o{mode:o}"),
                });
            }
            Ok(())
        }
    }
}

/// Whether an [`io::Error`] represents a permission denial (`EACCES` or `EPERM`).
pub fn is_io_permission_error(error: &io::Error) -> bool {
    if error.kind() == io::ErrorKind::PermissionDenied {
        return true;
    }
    #[cfg(unix)]
    {
        // EPERM = 1, EACCES = 13 on Linux and POSIX systems.
        matches!(error.raw_os_error(), Some(1 | 13))
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Whether a core [`FsError`] represents a permission denial (`EACCES` or `EPERM`).
pub fn is_permission_error(error: &FsError) -> bool {
    match error {
        FsError::PermissionDenied { .. } => true,
        FsError::Io { source, .. } => is_io_permission_error(source),
        _ => false,
    }
}

/// Whether `pkexec` is available on `PATH` (Linux only; always `false` on Windows/macOS).
pub fn pkexec_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        pkexec_in_path(std::env::var_os("PATH").as_deref())
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn pkexec_in_path(path_env: Option<&std::ffi::OsStr>) -> bool {
    let Some(path_env) = path_env else {
        return false;
    };
    for dir in std::env::split_paths(path_env) {
        let candidate = dir.join("pkexec");
        if is_executable_file(&candidate) {
            return true;
        }
    }
    false
}

#[cfg(any(target_os = "linux", all(test, unix)))]
fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    meta.is_file()
}

/// The steps to repeat for the errors that `wanted` accepts, without duplicates and without
/// the entries of a folder that is itself repeated.
///
/// An error without a step stopped a copy or a move before it touched anything, so every
/// source is still pending.
fn failed_steps(
    original: &FsOpRequest,
    outcome: &OpOutcome,
    wanted: impl Fn(&FsError) -> bool,
) -> Vec<FailedStep> {
    let mut steps: Vec<FailedStep> = Vec::new();
    let mut seen = HashSet::new();
    for error in outcome.errors.iter().filter(|error| wanted(&error.error)) {
        let Some(step) = &error.step else {
            return untouched_steps(original);
        };
        if seen.insert(step.source.clone()) {
            steps.push(step.clone());
        }
    }
    steps.retain(|step| {
        !step
            .source
            .ancestors()
            .skip(1)
            .any(|dir| seen.contains(dir))
    });
    steps
}

fn untouched_steps(original: &FsOpRequest) -> Vec<FailedStep> {
    let action = match original.options.conflict {
        ConflictPolicy::Overwrite => StepAction::Replace,
        ConflictPolicy::Merge => StepAction::Merge,
        _ => StepAction::Create,
    };
    original
        .sources
        .iter()
        .filter_map(|source| {
            let target = match &original.destination {
                Destination::IntoDir(dir) => {
                    let name = source.file_name()?;
                    let target = dir.join(name);
                    // A copy onto its own path is named beside the original.
                    if original.kind == OpKind::Duplicate
                        || (original.kind == OpKind::Copy && target == *source)
                    {
                        let is_dir = kind_of_path(source) == EntryKind::Dir;
                        super::unique_name(dir, name, super::NameStyle::Copy, is_dir)
                    } else {
                        target
                    }
                }
                Destination::Replace(target) => target.clone(),
                Destination::Targets(_) => return None,
            };
            Some(FailedStep {
                source: source.clone(),
                target,
                action,
            })
        })
        .collect()
}

/// The requested entries holding at least one of the errors that `wanted` accepts.
fn failed_sources(
    original: &FsOpRequest,
    outcome: &OpOutcome,
    wanted: impl Fn(&FsError) -> bool,
) -> Vec<PathBuf> {
    let requested: HashSet<&Path> = original.sources.iter().map(PathBuf::as_path).collect();
    let mut seen = HashSet::new();
    outcome
        .errors
        .iter()
        .filter(|error| wanted(&error.error))
        .filter_map(|error| error.path.ancestors().find(|path| requested.contains(path)))
        .filter(|source| seen.insert(*source))
        .map(Path::to_path_buf)
        .collect()
}

/// Build the ordinary retry of a failed operation, covering only what failed. Steps with
/// different folders or conflict decisions need separate operations.
pub fn build_normal_retry(original: &FsOpRequest, outcome: &OpOutcome) -> Vec<FsOpRequest> {
    if outcome.errors.is_empty() {
        return Vec::new();
    }
    if matches!(original.destination, Destination::Targets(_)) {
        // All or nothing: what could not be taken back needs a decision, not a repetition.
        return if outcome.files_done == 0 {
            vec![original.clone()]
        } else {
            Vec::new()
        };
    }
    match original.kind {
        OpKind::Copy | OpKind::Move | OpKind::Duplicate | OpKind::Rename => {
            if outcome.errors.iter().any(|error| error.step.is_none()) {
                return vec![original.clone()];
            }
            let mut requests: Vec<FsOpRequest> = Vec::new();
            for step in failed_steps(original, outcome, |_| true) {
                // What a duplicate made is already named: filling it is a plain copy.
                let kind = match (original.kind, step.action) {
                    (OpKind::Duplicate, StepAction::Fill) => OpKind::Copy,
                    (kind, _) => kind,
                };
                let conflict = match step.action {
                    StepAction::Create | StepAction::RemoveSource => original.options.conflict,
                    StepAction::Replace => ConflictPolicy::Overwrite,
                    StepAction::Merge | StepAction::Fill => ConflictPolicy::Merge,
                };
                let finish_move = step.action == StepAction::RemoveSource;
                let folder = step
                    .target
                    .parent()
                    .filter(|_| {
                        original.kind != OpKind::Rename
                            && step.target.file_name() == step.source.file_name()
                    })
                    .map(Path::to_path_buf);
                if let Some(folder) = &folder
                    && let Some(request) = requests.iter_mut().find(|request| {
                        request.kind == kind
                            && request.options.conflict == conflict
                            && request.options.finish_move == finish_move
                            && matches!(&request.destination, Destination::IntoDir(dir) if dir == folder)
                    })
                {
                    request.sources.push(step.source);
                    continue;
                }
                if requests.len() == MAX_RETRY_GROUPS {
                    return Vec::new();
                }
                requests.push(FsOpRequest {
                    sources: vec![step.source],
                    destination: match folder {
                        Some(folder) => Destination::IntoDir(folder),
                        None => Destination::Replace(step.target),
                    },
                    kind,
                    options: OpOptions {
                        conflict,
                        finish_move,
                        ..original.options
                    },
                });
            }
            requests
        }
        OpKind::Trash | OpKind::Delete | OpKind::RestoreTrash => {
            let sources = failed_sources(original, outcome, |_| true);
            if sources.is_empty() {
                return Vec::new();
            }
            vec![FsOpRequest {
                sources,
                ..original.clone()
            }]
        }
        OpKind::CreateDir | OpKind::CreateFile => vec![original.clone()],
        OpKind::ExtractArchive | OpKind::CompressArchive => Vec::new(),
    }
}

/// Build an administrator retry plan containing ONLY the items that failed with
/// `EACCES` / `EPERM`.
///
/// For `OpKind::Trash`, user Trash does not apply to root-owned system files, so the
/// plan converts the failed items into `AdminOp::Delete` and marks
/// `requires_permanent_delete_confirm = true`.
pub fn build_admin_retry(original: &FsOpRequest, outcome: &OpOutcome) -> Option<AdminRetryPlan> {
    if !outcome
        .errors
        .iter()
        .any(|error| is_permission_error(&error.error))
    {
        return None;
    }
    let preserve_metadata = original.options.preserve_metadata;
    let items: Vec<AdminOp> = match original.kind {
        OpKind::Rename if matches!(original.destination, Destination::Targets(_)) => {
            let Destination::Targets(targets) = &original.destination else {
                return None;
            };
            if outcome.files_done != 0 {
                return None;
            }
            let pairs = original.sources.iter().zip(targets);
            vec![AdminOp::RenameBatch {
                pairs: pairs
                    .map(|(source, target)| RenamePair {
                        source: source.clone(),
                        destination: target.clone(),
                    })
                    .collect(),
            }]
        }
        OpKind::Copy | OpKind::Move | OpKind::Duplicate | OpKind::Rename => {
            failed_steps(original, outcome, is_permission_error)
                .into_iter()
                .map(|step| {
                    let (source, destination) = (step.source, step.target);
                    let existing = step.action.into();
                    if step.action == StepAction::RemoveSource {
                        AdminOp::RemoveMoved {
                            source,
                            destination,
                            preserve_metadata,
                        }
                    } else if original.kind == OpKind::Rename {
                        AdminOp::Rename {
                            source,
                            destination,
                            existing,
                        }
                    } else if original.kind == OpKind::Move {
                        AdminOp::Move {
                            source,
                            destination,
                            existing,
                            preserve_metadata,
                        }
                    } else {
                        AdminOp::Copy {
                            source,
                            destination,
                            existing,
                            preserve_metadata,
                        }
                    }
                })
                .collect()
        }
        OpKind::Delete | OpKind::Trash => failed_sources(original, outcome, is_permission_error)
            .into_iter()
            .map(|path| AdminOp::Delete { path })
            .collect(),
        OpKind::CreateDir | OpKind::CreateFile => {
            let Destination::Replace(path) = &original.destination else {
                return None;
            };
            let path = path.clone();
            vec![if original.kind == OpKind::CreateDir {
                AdminOp::CreateDir { path }
            } else {
                AdminOp::CreateFile { path }
            }]
        }
        OpKind::RestoreTrash | OpKind::ExtractArchive | OpKind::CompressArchive => return None,
    };

    let affected_paths = items
        .iter()
        .map(|item| item.primary_path().to_path_buf())
        .collect();
    let request = AdminRequest::new(items);
    request.validate().ok()?;
    Some(AdminRetryPlan {
        request,
        requires_permanent_delete_confirm: original.kind == OpKind::Trash,
        affected_paths,
    })
}

/// Execute a validated [`AdminRequest`] directly (called inside the elevated helper).
pub fn execute_request(request: &AdminRequest) -> Result<AdminResponse, AdminProtocolError> {
    request.validate()?;
    let mut results = Vec::with_capacity(request.items.len());
    for (index, item) in request.items.iter().enumerate() {
        results.push(execute_one(index, item));
    }
    Ok(AdminResponse {
        version: PROTOCOL_VERSION,
        results,
    })
}

struct NoopProgress;

impl ProgressSink for NoopProgress {
    fn progress(&mut self, _progress: OpProgress) {}
}

/// Applies the decision sent with the item and remembers the first entry it had to leave
/// alone, so nothing is skipped without telling the user.
struct DecidedResolver {
    decision: ConflictDecision,
    kept: Option<PathBuf>,
}

impl DecidedResolver {
    fn new(existing: Existing) -> Self {
        Self {
            decision: match existing {
                Existing::Keep => ConflictDecision::Skip,
                Existing::Replace => ConflictDecision::Overwrite,
                Existing::Merge | Existing::Fill => ConflictDecision::Merge,
            },
            kept: None,
        }
    }
}

impl ConflictResolver for DecidedResolver {
    fn decide(&mut self, conflict: &OpConflict, _cancel: &CancelToken) -> ConflictAnswer {
        let source = conflict.metadata.source_kind.unwrap_or(EntryKind::Other);
        let target = conflict
            .metadata
            .destination_kind
            .unwrap_or(EntryKind::Other);
        let decision = normalize_decision(source, target, self.decision);
        if decision == ConflictDecision::Skip && self.kept.is_none() {
            self.kept = Some(conflict.destination.clone());
        }
        ConflictAnswer::once(decision)
    }
}

fn execute_one(index: usize, op: &AdminOp) -> AdminItemResult {
    let (path, error) = match perform(op) {
        Ok(()) => {
            return AdminItemResult {
                index,
                path: op.primary_path().to_path_buf(),
                ok: true,
                entries: op.entries(),
                error_kind: None,
                error_message: None,
            };
        }
        Err(failure) => failure,
    };
    AdminItemResult {
        index,
        path,
        ok: false,
        entries: op.entries(),
        error_kind: Some(AdminErrorKind::from_fs_error(&error)),
        // The path travels on its own and is added back when the error is shown.
        error_message: Some(match &error {
            FsError::Io { source, .. } => source.to_string(),
            other => other.to_string(),
        }),
    }
}

/// Run one operation; on failure, the path it is about and why.
fn perform(op: &AdminOp) -> Result<(), (PathBuf, FsError)> {
    let failed_at = |path: &Path, error: FsError| (path.to_path_buf(), error);
    match op {
        AdminOp::Copy {
            source,
            destination,
            existing,
            preserve_metadata,
        } => {
            let folder = (*existing == Existing::Fill && *preserve_metadata)
                .then(|| fs::symlink_metadata(source).ok())
                .flatten()
                .filter(|meta| meta.is_dir() && kind_of_path(destination) == EntryKind::Dir);
            // Before, so that what a private folder holds is never exposed; after, because
            // filling the folder changed its date.
            let finish = || {
                if let Some(meta) = &folder {
                    copy_dir_metadata(source, destination, meta, false);
                }
            };
            finish();
            let copied = run_engine(
                OpKind::Copy,
                Some(source),
                destination,
                *existing,
                *preserve_metadata,
            );
            finish();
            copied
        }
        AdminOp::Move {
            source,
            destination,
            existing,
            preserve_metadata,
        } => run_engine(
            OpKind::Move,
            Some(source),
            destination,
            *existing,
            *preserve_metadata,
        ),
        AdminOp::RemoveMoved {
            source,
            destination,
            preserve_metadata,
        } => {
            verify_copy(source, destination, *preserve_metadata)
                .map_err(|error| failed_at(source, error))?;
            run_engine(OpKind::Delete, Some(source), source, Existing::Keep, false)
        }
        AdminOp::Delete { path } => {
            run_engine(OpKind::Delete, Some(path), path, Existing::Keep, false)
        }
        AdminOp::Rename {
            source,
            destination,
            existing,
        } => run_engine(OpKind::Rename, Some(source), destination, *existing, true),
        AdminOp::RenameBatch { pairs } => {
            let (sources, targets) = pairs
                .iter()
                .map(|pair| (pair.source.clone(), pair.destination.clone()))
                .unzip();
            run_request(
                OpKind::Rename,
                sources,
                Destination::Targets(targets),
                Existing::Keep,
                true,
            )
        }
        AdminOp::CreateDir { path } => {
            run_engine(OpKind::CreateDir, None, path, Existing::Keep, false)
        }
        AdminOp::CreateFile { path } => {
            run_engine(OpKind::CreateFile, None, path, Existing::Keep, false)
        }
        AdminOp::SetPermissions { path, mode } => set_permissions_no_follow(path, *mode)
            .map_err(|error| failed_at(path, map_io(path, error))),
    }
}

fn run_engine(
    kind: OpKind,
    source: Option<&Path>,
    target: &Path,
    existing: Existing,
    preserve_metadata: bool,
) -> Result<(), (PathBuf, FsError)> {
    run_request(
        kind,
        source.map(Path::to_path_buf).into_iter().collect(),
        Destination::Replace(target.to_path_buf()),
        existing,
        preserve_metadata,
    )
}

fn run_request(
    kind: OpKind,
    sources: Vec<PathBuf>,
    destination: Destination,
    existing: Existing,
    preserve_metadata: bool,
) -> Result<(), (PathBuf, FsError)> {
    let target = match &destination {
        Destination::Replace(target) | Destination::IntoDir(target) => target.clone(),
        Destination::Targets(targets) => targets.first().cloned().unwrap_or_default(),
    };
    let request = FsOpRequest {
        sources,
        destination,
        kind,
        options: OpOptions {
            // Every conflict goes through the resolver, which reports what it keeps.
            conflict: ConflictPolicy::Ask,
            preserve_metadata,
            follow_symlinks: false,
            verify_after_copy: false,
            finish_move: false,
        },
    };
    let mut resolver = DecidedResolver::new(existing);
    let mut progress = NoopProgress;
    let mut ctx = OpContext::new(
        OpId(u64::from(std::process::id())),
        CancelToken::default(),
        &mut resolver,
        &mut progress,
    );
    ctx.privileged = true;
    let outcome = run(request, &mut ctx);
    if let Some(first) = outcome.errors.into_iter().next() {
        return Err((first.path, first.error));
    }
    // Replacing a folder that is not empty is refused without a word by a rename.
    let refused = kind == OpKind::Rename && outcome.files_done == 0;
    if let Some(kept) = resolver.kept.or_else(|| refused.then_some(target)) {
        let error = FsError::Io {
            path: kept.clone(),
            source: io::Error::new(
                io::ErrorKind::AlreadyExists,
                "an entry with that name already exists",
            ),
        };
        return Err((kept, error));
    }
    Ok(())
}

fn set_permissions_no_follow(path: &Path, mode: u32) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() && !meta.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "only files and folders can change permissions",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        // Changing the opened entry instead of the path leaves no room to swap a link in.
        let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(flags.bits() as i32)
            .open(path)?
            .set_permissions(fs::Permissions::from_mode(mode & 0o7777))
    }
    #[cfg(not(unix))]
    {
        let _ = mode;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "POSIX mode changes are only supported on Unix",
        ))
    }
}

/// Read a bounded [`AdminRequest`] JSON payload from `reader`, execute it, and write
/// the [`AdminResponse`] JSON payload to `writer`. Returns the helper exit code.
pub fn run_helper_stdio(reader: impl Read, mut writer: impl Write) -> i32 {
    let mut raw = Vec::new();
    let limit = (MAX_PAYLOAD_BYTES as u64).saturating_add(1);
    if reader.take(limit).read_to_end(&mut raw).is_err() {
        return 1;
    }
    if raw.len() > MAX_PAYLOAD_BYTES {
        return 2;
    }
    let request: AdminRequest = match serde_json::from_slice(&raw) {
        Ok(request) => request,
        Err(_) => return 2,
    };
    let response = match execute_request(&request) {
        Ok(response) => response,
        Err(_) => return 2,
    };
    let encoded = match serde_json::to_vec(&response) {
        Ok(encoded) => encoded,
        Err(_) => return 1,
    };
    if writer
        .write_all(&encoded)
        .and_then(|_| writer.flush())
        .is_err()
    {
        return 1;
    }
    0
}

/// Parse the exit status and captured stdout/stderr of a `pkexec` invocation.
pub fn parse_pkexec_output(
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<AdminResponse, AdminInvokeError> {
    match exit_code {
        Some(PKEXEC_EXIT_CANCELLED) => Err(AdminInvokeError::Cancelled),
        Some(PKEXEC_EXIT_NOT_AUTHORIZED) => Err(AdminInvokeError::NotAuthorized {
            detail: String::from_utf8_lossy(stderr).trim().to_owned(),
        }),
        Some(0) => {
            if stdout.len() > MAX_PAYLOAD_BYTES {
                return Err(AdminInvokeError::Protocol(
                    AdminProtocolError::PayloadTooLarge.to_string(),
                ));
            }
            let response: AdminResponse = serde_json::from_slice(stdout)
                .map_err(|error| AdminInvokeError::Protocol(error.to_string()))?;
            if response.version != PROTOCOL_VERSION {
                return Err(AdminInvokeError::Protocol(
                    AdminProtocolError::UnsupportedVersion(response.version).to_string(),
                ));
            }
            Ok(response)
        }
        other => Err(AdminInvokeError::HelperFailed {
            code: other,
            stderr: String::from_utf8_lossy(stderr).trim().to_owned(),
        }),
    }
}

/// Invoke `pkexec <current_exe> --cajonera-admin-helper` on Linux, passing `request` on
/// stdin and returning the structured [`AdminResponse`] from stdout.
#[cfg(target_os = "linux")]
pub fn invoke_pkexec(request: &AdminRequest) -> Result<AdminResponse, AdminInvokeError> {
    use std::process::{Command, Stdio};

    request
        .validate()
        .map_err(|error| AdminInvokeError::Protocol(error.to_string()))?;
    if !pkexec_available() {
        return Err(AdminInvokeError::PkexecUnavailable);
    }
    let payload = serde_json::to_vec(request)
        .map_err(|error| AdminInvokeError::Protocol(error.to_string()))?;
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err(AdminInvokeError::Protocol(
            AdminProtocolError::PayloadTooLarge.to_string(),
        ));
    }

    let exe = helper_program().map_err(|error| AdminInvokeError::Spawn(error.to_string()))?;
    let mut child = Command::new("pkexec")
        .arg(&exe)
        .arg(HELPER_FLAG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| AdminInvokeError::Spawn(error.to_string()))?;

    if let Some(mut stdin) = child.stdin.take()
        && let Err(error) = stdin.write_all(&payload).and_then(|_| stdin.flush())
    {
        // Ignore BrokenPipe when pkexec exits early (e.g. user cancelled the dialog).
        if error.kind() != io::ErrorKind::BrokenPipe {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AdminInvokeError::Spawn(error.to_string()));
        }
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = stdout_pipe {
            let limit = (MAX_PAYLOAD_BYTES as u64).saturating_add(1);
            let _ = pipe.take(limit).read_to_end(&mut buf);
        }
        buf
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = stderr_pipe {
            let _ = pipe.take(64 * 1024).read_to_end(&mut buf);
        }
        buf
    });

    let status = child
        .wait()
        .map_err(|error| AdminInvokeError::Spawn(error.to_string()))?;
    let stdout = stdout_reader.join().unwrap_or_default();
    let stderr = stderr_reader.join().unwrap_or_default();

    let response = parse_pkexec_output(status.code(), &stdout, &stderr)?;
    let complete = response.results.len() == request.items.len()
        && response
            .results
            .iter()
            .enumerate()
            .all(|(index, item)| item.index == index);
    if !complete {
        return Err(AdminInvokeError::Protocol(
            "the response does not match the request".to_owned(),
        ));
    }
    Ok(response)
}

/// The program root has to start: this binary, or the AppImage it was mounted from, because
/// root cannot read another user's AppImage mount.
#[cfg(target_os = "linux")]
fn helper_program() -> io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    if let (Some(image), Some(mount)) = (std::env::var_os("APPIMAGE"), std::env::var_os("APPDIR"))
        && exe.starts_with(&mount)
        && Path::new(&image).is_absolute()
        && Path::new(&image).is_file()
    {
        return Ok(image.into());
    }
    // An update replaced the running binary: the new one speaks for itself through the
    // protocol version.
    if !exe.exists()
        && let Some(path) = exe.to_str().and_then(|exe| exe.strip_suffix(" (deleted)"))
    {
        return Ok(PathBuf::from(path));
    }
    Ok(exe)
}

/// Non-Linux stub: `pkexec` is never invoked on Windows or macOS.
#[cfg(not(target_os = "linux"))]
pub fn invoke_pkexec(request: &AdminRequest) -> Result<AdminResponse, AdminInvokeError> {
    let _ = request;
    Err(AdminInvokeError::UnsupportedPlatform)
}

/// Convert an [`AdminResponse`] into an [`OpOutcome`] for unified UI reporting.
pub fn response_to_op_outcome(id: OpId, response: &AdminResponse, elapsed: Duration) -> OpOutcome {
    let mut files_done = 0u64;
    let mut errors = Vec::new();
    for item in &response.results {
        if item.ok {
            files_done += item.entries as u64;
        } else {
            let kind = item.error_kind.unwrap_or(AdminErrorKind::Other);
            errors.push(OpError::new(
                item.path.clone(),
                kind.into_fs_error(item.path.clone(), item.error_message.clone()),
            ));
        }
    }
    let status = if errors.is_empty() || files_done > 0 {
        OpStatus::Completed
    } else {
        OpStatus::Failed
    };
    OpOutcome {
        id,
        status,
        files_done,
        bytes_done: 0,
        errors,
        elapsed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn abs(parts: &[&str]) -> PathBuf {
        let mut p = if cfg!(windows) {
            PathBuf::from(r"C:\")
        } else {
            PathBuf::from("/")
        };
        for part in parts {
            p.push(part);
        }
        p
    }

    #[test]
    fn protocol_roundtrip_and_validation() {
        let req = AdminRequest::new(vec![
            AdminOp::Copy {
                source: abs(&["tmp", "a.txt"]),
                destination: abs(&["etc", "a.txt"]),
                existing: Existing::Keep,
                preserve_metadata: true,
            },
            AdminOp::Move {
                source: abs(&["tmp", "b.txt"]),
                destination: abs(&["etc", "b.txt"]),
                existing: Existing::Merge,
                preserve_metadata: true,
            },
            AdminOp::RemoveMoved {
                source: abs(&["opt", "c.txt"]),
                destination: abs(&["tmp", "c.txt"]),
                preserve_metadata: true,
            },
            AdminOp::Delete {
                path: abs(&["etc", "old.conf"]),
            },
            AdminOp::Rename {
                source: abs(&["etc", "x.conf"]),
                destination: abs(&["etc", "y.conf"]),
                existing: Existing::Replace,
            },
            AdminOp::CreateDir {
                path: abs(&["etc", "cajonera.d"]),
            },
            AdminOp::CreateFile {
                path: abs(&["etc", "cajonera.conf"]),
            },
            AdminOp::SetPermissions {
                path: abs(&["etc", "cajonera.conf"]),
                mode: 0o644,
            },
        ]);
        req.validate().expect("valid request");

        let json = serde_json::to_vec(&req).expect("serialize");
        let decoded: AdminRequest = serde_json::from_slice(&json).expect("deserialize");
        assert_eq!(decoded, req);
    }

    #[test]
    fn validation_rejects_bad_requests() {
        assert_eq!(
            AdminRequest {
                version: 99,
                items: vec![AdminOp::Delete {
                    path: abs(&["tmp", "a"]),
                }],
            }
            .validate(),
            Err(AdminProtocolError::UnsupportedVersion(99))
        );
        assert_eq!(
            AdminRequest::new(vec![]).validate(),
            Err(AdminProtocolError::EmptyRequest)
        );
        // Relative path
        assert!(matches!(
            AdminRequest::new(vec![AdminOp::Delete {
                path: PathBuf::from("relative/path"),
            }])
            .validate(),
            Err(AdminProtocolError::InvalidItem { index: 0, .. })
        ));
        // Parent traversal
        assert!(matches!(
            AdminRequest::new(vec![AdminOp::Delete {
                path: abs(&["etc", "..", "root"]),
            }])
            .validate(),
            Err(AdminProtocolError::InvalidItem { index: 0, .. })
        ));
        // Root path
        assert!(matches!(
            AdminRequest::new(vec![AdminOp::Delete {
                path: if cfg!(windows) {
                    PathBuf::from(r"C:\")
                } else {
                    PathBuf::from("/")
                },
            }])
            .validate(),
            Err(AdminProtocolError::InvalidItem { index: 0, .. })
        ));
        // Destination inside source
        assert!(matches!(
            AdminRequest::new(vec![AdminOp::Copy {
                source: abs(&["tmp", "dir"]),
                destination: abs(&["tmp", "dir", "sub"]),
                existing: Existing::Keep,
                preserve_metadata: true,
            }])
            .validate(),
            Err(AdminProtocolError::InvalidItem { index: 0, .. })
        ));
        // Unknown fields and operations never get through.
        for json in [
            r#"{"version":1,"items":[],"extra":1}"#,
            r#"{"version":1,"items":[{"op":"delete","path":"/tmp/a","force":true}]}"#,
            r#"{"version":1,"items":[{"op":"shell","path":"/tmp/a"}]}"#,
        ] {
            assert!(
                serde_json::from_str::<AdminRequest>(json).is_err(),
                "{json}"
            );
        }
        // Invalid mode
        assert!(matches!(
            AdminRequest::new(vec![AdminOp::SetPermissions {
                path: abs(&["tmp", "file"]),
                mode: 0o10000,
            }])
            .validate(),
            Err(AdminProtocolError::InvalidItem { index: 0, .. })
        ));
    }

    fn denied(path: &Path) -> FsError {
        FsError::PermissionDenied {
            path: path.to_path_buf(),
        }
    }

    fn failed(source: &Path, target: &Path, action: StepAction, error: FsError) -> OpError {
        OpError {
            path: source.to_path_buf(),
            error,
            step: Some(FailedStep {
                source: source.to_path_buf(),
                target: target.to_path_buf(),
                action,
            }),
        }
    }

    fn request(kind: OpKind, sources: Vec<PathBuf>, folder: &Path) -> FsOpRequest {
        FsOpRequest {
            sources,
            destination: Destination::IntoDir(folder.to_path_buf()),
            kind,
            options: OpOptions::default(),
        }
    }

    fn outcome(files_done: u64, errors: Vec<OpError>) -> OpOutcome {
        OpOutcome {
            id: OpId(1),
            status: OpStatus::Completed,
            files_done,
            bytes_done: 0,
            errors,
            elapsed: Duration::ZERO,
        }
    }

    #[test]
    fn only_denied_steps_are_repeated_and_with_the_same_decision() {
        let source = abs(&["src", "folder"]);
        let target = abs(&["etc", "folder"]);
        let original = request(
            OpKind::Copy,
            vec![abs(&["src", "ok.txt"]), source.clone()],
            &abs(&["etc"]),
        );
        let outcome = outcome(
            4,
            vec![
                failed(
                    &source.join("denied.txt"),
                    &target.join("denied.txt"),
                    StepAction::Create,
                    denied(&source.join("denied.txt")),
                ),
                failed(
                    &source.join("agreed.txt"),
                    &target.join("agreed.txt"),
                    StepAction::Replace,
                    denied(&target),
                ),
                failed(
                    &source.join("closed"),
                    &target.join("closed"),
                    StepAction::Fill,
                    denied(&source.join("closed")),
                ),
                // Inside a folder that is repeated whole.
                failed(
                    &source.join("closed").join("inner.txt"),
                    &target.join("closed").join("inner.txt"),
                    StepAction::Create,
                    denied(&source.join("closed")),
                ),
                failed(
                    &source.join("busy.txt"),
                    &target.join("busy.txt"),
                    StepAction::Create,
                    FsError::Busy {
                        path: source.join("busy.txt"),
                    },
                ),
            ],
        );

        let plan = build_admin_retry(&original, &outcome).expect("plan");
        assert!(!plan.requires_permanent_delete_confirm);
        let copy = |name: &str, existing| AdminOp::Copy {
            source: source.join(name),
            destination: target.join(name),
            existing,
            preserve_metadata: true,
        };
        assert_eq!(
            plan.request.items,
            [
                copy("denied.txt", Existing::Keep),
                copy("agreed.txt", Existing::Replace),
                copy("closed", Existing::Fill),
            ]
        );

        // The ordinary retry covers every failure, grouped by the decision taken.
        let retries = build_normal_retry(&original, &outcome);
        assert_eq!(retries.len(), 3);
        assert_eq!(
            retries[0].sources,
            [source.join("denied.txt"), source.join("busy.txt")]
        );
        assert_eq!(retries[1].options.conflict, ConflictPolicy::Overwrite);
        assert_eq!(retries[2].options.conflict, ConflictPolicy::Merge);
        for retry in &retries {
            assert!(matches!(&retry.destination, Destination::IntoDir(dir) if *dir == target));
        }
    }

    #[test]
    fn an_operation_that_never_started_repeats_every_source() {
        let sources = vec![abs(&["src", "a.txt"]), abs(&["src", "b.txt"])];
        let folder = abs(&["root", "closed"]);
        let original = request(OpKind::Move, sources.clone(), &folder);
        let outcome = outcome(0, vec![OpError::new(folder.clone(), denied(&folder))]);
        let plan = build_admin_retry(&original, &outcome).expect("plan");
        assert_eq!(plan.affected_paths, sources);
        let retries = build_normal_retry(&original, &outcome);
        assert_eq!(retries.len(), 1);
        assert_eq!(retries[0].sources, sources);
    }

    #[test]
    fn a_copied_move_only_removes_its_source() {
        let (source, target) = (abs(&["opt", "a"]), abs(&["home", "a"]));
        let original = request(OpKind::Move, vec![source.clone()], &abs(&["home"]));
        let outcome = outcome(
            1,
            vec![failed(
                &source,
                &target,
                StepAction::RemoveSource,
                denied(&source),
            )],
        );
        let plan = build_admin_retry(&original, &outcome).expect("plan");
        assert_eq!(
            plan.request.items,
            [AdminOp::RemoveMoved {
                source,
                destination: target,
                preserve_metadata: true,
            }]
        );
        let retries = build_normal_retry(&original, &outcome);
        assert_eq!(retries.len(), 1);
        assert_eq!(retries[0].sources, original.sources);
        assert!(retries[0].options.finish_move);
    }

    #[test]
    fn trash_permission_denied_switches_to_confirmed_permanent_delete() {
        let ok_src = abs(&["home", "user", "a.txt"]);
        let sys_src = abs(&["etc", "protected.conf"]);
        let original = FsOpRequest {
            sources: vec![ok_src, sys_src.clone()],
            destination: Destination::IntoDir(PathBuf::new()),
            kind: OpKind::Trash,
            options: OpOptions::default(),
        };
        let outcome = OpOutcome {
            id: OpId(2),
            status: OpStatus::Completed,
            files_done: 1,
            bytes_done: 0,
            errors: vec![OpError::new(
                sys_src.clone(),
                FsError::Io {
                    path: sys_src.clone(),
                    source: io::Error::new(io::ErrorKind::PermissionDenied, "EACCES"),
                },
            )],
            elapsed: Duration::from_millis(2),
        };

        let plan = build_admin_retry(&original, &outcome).expect("plan");
        assert!(plan.requires_permanent_delete_confirm);
        assert_eq!(
            plan.request.items,
            vec![AdminOp::Delete {
                path: sys_src.clone()
            }]
        );
        assert_eq!(plan.affected_paths, vec![sys_src]);
    }

    #[test]
    fn non_permission_errors_produce_no_admin_plan() {
        let src = abs(&["tmp", "missing.txt"]);
        let original = FsOpRequest {
            sources: vec![src.clone()],
            destination: Destination::IntoDir(PathBuf::new()),
            kind: OpKind::Delete,
            options: OpOptions::default(),
        };
        let outcome = OpOutcome {
            id: OpId(3),
            status: OpStatus::Failed,
            files_done: 0,
            bytes_done: 0,
            errors: vec![OpError::new(src.clone(), FsError::NotFound { path: src })],
            elapsed: Duration::ZERO,
        };
        assert!(build_admin_retry(&original, &outcome).is_none());
    }

    #[test]
    fn pkexec_output_handles_polkit_cancellation_and_errors() {
        assert_eq!(
            parse_pkexec_output(Some(PKEXEC_EXIT_CANCELLED), b"", b"Error executing command"),
            Err(AdminInvokeError::Cancelled)
        );
        assert_eq!(
            parse_pkexec_output(Some(PKEXEC_EXIT_NOT_AUTHORIZED), b"", b"Not authorized\n"),
            Err(AdminInvokeError::NotAuthorized {
                detail: "Not authorized".to_owned(),
            })
        );
        assert!(matches!(
            parse_pkexec_output(Some(0), b"{not json", b""),
            Err(AdminInvokeError::Protocol(_))
        ));
        assert!(matches!(
            parse_pkexec_output(Some(2), b"", b"invalid request"),
            Err(AdminInvokeError::HelperFailed { code: Some(2), .. })
        ));
    }

    #[test]
    fn helper_stdio_executes_atomic_ops_and_returns_structured_results() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let created_dir = root.join("sub");
        let created_file = created_dir.join("hello.txt");
        let renamed_file = created_dir.join("renamed.txt");
        let copied_file = root.join("copy.txt");

        let request = AdminRequest::new(vec![
            AdminOp::CreateDir {
                path: created_dir.clone(),
            },
            AdminOp::CreateFile {
                path: created_file.clone(),
            },
            AdminOp::Rename {
                source: created_file.clone(),
                destination: renamed_file.clone(),
                existing: Existing::Keep,
            },
            AdminOp::Copy {
                source: renamed_file.clone(),
                destination: copied_file.clone(),
                existing: Existing::Keep,
                preserve_metadata: true,
            },
            AdminOp::Delete {
                path: copied_file.clone(),
            },
        ]);

        let input = serde_json::to_vec(&request).expect("serialize");
        let mut output = Vec::new();
        let code = run_helper_stdio(Cursor::new(input), &mut output);
        assert_eq!(code, 0);

        let response = parse_pkexec_output(Some(code), &output, b"").expect("parse response");
        assert_eq!(response.version, PROTOCOL_VERSION);
        assert_eq!(response.results.len(), 5);
        assert!(response.results.iter().all(|r| r.ok));
        assert!(renamed_file.exists());
        assert!(!copied_file.exists());
    }

    fn run_one(op: AdminOp) -> AdminItemResult {
        let response = execute_request(&AdminRequest::new(vec![op])).expect("valid request");
        response.results.into_iter().next().unwrap()
    }

    #[test]
    fn an_existing_target_is_kept_reported_replaced_or_merged() {
        let dir = tempfile::tempdir().unwrap();
        let (source, target) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
        fs::write(&source, "new").unwrap();
        fs::write(&target, "old").unwrap();
        let copy = |existing| AdminOp::Copy {
            source: source.clone(),
            destination: target.clone(),
            existing,
            preserve_metadata: true,
        };
        let kept = run_one(copy(Existing::Keep));
        assert_eq!(kept.error_kind, Some(AdminErrorKind::AlreadyExists));
        assert_eq!(fs::read_to_string(&target).unwrap(), "old");
        assert!(run_one(copy(Existing::Replace)).ok);
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");

        let (from, into) = (dir.path().join("from"), dir.path().join("into"));
        for (path, text) in [
            (from.join("one"), "1"),
            (from.join("two"), "2"),
            (into.join("one"), "mine"),
        ] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let merged = run_one(AdminOp::Copy {
            source: from,
            destination: into.clone(),
            existing: Existing::Merge,
            preserve_metadata: true,
        });
        assert!(!merged.ok, "the entry left alone is reported");
        assert_eq!(merged.path, into.join("one"));
        assert_eq!(fs::read_to_string(into.join("one")).unwrap(), "mine");
        assert_eq!(fs::read_to_string(into.join("two")).unwrap(), "2");
    }

    #[test]
    fn a_denied_batch_rename_is_repeated_as_one_operation() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let original = FsOpRequest {
            sources: vec![a.clone(), b.clone()],
            destination: Destination::Targets(vec![b.clone(), a.clone()]),
            kind: OpKind::Rename,
            options: OpOptions::default(),
        };
        let failure = OpError::new(a.clone(), denied(&a));
        let plan = build_admin_retry(&original, &outcome(0, vec![failure.clone()])).unwrap();
        assert_eq!(plan.request.items.len(), 1);
        // A swap needs the whole batch: one rename at a time would find its name taken.
        let response = execute_request(&plan.request).unwrap();
        assert!(response.results[0].ok, "{response:?}");
        let done = response_to_op_outcome(OpId(1), &response, Duration::ZERO);
        assert_eq!(done.files_done, 2);
        assert_eq!(fs::read_to_string(&a).unwrap(), "b");
        assert_eq!(fs::read_to_string(&b).unwrap(), "a");
        // Entries that could not be taken back are not renamed a second time.
        let partial = outcome(1, vec![failure]);
        assert!(build_admin_retry(&original, &partial).is_none());
        assert!(build_normal_retry(&original, &partial).is_empty());
    }

    #[test]
    fn a_moved_source_is_only_removed_while_it_matches_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let (source, copy) = (dir.path().join("source"), dir.path().join("copy"));
        for folder in [&source, &copy] {
            fs::create_dir(folder).unwrap();
            fs::write(folder.join("a"), "a").unwrap();
        }
        fs::write(source.join("later"), "written after the copy").unwrap();
        let finish = AdminOp::RemoveMoved {
            source: source.clone(),
            destination: copy.clone(),
            preserve_metadata: false,
        };
        assert!(!run_one(finish.clone()).ok);
        assert!(source.join("a").exists() && source.join("later").exists());
        fs::remove_file(source.join("later")).unwrap();
        assert!(run_one(finish).ok);
        assert!(!source.exists() && copy.join("a").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_privileged_copy_never_hands_out_setuid() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (source, target) = (dir.path().join("tool"), dir.path().join("copy"));
        fs::write(&source, "x").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o6755)).unwrap();
        assert!(
            run_one(AdminOp::Copy {
                source,
                destination: target.clone(),
                existing: Existing::Keep,
                preserve_metadata: true,
            })
            .ok
        );
        let mode = fs::metadata(target).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o755);
    }

    #[cfg(unix)]
    #[test]
    fn a_private_folder_filled_later_stays_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (source, target) = (dir.path().join("private"), dir.path().join("copy"));
        for folder in [&source, &target] {
            fs::create_dir(folder).unwrap();
        }
        fs::write(source.join("a"), "a").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            run_one(AdminOp::Copy {
                source,
                destination: target.clone(),
                existing: Existing::Fill,
                preserve_metadata: true,
            })
            .ok
        );
        assert!(target.join("a").exists());
        let mode = fs::metadata(target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn permissions_never_follow_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (file, link) = (dir.path().join("file"), dir.path().join("link"));
        fs::write(&file, "x").unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let set = |path: &Path, mode| {
            run_one(AdminOp::SetPermissions {
                path: path.to_path_buf(),
                mode,
            })
        };
        assert!(set(&file, 0o640).ok);
        assert!(!set(&link, 0o777).ok);
        let mode = fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o640);
    }

    #[cfg(unix)]
    #[test]
    fn names_that_are_not_utf8_survive_the_protocol() {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(b"/tmp/caf\xe9");
        let request = AdminRequest::new(vec![AdminOp::Delete { path: name.into() }]);
        let json = serde_json::to_vec(&request).unwrap();
        assert_eq!(
            serde_json::from_slice::<AdminRequest>(&json).unwrap(),
            request
        );
    }

    #[cfg(unix)]
    #[test]
    fn pkexec_is_only_offered_when_path_holds_an_executable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("pkexec");
        let path = Some(dir.path().as_os_str());
        assert!(!pkexec_in_path(None));
        assert!(!pkexec_in_path(path));
        fs::write(&program, "").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!pkexec_in_path(path));
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(pkexec_in_path(path));
    }
}
