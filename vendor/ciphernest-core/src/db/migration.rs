//! Legacy v1 → VMK v2 database migration foundations (P2.5 Phase 1).
//!
//! This module implements only the recovery *infrastructure*: a versioned
//! migration journal, the migration state machine, read-only artifact
//! inspection/reconciliation, database-scheme inspection helpers, and a pure
//! recovery-classification function. It performs **no** database copy, VMK
//! installation, database switch, or artifact deletion — those arrive in a
//! later phase behind the explicit `ciphernest migrate` command.
//!
//! The journal is advisory evidence only: recovery decisions must always be
//! cross-checked against the actual artifacts (probed database scheme,
//! envelope validity), never taken from journal state alone.

use rand::RngCore;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;

pub const JOURNAL_FORMAT: &str = "ciphernest-migration-journal";
pub const JOURNAL_VERSION: u32 = 1;
/// Journals are tiny; anything larger is corrupt or hostile.
pub const MAX_JOURNAL_LEN: usize = 16 * 1024;

#[derive(Debug, Error)]
pub enum MigrationError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid migration journal")]
    InvalidJournal,
    #[error("unsupported migration journal version: {0}")]
    UnsupportedJournalVersion(u32),
    #[error("unknown migration journal state: {0}")]
    UnknownJournalState(String),
    #[error("migration artifact already exists: {0}")]
    AlreadyExists(PathBuf),
    #[error("migration journal identifier mismatch")]
    JournalIdMismatch,
    #[error("invalid migration transition from {from} to {to}")]
    InvalidTransition {
        from: MigrationState,
        to: MigrationState,
    },
    #[error("failed to fsync parent directory after installing journal (journal may already be in place): {0}")]
    ParentFsyncFailed(String),
    #[error("database error: {0}")]
    Database(String),
    #[error("another migration is already running")]
    Locked,
    #[error("insufficient disk space: required {required} bytes, available {available} bytes")]
    InsufficientDiskSpace { required: u64, available: u64 },
    #[error("available disk space could not be established: {0}")]
    DiskSpaceUnknown(String),
    #[error("VMK envelope is missing")]
    EnvelopeMissing,
    #[error("VMK envelope mismatch")]
    EnvelopeMismatch,
    #[error("database is already v2")]
    AlreadyMigrated,
    #[error("invalid migration artifact: {0}")]
    InvalidArtifact(PathBuf),
    #[error("verification failed: {0}")]
    VerificationFailed(String),
    #[error("fsync failed: {0}")]
    FsyncFailed(String),
    #[error("backup busy/locked retries exhausted")]
    BusyTimeout,
    #[error("source database changed during shadow build")]
    SourceModified,
}

pub type Result<T> = std::result::Result<T, MigrationError>;

impl From<crate::error::XyrisError> for MigrationError {
    fn from(e: crate::error::XyrisError) -> Self {
        MigrationError::Database(e.to_string())
    }
}

impl From<rusqlite::Error> for MigrationError {
    fn from(e: rusqlite::Error) -> Self {
        MigrationError::Database(e.to_string())
    }
}

/// Typed migration states. Serialization uses the snake_case names below.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationState {
    Legacy,
    MigrationStarted,
    EnvelopeVerified,
    DatabaseRebuilt,
    MigrationVerified,
    VmkV2,
}

impl MigrationState {
    pub fn as_str(&self) -> &'static str {
        match self {
            MigrationState::Legacy => "legacy",
            MigrationState::MigrationStarted => "migration_started",
            MigrationState::EnvelopeVerified => "envelope_verified",
            MigrationState::DatabaseRebuilt => "database_rebuilt",
            MigrationState::MigrationVerified => "migration_verified",
            MigrationState::VmkV2 => "vmk_v2",
        }
    }

    pub fn parse(s: &str) -> std::result::Result<Self, MigrationError> {
        match s {
            "legacy" => Ok(MigrationState::Legacy),
            "migration_started" => Ok(MigrationState::MigrationStarted),
            "envelope_verified" => Ok(MigrationState::EnvelopeVerified),
            "database_rebuilt" => Ok(MigrationState::DatabaseRebuilt),
            "migration_verified" => Ok(MigrationState::MigrationVerified),
            "vmk_v2" => Ok(MigrationState::VmkV2),
            other => Err(MigrationError::UnknownJournalState(other.to_string())),
        }
    }

    fn next_forward(&self) -> Option<MigrationState> {
        match self {
            MigrationState::Legacy => Some(MigrationState::MigrationStarted),
            MigrationState::MigrationStarted => Some(MigrationState::EnvelopeVerified),
            MigrationState::EnvelopeVerified => Some(MigrationState::DatabaseRebuilt),
            MigrationState::DatabaseRebuilt => Some(MigrationState::MigrationVerified),
            MigrationState::MigrationVerified => Some(MigrationState::VmkV2),
            MigrationState::VmkV2 => None,
        }
    }
}

impl std::fmt::Display for MigrationState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether a transition is a normal forward step or an explicit recovery
/// operation (abort/rollback). Backward moves are only legal as recovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionKind {
    Forward,
    RecoveryAbort,
}

/// Validate a state transition. Forward moves exactly one step along
/// `legacy → migration_started → envelope_verified → database_rebuilt →
/// migration_verified → vmk_v2`. Recovery aborts may return any
/// in-progress state (or `migration_verified`) to `legacy`, or
/// `migration_verified → vmk_v2` is forward-only. Everything else —
/// backward without recovery kind, skipped steps, self-transitions,
/// unknown states (unrepresentable) — is rejected.
pub fn validate_transition(
    from: MigrationState,
    to: MigrationState,
    kind: TransitionKind,
) -> Result<()> {
    let ok = match kind {
        TransitionKind::Forward => from.next_forward() == Some(to),
        TransitionKind::RecoveryAbort => {
            to == MigrationState::Legacy
                && !matches!(from, MigrationState::Legacy | MigrationState::VmkV2)
        }
    };
    if ok {
        Ok(())
    } else {
        Err(MigrationError::InvalidTransition { from, to })
    }
}

/// The versioned migration journal. Contains **no secrets**: no passphrases,
/// VMKs, derived keys, private-key material, or database contents — only
/// state, artifact basenames, public identifiers (RSA fingerprint hex,
/// envelope key-id hex), and timestamps. Safe to `Debug`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MigrationJournal {
    pub format: String,
    pub version: u32,
    /// 32 lowercase hex chars (16 random bytes); identifies one migration.
    pub migration_id: String,
    pub state: MigrationState,
    /// Basename of the source/main database file.
    pub source_database: String,
    /// Private-DER fingerprint hex (public identifier, as stored in DB).
    pub source_fingerprint: Option<String>,
    /// Envelope key-id hex (32 chars) once an envelope is expected/known.
    pub envelope_key_id: Option<String>,
    /// Basename of the shadow database file, once chosen.
    pub shadow_file: Option<String>,
    /// Basename of the preserved legacy backup file, once chosen.
    pub backup_file: Option<String>,
    /// Unix time the legacy backup was explicitly deleted during cleanup
    /// (Phase 2C). Additive within format v1; absent on older journals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_cleaned_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawJournal {
    format: String,
    version: u32,
    migration_id: String,
    state: String,
    source_database: String,
    source_fingerprint: Option<String>,
    envelope_key_id: Option<String>,
    shadow_file: Option<String>,
    backup_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    backup_cleaned_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

fn is_lower_hex(s: &str, len: usize) -> bool {
    s.len() == len
        && s.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn is_basename(s: &str) -> bool {
    !s.is_empty() && !s.contains('/') && !s.contains('\\') && s != "." && s != ".."
}

impl MigrationJournal {
    /// Start a fresh journal in `migration_started` for `database_path`.
    pub fn new_started(
        database_path: &Path,
        source_fingerprint: Option<String>,
    ) -> MigrationJournal {
        let mut id_bytes = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut id_bytes);
        let now = unix_now();
        MigrationJournal {
            format: JOURNAL_FORMAT.to_string(),
            version: JOURNAL_VERSION,
            migration_id: hex::encode(id_bytes),
            state: MigrationState::MigrationStarted,
            source_database: database_path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "database".to_string()),
            source_fingerprint,
            envelope_key_id: None,
            shadow_file: None,
            backup_file: None,
            backup_cleaned_at: None,
            created_at: now,
            updated_at: now,
        }
    }

    /// Advance state (validated) and refresh `updated_at`.
    pub fn advance(&mut self, to: MigrationState, kind: TransitionKind) -> Result<()> {
        validate_transition(self.state, to, kind)?;
        self.state = to;
        self.updated_at = unix_now();
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        if self.format != JOURNAL_FORMAT {
            return Err(MigrationError::InvalidJournal);
        }
        if self.version != JOURNAL_VERSION {
            return Err(MigrationError::UnsupportedJournalVersion(self.version));
        }
        if !is_lower_hex(&self.migration_id, 32) {
            return Err(MigrationError::InvalidJournal);
        }
        if !is_basename(&self.source_database) {
            return Err(MigrationError::InvalidJournal);
        }
        if let Some(fp) = &self.source_fingerprint {
            if !is_lower_hex(fp, 32) {
                return Err(MigrationError::InvalidJournal);
            }
        }
        if let Some(kid) = &self.envelope_key_id {
            if !is_lower_hex(kid, 32) {
                return Err(MigrationError::InvalidJournal);
            }
        }
        for name in [&self.shadow_file, &self.backup_file].into_iter().flatten() {
            if !is_basename(name) {
                return Err(MigrationError::InvalidJournal);
            }
        }
        if self.created_at < 0 || self.updated_at < self.created_at {
            return Err(MigrationError::InvalidJournal);
        }
        if let Some(cleaned) = self.backup_cleaned_at {
            if cleaned < self.created_at {
                return Err(MigrationError::InvalidJournal);
            }
        }
        Ok(())
    }

    fn to_raw(&self) -> RawJournal {
        RawJournal {
            format: self.format.clone(),
            version: self.version,
            migration_id: self.migration_id.clone(),
            state: self.state.as_str().to_string(),
            source_database: self.source_database.clone(),
            source_fingerprint: self.source_fingerprint.clone(),
            envelope_key_id: self.envelope_key_id.clone(),
            shadow_file: self.shadow_file.clone(),
            backup_file: self.backup_file.clone(),
            backup_cleaned_at: self.backup_cleaned_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }

    fn to_bytes(&self) -> Result<Vec<u8>> {
        self.validate()?;
        serde_json::to_vec_pretty(&self.to_raw()).map_err(|_| MigrationError::InvalidJournal)
    }

    /// Strictly parse journal bytes: bounded size is enforced by callers via
    /// `read_journal`; unknown fields/states/versions fail closed.
    pub fn from_bytes(bytes: &[u8]) -> Result<MigrationJournal> {
        if bytes.len() > MAX_JOURNAL_LEN {
            return Err(MigrationError::InvalidJournal);
        }
        let raw: RawJournal =
            serde_json::from_slice(bytes).map_err(|_| MigrationError::InvalidJournal)?;
        let journal = MigrationJournal {
            format: raw.format,
            version: raw.version,
            migration_id: raw.migration_id,
            state: MigrationState::parse(&raw.state)?,
            source_database: raw.source_database,
            source_fingerprint: raw.source_fingerprint,
            envelope_key_id: raw.envelope_key_id,
            shadow_file: raw.shadow_file,
            backup_file: raw.backup_file,
            backup_cleaned_at: raw.backup_cleaned_at,
            created_at: raw.created_at,
            updated_at: raw.updated_at,
        };
        journal.validate()?;
        Ok(journal)
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Artifact paths for one database's migration. The journal lives at
/// `<database-path>.migration-journal`.
#[derive(Debug, Clone)]
pub struct MigrationPaths {
    pub database: PathBuf,
    pub envelope: PathBuf,
    /// Canonical shadow location. The Phase 2A executor uses a random
    /// per-attempt name recorded in the journal instead (see
    /// `build_shadow_database`); this remains the expected prefix/suffix base.
    pub shadow: PathBuf,
    pub backup: PathBuf,
    pub journal: PathBuf,
    /// Advisory-lock file (`<database-path>.migration-lock`), held open for
    /// the whole migration and never deleted by the executor.
    pub lock: PathBuf,
}

fn appended_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

impl MigrationPaths {
    pub fn for_database(database: &Path, envelope: &Path) -> MigrationPaths {
        MigrationPaths {
            database: database.to_path_buf(),
            envelope: envelope.to_path_buf(),
            shadow: appended_suffix(database, ".v2-shadow"),
            backup: appended_suffix(database, ".legacy.bak"),
            journal: appended_suffix(database, ".migration-journal"),
            lock: appended_suffix(database, ".migration-lock"),
        }
    }
}

fn temp_sibling_path(final_path: &Path) -> PathBuf {
    let mut suffix = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut suffix);
    let file_name = final_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "journal".to_string());
    let tmp_name = format!(".{}.tmp{}", file_name, hex::encode(suffix));
    match final_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    }
}

fn fsync_parent(path: &Path) -> Result<()> {
    let parent: &Path = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let dir = std::fs::File::open(parent)
        .map_err(|e| MigrationError::ParentFsyncFailed(format!("open parent: {}", e)))?;
    dir.sync_all()
        .map_err(|e| MigrationError::ParentFsyncFailed(format!("fsync parent: {}", e)))
}

/// Write `bytes` to a fresh temp sibling (O_EXCL, 0600), fsync, then read
/// back and validate with `check`. Returns the temp path; caller installs.
fn write_temp_verified(path: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let mut last_err: Option<std::io::Error> = None;
    for _ in 0..16 {
        let candidate = temp_sibling_path(path);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(mut file) => {
                let outcome = (|| -> Result<()> {
                    file.write_all(bytes)?;
                    file.sync_all()?;
                    drop(file);
                    let read_back = read_bounded(&candidate)?;
                    // Read-back must parse as the journal we intended.
                    let parsed = MigrationJournal::from_bytes(&read_back)?;
                    if parsed.to_bytes()? != bytes {
                        return Err(MigrationError::InvalidJournal);
                    }
                    Ok(())
                })();
                return match outcome {
                    Ok(()) => Ok(candidate),
                    Err(e) => {
                        std::fs::remove_file(&candidate).ok();
                        Err(e)
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                last_err = Some(e);
                continue;
            }
            Err(e) => return Err(MigrationError::Io(e)),
        }
    }
    Err(MigrationError::Io(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::AlreadyExists, "temp")
    })))
}

fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    let mut file = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    std::io::Read::by_ref(&mut file)
        .take(MAX_JOURNAL_LEN as u64 + 1)
        .read_to_end(&mut buf)?;
    if buf.len() > MAX_JOURNAL_LEN {
        return Err(MigrationError::InvalidJournal);
    }
    Ok(buf)
}

/// Read and strictly validate the journal at `path`.
pub fn read_journal(path: &Path) -> Result<MigrationJournal> {
    let bytes = read_bounded(path)?;
    MigrationJournal::from_bytes(&bytes)
}

/// Create a new journal. Refuses (without touching anything) if any entry
/// already exists at `path` — journals are never silently replaced. The
/// verified temp file is installed with `hard_link` (no-overwrite).
pub fn create_journal(path: &Path, journal: &MigrationJournal) -> Result<()> {
    if std::fs::symlink_metadata(path).is_ok() {
        return Err(MigrationError::AlreadyExists(path.to_path_buf()));
    }
    let bytes = journal.to_bytes()?;
    let tmp = write_temp_verified(path, &bytes)?;
    let install = match std::fs::hard_link(&tmp, path) {
        Ok(()) => {
            std::fs::remove_file(&tmp).ok();
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(MigrationError::AlreadyExists(path.to_path_buf()))
        }
        Err(e) => Err(MigrationError::Io(e)),
    };
    if install.is_err() {
        std::fs::remove_file(&tmp).ok();
        return install;
    }
    fsync_parent(path)
}

/// Update an existing journal in place (atomic rename of a verified temp
/// file). Refuses if the existing journal's `migration_id` differs — an
/// update must never commandeer another migration's journal.
pub fn update_journal(path: &Path, journal: &MigrationJournal) -> Result<()> {
    let existing = read_journal(path)?;
    if existing.migration_id != journal.migration_id {
        return Err(MigrationError::JournalIdMismatch);
    }
    let bytes = journal.to_bytes()?;
    let tmp = write_temp_verified(path, &bytes)?;
    let install = std::fs::rename(&tmp, path).map_err(MigrationError::Io);
    if install.is_err() {
        std::fs::remove_file(&tmp).ok();
        return install;
    }
    fsync_parent(path)
}

/// What a path turned out to be, via `symlink_metadata` (never follows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtifactKind {
    Missing,
    RegularFile,
    Symlink,
    Directory,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactObservation {
    pub path: PathBuf,
    pub kind: ArtifactKind,
    pub size: Option<u64>,
}

pub fn observe_artifact(path: &Path) -> ArtifactObservation {
    match std::fs::symlink_metadata(path) {
        Ok(md) => {
            let ft = md.file_type();
            let kind = if ft.is_symlink() {
                ArtifactKind::Symlink
            } else if ft.is_dir() {
                ArtifactKind::Directory
            } else if ft.is_file() {
                ArtifactKind::RegularFile
            } else {
                ArtifactKind::Other
            };
            ArtifactObservation {
                path: path.to_path_buf(),
                kind,
                size: Some(md.len()),
            }
        }
        Err(_) => ArtifactObservation {
            path: path.to_path_buf(),
            kind: ArtifactKind::Missing,
            size: None,
        },
    }
}

/// Envelope observation (no key material read beyond public envelope fields).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvelopeObservation {
    Missing,
    /// Regular file that parses as a valid envelope; carries its key-id hex.
    Valid {
        key_id_hex: String,
    },
    /// Regular file that does not parse/validate.
    Invalid,
    /// Present but not a regular file (symlink, directory, special file).
    NonRegular,
}

/// Journal observation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JournalObservation {
    Missing,
    Valid(Box<MigrationJournal>),
    /// Present (any kind) but unreadable/unparseable/too large.
    Invalid,
    NonRegular,
}

/// Database scheme as observed by a caller-supplied probe (see
/// `inspect_db_scheme`). Artifact inspection alone cannot determine this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseSchemeObservation {
    NotProbed,
    LegacyV1,
    VmkV2,
    Unopenable,
}

/// Full read-only reconciliation of one migration's artifacts. Inspection
/// never modifies or deletes anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconciliationReport {
    pub database: ArtifactObservation,
    pub envelope: EnvelopeObservation,
    pub shadow: ArtifactObservation,
    pub backup: ArtifactObservation,
    pub journal: JournalObservation,
    pub database_scheme: DatabaseSchemeObservation,
}

/// Read-only artifact inspection. The database scheme is left `NotProbed`;
/// callers that hold key material may fill it in via `inspect_db_scheme`
/// on a separately opened connection (read-only queries only).
pub fn inspect_artifacts(paths: &MigrationPaths) -> ReconciliationReport {
    let envelope = match observe_artifact(&paths.envelope).kind {
        ArtifactKind::Missing => EnvelopeObservation::Missing,
        ArtifactKind::RegularFile => match crate::crypto::vmk::read_envelope(&paths.envelope) {
            Ok(env) => EnvelopeObservation::Valid {
                key_id_hex: hex::encode(env.key_id),
            },
            Err(_) => EnvelopeObservation::Invalid,
        },
        _ => EnvelopeObservation::NonRegular,
    };
    let journal = match observe_artifact(&paths.journal).kind {
        ArtifactKind::Missing => JournalObservation::Missing,
        ArtifactKind::RegularFile => match read_journal(&paths.journal) {
            Ok(j) => JournalObservation::Valid(Box::new(j)),
            Err(_) => JournalObservation::Invalid,
        },
        _ => JournalObservation::NonRegular,
    };
    // The executor uses a random per-attempt shadow name recorded in the
    // journal; reconcile against that recorded path when available.
    let shadow_path = match &journal {
        JournalObservation::Valid(j) => match &j.shadow_file {
            Some(name) if is_basename(name) => paths
                .database
                .parent()
                .map(|p| p.join(name))
                .unwrap_or_else(|| paths.shadow.clone()),
            _ => paths.shadow.clone(),
        },
        _ => paths.shadow.clone(),
    };
    ReconciliationReport {
        database: observe_artifact(&paths.database),
        envelope,
        shadow: observe_artifact(&shadow_path),
        backup: observe_artifact(&paths.backup),
        journal,
        database_scheme: DatabaseSchemeObservation::NotProbed,
    }
}

