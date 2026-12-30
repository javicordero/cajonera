//! Minimal session file store.
//!
//! `config` owns the production session store (path resolution, schema check, atomic
//! replacement and debouncing). This module keeps only the TOML helpers the restore
//! logic needs plus an explicit-path adapter, so tests never touch the user's real
//! state directory. There is one persistence implementation: [`FileSessionStore`]
//! delegates to [`crate::config::SessionStore`] instead of duplicating its load/save.

use std::path::{Path, PathBuf};

use crate::model::SessionSnapshot;

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("session file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("corrupt session file: {0}")]
    Corrupt(String),
    #[error("could not serialize session: {0}")]
    Serialize(String),
}

/// Persistence boundary kept for the session tests. Production uses
/// [`crate::config::SessionStore`] directly.
pub trait SessionStore {
    fn load(&self) -> Result<Option<SessionSnapshot>, SessionError>;
    fn save(&self, snapshot: &SessionSnapshot) -> Result<(), SessionError>;
}

pub fn snapshot_to_toml(snapshot: &SessionSnapshot) -> Result<String, SessionError> {
    toml::to_string_pretty(snapshot).map_err(|error| SessionError::Serialize(error.to_string()))
}

pub fn snapshot_from_toml(text: &str) -> Result<SessionSnapshot, SessionError> {
    toml::from_str(text).map_err(|error| SessionError::Corrupt(error.to_string()))
}

/// Session file at an explicit path, for tests and embedders. The production path
/// comes from `config::Paths::session_file`, the single source of truth.
///
/// This is an adapter, not a second implementation: loading, schema validation,
/// atomic replacement and the unchanged-file skip all live in
/// [`crate::config::SessionStore`].
#[derive(Clone, Debug)]
pub struct FileSessionStore {
    path: PathBuf,
}

impl FileSessionStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn store(&self) -> crate::config::SessionStore {
        crate::config::SessionStore::new(self.path.clone())
    }
}

impl SessionStore for FileSessionStore {
    fn load(&self) -> Result<Option<SessionSnapshot>, SessionError> {
        let loaded = self.store().load();
        match loaded.notice {
            Some(notice) => Err(SessionError::Corrupt(notice.to_string())),
            None => Ok(loaded.snapshot),
        }
    }

    fn save(&self, snapshot: &SessionSnapshot) -> Result<(), SessionError> {
        self.store().save(snapshot).map_err(|error| match error {
            crate::config::PersistError::Serialize(error) => {
                SessionError::Serialize(error.to_string())
            }
            crate::config::PersistError::Io { path, source } => SessionError::Io { path, source },
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::model::{
        GroupSnapshot, PaneGroupSnapshot, PaneLeafSnapshot, SidebarSnapshot, TabLeafSnapshot,
        ViewMode, WindowGeometry,
    };

    fn sample_snapshot() -> SessionSnapshot {
        SessionSnapshot {
            schema: SessionSnapshot::SCHEMA,
            windows: Vec::new(),
            window: WindowGeometry {
                x: 1,
                y: 2,
                width: 1280,
                height: 800,
                maximized: false,
                scale: 1.0,
            },
            sidebar: SidebarSnapshot {
                width: 240.0,
                visible: true,
            },
            layout: Some(GroupSnapshot::Leaf(PaneGroupSnapshot {
                tabs: vec![TabLeafSnapshot {
                    title: "home".to_owned(),
                    pane: PaneLeafSnapshot {
                        path: PathBuf::from("/tmp"),
                        view: ViewMode::List,
                        sort: Default::default(),
                        home: false,
                        show_hidden: true,
                    },
                }],
                active_tab: 0,
            })),
            active_group: 0,
            tabs: Vec::new(),
            active_tab: 0,
        }
    }

    #[test]
    fn store_roundtrip_and_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        let store = FileSessionStore::new(path.clone());
        assert!(store.load().unwrap().is_none());

        store.save(&sample_snapshot()).unwrap();
        let loaded = store.load().unwrap().unwrap();
        assert_eq!(loaded.schema, SessionSnapshot::SCHEMA);
        assert!(loaded.layout.is_some());
        assert_eq!(loaded.window.width, 1280);
        assert!(loaded.sidebar.visible);
    }

    #[test]
    fn corrupt_file_is_reported_as_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        std::fs::write(&path, "this is not toml [[[").unwrap();
        let store = FileSessionStore::new(path);
        assert!(matches!(store.load(), Err(SessionError::Corrupt(_))));
    }

    #[test]
    fn toml_helpers_roundtrip() {
        let text = snapshot_to_toml(&sample_snapshot()).unwrap();
        let parsed = snapshot_from_toml(&text).unwrap();
        assert_eq!(parsed.active_tab, 0);
        assert!(snapshot_from_toml("nope = [").is_err());
    }

    #[test]
    fn save_creates_missing_parent_directories() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("state").join("session.toml");
        let store = FileSessionStore::new(path.clone());
        store.save(&sample_snapshot()).unwrap();
        assert!(path.is_file());
        assert!(store.load().unwrap().is_some());
    }

