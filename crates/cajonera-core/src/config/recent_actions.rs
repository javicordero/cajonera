//! The actions run lately from the command palette: `recent-actions.json`.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::atomic_write;

/// How many actions are remembered.
pub const MAX_RECENT_ACTIONS: usize = 8;

/// Ids of the actions run lately, most recent first. An id this version does not know
/// stays in the list: it may belong to another one, or to a custom action now missing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentActions {
    ids: Vec<String>,
}

impl RecentActions {
    /// Put `id` first. Returns whether the list changed.
    pub fn record(&mut self, id: &str) -> bool {
        if self.ids.first().is_some_and(|first| first == id) {
            return false;
        }
        self.ids.retain(|known| known != id);
        self.ids.insert(0, id.to_owned());
        self.ids.truncate(MAX_RECENT_ACTIONS);
        true
    }

    /// The ids, most recent first.
    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    /// Read the list; a missing or unreadable file is an empty one.
    pub fn load(path: &Path) -> Self {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    tracing::warn!(path = %path.display(), %error, "could not read recent actions");
                }
                return Self::default();
            }
        };
        match serde_json::from_slice::<Self>(&bytes) {
            Ok(mut recent) => {
                recent.ids.truncate(MAX_RECENT_ACTIONS);
                recent
            }
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "could not parse recent actions");
                Self::default()
            }
        }
    }

    /// Replace the file atomically.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|error| error.to_string())?;
        atomic_write(path, &bytes)
            .map_err(|error| format!("could not write {}: {error}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_action_goes_first_once_and_the_list_is_bounded() {
        let mut recent = RecentActions::default();
        for id in ["a", "b", "a"] {
            assert!(recent.record(id));
        }
        assert!(!recent.record("a"), "already first");
        assert_eq!(recent.ids(), ["a", "b"]);
        for id in 0..20 {
            recent.record(&id.to_string());
        }
        assert_eq!(recent.ids().len(), MAX_RECENT_ACTIONS);
        assert_eq!(recent.ids()[0], "19");
    }

    #[test]
    fn the_list_survives_a_restart_and_a_broken_file_is_an_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state").join("recent-actions.json");
        assert_eq!(RecentActions::load(&path), RecentActions::default());
        let mut recent = RecentActions::default();
        recent.record("ops.copy");
        recent.save(&path).unwrap();
        assert_eq!(RecentActions::load(&path), recent);
        std::fs::write(&path, "{").unwrap();
        assert_eq!(RecentActions::load(&path), RecentActions::default());
    }
}