// ---- Database scheme inspection (schema-independent, read-only) ----

/// Recognized `db_scheme` marker values (additive column; absent on all
/// databases created before the migration phase).
pub const DB_SCHEME_RSA_V1: &str = "rsa-v1";
pub const DB_SCHEME_VMK_V2: &str = "vmk-v2";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemeInspection {
    pub column_present: bool,
    pub marker: Option<String>,
    pub schema_version: Option<i64>,
    pub key_fingerprint: Option<String>,
}

/// Read-only scheme inspection on an **already-keyed** connection: issues
/// only `PRAGMA table_info` and `SELECT`s — never writes. Safe on legacy
/// databases without the `db_scheme` column.
pub fn inspect_db_scheme(conn: &Connection) -> Result<SchemeInspection> {
    let mut stmt = conn
        .prepare("PRAGMA table_info(schema_meta)")
        .map_err(|e| MigrationError::Database(e.to_string()))?;
    let cols: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| MigrationError::Database(e.to_string()))?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);
    let column_present = cols.iter().any(|c| c == "db_scheme");
    let marker: Option<String> = if column_present {
        conn.query_row("SELECT db_scheme FROM schema_meta LIMIT 1", [], |r| {
            r.get::<_, Option<String>>(0)
        })
        .map_err(|e| MigrationError::Database(e.to_string()))?
    } else {
        None
    };
    let row: std::result::Result<(i64, String), rusqlite::Error> = conn.query_row(
        "SELECT version, key_fingerprint FROM schema_meta LIMIT 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    );
    let (schema_version, key_fingerprint) = match row {
        Ok((v, fp)) => (Some(v), Some(fp)),
        Err(_) => (None, None),
    };
    Ok(SchemeInspection {
        column_present,
        marker,
        schema_version,
        key_fingerprint,
    })
}

/// Classification of a scheme marker against envelope presence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemeClassification {
    LegacyV1,
    VmkV2,
    /// No marker column/value: distinguishable only when no envelope exists.
    Unmarked,
    UnknownMarker,
    /// Marker and envelope presence disagree (fail closed).
    Mismatch,
}

pub fn classify_scheme(
    marker: Option<&str>,
    column_present: bool,
    valid_envelope_present: bool,
) -> SchemeClassification {
    match marker {
        Some(DB_SCHEME_RSA_V1) => {
            if valid_envelope_present {
                SchemeClassification::Mismatch
            } else {
                SchemeClassification::LegacyV1
            }
        }
        Some(DB_SCHEME_VMK_V2) => {
            if valid_envelope_present {
                SchemeClassification::VmkV2
            } else {
                SchemeClassification::Mismatch
            }
        }
        Some(_) => SchemeClassification::UnknownMarker,
        None => {
            let _ = column_present;
            if valid_envelope_present {
                SchemeClassification::Mismatch
            } else {
                SchemeClassification::Unmarked
            }
        }
    }
}

// ---- Pure recovery classification ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryAction {
    NoMigrationNeeded,
    MigrationCanStart,
    ResumeCopy,
    VerifyShadow,
    /// Envelope/backup/rename/finalize steps remain; artifacts prove the
    /// shadow is verified (or being re-verified by the switch executor).
    ResumeSwitch,
    RestoreLegacy,
    ManualRecoveryRequired,
    InconsistentState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryClassification {
    pub action: RecoveryAction,
    pub reason: &'static str,
}

fn class(action: RecoveryAction, reason: &'static str) -> RecoveryClassification {
    RecoveryClassification { action, reason }
}

/// Pure classification of a reconciliation report. Recommendations only —
/// this function performs no I/O and authorizes no destructive action by
/// itself; callers must re-verify artifacts before acting.
pub fn classify_recovery(report: &ReconciliationReport) -> RecoveryClassification {
    use ArtifactKind as AK;
    use DatabaseSchemeObservation as P;
    use EnvelopeObservation as E;
    use JournalObservation as J;
    use RecoveryAction as A;

    // Non-regular artifacts (symlinks/dirs/special) at any expected path:
    // possible path substitution — never auto-recover.
    let non_regular = [&report.database, &report.shadow, &report.backup]
        .iter()
        .any(|o| matches!(o.kind, AK::Symlink | AK::Directory | AK::Other))
        || matches!(report.envelope, E::NonRegular)
        || matches!(report.journal, J::NonRegular);
    if non_regular {
        return class(
            A::ManualRecoveryRequired,
            "non-regular artifact at expected path",
        );
    }
    if matches!(report.journal, J::Invalid) {
        return class(
            A::InconsistentState,
            "migration journal present but invalid",
        );
    }
    if report.database.kind == AK::Missing {
        return class(A::ManualRecoveryRequired, "primary database missing");
    }
    if matches!(report.envelope, E::Invalid) {
        return class(A::InconsistentState, "VMK envelope present but invalid");
    }

    let env_valid = matches!(report.envelope, E::Valid { .. });
    let shadow_regular = report.shadow.kind == AK::RegularFile;
    let backup_regular = report.backup.kind == AK::RegularFile;

    match &report.journal {
        J::Valid(journal) => match journal.state {
            MigrationState::VmkV2 => {
                // Completed migrations retain the backup until explicit
                // cleanup (Phase 2C), after which `backup_cleaned_at` is set.
                if report.database_scheme == P::VmkV2 && env_valid && backup_regular {
                    class(A::NoMigrationNeeded, "migration complete and verified")
                } else if report.database_scheme == P::VmkV2
                    && env_valid
                    && journal.backup_cleaned_at.is_some()
                {
                    class(
                        A::NoMigrationNeeded,
                        "migration complete; backup explicitly cleaned",
                    )
                } else if report.database_scheme == P::VmkV2 && env_valid {
                    class(
                        A::InconsistentState,
                        "journal vmk_v2 but legacy backup missing",
                    )
                } else {
                    class(A::InconsistentState, "journal vmk_v2 contradicts artifacts")
                }
            }
            MigrationState::MigrationVerified => {
                if report.database_scheme == P::VmkV2 && env_valid && backup_regular {
                    class(
                        A::NoMigrationNeeded,
                        "switched; journal finalization pending",
                    )
                } else if report.database_scheme == P::VmkV2 {
                    class(
                        A::ManualRecoveryRequired,
                        "switched but envelope/backup not valid",
                    )
                } else if report.database_scheme == P::LegacyV1 && shadow_regular {
                    // Switch not yet performed (envelope may or may not be
                    // installed): the switch executor resumes by verifying
                    // shadow/envelope, creating the backup, and renaming.
                    class(A::ResumeSwitch, "migration verified; switch pending")
                } else {
                    class(
                        A::InconsistentState,
                        "journal migration_verified contradicts artifacts",
                    )
                }
            }
            MigrationState::DatabaseRebuilt => {
                if report.database_scheme == P::LegacyV1 && env_valid && shadow_regular {
                    class(A::VerifyShadow, "shadow rebuilt; verify before switch")
                } else if report.database_scheme == P::LegacyV1 && env_valid {
                    class(A::ResumeCopy, "shadow missing after rebuild; recopy")
                } else if report.database_scheme == P::VmkV2 && env_valid {
                    class(
                        A::NoMigrationNeeded,
                        "switch already happened; journal lagging",
                    )
                } else {
                    class(
                        A::InconsistentState,
                        "journal database_rebuilt contradicts artifacts",
                    )
                }
            }
            MigrationState::EnvelopeVerified => {
                if report.database_scheme == P::LegacyV1 && env_valid {
                    class(A::ResumeCopy, "envelope verified; resume database copy")
                } else if report.database_scheme == P::VmkV2 && env_valid {
                    class(A::NoMigrationNeeded, "database already v2; journal lagging")
                } else {
                    class(
                        A::InconsistentState,
                        "journal envelope_verified contradicts artifacts",
                    )
                }
            }
            MigrationState::MigrationStarted => {
                if report.database_scheme == P::VmkV2 && env_valid {
                    class(A::NoMigrationNeeded, "database already v2; journal lagging")
                } else if report.database_scheme == P::LegacyV1 && shadow_regular {
                    class(A::ResumeCopy, "partial shadow present; restart copy")
                } else if report.database_scheme == P::LegacyV1 {
                    class(A::MigrationCanStart, "migration started; safe to (re)start")
                } else {
                    class(
                        A::InconsistentState,
                        "journal migration_started contradicts artifacts",
                    )
                }
            }
            MigrationState::Legacy => {
                classify_no_journal(report, env_valid, shadow_regular, backup_regular)
            }
        },
        J::Missing => classify_no_journal(report, env_valid, shadow_regular, backup_regular),
        J::Invalid | J::NonRegular => unreachable!("handled above"),
    }
}

fn classify_no_journal(
    report: &ReconciliationReport,
    env_valid: bool,
    shadow_regular: bool,
    backup_regular: bool,
) -> RecoveryClassification {
    use DatabaseSchemeObservation as P;
    use RecoveryAction as A;
    match report.database_scheme {
        P::LegacyV1 => {
            if env_valid {
                class(
                    A::InconsistentState,
                    "valid envelope over legacy database without journal",
                )
            } else if shadow_regular || backup_regular {
                class(
                    A::InconsistentState,
                    "unexpected shadow/backup artifacts without journal",
                )
            } else {
                class(
                    A::MigrationCanStart,
                    "legacy database; no migration artifacts",
                )
            }
        }
        P::VmkV2 => {
            if env_valid {
                class(A::NoMigrationNeeded, "steady-state v2 database")
            } else {
                class(A::InconsistentState, "v2 database without valid envelope")
            }
        }
        P::NotProbed | P::Unopenable => class(
            A::InconsistentState,
            "database scheme not probed or unopenable",
        ),
    }
}

/// Recommendation to restore the legacy database from its backup. Only
/// produced for the narrow, safe case: journal at `database_rebuilt` with a
/// regular backup, a legacy-probed main database, and a valid envelope is
/// *not* sufficient — rollback always requires the caller to re-probe.
/// Kept as a named helper so the action is reachable in tests and future
/// recovery flows without widening `classify_recovery`'s automatic paths.
pub fn legacy_restore_recommendation(
    report: &ReconciliationReport,
) -> Option<RecoveryClassification> {
    use DatabaseSchemeObservation as P;
    use RecoveryAction as A;
    if report.database_scheme != P::LegacyV1 {
        return None;
    }
    if report.backup.kind != ArtifactKind::RegularFile {
        return None;
    }
    match &report.journal {
        JournalObservation::Valid(j)
            if matches!(
                j.state,
                MigrationState::DatabaseRebuilt | MigrationState::MigrationVerified
            ) =>
        {
            Some(class(
                A::RestoreLegacy,
                "backup retained and main still legacy; rollback available",
            ))
        }
        _ => None,
    }
}

// ---- Phase 2A: shadow database executor ----

/// Exclusive advisory migration lock. The lock *file* is created `0600` if
/// absent and **never deleted** by this code (deleting it could break flock
/// mutual exclusion between processes); dropping the guard releases the
/// `flock` and closes the fd.
#[derive(Debug)]
pub struct MigrationLock {
    file: std::fs::File,
}

impl Drop for MigrationLock {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            unsafe {
                libc::flock(std::os::fd::AsRawFd::as_raw_fd(&self.file), libc::LOCK_UN);
            }
        }
    }
}

/// Acquire the exclusive migration lock for `lock_path` (non-blocking).
/// Fails closed: any pre-existing non-regular file, unsupported platform,
/// or lock contention is an error.
pub fn acquire_migration_lock(lock_path: &Path) -> Result<MigrationLock> {
    match observe_artifact(lock_path).kind {
        ArtifactKind::Missing | ArtifactKind::RegularFile => {}
        _ => return Err(MigrationError::InvalidArtifact(lock_path.to_path_buf())),
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(lock_path)?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
                return Err(MigrationError::Locked);
            }
            return Err(MigrationError::Io(e));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(lock_path, std::fs::Permissions::from_mode(0o600));
        }
    }
    #[cfg(not(unix))]
    {
        return Err(MigrationError::Locked);
    }
    Ok(MigrationLock { file })
}

/// Conservative free-space requirement: twice the source size (shadow ≈
/// source, plus reserved headroom for the future switch/backup step in
/// later phases) plus a fixed 16 MiB margin and journal overhead. Source
/// size is never assumed to equal the exact requirement.
pub fn required_disk_bytes(source_size: u64) -> u64 {
    source_size
        .saturating_mul(2)
        .saturating_add(16 * 1024 * 1024)
        .saturating_add(MAX_JOURNAL_LEN as u64)
}

/// Available bytes on the filesystem containing `dir` (`statvfs`,
/// `f_bavail * f_frsize`). Fails closed when it cannot be established.
pub fn available_disk_bytes(dir: &Path) -> Result<u64> {
    #[cfg(unix)]
    {
        let dir_s = if dir.as_os_str().is_empty() {
            ".".to_string()
        } else {
            dir.to_string_lossy().to_string()
        };
        let cdir = std::ffi::CString::new(dir_s)
            .map_err(|e| MigrationError::DiskSpaceUnknown(e.to_string()))?;
        let mut stat = unsafe { std::mem::zeroed::<libc::statvfs>() };
        let rc = unsafe { libc::statvfs(cdir.as_ptr(), &mut stat) };
        if rc != 0 {
            return Err(MigrationError::DiskSpaceUnknown(
                std::io::Error::last_os_error().to_string(),
            ));
        }
        Ok(stat.f_bavail.saturating_mul(stat.f_frsize))
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Err(MigrationError::DiskSpaceUnknown(
            "statvfs unsupported on this platform".to_string(),
        ))
    }
}

/// Fault-injection points for tests. Production callers pass no hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultPoint {
    BeforeShadowCreation,
    AfterShadowCreation,
    AfterKeyApplication,
    DuringBackup { step: u64 },
    AfterBackup,
    AfterDestinationClose,
    BeforeFsync,
    DuringVerification,
    AfterVerification,
    BeforeJournalUpdate(MigrationState),
    AfterJournalUpdate(MigrationState),
    // Phase 2B switch points.
    BeforeEnvelopeInstall,
    AfterEnvelopeInstall,
    BeforeBackupLink,
    AfterBackupLink,
    BeforeBackupFsync,
    AfterBackupFsync,
    BeforeShadowRename,
    AfterShadowRename,
    BeforeParentFsyncAfterSwitch,
    AfterParentFsyncAfterSwitch,
    BeforePostSwitchVerify,
    AfterPostSwitchVerify,
}