    #[test]
    fn save_stamps_the_current_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        let store = FileSessionStore::new(path.clone());
        let mut stale = sample_snapshot();
        stale.schema = 0;

        store.save(&stale).unwrap();
        assert_eq!(
            store.load().unwrap().unwrap().schema,
            SessionSnapshot::SCHEMA
        );
    }

    #[test]
    fn save_skips_an_unchanged_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        let store = FileSessionStore::new(path.clone());
        store.save(&sample_snapshot()).unwrap();
        let first = fs::metadata(&path).unwrap().modified().unwrap();

        std::thread::sleep(std::time::Duration::from_millis(20));
        store.save(&sample_snapshot()).unwrap();
        let second = fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(
            first, second,
            "an identical snapshot must not rewrite the file"
        );

        let mut changed = sample_snapshot();
        changed.window.width = 999;
        store.save(&changed).unwrap();
        assert_eq!(store.load().unwrap().unwrap().window.width, 999);
    }

    #[test]
    fn save_replaces_the_previous_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        let store = FileSessionStore::new(path.clone());
        store.save(&sample_snapshot()).unwrap();

        let mut changed = sample_snapshot();
        if let Some(GroupSnapshot::Leaf(group)) = &mut changed.layout {
            group.tabs[0].title = "other".to_owned();
        }
        store.save(&changed).unwrap();

        let loaded = store.load().unwrap().unwrap();
        match loaded.layout.as_ref().unwrap() {
            GroupSnapshot::Leaf(group) => assert_eq!(group.tabs[0].title, "other"),
            GroupSnapshot::Split { .. } => panic!("expected leaf"),
        }
        // Atomic replacement leaves no temporary file behind.
        let entries: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![std::ffi::OsString::from("session.toml")]);
    }

    #[cfg(unix)]
    #[test]
    fn session_file_is_private() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.toml");
        FileSessionStore::new(path.clone())
            .save(&sample_snapshot())
            .unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(
            mode & 0o077,
            0,
            "session file must not be group/world accessible"
        );
    }

    #[test]
    fn unicode_paths_roundtrip() {
        let mut snapshot = sample_snapshot();
        let unicode = PathBuf::from("C:/Users/Usuario/Descargas/ñandú 🗂");
        if let Some(GroupSnapshot::Leaf(group)) = &mut snapshot.layout {
            group.tabs[0].pane.path = unicode.clone();
        }
        let text = snapshot_to_toml(&snapshot).unwrap();
        let parsed = snapshot_from_toml(&text).unwrap();
        match parsed.layout.as_ref().unwrap() {
            GroupSnapshot::Leaf(group) => assert_eq!(group.tabs[0].pane.path, unicode),
            GroupSnapshot::Split { .. } => panic!("expected leaf"),
        }
    }
}
