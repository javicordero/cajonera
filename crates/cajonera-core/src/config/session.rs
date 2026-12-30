//! The session store: `$XDG_STATE_HOME/cajonera/session.toml`.
//!
//! Pure load/save helpers over [`SessionSnapshot`] (schema-versioned TOML), plus
//! [`DebouncedSave`], a caller-driven timer for the 2 s debounce of features §9. Writes
//! are atomic; a corrupt file yields `None` plus a [`SessionNotice`], never an error.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::model::{SessionSnapshot, WindowGeometry};

use super::atomic::{PersistError, atomic_write, preserve_existing};
use super::issue::line_number;

/// Debounce used for session writes: 2 s after changes, and flush on quit (features §9).
pub const SESSION_DEBOUNCE: Duration = Duration::from_secs(2);

/// Why a session file was not restored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionNotice {
    /// The file exists but could not be read or parsed; start fresh.
    Corrupt { path: PathBuf, message: String },
    /// Written by a newer Cajonera; start fresh instead of guessing.
    UnsupportedSchema {
        path: PathBuf,
        found: u32,
        supported: u32,
    },
}

impl fmt::Display for SessionNotice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SessionNotice::Corrupt { path, message } => write!(
                f,
                "session file {} is corrupt ({message}); starting fresh",
                path.display()
            ),
            SessionNotice::UnsupportedSchema {
                path,
                found,
                supported,
            } => write!(
                f,
                "session file {} has schema {found} (supported: {supported}); starting fresh",
                path.display()
            ),
        }
    }
}

/// Result of loading the session file: the snapshot when usable, plus a notice for the UI.
#[derive(Clone, Debug)]
pub struct SessionLoad {
    pub snapshot: Option<SessionSnapshot>,
    pub notice: Option<SessionNotice>,
}

impl SessionLoad {
    fn empty() -> Self {
        Self {
            snapshot: None,
            notice: None,
        }
    }
}

/// Reads and writes one session file.
#[derive(Clone, Debug)]
pub struct SessionStore {
    path: PathBuf,
}