/// Narrow executor input: already-unlocked key material is supplied by the
/// caller (the executor never reads the VMK from `Session`; there is no
/// session getter change). `vmk`/`db_salt` are checked against the on-disk
/// envelope, which must already exist and unwrap to them.
pub struct ShadowBuildRequest<'a> {
    pub paths: MigrationPaths,
    pub private_key: &'a crate::crypto::keys::PrivateKey,
    pub vmk: &'a zeroize::Zeroizing<[u8; 32]>,
    pub db_salt: &'a [u8; 32],
    /// Test seam: override probed free space (production passes `None`).
    pub free_space_override: Option<u64>,
    /// Test seam: fault-injection hook (production passes `None`).
    pub fault_hook: Option<&'a (dyn Fn(FaultPoint) -> Result<()> + 'a)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableVerification {
    pub name: String,
    pub source_count: i64,
    pub destination_count: i64,
    pub hash_equal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationReport {
    pub integrity_ok: bool,
    pub schema_equal: bool,
    pub tables: Vec<TableVerification>,
    pub metadata_equal: bool,
    pub foreign_key_ok: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowBuildReport {
    pub shadow_path: PathBuf,
    pub journal_state: MigrationState,
    pub pages_copied: u64,
    pub reused_existing_shadow: bool,
    pub verification: VerificationReport,
    /// SHA-256 of the source file, identical before and after the build.
    pub source_sha256: String,
}

fn call_hook<Hook>(hook: &Option<&Hook>, point: FaultPoint) -> Result<()>
where
    Hook: Fn(FaultPoint) -> Result<()> + ?Sized,
{
    match hook {
        Some(h) => h(point),
        None => Ok(()),
    }
}

fn file_sha256(path: &Path) -> Result<String> {
    use sha2::Digest;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = sha2::Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = std::io::Read::by_ref(&mut file).read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

fn remove_shadow_artifacts(shadow_path: &Path) {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let p = appended_suffix(shadow_path, suffix);
        std::fs::remove_file(p).ok();
    }
}

fn hash_query(conn: &Connection, sql: &str) -> Result<(i64, String)> {
    use rusqlite::types::Value;
    use sha2::Digest;
    let mut stmt = conn
        .prepare(sql)
        .map_err(|e| MigrationError::Database(e.to_string()))?;
    let cols = stmt.column_count();
    let mut count: i64 = 0;
    let mut hasher = sha2::Sha256::new();
    let rows = stmt
        .query_map([], |row| {
            let mut vals = Vec::new();
            for i in 0..cols {
                vals.push(row.get::<_, Value>(i)?);
            }
            Ok(vals)
        })
        .map_err(|e| MigrationError::Database(e.to_string()))?;
    for r in rows {
        let vals = r.map_err(|e| MigrationError::Database(e.to_string()))?;
        count += 1;
        for v in &vals {
            match v {
                Value::Null => hasher.update([0u8]),
                Value::Integer(x) => {
                    hasher.update([1u8]);
                    hasher.update(x.to_be_bytes());
                }
                Value::Real(x) => {
                    hasher.update([2u8]);
                    hasher.update(x.to_bits().to_be_bytes());
                }
                Value::Text(s) => {
                    hasher.update([3u8]);
                    hasher.update((s.len() as u64).to_be_bytes());
                    hasher.update(s.as_bytes());
                }
                Value::Blob(b) => {
                    hasher.update([4u8]);
                    hasher.update((b.len() as u64).to_be_bytes());
                    hasher.update(b);
                }
            }
        }
    }
    Ok((count, hex::encode(hasher.finalize())))
}

fn integrity_ok(conn: &Connection) -> bool {
    let sql = "PRAGMA integrity_check";
    let mut stmt = match conn.prepare(sql) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let rows = match stmt.query_map([], |r| r.get::<_, String>(0)) {
        Ok(r) => r,
        Err(_) => return false,
    };
    let vals: Vec<String> = rows.filter_map(|r| r.ok()).collect();
    vals.len() == 1 && vals[0] == "ok"
}

fn fk_ok(conn: &Connection) -> bool {
    match conn.prepare("PRAGMA foreign_key_check") {
        Ok(mut stmt) => match stmt.query([]) {
            Ok(mut rows) => rows.next().ok().flatten().is_none(),
            Err(_) => false,
        },
        Err(_) => false,
    }
}

/// Stamp `db_scheme = 'vmk-v2'` into a shadow database in one transaction
/// (additive column if absent). Idempotent; durable (file + parent fsync).
fn set_v2_marker(shadow_path: &Path, v2_derived: &zeroize::Zeroizing<[u8; 32]>) -> Result<()> {
    {
        let conn =
            crate::db::metadata::Database::open_derived_connection(shadow_path, v2_derived, false)
                .map_err(|e| MigrationError::Database(e.to_string()))?;
        conn.execute_batch("PRAGMA journal_mode = DELETE;")
            .map_err(|e| MigrationError::Database(e.to_string()))?;
        let insp = inspect_db_scheme(&conn)?;
        let tx = conn
            .unchecked_transaction()
            .map_err(|e| MigrationError::Database(e.to_string()))?;
        if !insp.column_present {
            tx.execute_batch("ALTER TABLE schema_meta ADD COLUMN db_scheme TEXT;")
                .map_err(|e| MigrationError::Database(e.to_string()))?;
        }
        tx.execute_batch("UPDATE schema_meta SET db_scheme = 'vmk-v2';")
            .map_err(|e| MigrationError::Database(e.to_string()))?;
        tx.commit()
            .map_err(|e| MigrationError::Database(e.to_string()))?;
    }
    // Connection dropped (closed): fsync file + parent.
    let f = std::fs::File::open(shadow_path)?;
    f.sync_all()
        .map_err(|e| MigrationError::FsyncFailed(e.to_string()))?;
    fsync_parent(shadow_path).map_err(|e| match e {
        MigrationError::ParentFsyncFailed(m) => MigrationError::FsyncFailed(m),
        other => other,
    })
}

/// Full streaming equivalence verification of a shadow against its v1
/// source. Returns `Err(VerificationFailed)` on any mismatch. The shadow
/// is reopened read-only-style with the v2 key (no writes are issued), and
/// wrong-key/v1-key opens are confirmed to fail reads.
fn verify_shadow_databases(
    source_conn: &Connection,
    shadow_path: &Path,
    v2_derived: &zeroize::Zeroizing<[u8; 32]>,
    v1_derived: &zeroize::Zeroizing<[u8; 32]>,
    expect_v2_marker: bool,
) -> Result<VerificationReport> {
    let dst = crate::db::metadata::Database::open_derived_connection(shadow_path, v2_derived, true)
        .map_err(|e| MigrationError::VerificationFailed(format!("shadow reopen: {e}")))?;

    let src_integrity = integrity_ok(source_conn);
    let dst_integrity = integrity_ok(&dst);
    if !src_integrity || !dst_integrity {
        return Err(MigrationError::VerificationFailed("integrity_check".into()));
    }

    // Schema SQL equivalence (tables, indexes, triggers). With a v2 marker
    // expected, the additive `db_scheme` column is normalized away on both
    // sides (fresh sources have it, legacy sources/shadows gain it via
    // ALTER — either way the marker must be the *only* schema difference).
    let schema_sql =
        "SELECT type||'|'||name||'|'||ifnull(sql,'<null>') FROM sqlite_master ORDER BY type, name";
    let schema_equal = if expect_v2_marker {
        let dump = |c: &Connection| -> Result<Vec<String>> {
            let mut stmt = c
                .prepare(schema_sql)
                .map_err(|e| MigrationError::Database(e.to_string()))?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .map_err(|e| MigrationError::Database(e.to_string()))?;
            Ok(rows
                .filter_map(|r| r.ok())
                .map(|s| s.replace(", db_scheme TEXT", ""))
                .collect())
        };
        dump(source_conn)? == dump(&dst)?
    } else {
        let (s_cnt, s_hash) = hash_query(source_conn, schema_sql)?;
        let (d_cnt, d_hash) = hash_query(&dst, schema_sql)?;
        s_cnt == d_cnt && s_hash == d_hash
    };
    if !schema_equal {
        return Err(MigrationError::VerificationFailed("schema".into()));
    }
    if expect_v2_marker {
        let insp = inspect_db_scheme(&dst)?;
        if insp.marker.as_deref() != Some(DB_SCHEME_VMK_V2) {
            return Err(MigrationError::VerificationFailed(
                "db_scheme marker != vmk-v2".into(),
            ));
        }
    }

    // Per-table streaming content hashes + counts.
    let mut stmt = source_conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")
        .map_err(|e| MigrationError::Database(e.to_string()))?;
    let tables: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(|e| MigrationError::Database(e.to_string()))?
        .filter_map(|r| r.ok())
        .collect();
    drop(stmt);
    let mut checks = Vec::new();
    for t in &tables {
        // With a marker expected, schema_meta is compared without the
        // db_scheme cell (asserted separately above).
        let sql = if expect_v2_marker && t == "schema_meta" {
            "SELECT version, key_fingerprint, created_at FROM schema_meta ORDER BY rowid"
                .to_string()
        } else {
            format!(
                "SELECT * FROM \"{}\" ORDER BY rowid",
                t.replace('"', "\"\"")
            )
        };
        let (sc, sh) = hash_query(source_conn, &sql)?;
        let (dc, dh) = hash_query(&dst, &sql)?;
        let equal = sc == dc && sh == dh;
        checks.push(TableVerification {
            name: t.clone(),
            source_count: sc,
            destination_count: dc,
            hash_equal: equal,
        });
        if !equal {
            return Err(MigrationError::VerificationFailed(format!("table {t}")));
        }
    }

    // Metadata + relationship aggregates (covered by ordered hashes above,
    // asserted explicitly here for plain_sha256 and vault relationships).
    let metadata_equal = ["schema_meta", "key_metadata", "application_settings"]
        .iter()
        .all(|name| checks.iter().any(|c| &c.name == name && c.hash_equal));
    for q in [
        "SELECT vault_id, COUNT(*) FROM encrypted_files GROUP BY vault_id ORDER BY vault_id",
        "SELECT COUNT(*) FROM encrypted_files WHERE plain_sha256 IS NOT NULL",
        "SELECT status, COUNT(*) FROM vaults GROUP BY status ORDER BY status",
        "SELECT kind, COUNT(*) FROM nodes GROUP BY kind ORDER BY kind",
    ] {
        let (sc, sh) = hash_query(source_conn, q)?;
        let (dc, dh) = hash_query(&dst, q)?;
        if sc != dc || sh != dh {
            return Err(MigrationError::VerificationFailed(format!(
                "aggregate: {q}"
            )));
        }
    }

    if !fk_ok(source_conn) || !fk_ok(&dst) {
        return Err(MigrationError::VerificationFailed(
            "foreign_key_check".into(),
        ));
    }

    // Wrong keys must not read the shadow: v1 key and an unrelated key.
    for bad in [v1_derived, &zeroize::Zeroizing::new([0xEEu8; 32])] {
        let conn = crate::db::metadata::Database::open_derived_connection(shadow_path, bad, true)
            .map_err(|e| MigrationError::Database(e.to_string()))?;
        let readable: std::result::Result<i64, rusqlite::Error> =
            conn.query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r.get(0));
        if readable.is_ok() {
            return Err(MigrationError::VerificationFailed(
                "shadow readable with wrong key".into(),
            ));
        }
    }

    Ok(VerificationReport {
        integrity_ok: true,
        schema_equal,
        tables: checks,
        metadata_equal,
        foreign_key_ok: true,
    })
}

fn transition_journal(
    paths: &MigrationPaths,
    journal: &mut MigrationJournal,
    to: MigrationState,
    hook: &Option<&(dyn Fn(FaultPoint) -> Result<()> + '_)>,
) -> Result<()> {
    call_hook(hook, FaultPoint::BeforeJournalUpdate(to))?;
    journal.advance(to, TransitionKind::Forward)?;
    update_journal(&paths.journal, journal)?;
    call_hook(hook, FaultPoint::AfterJournalUpdate(to))?;
    Ok(())
}

/// Build a verified v2 shadow database from the v1 source. The source is
/// opened read-only and never written; no envelope is created here (a valid
/// envelope unwrapping to the supplied VMK/salt must already exist), no
/// backup is created, and nothing is renamed over the source. On failure
/// the current attempt's shadow (and sidecars) are removed; the journal
/// and source are preserved, and the error is reported with the journal
/// left at its last independently-verified state for safe retry.
pub fn build_shadow_database(request: &ShadowBuildRequest<'_>) -> Result<ShadowBuildReport> {
    // Exclusive migration lock for the whole build (never deleted).
    let _lock = acquire_migration_lock(&request.paths.lock)?;
    build_shadow_database_unlocked(request)
}

/// Lock-free core for orchestrators already holding the migration lock.
pub(crate) fn build_shadow_database_unlocked(
    request: &ShadowBuildRequest<'_>,
) -> Result<ShadowBuildReport> {
    let hook = &request.fault_hook;

    let mut shadow_path: Option<PathBuf> = None;
    let mut shadow_verified = false;
    let mut completed = false;
    let result = build_shadow_inner(
        request,
        &mut shadow_path,
        &mut shadow_verified,
        &mut completed,
    );
    if result.is_err() && !completed {
        if let Some(p) = &shadow_path {
            if !shadow_verified {
                remove_shadow_artifacts(p);
            }
        }
    }
    let _ = hook;
    result
}

#[allow(clippy::too_many_arguments)]
fn build_shadow_inner(
    request: &ShadowBuildRequest<'_>,
    shadow_path_slot: &mut Option<PathBuf>,
    shadow_verified: &mut bool,
    completed: &mut bool,
) -> Result<ShadowBuildReport> {
    let paths = &request.paths;
    let hook = &request.fault_hook;

    // --- Preflight: source artifact + disk space (before any journal). ---
    let src_obs = observe_artifact(&paths.database);
    if src_obs.kind != ArtifactKind::RegularFile {
        return Err(MigrationError::InvalidArtifact(paths.database.clone()));
    }
    let source_size = src_obs.size.unwrap_or(0);
    let required = required_disk_bytes(source_size);
    let available = match request.free_space_override {
        Some(v) => v,
        None => available_disk_bytes(parent_or_dot(&paths.database))?,
    };
    if available < required {
        return Err(MigrationError::InsufficientDiskSpace {
            required,
            available,
        });
    }

    // --- Journal: load or create (advisory; cross-checked below). ---
    let fingerprint = crate::db::metadata::compute_fingerprint(request.private_key);
    let mut journal = match observe_artifact(&paths.journal).kind {
        ArtifactKind::Missing => {
            let j = MigrationJournal::new_started(&paths.database, Some(fingerprint.clone()));
            create_journal(&paths.journal, &j)?;
            j
        }
        ArtifactKind::RegularFile => read_journal(&paths.journal)?,
        _ => return Err(MigrationError::InvalidArtifact(paths.journal.clone())),
    };
    if journal.state == MigrationState::VmkV2 {
        return Err(MigrationError::AlreadyMigrated);
    }
    if journal.state == MigrationState::Legacy {
        journal.advance(MigrationState::MigrationStarted, TransitionKind::Forward)?;
        update_journal(&paths.journal, &journal)?;
    }

    // --- Source: read-only v1 open + scheme probe (no writes). ---
    let v1_derived = crate::db::metadata::Database::derive_v1_db_key(request.private_key)?;
    let source_conn =
        crate::db::metadata::Database::open_derived_connection(&paths.database, &v1_derived, true)?;
    source_conn
        .execute_batch("PRAGMA query_only = ON;")
        .map_err(|e| MigrationError::Database(e.to_string()))?;
    let scheme = inspect_db_scheme(&source_conn)?;
    if scheme.marker.as_deref() == Some(DB_SCHEME_VMK_V2) {
        return Err(MigrationError::AlreadyMigrated);
    }
    if let Some(m) = &scheme.marker {
        if m != DB_SCHEME_RSA_V1 {
            return Err(MigrationError::Database("unknown db_scheme marker".into()));
        }
    }
    // Verified read on the source before doing any work.
    source_conn
        .query_row("SELECT version FROM schema_meta LIMIT 1", [], |r| {
            r.get::<_, i64>(0)
        })
        .map_err(|e| MigrationError::Database(e.to_string()))?;
    let source_sha_before = file_sha256(&paths.database)?;

    // --- Envelope: must exist, validate, unwrap to the supplied VMK/salt. ---
    let envelope = match crate::crypto::vmk::read_envelope(&paths.envelope) {
        Ok(e) => e,
        Err(e) => {
            return Err(
                if observe_artifact(&paths.envelope).kind == ArtifactKind::Missing {
                    MigrationError::EnvelopeMissing
                } else {
                    let _ = e;
                    MigrationError::VerificationFailed("envelope invalid".into())
                },
            )
        }
    };
    if !ct_eq(&envelope.db_salt, request.db_salt) {
        return Err(MigrationError::EnvelopeMismatch);
    }
    let unwrapped = crate::crypto::vmk::unwrap_vmk(&envelope, request.private_key)
        .map_err(|_| MigrationError::EnvelopeMismatch)?;
    if !ct_eq(&unwrapped[..], &request.vmk[..]) {
        return Err(MigrationError::EnvelopeMismatch);
    }
    let envelope_key_id_hex = hex::encode(envelope.key_id);
    if let Some(recorded) = &journal.envelope_key_id {
        if recorded != &envelope_key_id_hex {
            return Err(MigrationError::EnvelopeMismatch);
        }
    }
    if journal.state == MigrationState::MigrationStarted {
        journal.envelope_key_id = Some(envelope_key_id_hex.clone());
        transition_journal(paths, &mut journal, MigrationState::EnvelopeVerified, hook)?;
    }

    let v2_derived = crate::crypto::vmk::derive_vmk_db_key(&unwrapped, &envelope.db_salt);

    // --- Resume: a journal-recorded shadow may already be verified. ---
    if let Some(recorded_name) = journal.shadow_file.clone() {
        if !is_basename(&recorded_name) {
            return Err(MigrationError::InvalidArtifact(paths.database.clone()));
        }
        let recorded = paths
            .database
            .parent()
            .map(|p| p.join(&recorded_name))
            .unwrap_or_else(|| PathBuf::from(&recorded_name));
        match observe_artifact(&recorded).kind {
            ArtifactKind::RegularFile => {
                match verify_shadow_databases(
                    &source_conn,
                    &recorded,
                    &v2_derived,
                    &v1_derived,
                    true,
                ) {
                    Ok(verification) => {
                        *shadow_verified = true;
                        *shadow_path_slot = Some(recorded.clone());
                        if journal.state == MigrationState::DatabaseRebuilt {
                            transition_journal(
                                paths,
                                &mut journal,
                                MigrationState::MigrationVerified,
                                hook,
                            )?;
                        }
                        drop(source_conn);
                        let source_sha = file_sha256(&paths.database)?;
                        if source_sha != source_sha_before {
                            return Err(MigrationError::SourceModified);
                        }
                        *completed = true;
                        return Ok(ShadowBuildReport {
                            shadow_path: recorded,
                            journal_state: journal.state,
                            pages_copied: 0,
                            reused_existing_shadow: true,
                            verification,
                            source_sha256: source_sha,
                        });
                    }
                    Err(e) => {
                        if journal.state == MigrationState::MigrationVerified {
                            return Err(e);
                        }
                        // Unsafe/partial recorded shadow: discard (owned by
                        // this migration) and rebuild fresh below.
                        remove_shadow_artifacts(&recorded);
                    }
                }
            }
            ArtifactKind::Missing => {}
            _ => return Err(MigrationError::InvalidArtifact(recorded)),
        }
    }

    // --- Fresh shadow creation (random name, O_EXCL, 0600). ---
    call_hook(hook, FaultPoint::BeforeShadowCreation)?;
    let shadow_path = create_fresh_shadow(&paths.database)?;
    *shadow_path_slot = Some(shadow_path.clone());
    journal.shadow_file = Some(
        shadow_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default(),
    );
    update_journal(&paths.journal, &journal)?;
    call_hook(hook, FaultPoint::AfterShadowCreation)?;

    // --- Destination: v2 key BEFORE backup, production cipher settings. ---
    let mut dst_conn =
        crate::db::metadata::Database::open_derived_connection(&shadow_path, &v2_derived, false)?;
    dst_conn
        .execute_batch("PRAGMA journal_mode = DELETE;")
        .map_err(|e| MigrationError::Database(e.to_string()))?;
    call_hook(hook, FaultPoint::AfterKeyApplication)?;

    // --- Backup copy with bounded steps and bounded Busy/Locked retries. ---
    let mut step_idx: u64 = 0;
    let mut busy_retries: u32 = 0;
    let pages_copied: u64 = {
        let backup = rusqlite::backup::Backup::new(&source_conn, &mut dst_conn)?;
        let pages = loop {
            call_hook(hook, FaultPoint::DuringBackup { step: step_idx })?;
            match backup.step(64) {
                Ok(rusqlite::backup::StepResult::Done) => break backup.progress().pagecount as u64,
                Ok(rusqlite::backup::StepResult::More) => {
                    step_idx += 1;
                    continue;
                }
                Ok(rusqlite::backup::StepResult::Busy)
                | Ok(rusqlite::backup::StepResult::Locked) => {
                    busy_retries += 1;
                    if busy_retries > 200 {
                        return Err(MigrationError::BusyTimeout);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                }
                Ok(_) => return Err(MigrationError::Database("backup step failed".into())),
                Err(e) => return Err(MigrationError::Database(e.to_string())),
            }
        };
        drop(backup);
        pages
    };
    call_hook(hook, FaultPoint::AfterBackup)?;
    drop(dst_conn);
    call_hook(hook, FaultPoint::AfterDestinationClose)?;

    // SQLite sidecars must be gone after a clean close in DELETE mode.
    for suffix in ["-journal", "-wal", "-shm"] {
        if observe_artifact(&appended_suffix(&shadow_path, suffix)).kind
            == ArtifactKind::RegularFile
        {
            return Err(MigrationError::FsyncFailed(format!(
                "shadow sidecar remains: {suffix}"
            )));
        }
    }
    call_hook(hook, FaultPoint::BeforeFsync)?;
    {
        let f = std::fs::File::open(&shadow_path)?;
        f.sync_all()
            .map_err(|e| MigrationError::FsyncFailed(e.to_string()))?;
    }
    fsync_parent(&shadow_path).map_err(|e| match e {
        MigrationError::ParentFsyncFailed(m) => MigrationError::FsyncFailed(m),
        other => other,
    })?;

    // Stamp the v2 scheme marker into the shadow (single transaction:
    // additive column if absent + value) BEFORE final verification, so
    // the marker is covered by it. The source is never marked.
    set_v2_marker(&shadow_path, &v2_derived)?;

    if journal.state == MigrationState::EnvelopeVerified {
        transition_journal(paths, &mut journal, MigrationState::DatabaseRebuilt, hook)?;
    }

    // --- Verification (before migration_verified can be claimed). ---
    call_hook(hook, FaultPoint::DuringVerification)?;
    let verification =
        verify_shadow_databases(&source_conn, &shadow_path, &v2_derived, &v1_derived, true)?;
    *shadow_verified = true;
    call_hook(hook, FaultPoint::AfterVerification)?;

    drop(source_conn);
    let source_sha = file_sha256(&paths.database)?;
    if source_sha != source_sha_before {
        return Err(MigrationError::SourceModified);
    }

    *completed = true;
    if journal.state == MigrationState::DatabaseRebuilt {
        transition_journal(paths, &mut journal, MigrationState::MigrationVerified, hook)?;
    }

    Ok(ShadowBuildReport {
        shadow_path,
        journal_state: journal.state,
        pages_copied,
        reused_existing_shadow: false,
        verification,
        source_sha256: source_sha,
    })
}

fn parent_or_dot(path: &Path) -> &Path {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

/// Create a fresh, empty shadow file beside the database: random
/// unpredictable name, `O_EXCL`, `0600`, parent fsynced.
fn create_fresh_shadow(database_path: &Path) -> Result<PathBuf> {
    let parent = parent_or_dot(database_path);
    let base = database_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "database".to_string());
    let mut last_err: Option<std::io::Error> = None;
    for _ in 0..16 {
        let mut suffix = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut suffix);
        let candidate = parent.join(format!("{base}.v2-shadow-{}", hex::encode(suffix)));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(file) => {
                file.sync_all()
                    .map_err(|e| MigrationError::FsyncFailed(e.to_string()))?;
                drop(file);
                fsync_parent(&candidate).map_err(|e| match e {
                    MigrationError::ParentFsyncFailed(m) => MigrationError::FsyncFailed(m),
                    other => other,
                })?;
                return Ok(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                last_err = Some(e);
                continue;
            }
            Err(e) => return Err(MigrationError::Io(e)),
        }
    }
    Err(MigrationError::Io(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::AlreadyExists, "shadow candidate")
    })))
}

// ---- Phase 2B: database switch & rollback ----

/// Switch/rollback input: same already-unlocked material as the shadow
/// executor (no session getter additions; no VMK exposure beyond the
/// caller's own `Zeroizing` buffer).
pub struct SwitchRequest<'a> {
    pub paths: MigrationPaths,
    pub private_key: &'a crate::crypto::keys::PrivateKey,
    pub vmk: &'a zeroize::Zeroizing<[u8; 32]>,
    pub db_salt: &'a [u8; 32],
    pub fault_hook: Option<&'a (dyn Fn(FaultPoint) -> Result<()> + 'a)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchReport {
    pub backup_path: PathBuf,
    pub envelope_installed: bool,
    pub already_switched: bool,
    pub journal_state: MigrationState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollbackReport {
    pub envelope_removed: bool,
    /// Where the displaced v2 database was preserved, if main had been v2.
    pub preserved_v2_path: Option<PathBuf>,
}

fn probe_readable(path: &Path, derived: &zeroize::Zeroizing<[u8; 32]>) -> bool {
    match crate::db::metadata::Database::open_derived_connection(path, derived, true) {
        Ok(conn) => conn
            .query_row("SELECT COUNT(*) FROM schema_meta", [], |r| {
                r.get::<_, i64>(0)
            })
            .is_ok(),
        Err(_) => false,
    }
}

fn same_inode(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(ma), Ok(mb)) => ma.ino() == mb.ino() && ma.dev() == mb.dev(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        false
    }
}

fn fsync_file(path: &Path) -> Result<()> {
    let f = std::fs::File::open(path)?;
    f.sync_all()
        .map_err(|e| MigrationError::FsyncFailed(e.to_string()))
}

fn fsync_parent_mapped(path: &Path) -> Result<()> {
    fsync_parent(path).map_err(|e| match e {
        MigrationError::ParentFsyncFailed(m) => MigrationError::FsyncFailed(m),
        other => other,
    })
}

fn advance_to(
    paths: &MigrationPaths,
    journal: &mut MigrationJournal,
    target: MigrationState,
    hook: &Option<&(dyn Fn(FaultPoint) -> Result<()> + '_)>,
) -> Result<()> {
    while journal.state != target {
        let next = journal
            .state
            .next_forward()
            .ok_or(MigrationError::InvalidJournal)?;
        transition_journal(paths, journal, next, hook)?;
        if next == MigrationState::VmkV2 {
            break;
        }
    }
    Ok(())
}

fn recorded_shadow_path(paths: &MigrationPaths, journal: &MigrationJournal) -> Result<PathBuf> {
    let name = journal
        .shadow_file
        .as_deref()
        .ok_or(MigrationError::InvalidJournal)?;
    if !is_basename(name) {
        return Err(MigrationError::InvalidArtifact(paths.database.clone()));
    }
    Ok(paths
        .database
        .parent()
        .map(|p| p.join(name))
        .unwrap_or_else(|| PathBuf::from(name)))
}

fn verify_supplied_envelope(
    paths: &MigrationPaths,
    private_key: &crate::crypto::keys::PrivateKey,
    vmk: &[u8; 32],
    db_salt: &[u8; 32],
) -> Result<crate::crypto::vmk::VmkEnvelope> {
    let env = crate::crypto::vmk::read_envelope(&paths.envelope)
        .map_err(|_| MigrationError::VerificationFailed("envelope invalid".into()))?;
    if !ct_eq(&env.db_salt, db_salt) {
        return Err(MigrationError::EnvelopeMismatch);
    }
    if !ct_eq(&env.key_id, &private_key.public_key().fingerprint()) {
        return Err(MigrationError::EnvelopeMismatch);
    }
    let unwrapped = crate::crypto::vmk::unwrap_vmk(&env, private_key)
        .map_err(|_| MigrationError::EnvelopeMismatch)?;
    if !ct_eq(&unwrapped[..], vmk) {
        return Err(MigrationError::EnvelopeMismatch);
    }
    Ok(env)
}

/// Execute the database switch: install (or verify) the VMK envelope,
/// checkpoint any WAL, create the hard-link legacy backup, re-verify the
/// shadow, atomically rename it over the main path, fsync, post-verify,
/// and only then advance the journal to `vmk_v2`.
///
/// Ordering justification: the envelope is installed **before** the rename
/// because it is verified durable key material created from in-memory
/// secrets that would be lost on process death; a crash in that window is
/// recoverable in both directions (the v1 main is untouched, the shadow is
/// still verified, and rollback proves main=v1 before removing the
/// envelope). Switching first would risk a v2 main database with no way
/// to derive its key after a crash. The rename itself is atomic; backup
/// creation via hard link means the main pathname is never absent.
pub fn execute_database_switch(request: &SwitchRequest<'_>) -> Result<SwitchReport> {
    let _lock = acquire_migration_lock(&request.paths.lock)?;
    execute_database_switch_unlocked(request)
}

/// Lock-free core for orchestrators already holding the migration lock.
pub(crate) fn execute_database_switch_unlocked(
    request: &SwitchRequest<'_>,
) -> Result<SwitchReport> {
    switch_inner(request)
}

fn switch_inner(request: &SwitchRequest<'_>) -> Result<SwitchReport> {
    let paths = &request.paths;
    let hook = &request.fault_hook;
    if observe_artifact(&paths.database).kind != ArtifactKind::RegularFile {
        return Err(MigrationError::InvalidArtifact(paths.database.clone()));
    }
    match observe_artifact(&paths.backup).kind {
        ArtifactKind::Missing | ArtifactKind::RegularFile => {}
        _ => return Err(MigrationError::InvalidArtifact(paths.backup.clone())),
    }
    let mut journal = read_journal(&paths.journal)?;
    if !matches!(
        journal.state,
        MigrationState::DatabaseRebuilt | MigrationState::MigrationVerified | MigrationState::VmkV2
    ) {
        return Err(MigrationError::InvalidJournal);
    }
    let v1_derived = crate::db::metadata::Database::derive_v1_db_key(request.private_key)?;
    let main_is_v1 = probe_readable(&paths.database, &v1_derived);

    if !main_is_v1 {
        // Already switched (e.g. crash after rename, or a retry): prove it
        // from artifacts, verify main-vs-backup equivalence, then finalize.
        let env =
            verify_supplied_envelope(paths, request.private_key, request.vmk, request.db_salt)
                .map_err(|e| match e {
                    MigrationError::VerificationFailed(_) => MigrationError::EnvelopeMissing,
                    other => other,
                })?;
        let v2_derived = crate::crypto::vmk::derive_vmk_db_key(request.vmk, &env.db_salt);
        if !probe_readable(&paths.database, &v2_derived) {
            return Err(MigrationError::VerificationFailed(
                "main database opens with neither v1 nor v2 key".into(),
            ));
        }
        if journal.backup_cleaned_at.is_none() {
            if observe_artifact(&paths.backup).kind != ArtifactKind::RegularFile
                || !probe_readable(&paths.backup, &v1_derived)
            {
                return Err(MigrationError::VerificationFailed(
                    "legacy backup missing or unreadable".into(),
                ));
            }
            let backup_conn = crate::db::metadata::Database::open_derived_connection(
                &paths.backup,
                &v1_derived,
                true,
            )?;
            verify_shadow_databases(
                &backup_conn,
                &paths.database,
                &v2_derived,
                &v1_derived,
                true,
            )?;
            drop(backup_conn);
        }
        advance_to(paths, &mut journal, MigrationState::VmkV2, hook)?;
        return Ok(SwitchReport {
            backup_path: paths.backup.clone(),
            envelope_installed: false,
            already_switched: true,
            journal_state: journal.state,
        });
    }

    // Main is v1. The recorded shadow must exist as a regular file.
    let shadow_path = recorded_shadow_path(paths, &journal)?;
    if observe_artifact(&shadow_path).kind != ArtifactKind::RegularFile {
        return Err(MigrationError::InvalidArtifact(shadow_path));
    }

    // WAL checkpoint before backup: the hard-linked backup must contain
    // all committed content, which for a WAL source lives in the -wal file
    // until checkpointed into main. Byte identity is not guaranteed for
    // WAL sources (checkpoint rewrites main); logical content is.
    let wal_path = appended_suffix(&paths.database, "-wal");
    if observe_artifact(&wal_path).kind == ArtifactKind::RegularFile {
        let conn = crate::db::metadata::Database::open_derived_connection(
            &paths.database,
            &v1_derived,
            false,
        )?;
        let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        });
        drop(conn);
        if observe_artifact(&wal_path).kind == ArtifactKind::RegularFile
            && std::fs::metadata(&wal_path).map(|m| m.len()).unwrap_or(1) > 0
        {
            return Err(MigrationError::FsyncFailed(
                "WAL remains after checkpoint".into(),
            ));
        }
        {
            let side = appended_suffix(&paths.database, "-shm");
            if observe_artifact(&side).kind == ArtifactKind::RegularFile {
                return Err(MigrationError::FsyncFailed(
                    "sidecar remains after checkpoint: -shm".into(),
                ));
            }
        }
    }

    // Envelope: install if absent (never overwrite), else verify-to-supplied.
    let mut envelope_installed = false;
    let env = match observe_artifact(&paths.envelope).kind {
        ArtifactKind::Missing => {
            call_hook(hook, FaultPoint::BeforeEnvelopeInstall)?;
            let public = request.private_key.public_key();
            let env = crate::crypto::vmk::wrap_vmk(request.vmk, &public, request.db_salt)
                .map_err(|_| MigrationError::VerificationFailed("envelope wrap failed".into()))?;
            crate::crypto::vmk::write_envelope_atomic(
                &paths.envelope,
                &env,
                request.vmk,
                request.private_key,
                false,
            )
            .map_err(|e| match e {
                crate::crypto::vmk::VmkError::AlreadyExists(p) => MigrationError::AlreadyExists(p),
                crate::crypto::vmk::VmkError::ParentFsyncFailed(m) => {
                    MigrationError::FsyncFailed(m)
                }
                _ => MigrationError::VerificationFailed("envelope install failed".into()),
            })?;
            envelope_installed = true;
            call_hook(hook, FaultPoint::AfterEnvelopeInstall)?;
            env
        }
        ArtifactKind::RegularFile => {
            verify_supplied_envelope(paths, request.private_key, request.vmk, request.db_salt)?
        }
        _ => return Err(MigrationError::InvalidArtifact(paths.envelope.clone())),
    };
    // Journal/envelope correspondence.
    let env_key_id_hex = hex::encode(env.key_id);
    if let Some(recorded) = &journal.envelope_key_id {
        if recorded != &env_key_id_hex {
            return Err(MigrationError::EnvelopeMismatch);
        }
    } else {
        journal.envelope_key_id = Some(env_key_id_hex);
        update_journal(&paths.journal, &journal)?;
    }
    let v2_derived = crate::crypto::vmk::derive_vmk_db_key(request.vmk, request.db_salt);

    // Re-verify the shadow against a fresh read-only source connection,
    // BEFORE creating the backup or touching the main path.
    let source_conn =
        crate::db::metadata::Database::open_derived_connection(&paths.database, &v1_derived, true)?;
    call_hook(hook, FaultPoint::DuringVerification)?;
    verify_shadow_databases(&source_conn, &shadow_path, &v2_derived, &v1_derived, true)?;
    drop(source_conn);

    // Legacy backup: hard link (never overwrite), same-inode verified.
    call_hook(hook, FaultPoint::BeforeBackupLink)?;
    match observe_artifact(&paths.backup).kind {
        ArtifactKind::Missing => {
            std::fs::hard_link(&paths.database, &paths.backup)?;
            call_hook(hook, FaultPoint::AfterBackupLink)?;
            if !same_inode(&paths.database, &paths.backup) {
                return Err(MigrationError::VerificationFailed(
                    "backup is not the same inode as source".into(),
                ));
            }
        }
        ArtifactKind::RegularFile => {
            if !same_inode(&paths.database, &paths.backup) {
                return Err(MigrationError::AlreadyExists(paths.backup.clone()));
            }
            call_hook(hook, FaultPoint::AfterBackupLink)?;
        }
        _ => return Err(MigrationError::InvalidArtifact(paths.backup.clone())),
    }
    call_hook(hook, FaultPoint::BeforeBackupFsync)?;
    fsync_file(&paths.backup)?;
    fsync_parent_mapped(&paths.backup)?;
    call_hook(hook, FaultPoint::AfterBackupFsync)?;

    // Sidecars on the main path must be absent before the rename replaces it.
    // A hot -journal or a non-empty -wal (uncheckpointed frames) is never
    // discarded. A zero-byte -wal (recreated by read-only WAL opens during
    // verification) carries no frames and is removed; -shm is a
    // reconstructible index (nonzero whenever present) and is removed once
    // the WAL is empty/absent. All connections here are closed by us.
    {
        let wal = appended_suffix(&paths.database, "-wal");
        let wal_obs = observe_artifact(&wal);
        let wal_empty = wal_obs.kind != ArtifactKind::RegularFile || wal_obs.size == Some(0);
        for suffix in ["-journal", "-wal", "-shm"] {
            let side = appended_suffix(&paths.database, suffix);
            let obs = observe_artifact(&side);
            if obs.kind == ArtifactKind::RegularFile {
                let removable = (suffix == "-wal" || suffix == "-shm") && wal_empty;
                if removable {
                    std::fs::remove_file(&side)?;
                } else {
                    return Err(MigrationError::FsyncFailed(format!(
                        "main sidecar present pre-switch: {suffix}"
                    )));
                }
            }
        }
    }

    call_hook(hook, FaultPoint::BeforeShadowRename)?;
    std::fs::rename(&shadow_path, &paths.database)?;
    call_hook(hook, FaultPoint::AfterShadowRename)?;
    call_hook(hook, FaultPoint::BeforeParentFsyncAfterSwitch)?;
    fsync_parent_mapped(&paths.database)?;
    call_hook(hook, FaultPoint::AfterParentFsyncAfterSwitch)?;

    // Post-switch verification on the real path.
    call_hook(hook, FaultPoint::BeforePostSwitchVerify)?;
    {
        let main_conn = crate::db::metadata::Database::open_derived_connection(
            &paths.database,
            &v2_derived,
            true,
        )?;
        if !integrity_ok(&main_conn) {
            return Err(MigrationError::VerificationFailed(
                "post-switch integrity_check".into(),
            ));
        }
        let insp = inspect_db_scheme(&main_conn)?;
        if insp.marker.as_deref() != Some(DB_SCHEME_VMK_V2) {
            return Err(MigrationError::VerificationFailed(
                "post-switch marker != vmk-v2".into(),
            ));
        }
        main_conn
            .query_row("SELECT COUNT(*) FROM vaults", [], |r| r.get::<_, i64>(0))
            .map_err(|e| MigrationError::VerificationFailed(format!("post-switch read: {e}")))?;
    }
    if !probe_readable(&paths.backup, &v1_derived) {
        return Err(MigrationError::VerificationFailed(
            "legacy backup unreadable after switch".into(),
        ));
    }
    if probe_readable(&paths.database, &v1_derived) {
        return Err(MigrationError::VerificationFailed(
            "v2 database readable with v1 key".into(),
        ));
    }
    call_hook(hook, FaultPoint::AfterPostSwitchVerify)?;

    advance_to(paths, &mut journal, MigrationState::VmkV2, hook)?;
    Ok(SwitchReport {
        backup_path: paths.backup.clone(),
        envelope_installed,
        already_switched: false,
        journal_state: journal.state,
    })
}

/// Conservative rollback. Proves the current main scheme and the backup
/// independently before touching anything; on ambiguity returns an error
/// with **all artifacts preserved**. The legacy backup is never deleted.
/// Envelope removal happens only after the main path is proven legacy
/// (either it already was, or it was just restored from the backup) and
/// the envelope is proven to be this migration's (unwraps to the supplied
/// VMK/salt for the supplied RSA identity).
pub fn rollback_migration(request: &SwitchRequest<'_>) -> Result<RollbackReport> {
    let _lock = acquire_migration_lock(&request.paths.lock)?;
    rollback_migration_unlocked(request)
}

/// Lock-free core for orchestrators already holding the migration lock.
pub(crate) fn rollback_migration_unlocked(request: &SwitchRequest<'_>) -> Result<RollbackReport> {
    rollback_inner(request)
}

fn rollback_inner(request: &SwitchRequest<'_>) -> Result<RollbackReport> {
    let paths = &request.paths;
    let hook = &request.fault_hook;
    if observe_artifact(&paths.database).kind != ArtifactKind::RegularFile {
        return Err(MigrationError::InvalidArtifact(paths.database.clone()));
    }
    let journal = read_journal(&paths.journal)?;
    if journal.state == MigrationState::Legacy {
        return Err(MigrationError::InvalidJournal);
    }
    let v1_derived = crate::db::metadata::Database::derive_v1_db_key(request.private_key)?;
    let main_is_v1 = probe_readable(&paths.database, &v1_derived);
    let env_present = observe_artifact(&paths.envelope).kind == ArtifactKind::RegularFile;
    if env_present {
        // Prove the envelope is ours before any removal is considered.
        verify_supplied_envelope(paths, request.private_key, request.vmk, request.db_salt)?;
    }
    let backup_present = observe_artifact(&paths.backup).kind == ArtifactKind::RegularFile;
    if backup_present && !probe_readable(&paths.backup, &v1_derived) {
        return Err(MigrationError::VerificationFailed(
            "legacy backup unreadable; preserving all artifacts".into(),
        ));
    }

    let mut preserved_v2_path: Option<PathBuf> = None;
    if !main_is_v1 {
        // Main is (presumably) v2: prove it with the envelope-derived key,
        // preserve the v2 inode under a shadow/rollback name, then atomically
        // replace main with a fresh link to the backup inode. The backup
        // pathname itself is never removed or renamed.
        if !env_present {
            return Err(MigrationError::EnvelopeMismatch);
        }
        let env =
            verify_supplied_envelope(paths, request.private_key, request.vmk, request.db_salt)?;
        let v2_derived = crate::crypto::vmk::derive_vmk_db_key(request.vmk, &env.db_salt);
        if !probe_readable(&paths.database, &v2_derived) {
            return Err(MigrationError::VerificationFailed(
                "main database opens with neither v1 nor v2 key; preserving artifacts".into(),
            ));
        }
        if !backup_present {
            return Err(MigrationError::VerificationFailed(
                "main is v2 but no legacy backup to restore; preserving artifacts".into(),
            ));
        }
        let recorded = recorded_shadow_path(paths, &journal).ok();
        let preserved = match &recorded {
            Some(p) if observe_artifact(p).kind == ArtifactKind::Missing => p.clone(),
            _ => {
                let mut suffix = [0u8; 16];
                rand::rngs::OsRng.fill_bytes(&mut suffix);
                appended_suffix(
                    &paths.database,
                    &format!(".v2-rollback-{}", hex::encode(suffix)),
                )
            }
        };
        std::fs::hard_link(&paths.database, &preserved)?;
        fsync_parent_mapped(&preserved)?;
        let mut rsuffix = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut rsuffix);
        let tmp_restore = appended_suffix(
            &paths.database,
            &format!(".restore-{}", hex::encode(rsuffix)),
        );
        std::fs::hard_link(&paths.backup, &tmp_restore)?;
        call_hook(hook, FaultPoint::BeforeShadowRename)?;
        if let Err(e) = std::fs::rename(&tmp_restore, &paths.database) {
            std::fs::remove_file(&tmp_restore).ok();
            return Err(MigrationError::Io(e));
        }
        call_hook(hook, FaultPoint::AfterShadowRename)?;
        fsync_parent_mapped(&paths.database)?;
        preserved_v2_path = Some(preserved);
        if !probe_readable(&paths.database, &v1_derived) {
            return Err(MigrationError::VerificationFailed(
                "restored main database does not open with v1 key; artifacts preserved".into(),
            ));
        }
    }

    // Main is proven legacy now. Safe to remove our envelope (if any),
    // the recorded shadow, and finally the journal. Backup always stays.
    let mut envelope_removed = false;
    if env_present {
        std::fs::remove_file(&paths.envelope)?;
        envelope_removed = true;
        fsync_parent_mapped(&paths.envelope)?;
    }
    if let Ok(recorded) = recorded_shadow_path(paths, &journal) {
        if observe_artifact(&recorded).kind == ArtifactKind::RegularFile
            && preserved_v2_path.as_deref() != Some(recorded.as_path())
        {
            remove_shadow_artifacts(&recorded);
        }
    }
    if observe_artifact(&paths.journal).kind == ArtifactKind::RegularFile {
        std::fs::remove_file(&paths.journal)?;
        fsync_parent_mapped(&paths.journal)?;
    }
    Ok(RollbackReport {
        envelope_removed,
        preserved_v2_path,
    })
}

// ---- Phase 2C: migration orchestration (CLI-facing core API) ----