impl SessionStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Load the session. A missing file is silently empty; a corrupt or newer file is
    /// `None` with a notice.
    pub fn load(&self) -> SessionLoad {
        let source = match fs::read_to_string(&self.path) {
            Ok(source) => source,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return SessionLoad::empty(),
            Err(error) => {
                return SessionLoad {
                    snapshot: None,
                    notice: Some(self.corrupt_notice(error.to_string())),
                };
            }
        };
        match self.parse(&source) {
            Ok(snapshot) => SessionLoad {
                snapshot: Some(snapshot),
                notice: None,
            },
            Err(notice) => SessionLoad {
                snapshot: None,
                notice: Some(notice),
            },
        }
    }

    /// The first window's frame alone, for opening it before the session is restored.
    /// `None` when the file is missing, unusable or was written before frames were saved.
    pub fn load_geometry(&self) -> Option<WindowGeometry> {
        #[derive(Deserialize)]
        struct Head {
            schema: u32,
            window: WindowGeometry,
        }
        let head: Head = toml::from_str(&fs::read_to_string(&self.path).ok()?).ok()?;
        let usable = (1..=SessionSnapshot::SCHEMA).contains(&head.schema)
            && head.window.width > 0
            && head.window.height > 0;
        usable.then_some(head.window)
    }

    /// Parse one session document, validating the schema before restoring anything.
    fn parse(&self, source: &str) -> Result<SessionSnapshot, SessionNotice> {
        let document: toml::Table = source.parse::<toml::Table>().map_err(|error| {
            let message = match error.span() {
                Some(span) => format!(
                    "line {}: {}",
                    line_number(source, span.start),
                    error.message()
                ),
                None => error.message().to_string(),
            };
            self.corrupt_notice(message)
        })?;

        let found = document
            .get("schema")
            .and_then(toml::Value::as_integer)
            .unwrap_or(0);
        let supported = i64::from(SessionSnapshot::SCHEMA);
        if found > supported {
            return Err(SessionNotice::UnsupportedSchema {
                path: self.path.clone(),
                found: u32::try_from(found).unwrap_or(u32::MAX),
                supported: SessionSnapshot::SCHEMA,
            });
        }
        if !(1..=supported).contains(&found) {
            return Err(self.corrupt_notice(format!(
                "missing or invalid schema (found {found}, expected 1..={supported})"
            )));
        }

        SessionSnapshot::deserialize(document)
            .map_err(|error| self.corrupt_notice(error.to_string()))
    }

    /// Write the snapshot atomically with the current schema version.
    ///
    /// An identical file is left untouched, and a file that cannot be interpreted
    /// (corrupt, or written by a newer schema) is copied to a `.bak` sibling before it
    /// is replaced, so a downgrade or a broken file never loses the user's session.
    pub fn save(&self, snapshot: &SessionSnapshot) -> Result<(), PersistError> {
        let mut snapshot = snapshot.clone();
        snapshot.schema = SessionSnapshot::SCHEMA;
        let text = toml::to_string_pretty(&snapshot)?;
        if !self
            .should_write(&text)
            .map_err(|source| PersistError::Io {
                path: self.path.clone(),
                source,
            })?
        {
            return Ok(());
        }
        atomic_write(&self.path, text.as_bytes()).map_err(|source| PersistError::Io {
            path: self.path.clone(),
            source,
        })
    }

    /// Whether `text` must replace the file: `false` when it already holds exactly it;
    /// an unreadable/unparseable file is preserved as a `.bak` first.
    fn should_write(&self, text: &str) -> io::Result<bool> {
        let existing = match fs::read_to_string(&self.path) {
            Ok(existing) => existing,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(true),
            Err(error) => return Err(error),
        };
        if existing == text {
            return Ok(false);
        }
        if !existing.trim().is_empty() && self.parse(&existing).is_err() {
            preserve_existing(&self.path)?;
        }
        Ok(true)
    }

    /// Save if the debounce deadline has passed; returns `None` while still waiting.
    pub fn save_debounced(
        &self,
        pending: &mut DebouncedSave,
        now: Instant,
    ) -> Option<Result<(), PersistError>> {
        pending.take_due(now).map(|snapshot| self.save(&snapshot))
    }

    /// Save any pending snapshot immediately (on quit); returns `None` if there was none.
    pub fn flush(&self, pending: &mut DebouncedSave) -> Option<Result<(), PersistError>> {
        pending.flush().map(|snapshot| self.save(&snapshot))
    }

    fn corrupt_notice(&self, message: impl Into<String>) -> SessionNotice {
        SessionNotice::Corrupt {
            path: self.path.clone(),
            message: message.into(),
        }
    }
}

/// Caller-driven debounce timer for session writes.
///
/// It owns no thread and no clock: the caller schedules a snapshot and polls with
/// `Instant::now()` (or flushes on quit). This keeps it pure and testable.
#[derive(Clone, Debug)]
pub struct DebouncedSave {
    delay: Duration,
    pending: Option<SessionSnapshot>,
    deadline: Option<Instant>,
}

impl DebouncedSave {
    pub fn new(delay: Duration) -> Self {
        Self {
            delay,
            pending: None,
            deadline: None,
        }
    }

    /// Queue `snapshot`, restarting the debounce window at `now`.
    pub fn schedule(&mut self, snapshot: SessionSnapshot, now: Instant) {
        self.pending = Some(snapshot);
        self.deadline = Some(now + self.delay);
    }

    pub fn cancel(&mut self) {
        self.pending = None;
        self.deadline = None;
    }

    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    /// The snapshot when the delay has elapsed, otherwise `None`.
    pub fn take_due(&mut self, now: Instant) -> Option<SessionSnapshot> {
        match self.deadline {
            Some(deadline) if now >= deadline => self.flush(),
            _ => None,
        }
    }