#[derive(Debug, Error)]
pub enum MigrateError {
    #[error("authentication failed")]
    AuthFailed,
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("recovery required: {0}")]
    RecoveryRequired(RecoveryClassification),
    #[error("backup cleanup refused: {0}")]
    CleanupRefused(&'static str),
    #[error("{0}")]
    Migration(#[from] MigrationError),
}

pub type MigrateResult<T> = std::result::Result<T, MigrateError>;

impl std::fmt::Display for RecoveryClassification {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.action, self.reason)
    }
}

impl From<crate::error::XyrisError> for MigrateError {
    fn from(e: crate::error::XyrisError) -> Self {
        MigrateError::Migration(MigrationError::Database(e.to_string()))
    }
}

impl From<std::io::Error> for MigrateError {
    fn from(e: std::io::Error) -> Self {
        MigrateError::Migration(MigrationError::Io(e))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigrationOutcome {
    pub backup_path: PathBuf,
    pub already_v2: bool,
    pub resumed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupOutcome {
    pub backup_path: PathBuf,
    pub already_cleaned: bool,
}

fn load_private_key(
    key_path: &Path,
    passphrase: Option<&str>,
) -> std::result::Result<crate::crypto::keys::PrivateKey, MigrateError> {
    crate::crypto::keys::PrivateKey::load(key_path, passphrase).map_err(|e| match e {
        crate::error::XyrisError::InvalidPassphrase | crate::error::XyrisError::KeyParsing(_) => {
            MigrateError::AuthFailed
        }
        crate::error::XyrisError::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
            MigrateError::InvalidInput("key file not found".into())
        }
        _ => MigrateError::AuthFailed,
    })
}

fn paths_for_key(key_path: &Path) -> MigrationPaths {
    let db_path = key_path.with_extension("db");
    let env_path = crate::crypto::vmk::envelope_path_for_key(key_path);
    MigrationPaths::for_database(&db_path, &env_path)
}

fn probe_scheme(
    paths: &MigrationPaths,
    private_key: &crate::crypto::keys::PrivateKey,
) -> DatabaseSchemeObservation {
    let v1 = match crate::db::metadata::Database::derive_v1_db_key(private_key) {
        Ok(v) => v,
        Err(_) => return DatabaseSchemeObservation::Unopenable,
    };
    if probe_readable(&paths.database, &v1) {
        return DatabaseSchemeObservation::LegacyV1;
    }
    if let Ok(env) = crate::crypto::vmk::read_envelope(&paths.envelope) {
        if let Ok(unwrapped) = crate::crypto::vmk::unwrap_vmk(&env, private_key) {
            let v2 = crate::crypto::vmk::derive_vmk_db_key(&unwrapped, &env.db_salt);
            if probe_readable(&paths.database, &v2) {
                return DatabaseSchemeObservation::VmkV2;
            }
        }
    }
    DatabaseSchemeObservation::Unopenable
}

fn classify_current(
    paths: &MigrationPaths,
    private_key: &crate::crypto::keys::PrivateKey,
) -> (ReconciliationReport, RecoveryClassification) {
    let mut report = inspect_artifacts(paths);
    report.database_scheme = probe_scheme(paths, private_key);
    let classification = classify_recovery(&report);
    (report, classification)
}

fn verify_fresh_session_unlock(
    key_path: &Path,
    passphrase: Option<&str>,
) -> std::result::Result<(), MigrateError> {
    let session = crate::session::Session::new();
    session
        .unlock(key_path, passphrase)
        .map_err(|_| MigrateError::AuthFailed)?;
    let ok = session.database().is_some()
        && session
            .key_fingerprint()
            .and_then(|fp| {
                session
                    .database()
                    .and_then(|db| db.get_key_metadata(&fp).ok().flatten())
                    .map(|_| ())
            })
            .is_some();
    session.lock();
    if ok {
        Ok(())
    } else {
        Err(MigrateError::Migration(MigrationError::VerificationFailed(
            "post-migration session verification".into(),
        )))
    }
}

/// Explicit v1 → v2 migration (fresh start or safe resume, dispatched by
/// the recovery classifier on probed artifacts — never by journal alone).
/// Normal unlock never calls this. On an already-v2 vault this verifies
/// the normal session unlock path and reports `already_v2`.
pub fn migrate_vault(key_path: &Path, passphrase: Option<&str>) -> MigrateResult<MigrationOutcome> {
    migrate_vault_with_hook(key_path, passphrase, None)
}

pub fn migrate_vault_with_hook(
    key_path: &Path,
    passphrase: Option<&str>,
    fault_hook: Option<&(dyn Fn(FaultPoint) -> Result<()> + '_)>,
) -> MigrateResult<MigrationOutcome> {
    let paths = paths_for_key(key_path);
    let _lock = acquire_migration_lock(&paths.lock)?;
    if observe_artifact(&paths.database).kind != ArtifactKind::RegularFile {
        return Err(MigrateError::InvalidInput(
            "database not found for key path".into(),
        ));
    }
    let private_key = load_private_key(key_path, passphrase)?;
    let (report, classification) = classify_current(&paths, &private_key);
    let resumed = matches!(report.journal, JournalObservation::Valid(_));
    // Narrow stray-envelope dispatch: a valid envelope over a legacy
    // database with no journal/shadow/backup is startable ONLY when the
    // envelope independently unwraps for this RSA identity (proving it is
    // this vault's envelope, e.g. left by an interrupted install). The
    // journal is created before any further envelope work in proceed.
    if classification.action == RecoveryAction::InconsistentState
        && matches!(report.journal, JournalObservation::Missing)
        && matches!(report.envelope, EnvelopeObservation::Valid { .. })
        && matches!(report.shadow.kind, ArtifactKind::Missing)
        && matches!(report.backup.kind, ArtifactKind::Missing)
        && report.database_scheme == DatabaseSchemeObservation::LegacyV1
        && crate::crypto::vmk::read_envelope(&paths.envelope)
            .and_then(|env| crate::crypto::vmk::unwrap_vmk(&env, &private_key))
            .is_ok()
    {
        return proceed_migration(
            &paths,
            &private_key,
            key_path,
            passphrase,
            fault_hook,
            false,
        );
    }
    match classification.action {
        RecoveryAction::NoMigrationNeeded => {
            verify_fresh_session_unlock(key_path, passphrase)?;
            Ok(MigrationOutcome {
                backup_path: paths.backup.clone(),
                already_v2: true,
                resumed,
            })
        }
        RecoveryAction::MigrationCanStart
        | RecoveryAction::ResumeCopy
        | RecoveryAction::VerifyShadow
        | RecoveryAction::ResumeSwitch => proceed_migration(
            &paths,
            &private_key,
            key_path,
            passphrase,
            fault_hook,
            resumed,
        ),
        RecoveryAction::ManualRecoveryRequired
        | RecoveryAction::InconsistentState
        | RecoveryAction::RestoreLegacy => Err(MigrateError::RecoveryRequired(classification)),
    }
}

fn proceed_migration(
    paths: &MigrationPaths,
    private_key: &crate::crypto::keys::PrivateKey,
    key_path: &Path,
    passphrase: Option<&str>,
    fault_hook: Option<&(dyn Fn(FaultPoint) -> Result<()> + '_)>,
    resumed: bool,
) -> MigrateResult<MigrationOutcome> {
    // Valid unlocked v1 session (fresh legacy only; with an envelope
    // present over a v1 main the normal unlock correctly fails closed and
    // there is no session to protect). Locked and dropped BEFORE any
    // build/switch step so no stale handle can write during migration.
    if observe_artifact(&paths.envelope).kind == ArtifactKind::Missing {
        let session = crate::session::Session::new();
        session
            .unlock(key_path, passphrase)
            .map_err(|_| MigrateError::AuthFailed)?;
        session.lock();
        drop(session);
    }

    // VMK/salt: unwrap the existing envelope, or generate+install fresh.
    // Never regenerate for an existing migration.
    let (vmk, salt) = if observe_artifact(&paths.envelope).kind == ArtifactKind::RegularFile {
        let env = crate::crypto::vmk::read_envelope(&paths.envelope).map_err(|_| {
            MigrateError::RecoveryRequired(RecoveryClassification {
                action: RecoveryAction::InconsistentState,
                reason: "VMK envelope present but invalid",
            })
        })?;
        let unwrapped = crate::crypto::vmk::unwrap_vmk(&env, private_key).map_err(|_| {
            MigrateError::RecoveryRequired(RecoveryClassification {
                action: RecoveryAction::InconsistentState,
                reason: "VMK envelope does not unwrap with this RSA identity",
            })
        })?;
        (unwrapped, env.db_salt)
    } else {
        // Journal FIRST (before envelope install): a crash after install
        // then resumes via the classifier instead of stranding an
        // envelope over a legacy database with no journal.
        if observe_artifact(&paths.journal).kind == ArtifactKind::Missing {
            let fp = crate::db::metadata::compute_fingerprint(private_key);
            let j = MigrationJournal::new_started(&paths.database, Some(fp));
            create_journal(&paths.journal, &j)?;
        }
        let vmk = crate::crypto::vmk::generate_vmk();
        let salt = crate::crypto::vmk::generate_db_salt();
        let env =
            crate::crypto::vmk::wrap_vmk(&vmk, &private_key.public_key(), &salt).map_err(|_| {
                MigrateError::Migration(MigrationError::VerificationFailed(
                    "envelope wrap failed".into(),
                ))
            })?;
        crate::crypto::vmk::write_envelope_atomic(&paths.envelope, &env, &vmk, private_key, false)
            .map_err(|e| match e {
                crate::crypto::vmk::VmkError::AlreadyExists(p) => {
                    MigrateError::Migration(MigrationError::AlreadyExists(p))
                }
                crate::crypto::vmk::VmkError::ParentFsyncFailed(m) => {
                    MigrateError::Migration(MigrationError::FsyncFailed(m))
                }
                _ => MigrateError::Migration(MigrationError::VerificationFailed(
                    "envelope install failed".into(),
                )),
            })?;
        (vmk, salt)
    };

    build_shadow_database_unlocked(&ShadowBuildRequest {
        paths: paths.clone(),
        private_key,
        vmk: &vmk,
        db_salt: &salt,
        free_space_override: None,
        fault_hook,
    })?;
    execute_database_switch_unlocked(&SwitchRequest {
        paths: paths.clone(),
        private_key,
        vmk: &vmk,
        db_salt: &salt,
        fault_hook,
    })?;

    // Fresh normal v2 session unlock is the success criterion.
    verify_fresh_session_unlock(key_path, passphrase)?;
    Ok(MigrationOutcome {
        backup_path: paths.backup.clone(),
        already_v2: false,
        resumed,
    })
}

/// Explicit resume: only valid when a migration journal already exists;
/// dispatch is identical to `migrate_vault`'s safe-resume paths.
pub fn resume_migration(
    key_path: &Path,
    passphrase: Option<&str>,
) -> MigrateResult<MigrationOutcome> {
    let paths = paths_for_key(key_path);
    if observe_artifact(&paths.journal).kind == ArtifactKind::Missing {
        return Err(MigrateError::RecoveryRequired(RecoveryClassification {
            action: RecoveryAction::InconsistentState,
            reason: "no migration in progress to resume; run migrate to start",
        }));
    }
    migrate_vault(key_path, passphrase)
}

/// Explicit rollback of an in-progress or completed-but-not-cleaned
/// migration. Refuses (preserving all artifacts) unless classification
/// and artifact probing prove rollback safe.
pub fn rollback_vault(key_path: &Path, passphrase: Option<&str>) -> MigrateResult<RollbackReport> {
    let paths = paths_for_key(key_path);
    let _lock = acquire_migration_lock(&paths.lock)?;
    if observe_artifact(&paths.database).kind != ArtifactKind::RegularFile {
        return Err(MigrateError::InvalidInput(
            "database not found for key path".into(),
        ));
    }
    let private_key = load_private_key(key_path, passphrase)?;
    let (_report, classification) = classify_current(&paths, &private_key);
    match classification.action {
        RecoveryAction::ManualRecoveryRequired | RecoveryAction::InconsistentState => {
            return Err(MigrateError::RecoveryRequired(classification));
        }
        RecoveryAction::NoMigrationNeeded
        | RecoveryAction::MigrationCanStart
        | RecoveryAction::ResumeCopy
        | RecoveryAction::VerifyShadow
        | RecoveryAction::ResumeSwitch
        | RecoveryAction::RestoreLegacy => {}
    }
    // VMK/salt only if an envelope can be unwrapped; rollback paths that
    // need them re-prove main scheme independently and fail closed.
    let (vmk, salt) = match crate::crypto::vmk::read_envelope(&paths.envelope) {
        Ok(env) => match crate::crypto::vmk::unwrap_vmk(&env, &private_key) {
            Ok(v) => (v, env.db_salt),
            Err(_) => (zeroize::Zeroizing::new([0u8; 32]), [0u8; 32]),
        },
        Err(_) => (zeroize::Zeroizing::new([0u8; 32]), [0u8; 32]),
    };
    Ok(rollback_migration_unlocked(&SwitchRequest {
        paths: paths.clone(),
        private_key: &private_key,
        vmk: &vmk,
        db_salt: &salt,
        fault_hook: None,
    })?)
}

/// Explicit legacy-backup cleanup. Requires `confirmed == true` (the CLI
/// obtains it via an interactive prompt; there is no `--yes` shortcut).
/// Every precondition is re-proved here: v2 main readable with marker,
/// envelope valid+unwrappable for this identity, integrity ok, normal
/// session unlock + representative read, and the backup opens with the
/// v1 key and matches the journal's recorded backup name. Deletion is
/// followed by parent fsync and a journal `backup_cleaned_at` record
/// (state stays `vmk_v2`); an interruption between delete and journal
/// update is finalized idempotently by re-running cleanup.
pub fn cleanup_legacy_backup(
    key_path: &Path,
    passphrase: Option<&str>,
    confirmed: bool,
) -> MigrateResult<CleanupOutcome> {
    let paths = paths_for_key(key_path);
    let _lock = acquire_migration_lock(&paths.lock)?;
    if !confirmed {
        return Err(MigrateError::CleanupRefused(
            "explicit confirmation required",
        ));
    }
    let private_key = load_private_key(key_path, passphrase)?;
    let mut journal = read_journal(&paths.journal)?;
    if journal.state != MigrationState::VmkV2 {
        return Err(MigrateError::CleanupRefused(
            "migration is not complete (journal not vmk_v2)",
        ));
    }
    // Envelope: valid, belongs to this identity, unwraps.
    let env = crate::crypto::vmk::read_envelope(&paths.envelope)
        .map_err(|_| MigrateError::CleanupRefused("VMK envelope missing or invalid"))?;
    if !ct_eq(&env.key_id, &private_key.public_key().fingerprint()) {
        return Err(MigrateError::CleanupRefused(
            "envelope belongs to a different RSA identity",
        ));
    }
    let unwrapped = crate::crypto::vmk::unwrap_vmk(&env, &private_key)
        .map_err(|_| MigrateError::CleanupRefused("envelope does not unwrap"))?;
    let v2_derived = crate::crypto::vmk::derive_vmk_db_key(&unwrapped, &env.db_salt);
    // Main: v2-readable, marker, integrity.
    let main_conn =
        crate::db::metadata::Database::open_derived_connection(&paths.database, &v2_derived, true)
            .map_err(|_| MigrateError::CleanupRefused("main database does not open with v2 key"))?;
    let insp = inspect_db_scheme(&main_conn)?;
    if insp.marker.as_deref() != Some(DB_SCHEME_VMK_V2) {
        return Err(MigrateError::CleanupRefused(
            "main database lacks vmk-v2 marker",
        ));
    }
    if !integrity_ok(&main_conn) {
        return Err(MigrateError::CleanupRefused(
            "main database integrity check failed",
        ));
    }
    drop(main_conn);
    // Normal session unlock + representative read.
    verify_fresh_session_unlock(key_path, passphrase).map_err(|_| {
        MigrateError::CleanupRefused("normal v2 session unlock verification failed")
    })?;

    let backup_obs = observe_artifact(&paths.backup);
    if backup_obs.kind == ArtifactKind::Missing {
        if journal.backup_cleaned_at.is_some() {
            return Ok(CleanupOutcome {
                backup_path: paths.backup.clone(),
                already_cleaned: true,
            });
        }
        // Interrupted cleanup (deleted, journal not yet updated): finalize.
        journal.backup_cleaned_at = Some(unix_now());
        journal.updated_at = unix_now();
        update_journal(&paths.journal, &journal)?;
        return Ok(CleanupOutcome {
            backup_path: paths.backup.clone(),
            already_cleaned: true,
        });
    }
    if backup_obs.kind != ArtifactKind::RegularFile {
        return Err(MigrateError::CleanupRefused(
            "backup path is not a regular file",
        ));
    }
    if let Some(recorded) = &journal.backup_file {
        let actual = paths
            .backup
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if recorded != &actual {
            return Err(MigrateError::CleanupRefused(
                "backup filename does not match journal",
            ));
        }
    }
    let v1_derived = crate::db::metadata::Database::derive_v1_db_key(&private_key)?;
    if !probe_readable(&paths.backup, &v1_derived) {
        return Err(MigrateError::CleanupRefused(
            "legacy backup does not open with v1 key",
        ));
    }
    {
        let bconn = crate::db::metadata::Database::open_derived_connection(
            &paths.backup,
            &v1_derived,
            true,
        )?;
        let binsp = inspect_db_scheme(&bconn)?;
        if binsp.marker.as_deref() == Some(DB_SCHEME_VMK_V2) {
            return Err(MigrateError::CleanupRefused(
                "backup carries a v2 marker; unexpected file",
            ));
        }
    }

    std::fs::remove_file(&paths.backup)?;
    fsync_parent_mapped(&paths.backup)?;
    journal.backup_cleaned_at = Some(unix_now());
    journal.updated_at = unix_now();
    update_journal(&paths.journal, &journal)?;
    Ok(CleanupOutcome {
        backup_path: paths.backup.clone(),
        already_cleaned: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::keys::{generate_rsa_keypair, save_private_key_pem, PrivateKey};
    use crate::db::metadata::Database;

    fn test_paths(dir: &Path) -> MigrationPaths {
        let db = dir.join("key.db");
        let env = dir.join("key.pem.vmk");
        MigrationPaths::for_database(&db, &env)
    }

    fn sample_journal(state: MigrationState) -> MigrationJournal {
        MigrationJournal {
            format: JOURNAL_FORMAT.to_string(),
            version: JOURNAL_VERSION,
            migration_id: "0123456789abcdef0123456789abcdef".to_string(),
            state,
            source_database: "key.db".to_string(),
            source_fingerprint: Some("fedcba9876543210fedcba9876543210".to_string()),
            envelope_key_id: None,
            shadow_file: None,
            backup_file: None,
            backup_cleaned_at: None,
            created_at: 1_700_000_000,
            updated_at: 1_700_000_000,
        }
    }

    #[test]
    fn journal_roundtrip_and_atomic_update() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(dir.path());
        let mut j = sample_journal(MigrationState::MigrationStarted);
        create_journal(&paths.journal, &j).unwrap();
        assert_eq!(read_journal(&paths.journal).unwrap(), j);

        j.advance(MigrationState::EnvelopeVerified, TransitionKind::Forward)
            .unwrap();
        update_journal(&paths.journal, &j).unwrap();
        assert_eq!(read_journal(&paths.journal).unwrap(), j);

        // Permissions 0600 on Unix.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&paths.journal)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn journal_create_refuses_existing_and_update_refuses_wrong_id() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(dir.path());
        let j = sample_journal(MigrationState::MigrationStarted);
        create_journal(&paths.journal, &j).unwrap();
        let before = std::fs::read(&paths.journal).unwrap();

        // Second create must not replace the existing journal.
        let j2 = sample_journal(MigrationState::MigrationStarted);
        assert!(matches!(
            create_journal(&paths.journal, &j2),
            Err(MigrationError::AlreadyExists(_))
        ));
        assert_eq!(std::fs::read(&paths.journal).unwrap(), before);

        // Update with a different migration_id must be refused, file intact.
        let mut foreign = sample_journal(MigrationState::EnvelopeVerified);
        foreign.migration_id = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_string();
        assert!(matches!(
            update_journal(&paths.journal, &foreign),
            Err(MigrationError::JournalIdMismatch)
        ));
        assert_eq!(std::fs::read(&paths.journal).unwrap(), before);
    }

    #[test]
    fn journal_corrupt_truncated_unknown_and_oversized() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(dir.path());
        let good =
            serde_json::to_vec_pretty(&sample_journal(MigrationState::Legacy).to_raw()).unwrap();

        // Corrupt JSON.
        std::fs::write(&paths.journal, b"{not json").unwrap();
        assert!(matches!(
            read_journal(&paths.journal),
            Err(MigrationError::InvalidJournal)
        ));

        // Truncated.
        std::fs::write(&paths.journal, &good[..good.len() / 2]).unwrap();
        assert!(matches!(
            read_journal(&paths.journal),
            Err(MigrationError::InvalidJournal)
        ));

        // Unknown version.
        let mut v: serde_json::Value = serde_json::from_slice(&good).unwrap();
        v["version"] = serde_json::json!(99);
        std::fs::write(&paths.journal, serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(matches!(
            read_journal(&paths.journal),
            Err(MigrationError::UnsupportedJournalVersion(99))
        ));

        // Unknown state.
        let mut v: serde_json::Value = serde_json::from_slice(&good).unwrap();
        v["state"] = serde_json::json!("half_migrated");
        std::fs::write(&paths.journal, serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(matches!(
            read_journal(&paths.journal),
            Err(MigrationError::UnknownJournalState(_))
        ));

        // Oversized.
        std::fs::write(&paths.journal, vec![b'x'; MAX_JOURNAL_LEN + 1]).unwrap();
        assert!(matches!(
            read_journal(&paths.journal),
            Err(MigrationError::InvalidJournal)
        ));
    }

    #[test]
    fn journal_interrupted_temp_write_does_not_affect_journal() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(dir.path());
        let j = sample_journal(MigrationState::MigrationStarted);
        create_journal(&paths.journal, &j).unwrap();
        // Simulate an interrupted later update: a stray temp sibling remains.
        std::fs::write(
            dir.path().join(".key.db.migration-journal.tmpdeadbeef"),
            b"partial",
        )
        .unwrap();
        assert_eq!(read_journal(&paths.journal).unwrap(), j);
        // Inspection must not be confused by the stray temp file.
        let report = inspect_artifacts(&paths);
        assert!(matches!(report.journal, JournalObservation::Valid(_)));
    }

    #[test]
    fn state_machine_valid_and_invalid_transitions() {
        use MigrationState as S;
        let forward = [
            (S::Legacy, S::MigrationStarted),
            (S::MigrationStarted, S::EnvelopeVerified),
            (S::EnvelopeVerified, S::DatabaseRebuilt),
            (S::DatabaseRebuilt, S::MigrationVerified),
            (S::MigrationVerified, S::VmkV2),
        ];
        for (a, b) in forward {
            assert!(
                validate_transition(a, b, TransitionKind::Forward).is_ok(),
                "{a}->{b}"
            );
        }
        // Recovery aborts to legacy from every in-progress state.
        for from in [
            S::MigrationStarted,
            S::EnvelopeVerified,
            S::DatabaseRebuilt,
            S::MigrationVerified,
        ] {
            assert!(validate_transition(from, S::Legacy, TransitionKind::RecoveryAbort).is_ok());
        }
        // Invalid: backward as forward, skipped, self, from terminal, abort to non-legacy.
        let invalid = [
            (S::MigrationStarted, S::Legacy, TransitionKind::Forward),
            (S::Legacy, S::EnvelopeVerified, TransitionKind::Forward),
            (S::Legacy, S::DatabaseRebuilt, TransitionKind::Forward),
            (
                S::MigrationStarted,
                S::MigrationStarted,
                TransitionKind::Forward,
            ),
            (S::VmkV2, S::Legacy, TransitionKind::RecoveryAbort),
            (S::VmkV2, S::VmkV2, TransitionKind::Forward),
            (
                S::EnvelopeVerified,
                S::MigrationVerified,
                TransitionKind::RecoveryAbort,
            ),
            (S::Legacy, S::Legacy, TransitionKind::RecoveryAbort),
        ];
        for (a, b, k) in invalid {
            assert!(validate_transition(a, b, k).is_err(), "{a}->{b} {k:?}");
        }
        // Journal.advance enforces the same rules. Unknown states are
        // rejected at parse time (covered in journal tests).
        assert!(S::parse("nonsense").is_err());
    }

    fn write_valid_envelope(dir: &Path) -> (PathBuf, MigrationPaths) {
        let (priv_key, pub_key) = generate_rsa_keypair(2048).unwrap();
        let key_path = dir.join("key.pem");
        save_private_key_pem(&priv_key, &key_path, Some("pw-test")).unwrap();
        let vmk = crate::crypto::vmk::generate_vmk();
        let salt = crate::crypto::vmk::generate_db_salt();
        let env = crate::crypto::vmk::wrap_vmk(&vmk, &pub_key, &salt).unwrap();
        let paths = test_paths(dir);
        crate::crypto::vmk::write_envelope_atomic(&paths.envelope, &env, &vmk, &priv_key, false)
            .unwrap();
        (key_path, paths)
    }

    #[test]
    fn artifact_inspection_missing_regular_and_kinds() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(dir.path());
        let report = inspect_artifacts(&paths);
        assert_eq!(report.database.kind, ArtifactKind::Missing);
        assert_eq!(report.envelope, EnvelopeObservation::Missing);
        assert_eq!(report.journal, JournalObservation::Missing);

        std::fs::write(&paths.database, b"x").unwrap();
        std::fs::write(&paths.shadow, b"partial").unwrap();
        let report = inspect_artifacts(&paths);
        assert_eq!(report.database.kind, ArtifactKind::RegularFile);
        assert_eq!(report.shadow.kind, ArtifactKind::RegularFile);
        assert_eq!(report.shadow.size, Some(7));
    }

    #[test]
    fn artifact_inspection_symlinks_dirs_and_invalid_envelope() {
        let dir = tempfile::tempdir().unwrap();
        let paths = test_paths(dir.path());
        std::fs::write(&paths.database, b"x").unwrap();

        // Directory at shadow path.
        std::fs::create_dir(&paths.shadow).unwrap();
        // Broken symlink at backup path.
        #[cfg(unix)]
        std::os::unix::fs::symlink("nowhere", &paths.backup).unwrap();
        // Garbage envelope (regular file, invalid content).
        std::fs::write(&paths.envelope, b"garbage").unwrap();

        let report = inspect_artifacts(&paths);
        assert_eq!(report.shadow.kind, ArtifactKind::Directory);
        #[cfg(unix)]
        assert_eq!(report.backup.kind, ArtifactKind::Symlink);
        assert_eq!(report.envelope, EnvelopeObservation::Invalid);
        assert_eq!(
            classify_recovery(&report).action,
            RecoveryAction::ManualRecoveryRequired
        );
    }

    #[test]
    fn artifact_inspection_valid_envelope() {
        let dir = tempfile::tempdir().unwrap();
        let (_key, paths) = write_valid_envelope(dir.path());
        std::fs::write(&paths.database, b"x").unwrap();
        let report = inspect_artifacts(&paths);
        match &report.envelope {
            EnvelopeObservation::Valid { key_id_hex } => assert_eq!(key_id_hex.len(), 32),
            other => panic!("expected Valid envelope, got {other:?}"),
        }
    }

    fn base_report() -> ReconciliationReport {
        ReconciliationReport {
            database: ArtifactObservation {
                path: PathBuf::from("key.db"),
                kind: ArtifactKind::RegularFile,
                size: Some(1),
            },
            envelope: EnvelopeObservation::Missing,
            shadow: ArtifactObservation {
                path: PathBuf::from("key.db.v2-shadow"),
                kind: ArtifactKind::Missing,
                size: None,
            },
            backup: ArtifactObservation {
                path: PathBuf::from("key.db.legacy.bak"),
                kind: ArtifactKind::Missing,
                size: None,
            },
            journal: JournalObservation::Missing,
            database_scheme: DatabaseSchemeObservation::LegacyV1,
        }
    }

    fn valid_env(r: &mut ReconciliationReport) {
        r.envelope = EnvelopeObservation::Valid {
            key_id_hex: "00".repeat(16),
        };
    }

    #[test]
    fn recovery_classification_matrix() {
        use DatabaseSchemeObservation as P;
        use MigrationState as S;
        use RecoveryAction as A;

        // No journal + legacy + clean => can start.
        let r = base_report();
        assert_eq!(classify_recovery(&r).action, A::MigrationCanStart);

        // No journal + steady v2 => no action.
        let mut r = base_report();
        r.database_scheme = P::VmkV2;
        valid_env(&mut r);
        assert_eq!(classify_recovery(&r).action, A::NoMigrationNeeded);

        // No journal + valid env over legacy => inconsistent.
        let mut r = base_report();
        valid_env(&mut r);
        assert_eq!(classify_recovery(&r).action, A::InconsistentState);

        // migration_started + legacy => can start; + shadow => resume copy.
        let mut r = base_report();
        r.journal = JournalObservation::Valid(Box::new(sample_journal(S::MigrationStarted)));
        assert_eq!(classify_recovery(&r).action, A::MigrationCanStart);
        r.shadow.kind = ArtifactKind::RegularFile;
        assert_eq!(classify_recovery(&r).action, A::ResumeCopy);

        // envelope_verified + legacy + valid env => resume copy.
        let mut r = base_report();
        r.journal = JournalObservation::Valid(Box::new(sample_journal(S::EnvelopeVerified)));
        valid_env(&mut r);
        assert_eq!(classify_recovery(&r).action, A::ResumeCopy);

        // database_rebuilt + legacy + shadow => verify shadow.
        let mut r = base_report();
        r.journal = JournalObservation::Valid(Box::new(sample_journal(S::DatabaseRebuilt)));
        valid_env(&mut r);
        r.shadow.kind = ArtifactKind::RegularFile;
        assert_eq!(classify_recovery(&r).action, A::VerifyShadow);

        // database_rebuilt but main already v2 => no action (journal lag).
        let mut r = base_report();
        r.journal = JournalObservation::Valid(Box::new(sample_journal(S::DatabaseRebuilt)));
        r.database_scheme = P::VmkV2;
        valid_env(&mut r);
        assert_eq!(classify_recovery(&r).action, A::NoMigrationNeeded);

        // migration_verified + v2 + backup => no migration needed (cleanup pending).
        let mut r = base_report();
        r.journal = JournalObservation::Valid(Box::new(sample_journal(S::MigrationVerified)));
        r.database_scheme = P::VmkV2;
        valid_env(&mut r);
        r.backup.kind = ArtifactKind::RegularFile;
        assert_eq!(classify_recovery(&r).action, A::NoMigrationNeeded);

        // vmk_v2 consistent (backup retained) => no action; without the
        // backup Phase 2B completion is inconsistent; contradictory => inconsistent.
        let mut r = base_report();
        r.journal = JournalObservation::Valid(Box::new(sample_journal(S::VmkV2)));
        r.database_scheme = P::VmkV2;
        valid_env(&mut r);
        r.backup.kind = ArtifactKind::RegularFile;
        assert_eq!(classify_recovery(&r).action, A::NoMigrationNeeded);
        let mut r = base_report();
        r.journal = JournalObservation::Valid(Box::new(sample_journal(S::VmkV2)));
        r.database_scheme = P::VmkV2;
        valid_env(&mut r);
        assert_eq!(classify_recovery(&r).action, A::InconsistentState);
        let mut r = base_report();
        r.journal = JournalObservation::Valid(Box::new(sample_journal(S::VmkV2)));
        assert_eq!(classify_recovery(&r).action, A::InconsistentState);

        // Invalid journal / invalid envelope / missing database.
        let mut r = base_report();
        r.journal = JournalObservation::Invalid;
        assert_eq!(classify_recovery(&r).action, A::InconsistentState);
        let mut r = base_report();
        r.envelope = EnvelopeObservation::Invalid;
        assert_eq!(classify_recovery(&r).action, A::InconsistentState);
        let mut r = base_report();
        r.database.kind = ArtifactKind::Missing;
        assert_eq!(classify_recovery(&r).action, A::ManualRecoveryRequired);

        // Not probed => inconsistent (never guess the scheme).
        let mut r = base_report();
        r.database_scheme = P::NotProbed;
        assert_eq!(classify_recovery(&r).action, A::InconsistentState);
    }

    #[test]
    fn scheme_classification_rules() {
        assert_eq!(
            classify_scheme(Some("rsa-v1"), true, false),
            SchemeClassification::LegacyV1
        );
        assert_eq!(
            classify_scheme(Some("rsa-v1"), true, true),
            SchemeClassification::Mismatch
        );
        assert_eq!(
            classify_scheme(Some("vmk-v2"), true, true),
            SchemeClassification::VmkV2
        );
        assert_eq!(
            classify_scheme(Some("vmk-v2"), true, false),
            SchemeClassification::Mismatch
        );
        assert_eq!(
            classify_scheme(Some("bogus"), true, false),
            SchemeClassification::UnknownMarker
        );
        assert_eq!(
            classify_scheme(None, false, false),
            SchemeClassification::Unmarked
        );
        assert_eq!(
            classify_scheme(None, false, true),
            SchemeClassification::Mismatch
        );
        assert_eq!(
            classify_scheme(None, true, false),
            SchemeClassification::Unmarked
        );
    }

    #[test]
    fn scheme_inspection_on_temp_databases() {
        let dir = tempfile::tempdir().unwrap();
        // Production v1 database: no db_scheme column (Unmarked).
        let (priv_key, _) = generate_rsa_keypair(2048).unwrap();
        let db_path = dir.path().join("key.db");
        let _db = Database::open_encrypted(&db_path, &priv_key).unwrap();
        let key_hex = "11".repeat(32);
        // Reopen raw with a *different* key would fail reads; instead create
        // raw fixture DBs with a known test key for inspection purposes.
        let raw_path = dir.path().join("raw.db");
        {
            let conn = Connection::open(&raw_path).unwrap();
            conn.execute_batch(&format!("PRAGMA key = \"x'{key_hex}'\";"))
                .unwrap();
            conn.execute_batch(
                "CREATE TABLE schema_meta (version INTEGER PRIMARY KEY DEFAULT 2, key_fingerprint TEXT NOT NULL, created_at INTEGER NOT NULL);\
                 INSERT INTO schema_meta VALUES (2,'fp-raw',1700000000);",
            ).unwrap();
        }
        let conn = Connection::open(&raw_path).unwrap();
        conn.execute_batch(&format!("PRAGMA key = \"x'{key_hex}'\";"))
            .unwrap();
        let insp = inspect_db_scheme(&conn).unwrap();
        assert!(!insp.column_present);
        assert_eq!(insp.marker, None);
        assert_eq!(insp.key_fingerprint.as_deref(), Some("fp-raw"));
        assert_eq!(
            classify_scheme(insp.marker.as_deref(), insp.column_present, false),
            SchemeClassification::Unmarked
        );

        // Add the marker column (as the future migration will) and set v2.
        conn.execute_batch("ALTER TABLE schema_meta ADD COLUMN db_scheme TEXT; UPDATE schema_meta SET db_scheme='vmk-v2';").unwrap();
        let insp = inspect_db_scheme(&conn).unwrap();
        assert!(insp.column_present);
        assert_eq!(insp.marker.as_deref(), Some("vmk-v2"));
        assert_eq!(
            classify_scheme(insp.marker.as_deref(), insp.column_present, true),
            SchemeClassification::VmkV2
        );
    }

    #[test]
    fn backup_api_usable_from_production_crate() {
        // Minimal Phase 0 regression: production crate (with `backup`
        // feature) can copy a keyed DB to a differently-keyed destination,
        // and the destination is readable only under the new key.
        let dir = tempfile::tempdir().unwrap();
        let src_path = dir.path().join("src.db");
        let dst_path = dir.path().join("dst.db");
        let k1 = "11".repeat(32);
        let k2 = "22".repeat(32);
        {
            let conn = Connection::open(&src_path).unwrap();
            conn.execute_batch(&format!("PRAGMA key = \"x'{k1}'\"; CREATE TABLE t (v TEXT); INSERT INTO t VALUES ('hello');")).unwrap();
        }
        let result = (|| -> Result<()> {
            let sconn = Connection::open(&src_path)?;
            sconn.execute_batch(&format!("PRAGMA key = \"x'{k1}'\";"))?;
            let mut dconn = Connection::open(&dst_path)?;
            dconn.execute_batch(&format!("PRAGMA key = \"x'{k2}'\";"))?;
            use rusqlite::backup::StepResult;
            let backup = rusqlite::backup::Backup::new(&sconn, &mut dconn)?;
            loop {
                match backup.step(10)? {
                    StepResult::Done => break,
                    StepResult::More => continue,
                    StepResult::Busy => std::thread::sleep(std::time::Duration::from_millis(5)),
                    _ => return Err(MigrationError::InvalidJournal),
                }
            }
            Ok(())
        })();
        assert!(result.is_ok(), "backup failed: {result:?}");

        let conn = Connection::open(&dst_path).unwrap();
        conn.execute_batch(&format!("PRAGMA key = \"x'{k2}'\";"))
            .unwrap();
        let v: String = conn.query_row("SELECT v FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(v, "hello");

        let conn = Connection::open(&dst_path).unwrap();
        conn.execute_batch(&format!("PRAGMA key = \"x'{k1}'\";"))
            .unwrap();
        assert!(conn
            .query_row("SELECT v FROM t", [], |r| r.get::<_, String>(0))
            .is_err());
    }

    // ---- Phase 2A: shadow executor tests ----

    struct Fixture {
        dir: tempfile::TempDir,
        paths: MigrationPaths,
        priv_key: PrivateKey,
        vmk: zeroize::Zeroizing<[u8; 32]>,
        salt: [u8; 32],
        source_sha: String,
    }

    fn make_fixture(wal: bool, big: bool) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let (priv_key, pub_key) = generate_rsa_keypair(2048).unwrap();
        let key_path = dir.path().join("key.pem");
        save_private_key_pem(&priv_key, &key_path, Some("pw-test")).unwrap();
        let paths = test_paths(dir.path());
        let fp = crate::db::metadata::compute_fingerprint(&priv_key);
        let v1 = Database::derive_v1_db_key(&priv_key).unwrap();
        {
            let conn = Database::open_derived_connection(&paths.database, &v1, false).unwrap();
            if wal {
                conn.execute_batch("PRAGMA journal_mode = WAL;").unwrap();
            } else {
                conn.execute_batch("PRAGMA journal_mode = DELETE;").unwrap();
            }
            conn.execute_batch(crate::db::schema::SCHEMA).unwrap();
            conn.execute_batch(&format!(
                "INSERT INTO schema_meta (version, key_fingerprint, created_at) VALUES (2,'{fp}',1700000000);\
                 INSERT INTO key_metadata VALUES (1,'{fp}','PEM',2048,1700000000,'RSA key');\
                 INSERT INTO application_settings VALUES ('theme','dark');\
                 INSERT INTO vaults VALUES (1,'{fp}','/vault/a','complete',1700000001,1700000002);\
                 INSERT INTO nodes VALUES (1,1,NULL,'dir','root-a');\
                 INSERT INTO nodes VALUES (2,1,1,'file','a.txt');\
                 CREATE TRIGGER trg_test AFTER INSERT ON nodes BEGIN \
                   INSERT INTO operations (vault_id,operation_type,source_path,dest_path,file_count,bytes_processed,status,started_at) \
                   VALUES (NEW.vault_id,'node',NEW.original_name,'',0,0,'complete',1700000000); END;"
            )).unwrap();
            for i in 0..10 {
                conn.execute(
                    "INSERT INTO nodes VALUES (?1,1,1,'file',?2)",
                    rusqlite::params![10 + i, format!("f{i}")],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO encrypted_files VALUES (?1,?2,1,?3,?4,?5,'encrypted',?6,1700000100,?7)",
                    rusqlite::params![
                        100 + i,
                        10 + i,
                        format!("f{i}.ciphernest"),
                        format!("f{i}"),
                        1000 + i,
                        fp,
                        Some(format!("{:064x}", i * 31))
                    ],
                )
                .unwrap();
            }
            if big {
                conn.execute_batch("CREATE TABLE big_blobs (id INTEGER PRIMARY KEY, data BLOB);")
                    .unwrap();
                for i in 0..150 {
                    let blob = vec![(i % 251) as u8; 32 * 1024];
                    conn.execute(
                        "INSERT INTO big_blobs VALUES (?1,?2)",
                        rusqlite::params![i, blob],
                    )
                    .unwrap();
                }
            }
        }
        let vmk = crate::crypto::vmk::generate_vmk();
        let salt = crate::crypto::vmk::generate_db_salt();
        let env = crate::crypto::vmk::wrap_vmk(&vmk, &pub_key, &salt).unwrap();
        crate::crypto::vmk::write_envelope_atomic(&paths.envelope, &env, &vmk, &priv_key, false)
            .unwrap();
        let source_sha = file_sha256(&paths.database).unwrap();
        Fixture {
            dir,
            paths,
            priv_key,
            vmk,
            salt,
            source_sha,
        }
    }

    fn request<'a>(fx: &'a Fixture) -> ShadowBuildRequest<'a> {
        ShadowBuildRequest {
            paths: fx.paths.clone(),
            private_key: &fx.priv_key,
            vmk: &fx.vmk,
            db_salt: &fx.salt,
            free_space_override: None,
            fault_hook: None,
        }
    }

    fn source_opens_v1(fx: &Fixture) -> bool {
        let v1 = Database::derive_v1_db_key(&fx.priv_key).unwrap();
        match Database::open_derived_connection(&fx.paths.database, &v1, true) {
            Ok(conn) => conn
                .query_row("SELECT COUNT(*) FROM schema_meta", [], |r| {
                    r.get::<_, i64>(0)
                })
                .is_ok(),
            Err(_) => false,
        }
    }

    fn classify_with(
        fx_paths: &MigrationPaths,
        scheme: DatabaseSchemeObservation,
    ) -> RecoveryAction {
        let mut report = inspect_artifacts(fx_paths);
        report.database_scheme = scheme;
        classify_recovery(&report).action
    }

    fn assert_source_intact(fx: &Fixture) {
        assert_eq!(file_sha256(&fx.paths.database).unwrap(), fx.source_sha);
        assert!(source_opens_v1(fx));
        assert_eq!(
            observe_artifact(&fx.paths.backup).kind,
            ArtifactKind::Missing
        );
    }

    #[test]
    fn shadow_build_success_and_idempotent_retry() {
        let fx = make_fixture(false, false);
        let report = build_shadow_database(&request(&fx)).unwrap();
        assert_eq!(report.journal_state, MigrationState::MigrationVerified);
        assert!(!report.reused_existing_shadow);
        assert!(report.verification.integrity_ok);
        assert!(report.verification.schema_equal);
        assert!(report.verification.tables.iter().all(|t| t.hash_equal));
        assert_eq!(report.source_sha256, fx.source_sha);
        assert_eq!(
            observe_artifact(&report.shadow_path).kind,
            ArtifactKind::RegularFile
        );
        assert_eq!(
            observe_artifact(&fx.paths.backup).kind,
            ArtifactKind::Missing
        );
        assert_eq!(
            read_journal(&fx.paths.journal).unwrap().state,
            MigrationState::MigrationVerified
        );
        assert_source_intact(&fx);

        // Retry: verified shadow is reused, not recopied. (Done BEFORE any
        // production-API reopen below: open_encrypted_vmk rewrites
        // created_at timestamps, which would legitimately diverge the
        // shadow from the source snapshot.)
        let report2 = build_shadow_database(&request(&fx)).unwrap();
        assert!(report2.reused_existing_shadow);
        assert_eq!(report2.shadow_path, report.shadow_path);
        assert_source_intact(&fx);

        // Shadow opens through the production v2 API.
        let derived = crate::crypto::vmk::derive_vmk_db_key(&fx.vmk, &fx.salt);
        let fp = crate::db::metadata::compute_fingerprint(&fx.priv_key);
        let db = Database::open_encrypted_vmk(&report.shadow_path, &derived, &fp, 2048).unwrap();
        assert!(db.get_setting("theme").is_ok());
        drop(db);
    }

    #[test]
    fn shadow_fault_injection_preserves_source_and_recovers() {
        use MigrationState as S;
        let points = [
            FaultPoint::BeforeShadowCreation,
            FaultPoint::AfterShadowCreation,
            FaultPoint::AfterKeyApplication,
            FaultPoint::DuringBackup { step: 0 },
            FaultPoint::AfterBackup,
            FaultPoint::AfterDestinationClose,
            FaultPoint::BeforeFsync,
            FaultPoint::DuringVerification,
            FaultPoint::AfterVerification,
            FaultPoint::BeforeJournalUpdate(S::EnvelopeVerified),
            FaultPoint::AfterJournalUpdate(S::EnvelopeVerified),
            FaultPoint::BeforeJournalUpdate(S::DatabaseRebuilt),
            FaultPoint::AfterJournalUpdate(S::DatabaseRebuilt),
            FaultPoint::BeforeJournalUpdate(S::MigrationVerified),
        ];
        for point in points {
            let fx = make_fixture(false, false);
            std::fs::write(fx.dir.path().join("unrelated.txt"), b"keep me").unwrap();
            let hook = move |p: FaultPoint| -> Result<()> {
                if p == point {
                    Err(MigrationError::Database("injected fault".into()))
                } else {
                    Ok(())
                }
            };
            let mut req = request(&fx);
            req.fault_hook = Some(&hook);
            let err = build_shadow_database(&req).unwrap_err();
            assert!(
                matches!(err, MigrationError::Database(_)),
                "{point:?}: {err:?}"
            );
            assert_source_intact(&fx);
            assert_eq!(
                std::fs::read(fx.dir.path().join("unrelated.txt")).unwrap(),
                b"keep me"
            );
            let action = classify_with(&fx.paths, DatabaseSchemeObservation::LegacyV1);
            assert!(
                matches!(
                    action,
                    RecoveryAction::ResumeCopy
                        | RecoveryAction::MigrationCanStart
                        | RecoveryAction::VerifyShadow
                ),
                "{point:?} classified as {action:?}"
            );
            // Retry without the fault succeeds with a fresh shadow.
            let report = build_shadow_database(&request(&fx)).unwrap();
            assert_eq!(report.journal_state, MigrationState::MigrationVerified);
            assert_source_intact(&fx);
        }
    }

    #[test]
    fn shadow_fault_after_final_journal_update_retries_as_reused() {
        let fx = make_fixture(false, false);
        let hook = |p: FaultPoint| -> Result<()> {
            if p == FaultPoint::AfterJournalUpdate(MigrationState::MigrationVerified) {
                Err(MigrationError::Database("injected fault".into()))
            } else {
                Ok(())
            }
        };
        let mut req = request(&fx);
        req.fault_hook = Some(&hook);
        assert!(build_shadow_database(&req).is_err());
        assert_eq!(
            read_journal(&fx.paths.journal).unwrap().state,
            MigrationState::MigrationVerified
        );
        assert_source_intact(&fx);
        let report = build_shadow_database(&request(&fx)).unwrap();
        assert!(report.reused_existing_shadow);
    }

    #[test]
    fn shadow_disk_preflight_refuses_without_artifacts() {
        let fx = make_fixture(false, false);
        let mut req = request(&fx);
        req.free_space_override = Some(0);
        assert!(matches!(
            build_shadow_database(&req),
            Err(MigrationError::InsufficientDiskSpace { .. })
        ));
        assert_source_intact(&fx);
        assert_eq!(
            observe_artifact(&fx.paths.journal).kind,
            ArtifactKind::Missing
        );
        let shadows: Vec<_> = std::fs::read_dir(fx.dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("v2-shadow"))
            .collect();
        assert!(shadows.is_empty());
    }

    #[test]
    fn shadow_concurrent_lock_refused_then_released() {
        let fx = make_fixture(false, false);
        let lock = acquire_migration_lock(&fx.paths.lock).unwrap();
        assert!(matches!(
            build_shadow_database(&request(&fx)),
            Err(MigrationError::Locked)
        ));
        drop(lock);
        assert!(build_shadow_database(&request(&fx)).is_ok());
        assert_source_intact(&fx);
    }

    #[test]
    fn shadow_symlink_lock_and_journal_fail_closed() {
        #[cfg(unix)]
        {
            let fx = make_fixture(false, false);
            std::os::unix::fs::symlink("target", &fx.paths.lock).unwrap();
            assert!(build_shadow_database(&request(&fx)).is_err());
            assert_source_intact(&fx);

            let fx = make_fixture(false, false);
            std::os::unix::fs::symlink("target", &fx.paths.journal).unwrap();
            assert!(build_shadow_database(&request(&fx)).is_err());
            assert_source_intact(&fx);
        }
    }

    #[test]
    fn shadow_permission_denied_fails_source_intact() {
        #[cfg(unix)]
        {
            let fx = make_fixture(false, false);
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(fx.dir.path(), std::fs::Permissions::from_mode(0o555))
                .unwrap();
            let result = build_shadow_database(&request(&fx));
            std::fs::set_permissions(fx.dir.path(), std::fs::Permissions::from_mode(0o755))
                .unwrap();
            assert!(result.is_err());
            assert_source_intact(&fx);
        }
    }

    #[test]
    fn shadow_wrong_source_key_and_wrong_salt_rejected() {
        let fx = make_fixture(false, false);
        let (other_priv, _) = generate_rsa_keypair(2048).unwrap();
        let mut req = request(&fx);
        req.private_key = &other_priv;
        assert!(build_shadow_database(&req).is_err());
        assert_source_intact(&fx);

        let mut bad_salt = fx.salt;
        bad_salt[0] ^= 0xFF;
        let mut req = request(&fx);
        req.db_salt = &bad_salt;
        assert!(matches!(
            build_shadow_database(&req),
            Err(MigrationError::EnvelopeMismatch)
        ));
        assert_source_intact(&fx);
    }

    #[test]
    fn shadow_multimegabyte_and_wal_sources() {
        let fx = make_fixture(false, true);
        let report = build_shadow_database(&request(&fx)).unwrap();
        assert!(report.pages_copied > 100, "pages={}", report.pages_copied);
        assert_source_intact(&fx);

        // WAL fixture: hold an anchor connection open so the main file is
        // not checkpointed by the executor's read-only close.
        let fx = make_fixture(true, false);
        let v1 = Database::derive_v1_db_key(&fx.priv_key).unwrap();
        let anchor = Database::open_derived_connection(&fx.paths.database, &v1, false).unwrap();
        anchor
            .execute_batch("PRAGMA journal_mode = WAL; INSERT INTO application_settings VALUES ('wal-row','1');")
            .unwrap();
        let sha_with_wal = file_sha256(&fx.paths.database).unwrap();
        let report = build_shadow_database(&request(&fx)).unwrap();
        assert_eq!(report.journal_state, MigrationState::MigrationVerified);
        assert_eq!(file_sha256(&fx.paths.database).unwrap(), sha_with_wal);
        drop(anchor);
    }

    // ---- Phase 2B: switch, rollback, session reopening ----

    fn switch_request<'a>(fx: &'a Fixture) -> SwitchRequest<'a> {
        SwitchRequest {
            paths: fx.paths.clone(),
            private_key: &fx.priv_key,
            vmk: &fx.vmk,
            db_salt: &fx.salt,
            fault_hook: None,
        }
    }