    /// Take the pending snapshot regardless of the deadline (on quit).
    pub fn flush(&mut self) -> Option<SessionSnapshot> {
        self.deadline = None;
        self.pending.take()
    }
}

impl Default for DebouncedSave {
    fn default() -> Self {
        Self::new(SESSION_DEBOUNCE)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::model::{
        GroupSnapshot, PaneGroupSnapshot, PaneLeafSnapshot, SidebarSnapshot, SortSpec,
        TabLeafSnapshot, ViewMode, WindowGeometry,
    };

    use super::*;

    #[test]
    fn geometry_loads_alone_and_only_when_it_was_captured() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path().join("session.toml"));
        assert_eq!(store.load_geometry(), None);
        let mut snapshot = sample_snapshot();
        store.save(&snapshot).unwrap();
        assert_eq!(store.load_geometry(), Some(snapshot.window));

        // Files from before `scale` existed still load.
        let text = fs::read_to_string(store.path()).unwrap();
        assert!(text.contains("scale = 1.0\n"));
        fs::write(store.path(), text.replace("scale = 1.0\n", "")).unwrap();
        assert_eq!(store.load_geometry().unwrap().scale, 0.0);
        assert!(store.load().snapshot.is_some());

        snapshot.window = WindowGeometry::default();
        store.save(&snapshot).unwrap();
        assert_eq!(store.load_geometry(), None);
        fs::write(store.path(), text.replace("schema = 2", "schema = 99")).unwrap();
        assert_eq!(store.load_geometry(), None);
        fs::write(store.path(), "not toml [").unwrap();
        assert_eq!(store.load_geometry(), None);
    }

    fn sample_snapshot() -> SessionSnapshot {
        SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            windows: Vec::new(),
            window: WindowGeometry {
                x: 10,
                y: 20,
                width: 1280,
                height: 800,
                maximized: false,
                scale: 1.0,
            },
            sidebar: SidebarSnapshot {
                width: 220.0,
                visible: true,
            },
            layout: Some(GroupSnapshot::Leaf(PaneGroupSnapshot {
                tabs: vec![TabLeafSnapshot {
                    title: "Home".to_owned(),
                    pane: PaneLeafSnapshot {
                        path: PathBuf::from("/home/user"),
                        view: ViewMode::Details,
                        sort: SortSpec::default(),
                        home: false,
                        show_hidden: false,
                    },
                }],
                active_tab: 0,
            })),
            active_group: 0,
            tabs: Vec::new(),
            active_tab: 0,
        }
    }

    fn as_toml(snapshot: &SessionSnapshot) -> String {
        toml::to_string_pretty(snapshot).unwrap()
    }

    #[test]
    fn missing_file_is_silently_empty() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path().join("session.toml"));
        let loaded = store.load();
        assert!(loaded.snapshot.is_none());
        assert!(loaded.notice.is_none());
    }

    #[test]
    fn session_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path().join("session.toml"));
        let snapshot = sample_snapshot();

        store.save(&snapshot).unwrap();
        let loaded = store.load();
        assert!(loaded.notice.is_none());
        assert_eq!(as_toml(&loaded.snapshot.unwrap()), as_toml(&snapshot));
    }

    #[test]
    fn corrupt_session_is_none_with_notice() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        fs::write(&path, "schema = [ not toml").unwrap();
        let loaded = SessionStore::new(&path).load();
        assert!(loaded.snapshot.is_none());
        assert!(matches!(loaded.notice, Some(SessionNotice::Corrupt { .. })));
    }

    #[test]
    fn newer_schema_is_not_restored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        fs::write(&path, "schema = 99\n").unwrap();
        let loaded = SessionStore::new(&path).load();
        assert!(loaded.snapshot.is_none());
        assert!(matches!(
            loaded.notice,
            Some(SessionNotice::UnsupportedSchema { found: 99, .. })
        ));
    }

    #[test]
    fn debounce_waits_for_the_delay() {
        let start = Instant::now();
        let mut pending = DebouncedSave::new(Duration::from_secs(2));
        pending.schedule(sample_snapshot(), start);

        assert!(
            pending
                .take_due(start + Duration::from_millis(1999))
                .is_none()
        );
        assert!(pending.is_pending());
        assert!(pending.take_due(start + Duration::from_secs(2)).is_some());
        assert!(!pending.is_pending());
        assert!(pending.take_due(start + Duration::from_secs(10)).is_none());
    }

    #[test]
    fn scheduling_again_restarts_the_window() {
        let start = Instant::now();
        let mut pending = DebouncedSave::default();
        pending.schedule(sample_snapshot(), start);
        pending.schedule(sample_snapshot(), start + Duration::from_millis(1500));

        assert!(
            pending
                .take_due(start + Duration::from_millis(2500))
                .is_none()
        );
        assert!(
            pending
                .take_due(start + Duration::from_millis(3500))
                .is_some()
        );
    }

    #[test]
    fn save_debounced_writes_only_when_due() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path().join("session.toml"));
        let mut pending = DebouncedSave::new(Duration::from_secs(2));
        let start = Instant::now();
        pending.schedule(sample_snapshot(), start);

        assert!(store.save_debounced(&mut pending, start).is_none());
        assert!(!store.path().exists());

        let result = store.save_debounced(&mut pending, start + Duration::from_secs(3));
        assert!(matches!(result, Some(Ok(()))));
        assert!(store.load().snapshot.is_some());
    }

    #[test]
    fn flush_writes_the_pending_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path().join("session.toml"));
        let mut pending = DebouncedSave::default();
        pending.schedule(sample_snapshot(), Instant::now());

        assert!(matches!(store.flush(&mut pending), Some(Ok(()))));
        assert!(store.path().exists());
        assert!(store.flush(&mut pending).is_none());
    }

    #[test]
    fn unchanged_save_does_not_rewrite_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = SessionStore::new(dir.path().join("session.toml"));
        store.save(&sample_snapshot()).unwrap();

        let stamp = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        {
            let file = fs::OpenOptions::new()
                .write(true)
                .open(store.path())
                .unwrap();
            file.set_times(fs::FileTimes::new().set_modified(stamp))
                .unwrap();
        }
        store.save(&sample_snapshot()).unwrap();

        let after = fs::metadata(store.path()).unwrap().modified().unwrap();
        assert_eq!(
            after, stamp,
            "an identical snapshot must not touch the file"
        );
    }

    #[test]
    fn corrupt_session_is_backed_up_before_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        fs::write(&path, "schema = [ not toml").unwrap();
        let store = SessionStore::new(&path);
        assert!(store.load().snapshot.is_none());

        store.save(&sample_snapshot()).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("session.toml.bak")).unwrap(),
            "schema = [ not toml"
        );
        assert!(store.load().snapshot.is_some());
    }

    #[test]
    fn newer_schema_session_is_backed_up_instead_of_destroyed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        fs::write(&path, "schema = 99\n").unwrap();
        let store = SessionStore::new(&path);
        assert!(store.load().snapshot.is_none());

        store.save(&sample_snapshot()).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("session.toml.bak")).unwrap(),
            "schema = 99\n"
        );
        assert!(store.load().snapshot.is_some());
    }

    #[test]
    fn empty_session_file_is_replaced_without_a_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        fs::write(&path, "").unwrap();
        let store = SessionStore::new(&path);

        store.save(&sample_snapshot()).unwrap();
        assert!(!dir.path().join("session.toml.bak").exists());
    }

    #[test]
    fn older_schema_is_reported_and_the_file_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        fs::write(&path, "schema = 0\n").unwrap();
        let loaded = SessionStore::new(&path).load();

        assert!(loaded.snapshot.is_none());
        assert!(matches!(loaded.notice, Some(SessionNotice::Corrupt { .. })));
        assert_eq!(fs::read_to_string(&path).unwrap(), "schema = 0\n");
    }
}