    fn remove_envelope(fx: &Fixture) {
        std::fs::remove_file(&fx.paths.envelope).unwrap();
    }

    fn build_ok(fx: &Fixture) {
        build_shadow_database(&request(fx)).unwrap();
    }

    fn probe_with(_fx: &Fixture, path: &Path, derived: &zeroize::Zeroizing<[u8; 32]>) -> bool {
        probe_readable(path, derived)
    }

    #[test]
    fn switch_end_to_end_session_reopen_and_file_decrypt() {
        let fx = make_fixture(false, false);
        // Real encrypted file created pre-migration.
        let plain = fx.dir.path().join("secret.txt");
        let enc = fx.dir.path().join("secret.txt.ciphernest");
        std::fs::write(&plain, b"top secret payload").unwrap();
        crate::crypto::hybrid::encrypt_file_streaming(
            &plain,
            &enc,
            &fx.priv_key.public_key(),
            &mut |_, _| {},
        )
        .unwrap();
        build_ok(&fx);
        remove_envelope(&fx); // switch must install it
        let report = execute_database_switch(&switch_request(&fx)).unwrap();
        assert!(report.envelope_installed);
        assert_eq!(report.journal_state, MigrationState::VmkV2);
        assert_eq!(
            read_journal(&fx.paths.journal).unwrap().state,
            MigrationState::VmkV2
        );

        // Backup remains independently readable with the v1 key.
        let v1 = Database::derive_v1_db_key(&fx.priv_key).unwrap();
        assert!(probe_with(&fx, &fx.paths.backup, &v1));
        assert!(!probe_with(&fx, &fx.paths.database, &v1));

        // Real session unlock path (v2): envelope unwrap + derived open.
        let key_path = fx.dir.path().join("key.pem");
        let session = crate::session::Session::new();
        session.unlock(&key_path, Some("pw-test")).unwrap();
        assert!(session.is_unlocked());
        let _db = session.database().expect("v2 database");
        // Encrypted file still decrypts with the session private key.
        let out = fx.dir.path().join("secret.out");
        let pk = session.private_key().unwrap();
        crate::crypto::hybrid::decrypt_file_streaming(&enc, &out, &pk, &mut |_, _| {}).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), b"top secret payload");
        session.lock();
        assert!(!session.is_unlocked());
        // Re-unlock works; wrong passphrase fails and retains nothing.
        session.unlock(&key_path, Some("pw-test")).unwrap();
        assert!(session.is_unlocked());
        assert!(session.unlock(&key_path, Some("wrong")).is_err());
        assert!(!session.is_unlocked());
    }

    #[test]
    fn switch_fault_matrix_recovers_or_completes() {
        let points = [
            FaultPoint::BeforeEnvelopeInstall,
            FaultPoint::AfterEnvelopeInstall,
            FaultPoint::BeforeBackupLink,
            FaultPoint::AfterBackupLink,
            FaultPoint::BeforeBackupFsync,
            FaultPoint::AfterBackupFsync,
            FaultPoint::BeforeShadowRename,
            FaultPoint::AfterShadowRename,
            FaultPoint::BeforeParentFsyncAfterSwitch,
            FaultPoint::AfterParentFsyncAfterSwitch,
            FaultPoint::BeforePostSwitchVerify,
            FaultPoint::AfterPostSwitchVerify,
            FaultPoint::BeforeJournalUpdate(MigrationState::VmkV2),
            FaultPoint::AfterJournalUpdate(MigrationState::VmkV2),
        ];
        for point in points {
            let fx = make_fixture(false, false);
            build_ok(&fx);
            remove_envelope(&fx);
            let v1 = Database::derive_v1_db_key(&fx.priv_key).unwrap();
            let hook = move |p: FaultPoint| -> Result<()> {
                if p == point {
                    Err(MigrationError::Database("injected fault".into()))
                } else {
                    Ok(())
                }
            };
            let mut req = switch_request(&fx);
            req.fault_hook = Some(&hook);
            let err = execute_database_switch(&req).unwrap_err();
            assert!(
                matches!(err, MigrationError::Database(_)),
                "{point:?}: {err:?}"
            );
            // Recoverable: main opens with v1 xor v2; backup (if any) opens v1.
            let main_v1 = probe_with(&fx, &fx.paths.database, &v1);
            let v2 = crate::crypto::vmk::derive_vmk_db_key(&fx.vmk, &fx.salt);
            let main_v2 = probe_with(&fx, &fx.paths.database, &v2);
            assert!(
                main_v1 ^ main_v2,
                "{point:?} main_v1={main_v1} main_v2={main_v2}"
            );
            if observe_artifact(&fx.paths.backup).kind == ArtifactKind::RegularFile {
                assert!(
                    probe_with(&fx, &fx.paths.backup, &v1),
                    "{point:?} backup unreadable"
                );
            }
            // Classification must be a safe action, never a blind guess.
            let scheme = if main_v2 {
                DatabaseSchemeObservation::VmkV2
            } else {
                DatabaseSchemeObservation::LegacyV1
            };
            let action = classify_with(&fx.paths, scheme);
            assert!(
                matches!(
                    action,
                    RecoveryAction::ResumeSwitch
                        | RecoveryAction::NoMigrationNeeded
                        | RecoveryAction::VerifyShadow
                        | RecoveryAction::ResumeCopy
                ),
                "{point:?} classified {action:?}"
            );
            // Retry completes the migration idempotently.
            let report = execute_database_switch(&switch_request(&fx)).unwrap();
            assert_eq!(report.journal_state, MigrationState::VmkV2, "{point:?}");
            assert!(
                probe_with(&fx, &fx.paths.database, &v2),
                "{point:?} final v2 open"
            );
            assert!(
                probe_with(&fx, &fx.paths.backup, &v1),
                "{point:?} final backup"
            );
        }
    }

    #[test]
    fn rollback_after_switch_restores_v1_and_preserves_backup() {
        let fx = make_fixture(false, false);
        build_ok(&fx);
        remove_envelope(&fx);
        execute_database_switch(&switch_request(&fx)).unwrap();
        let report = rollback_migration(&switch_request(&fx)).unwrap();
        assert!(report.envelope_removed);
        assert!(report.preserved_v2_path.is_some());
        let v1 = Database::derive_v1_db_key(&fx.priv_key).unwrap();
        assert!(probe_with(&fx, &fx.paths.database, &v1));
        assert!(probe_with(&fx, &fx.paths.backup, &v1));
        assert_eq!(
            observe_artifact(&fx.paths.envelope).kind,
            ArtifactKind::Missing
        );
        assert_eq!(
            observe_artifact(&fx.paths.journal).kind,
            ArtifactKind::Missing
        );
        // Real session unlocks as legacy v1 again.
        let key_path = fx.dir.path().join("key.pem");
        let session = crate::session::Session::new();
        session.unlock(&key_path, Some("pw-test")).unwrap();
        assert!(session.database().is_some());
    }

    #[test]
    fn rollback_pre_switch_removes_envelope_and_shadow() {
        let fx = make_fixture(false, false);
        build_ok(&fx);
        remove_envelope(&fx);
        // Simulate crash after envelope install, before switch completes.
        let hook = |p: FaultPoint| -> Result<()> {
            if p == FaultPoint::AfterEnvelopeInstall {
                Err(MigrationError::Database("injected fault".into()))
            } else {
                Ok(())
            }
        };
        let mut req = switch_request(&fx);
        req.fault_hook = Some(&hook);
        assert!(execute_database_switch(&req).is_err());
        assert_eq!(
            observe_artifact(&fx.paths.envelope).kind,
            ArtifactKind::RegularFile
        );
        let report = rollback_migration(&switch_request(&fx)).unwrap();
        assert!(report.envelope_removed);
        assert_eq!(
            observe_artifact(&fx.paths.envelope).kind,
            ArtifactKind::Missing
        );
        assert_eq!(
            observe_artifact(&fx.paths.journal).kind,
            ArtifactKind::Missing
        );
        assert!(source_opens_v1(&fx));
    }

    #[test]
    fn rollback_ambiguous_corrupt_backup_preserves_everything() {
        let fx = make_fixture(false, false);
        build_ok(&fx);
        execute_database_switch(&switch_request(&fx)).unwrap();
        // Corrupt the backup (distinct inode from main after rename).
        std::fs::write(&fx.paths.backup, b"corrupted").unwrap();
        assert!(rollback_migration(&switch_request(&fx)).is_err());
        // Nothing was destroyed: main still v2-openable, envelope present.
        let v2 = crate::crypto::vmk::derive_vmk_db_key(&fx.vmk, &fx.salt);
        assert!(probe_with(&fx, &fx.paths.database, &v2));
        assert_eq!(
            observe_artifact(&fx.paths.envelope).kind,
            ArtifactKind::RegularFile
        );
        assert_eq!(
            observe_artifact(&fx.paths.journal).kind,
            ArtifactKind::RegularFile
        );
    }

    #[test]
    fn switch_refuses_existing_backup_symlink_and_corrupt_shadow() {
        // Existing regular backup: preserved untouched, switch refuses.
        let fx = make_fixture(false, false);
        build_ok(&fx);
        std::fs::write(&fx.paths.backup, b"pre-existing").unwrap();
        assert!(execute_database_switch(&switch_request(&fx)).is_err());
        assert_eq!(std::fs::read(&fx.paths.backup).unwrap(), b"pre-existing");
        assert!(source_opens_v1(&fx));

        // Symlink backup: refused, target untouched.
        #[cfg(unix)]
        {
            let fx = make_fixture(false, false);
            build_ok(&fx);
            let target = fx.dir.path().join("target.txt");
            std::fs::write(&target, b"target").unwrap();
            std::os::unix::fs::symlink(&target, &fx.paths.backup).unwrap();
            assert!(execute_database_switch(&switch_request(&fx)).is_err());
            assert_eq!(std::fs::read(&target).unwrap(), b"target");
            assert!(source_opens_v1(&fx));
        }

        // Corrupted shadow: re-verification fails before any backup/rename.
        let fx = make_fixture(false, false);
        let built = build_shadow_database(&request(&fx)).unwrap();
        let mut bytes = std::fs::read(&built.shadow_path).unwrap();
        bytes[6000] ^= 0xFF;
        std::fs::write(&built.shadow_path, &bytes).unwrap();
        assert!(execute_database_switch(&switch_request(&fx)).is_err());
        assert!(source_opens_v1(&fx));
        assert_eq!(
            observe_artifact(&fx.paths.backup).kind,
            ArtifactKind::Missing
        );
    }

    #[test]
    fn switch_permissions_and_marker_persistence() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let fx = make_fixture(false, false);
            // Source mode 0640 must be preserved on the backup (same inode).
            std::fs::set_permissions(&fx.paths.database, std::fs::Permissions::from_mode(0o640))
                .unwrap();
            build_ok(&fx);
            remove_envelope(&fx);
            let built_journal = read_journal(&fx.paths.journal).unwrap();
            let shadow = fx
                .paths
                .database
                .parent()
                .unwrap()
                .join(built_journal.shadow_file.unwrap());
            assert_eq!(
                std::fs::metadata(&shadow).unwrap().permissions().mode() & 0o777,
                0o600
            );
            execute_database_switch(&switch_request(&fx)).unwrap();
            assert_eq!(
                std::fs::metadata(&fx.paths.backup)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o640
            );
            assert_eq!(
                std::fs::metadata(&fx.paths.envelope)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(&fx.paths.journal)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(&fx.paths.lock)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
            assert_eq!(
                std::fs::metadata(&fx.paths.database)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );

            // Marker survives repeated production v2 opens (no downgrade).
            let key_path = fx.dir.path().join("key.pem");
            for _ in 0..2 {
                let s = crate::session::Session::new();
                s.unlock(&key_path, Some("pw-test")).unwrap();
                assert!(s.database().is_some());
            }
            let v2 = crate::crypto::vmk::derive_vmk_db_key(&fx.vmk, &fx.salt);
            let conn = Database::open_derived_connection(&fx.paths.database, &v2, true).unwrap();
            let insp = inspect_db_scheme(&conn).unwrap();
            assert_eq!(insp.marker.as_deref(), Some("vmk-v2"));
        }
    }

    #[test]
    fn switch_wal_source_logical_preservation() {
        let fx = make_fixture(true, false);
        let v1 = Database::derive_v1_db_key(&fx.priv_key).unwrap();
        let anchor = Database::open_derived_connection(&fx.paths.database, &v1, false).unwrap();
        anchor
            .execute_batch("INSERT INTO application_settings VALUES ('wal-row','1');")
            .unwrap();
        build_ok(&fx);
        remove_envelope(&fx);
        drop(anchor); // last close checkpoints WAL into main
        execute_database_switch(&switch_request(&fx)).unwrap();
        // Logical content (incl. the WAL-originated row) is preserved in v2;
        // byte identity of a WAL main file is explicitly NOT claimed.
        let v2 = crate::crypto::vmk::derive_vmk_db_key(&fx.vmk, &fx.salt);
        let conn = Database::open_derived_connection(&fx.paths.database, &v2, true).unwrap();
        let v: String = conn
            .query_row(
                "SELECT value FROM application_settings WHERE key='wal-row'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(v, "1");
    }

    // ---- Bug-hunt regression tests (independent Phase 2B validation) ----

    #[test]
    fn bogus_or_downgraded_marker_fails_closed_on_unlock() {
        let fx = make_fixture(false, false);
        build_ok(&fx);
        execute_database_switch(&switch_request(&fx)).unwrap();
        let v2 = crate::crypto::vmk::derive_vmk_db_key(&fx.vmk, &fx.salt);
        // Tamper marker to an unknown value, then to a downgrade value:
        // session unlock (v2 path) must fail closed both times.
        for bogus in ["bogus-scheme", "rsa-v1"] {
            let conn = Database::open_derived_connection(&fx.paths.database, &v2, false).unwrap();
            conn.execute_batch(&format!("UPDATE schema_meta SET db_scheme = '{bogus}';"))
                .unwrap();
            drop(conn);
            let key_path = fx.dir.path().join("key.pem");
            let s = crate::session::Session::new();
            assert!(
                s.unlock(&key_path, Some("pw-test")).is_err(),
                "marker {bogus}"
            );
            assert!(!s.is_unlocked());
        }
    }

    #[test]
    fn journal_shadow_path_traversal_rejected() {
        let fx = make_fixture(false, false);
        build_ok(&fx);
        let outside = fx.dir.path().join("evil.db");
        std::fs::write(&outside, b"evil").unwrap();
        // Tamper the journal file directly (bypassing write validation, as a
        // hostile/corrupt on-disk journal would): replace the recorded
        // shadow basename with a traversal sequence.
        let raw = std::fs::read_to_string(&fx.paths.journal).unwrap();
        let evil_name = format!("../{}", outside.file_name().unwrap().to_string_lossy());
        let tampered = raw.replace(
            &read_journal(&fx.paths.journal)
                .unwrap()
                .shadow_file
                .unwrap(),
            &evil_name,
        );
        std::fs::write(&fx.paths.journal, tampered).unwrap();
        assert!(execute_database_switch(&switch_request(&fx)).is_err());
        assert_eq!(std::fs::read(&outside).unwrap(), b"evil");
        assert!(source_opens_v1(&fx));
    }

    #[test]
    fn switch_missing_shadow_refused_main_intact() {
        let fx = make_fixture(false, false);
        let built = build_shadow_database(&request(&fx)).unwrap();
        std::fs::remove_file(&built.shadow_path).unwrap();
        assert!(execute_database_switch(&switch_request(&fx)).is_err());
        assert!(source_opens_v1(&fx));
        assert_eq!(
            observe_artifact(&fx.paths.backup).kind,
            ArtifactKind::Missing
        );
    }

    #[test]
    fn empty_database_migrates() {
        // Schema-only v1 database (all tables empty).
        let dir = tempfile::tempdir().unwrap();
        let (priv_key, pub_key) = generate_rsa_keypair(2048).unwrap();
        let key_path = dir.path().join("key.pem");
        save_private_key_pem(&priv_key, &key_path, Some("pw-test")).unwrap();
        let paths = test_paths(dir.path());
        let fp = crate::db::metadata::compute_fingerprint(&priv_key);
        let v1 = Database::derive_v1_db_key(&priv_key).unwrap();
        {
            let conn = Database::open_derived_connection(&paths.database, &v1, false).unwrap();
            conn.execute_batch(crate::db::schema::SCHEMA).unwrap();
            conn.execute_batch(&format!(
                "INSERT INTO schema_meta (version, key_fingerprint, created_at) VALUES (2,'{fp}',1700000000);\
                 INSERT INTO key_metadata VALUES (1,'{fp}','PEM',2048,1700000000,'RSA key');"
            ))
            .unwrap();
        }
        let vmk = crate::crypto::vmk::generate_vmk();
        let salt = crate::crypto::vmk::generate_db_salt();
        let env = crate::crypto::vmk::wrap_vmk(&vmk, &pub_key, &salt).unwrap();
        crate::crypto::vmk::write_envelope_atomic(&paths.envelope, &env, &vmk, &priv_key, false)
            .unwrap();
        let fx = Fixture {
            source_sha: file_sha256(&paths.database).unwrap(),
            dir,
            paths: paths.clone(),
            priv_key,
            vmk,
            salt,
        };
        build_ok(&fx);
        std::fs::remove_file(&paths.envelope).unwrap();
        let report = execute_database_switch(&switch_request(&fx)).unwrap();
        assert!(report.envelope_installed);
        let s = crate::session::Session::new();
        s.unlock(&key_path, Some("pw-test")).unwrap();
        assert!(s.database().is_some());
    }

    #[test]
    fn stale_session_handle_write_fails_closed_after_switch() {
        // Characterization (verified behavior): a Session opened before the
        // switch holds an open fd to the pre-switch inode. After the rename
        // that inode is the backup file, but SQLite's unix VFS validates the
        // file identity (dev/ino) at transaction start, so writes through
        // the stale handle FAIL (`file is not a database`) instead of
        // silently corrupting the backup. The future orchestrator must
        // still lock/drop the session before switching — stale *reads* may
        // succeed against the old snapshot — but writes cannot land in
        // either file through a replaced pathname handle.
        let fx = make_fixture(false, false);
        let key_path = fx.dir.path().join("key.pem");
        // Open the stale v1 session BEFORE the envelope exists again
        // (fixture envelope removed, session unlocks legacy v1), then
        // restore the envelope for build/switch.
        remove_envelope(&fx);
        let session = crate::session::Session::new();
        session.unlock(&key_path, Some("pw-test")).unwrap();
        let env =
            crate::crypto::vmk::wrap_vmk(&fx.vmk, &fx.priv_key.public_key(), &fx.salt).unwrap();
        crate::crypto::vmk::write_envelope_atomic(
            &fx.paths.envelope,
            &env,
            &fx.vmk,
            &fx.priv_key,
            false,
        )
        .unwrap();
        build_ok(&fx);
        execute_database_switch(&switch_request(&fx)).unwrap();
        let stale_db = session.database().expect("stale handle still returns db");
        assert!(stale_db.set_setting("stale-write", "yes").is_err());
        drop(stale_db);
        session.lock();
        // Neither backup nor main gained the stale write.
        let v1 = Database::derive_v1_db_key(&fx.priv_key).unwrap();
        let backup_conn = Database::open_derived_connection(&fx.paths.backup, &v1, true).unwrap();
        let in_backup: Option<String> = backup_conn
            .query_row(
                "SELECT value FROM application_settings WHERE key='stale-write'",
                [],
                |r| r.get(0),
            )
            .ok();
        assert_eq!(in_backup, None);
        let v2 = crate::crypto::vmk::derive_vmk_db_key(&fx.vmk, &fx.salt);
        let main_conn = Database::open_derived_connection(&fx.paths.database, &v2, true).unwrap();
        let in_main: Option<String> = main_conn
            .query_row(
                "SELECT value FROM application_settings WHERE key='stale-write'",
                [],
                |r| r.get(0),
            )
            .ok();
        assert_eq!(in_main, None);
    }

    // ---- Phase 2C: orchestration, cleanup, subprocess tests ----

    fn key_path_of(fx: &Fixture) -> PathBuf {
        fx.dir.path().join("key.pem")
    }

    #[test]
    fn orchestrator_fresh_migrate_and_already_v2() {
        let fx = make_fixture(false, false);
        remove_envelope(&fx);
        // Wrong passphrase: AuthFailed, nothing created.
        assert!(matches!(
            migrate_vault(&key_path_of(&fx), Some("wrong")),
            Err(MigrateError::AuthFailed)
        ));
        assert_eq!(
            observe_artifact(&fx.paths.envelope).kind,
            ArtifactKind::Missing
        );
        assert_eq!(
            observe_artifact(&fx.paths.journal).kind,
            ArtifactKind::Missing
        );
        assert_source_intact(&fx);

        let outcome = migrate_vault(&key_path_of(&fx), Some("pw-test")).unwrap();
        assert!(!outcome.already_v2);
        assert_eq!(
            read_journal(&fx.paths.journal).unwrap().state,
            MigrationState::VmkV2
        );
        assert_eq!(
            observe_artifact(&outcome.backup_path).kind,
            ArtifactKind::RegularFile
        );
        let v1 = Database::derive_v1_db_key(&fx.priv_key).unwrap();
        assert!(probe_with(&fx, &fx.paths.backup, &v1));

        // Repeat: already v2, verified via normal unlock.
        let outcome2 = migrate_vault(&key_path_of(&fx), Some("pw-test")).unwrap();
        assert!(outcome2.already_v2);
    }

    #[test]
    fn orchestrator_resume_and_rollback_dispatch() {
        // Resume with no journal: recovery-required, nothing created.
        let fx = make_fixture(false, false);
        assert!(matches!(
            resume_migration(&key_path_of(&fx), Some("pw-test")),
            Err(MigrateError::RecoveryRequired(_))
        ));

        // Build to MigrationVerified, then resume completes the switch.
        build_ok(&fx);
        let outcome = resume_migration(&key_path_of(&fx), Some("pw-test")).unwrap();
        assert!(outcome.resumed);
        assert_eq!(
            read_journal(&fx.paths.journal).unwrap().state,
            MigrationState::VmkV2
        );

        // Rollback dispatch on a fresh built-but-not-switched fixture.
        let fx = make_fixture(false, false);
        build_ok(&fx);
        let report = rollback_vault(&key_path_of(&fx), Some("pw-test")).unwrap();
        assert!(report.envelope_removed);
        assert!(source_opens_v1(&fx));
        assert_eq!(
            observe_artifact(&fx.paths.journal).kind,
            ArtifactKind::Missing
        );
    }

    #[test]
    fn cleanup_requires_confirmation_and_is_idempotent() {
        let fx = make_fixture(false, false);
        build_ok(&fx);
        execute_database_switch(&switch_request(&fx)).unwrap();
        assert_eq!(
            observe_artifact(&fx.paths.backup).kind,
            ArtifactKind::RegularFile
        );
        // Refused without confirmation; backup intact.
        assert!(matches!(
            cleanup_legacy_backup(&key_path_of(&fx), Some("pw-test"), false),
            Err(MigrateError::CleanupRefused(_))
        ));
        assert_eq!(
            observe_artifact(&fx.paths.backup).kind,
            ArtifactKind::RegularFile
        );
        // Confirmed: deleted, journal records cleanup, main+env intact.
        let out = cleanup_legacy_backup(&key_path_of(&fx), Some("pw-test"), true).unwrap();
        assert!(!out.already_cleaned);
        assert_eq!(
            observe_artifact(&fx.paths.backup).kind,
            ArtifactKind::Missing
        );
        assert!(read_journal(&fx.paths.journal)
            .unwrap()
            .backup_cleaned_at
            .is_some());
        assert_eq!(
            observe_artifact(&fx.paths.envelope).kind,
            ArtifactKind::RegularFile
        );
        let s = crate::session::Session::new();
        s.unlock(&key_path_of(&fx), Some("pw-test")).unwrap();
        assert!(s.database().is_some());
        // Repeated cleanup: idempotent already-cleaned.
        let out2 = cleanup_legacy_backup(&key_path_of(&fx), Some("pw-test"), true).unwrap();
        assert!(out2.already_cleaned);
        // Classification agrees: steady v2.
        let action = classify_with(&fx.paths, DatabaseSchemeObservation::VmkV2);
        assert_eq!(action, RecoveryAction::NoMigrationNeeded);
    }

    #[test]
    fn wal_without_anchor_migrates_logical_content() {
        let fx = make_fixture(true, false);
        let v1 = Database::derive_v1_db_key(&fx.priv_key).unwrap();
        let anchor = Database::open_derived_connection(&fx.paths.database, &v1, false).unwrap();
        anchor
            .execute_batch("INSERT INTO application_settings VALUES ('wal-row','1');")
            .unwrap();
        // Copy db+wal while the anchor is idle (quiescent), then drop the
        // anchor away in the original dir and migrate the *copy pair* with
        // no anchor connection at all.
        let copy_dir = tempfile::tempdir().unwrap();
        for name in ["key.db", "key.db-wal", "key.pem", "key.pem.vmk"] {
            std::fs::copy(fx.dir.path().join(name), copy_dir.path().join(name)).unwrap();
        }
        drop(anchor);
        let paths = MigrationPaths::for_database(
            &copy_dir.path().join("key.db"),
            &copy_dir.path().join("key.pem.vmk"),
        );
        let outcome = migrate_vault(&copy_dir.path().join("key.pem"), Some("pw-test")).unwrap();
        assert!(!outcome.already_v2);
        // Logical preservation (byte identity explicitly not claimed):
        let s = crate::session::Session::new();
        s.unlock(&copy_dir.path().join("key.pem"), Some("pw-test"))
            .unwrap();
        let db = s.database().unwrap();
        let v = db.get_setting("wal-row").unwrap();
        assert_eq!(v.as_deref(), Some("1"));
        let _ = paths;
    }

    #[test]
    fn stale_external_session_cannot_write_after_orchestrated_switch() {
        let fx = make_fixture(false, false);
        remove_envelope(&fx);
        let session = crate::session::Session::new();
        session.unlock(&key_path_of(&fx), Some("pw-test")).unwrap();
        // Orchestrator runs its own sessions; the external stale handle
        // must fail closed on write after the switch.
        migrate_vault(&key_path_of(&fx), Some("pw-test")).unwrap();
        if let Some(db) = session.database() {
            assert!(db.set_setting("stale", "1").is_err());
        }
        session.lock();
        assert!(session.private_key().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn subprocess_lock_holder_child() {
        let Ok(dir) = std::env::var("MIGRATION_SPIKE_DIR") else {
            return;
        };
        let lock_path = Path::new(&dir).join("key.db.migration-lock");
        let _lock = acquire_migration_lock(&lock_path).unwrap();
        std::fs::write(Path::new(&dir).join("ready"), b"1").unwrap();
        std::thread::sleep(std::time::Duration::from_secs(60));
    }

    #[cfg(unix)]
    #[test]
    fn subprocess_termination_releases_lock_and_resume_succeeds() {
        if std::env::var("MIGRATION_SPIKE_DIR").is_ok() {
            return; // child invocation guard
        }
        let fx = make_fixture(false, false);
        build_ok(&fx);
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "db::migration::tests::subprocess_lock_holder_child",
                "--exact",
                "--nocapture",
            ])
            .env("MIGRATION_SPIKE_DIR", fx.dir.path())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // Wait for the child to hold the lock.
        let ready = fx.dir.path().join("ready");
        for _ in 0..200 {
            if ready.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(ready.exists(), "child never acquired lock");
        // While held: orchestrator refuses with Locked.
        assert!(matches!(
            migrate_vault(&key_path_of(&fx), Some("pw-test")),
            Err(MigrateError::Migration(MigrationError::Locked))
        ));
        // Force-terminate (SIGKILL) and resume from real on-disk artifacts.
        let mut child = child;
        child.kill().unwrap();
        let _ = child.wait();
        let outcome = migrate_vault(&key_path_of(&fx), Some("pw-test")).unwrap();
        assert!(!outcome.already_v2);
        assert_eq!(
            read_journal(&fx.paths.journal).unwrap().state,
            MigrationState::VmkV2
        );
        assert_source_intact_or_backup(&fx);
    }

    fn assert_source_intact_or_backup(fx: &Fixture) {
        // After a completed switch the v1 content lives in the backup.
        let v1 = Database::derive_v1_db_key(&fx.priv_key).unwrap();
        assert!(probe_with(fx, &fx.paths.backup, &v1));
    }

    #[test]
    fn switch_lock_contention_refused() {
        let fx = make_fixture(false, false);
        build_ok(&fx);
        let lock = acquire_migration_lock(&fx.paths.lock).unwrap();
        assert!(matches!(
            execute_database_switch(&switch_request(&fx)),
            Err(MigrationError::Locked)
        ));
        drop(lock);
        assert!(execute_database_switch(&switch_request(&fx)).is_ok());
    }
}
