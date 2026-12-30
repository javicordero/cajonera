//! Loading and saving `config.toml` while preserving hand-written unknown keys.
//!
//! A load never fails: a missing file is just the defaults, and a broken file yields the
//! defaults plus an [`ErrorReport`](super::ErrorReport). Saves are atomic.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use toml::{Table, Value};

use super::atomic::{PersistError, atomic_write, preserve_existing};
use super::issue::{ErrorReport, Issue, Severity, line_number};
use super::schema::Config;

/// Serializes concurrent `save()` calls within the same process so their
/// read-merge-write cycles do not clobber each other.
static SAVE_LOCK: Mutex<()> = Mutex::new(());

/// A `config.toml` loaded from disk.
///
/// The parsed document is kept next to the typed configuration, along with a snapshot of
/// the serialized known keys at the last load or save. On save, `config.toml` is re-read
/// from disk and only the keys modified or removed by this instance are applied on top,
/// preserving concurrent edits from other windows/processes as well as unknown
/// hand-written keys and sections. TOML comments and formatting are preserved on no-op
/// saves, but are not preserved when the file is rewritten.
#[derive(Clone, Debug)]
pub struct ConfigFile {
    path: PathBuf,
    document: Table,
    config: Config,
    issues: Vec<Issue>,
    /// The document as last read from disk or written back; `None` after a load error.
    last_saved: Option<Table>,
    /// Serialized known keys at the last load or save, used to compute the exact diff
    /// this instance made. `None` after a load error.
    last_saved_known: Option<Table>,
    /// The loaded file could not be interpreted: back it up before the first save.
    preserve_original: bool,
    saved_revision: u64,
    /// Saves only update memory; the file on disk is never written.
    read_only: bool,
}

impl ConfigFile {
    /// Load `path`, falling back to defaults on any error.
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        match fs::read_to_string(&path) {
            Ok(source) => Self::from_source(path, &source),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::from_source(path, ""),
            Err(error) => {
                let issue =
                    Issue::error(format!("could not read configuration: {error}")).at(path.clone());
                Self {
                    path,
                    document: Table::new(),
                    config: Config::default(),
                    issues: vec![issue],
                    saved_revision: 0,
                    read_only: false,
                    last_saved: None,
                    last_saved_known: None,
                    preserve_original: true,
                }
            }
        }
    }

    /// Parse `source` as if it had been read from `path` (used by tests and callers that
    /// already have the text).
    pub fn from_source(path: impl Into<PathBuf>, source: &str) -> Self {
        let path = path.into();
        match source.parse::<Table>() {
            Ok(document) => {
                let (config, mut issues) = Config::from_document(&document);
                for issue in &mut issues {
                    if issue.file.is_none() {
                        issue.file = Some(path.clone());
                    }
                }
                let last_saved_known = config.to_document().ok();
                Self {
                    path,
                    document: document.clone(),
                    config,
                    issues,
                    saved_revision: 0,
                    read_only: false,
                    last_saved: Some(document),
                    last_saved_known,
                    preserve_original: false,
                }
            }
            Err(error) => {
                let line = error.span().map(|span| line_number(source, span.start));
                let issue = Issue::error(error.message().to_string()).at(path.clone());
                let issue = match line {
                    Some(line) => issue.on_line(line),
                    None => issue,
                };
                Self {
                    path,
                    document: Table::new(),
                    config: Config::default(),
                    issues: vec![issue],
                    saved_revision: 0,
                    read_only: false,
                    last_saved: None,
                    last_saved_known: None,
                    preserve_original: true,
                }
            }
        }
    }

    /// Process-local change token. Loading or editing a draft does not publish a save.
    pub fn saved_revision(&self) -> u64 {
        self.saved_revision
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn config_mut(&mut self) -> &mut Config {
        &mut self.config
    }

    /// The last loaded/merged TOML document, unknown keys included.
    pub fn document(&self) -> &Table {
        &self.document
    }

    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    pub fn report(&self) -> ErrorReport {
        self.issues.iter().cloned().collect()
    }

    pub fn has_errors(&self) -> bool {
        self.issues
            .iter()
            .any(|issue| issue.severity == Severity::Error)
    }

    /// Replace the in-memory configuration, clamping values that can be fixed.
    pub fn set(&mut self, mut config: Config) {
        self.issues.extend(config.validate());
        self.config = config;
    }

    /// Keep every later change in memory: [`save`](Self::save) succeeds without writing.
    pub fn set_read_only(&mut self) {
        self.read_only = true;
    }

    /// Make the next save write `key` of `[section]` even if it has not changed since this
    /// instance last loaded or saved: a copy of it may have written another value since.
    pub fn mark_changed(&mut self, section: &str, key: &str) {
        if let Some(Value::Table(known)) = self
            .last_saved_known
            .as_mut()
            .and_then(|known| known.get_mut(section))
        {
            known.remove(key);
        }
    }

    /// Re-read `config.toml` from disk (when present and valid), apply only the keys
    /// modified or removed by this instance since its last load or save, and write the
    /// merged document atomically.
    ///
    /// Concurrent edits from other instances and unknown hand-written keys survive.
    /// Nothing is written when nothing changed for this instance and disk already
    /// contains all known keys. A file that failed to parse (at load or save time) is
    /// copied to a `.bak` sibling before being replaced.
    pub fn save(&mut self) -> Result<(), PersistError> {
        let _guard = SAVE_LOCK.lock();
        let current_known = self.config.to_document()?;
        if self.read_only {
            merge_known(&mut self.document, current_known);
            return Ok(());
        }
        let disk = read_disk_state(&self.path).map_err(|source| PersistError::Io {
            path: self.path.clone(),
            source,
        })?;

        let (mut target, backup_needed, force_write) = match disk {
            DiskState::Valid(table) => {
                if self.preserve_original {
                    let mut doc = table;
                    merge_known(&mut doc, current_known.clone());
                    (doc, true, true)
                } else {
                    (table, false, false)
                }
            }
            DiskState::Missing => {
                let mut doc = self.document.clone();
                merge_known(&mut doc, current_known.clone());
                (doc, false, true)
            }
            DiskState::Corrupt => {
                let mut doc = self.document.clone();
                merge_known(&mut doc, current_known.clone());
                (doc, true, true)
            }
        };

        let changed = if !force_write {
            match self.last_saved_known.as_ref() {
                Some(base_known) if base_known != &current_known => apply_table_diff(
                    &mut target,
                    base_known,
                    &current_known,
                    self.last_saved.as_ref(),
                    &[],
                ),
                Some(_) => merge_known_missing_only(&mut target, current_known.clone()),
                None => {
                    merge_known(&mut target, current_known.clone());
                    true
                }
            }
        } else {
            true
        };

        if !force_write && !changed {
            self.last_saved_known = Some(current_known);
            return Ok(());
        }

        let text = toml::to_string_pretty(&target)?;
        if backup_needed {
            preserve_existing(&self.path).map_err(|source| PersistError::Io {
                path: self.path.clone(),
                source,
            })?;
        }
        atomic_write(&self.path, text.as_bytes()).map_err(|source| PersistError::Io {
            path: self.path.clone(),
            source,
        })?;
        static NEXT_SAVE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.saved_revision = NEXT_SAVE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.document = target.clone();
        self.last_saved = Some(target);
        // Keep the typed snapshot of *this* instance (not `target`), so a later save
        // does not mistake another instance's concurrent keys for local edits to revert.
        self.last_saved_known = Some(current_known);
        self.preserve_original = false;
        Ok(())
    }
}

enum DiskState {
    Missing,
    Valid(Table),
    Corrupt,
}

fn read_disk_state(path: &Path) -> Result<DiskState, io::Error> {
    match fs::read_to_string(path) {
        Ok(source) => match source.parse::<Table>() {
            Ok(table) => Ok(DiskState::Valid(table)),
            Err(_) => Ok(DiskState::Corrupt),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(DiskState::Missing),
        Err(error) => Err(error),
    }
}

/// Apply only the differences from `base` to `current` onto `target`.
///
/// Untouched keys are left intact in `target`, preserving concurrent edits from other
/// instances and hand-written unknown keys. Keys removed between `base` and `current`
/// are removed from `target`, except non-string entries inside `[keymap.override]`.
/// When a section is modified, stale invalid optional keys that were present in
/// `base_raw` (but dropped from `base`) and remain omitted in `current` are cleaned up.
fn apply_table_diff(
    target: &mut Table,
    base: &Table,
    current: &Table,
    base_raw: Option<&Table>,
    path: &[&str],
) -> bool {
    let mut changed = false;
    let in_keymap_override = path == ["keymap", "override"];

    // 1. Removals: keys present in `base` but absent in `current`.
    for key in base.keys() {
        if current.contains_key(key) {
            continue;
        }
        if in_keymap_override {
            if matches!(target.get(key), Some(Value::String(_))) {
                target.remove(key);
                changed = true;
            }
        } else if target.remove(key).is_some() {
            changed = true;
        }
    }

    // Also drop stale optional keys that were present in the loaded raw document with
    // invalid types (so absent from `base`) when this section is actively rewritten.
    // Keys added concurrently by another instance are absent from `base_raw` and survive.
    if path.len() == 1
        && let Some(raw_section) = base_raw
    {
        for &key in optional_keys(path[0]) {
            if !current.contains_key(key)
                && raw_section.contains_key(key)
                && !base.contains_key(key)
                && target.remove(key).is_some()
            {
                changed = true;
            }
        }
    }

    // 2. Additions and modifications.
    for (key, cur_val) in current {
        match base.get(key) {
            None => {
                if target.get(key) != Some(cur_val) {
                    target.insert(key.clone(), cur_val.clone());
                    changed = true;
                }
            }
            Some(base_val) if base_val == cur_val => {
                // Unchanged by this instance; never overwrite what is on disk.
            }
            Some(Value::Table(base_t)) => {
                if let Value::Table(cur_t) = cur_val {
                    if let Some(Value::Table(target_t)) = target.get_mut(key) {
                        let mut next_path = Vec::with_capacity(path.len() + 1);
                        next_path.extend_from_slice(path);
                        next_path.push(key.as_str());
                        let next_raw = base_raw.and_then(|t| t.get(key)).and_then(Value::as_table);
                        if apply_table_diff(target_t, base_t, cur_t, next_raw, &next_path) {
                            changed = true;
                        }
                    } else {
                        target.insert(key.clone(), cur_val.clone());
                        changed = true;
                    }
                } else if target.get(key) != Some(cur_val) {
                    target.insert(key.clone(), cur_val.clone());
                    changed = true;
                }
            }
            Some(_) => {
                if target.get(key) != Some(cur_val) {
                    target.insert(key.clone(), cur_val.clone());
                    changed = true;
                }
            }
        }
    }

    changed
}

/// Fill only missing or wrong-typed known keys in `target` without overwriting valid
/// values already on disk (used when this instance has no local edits).
fn merge_known_missing_only(target: &mut Table, known: Table) -> bool {
    let mut changed = false;
    for (section, value) in known {
        match (target.get_mut(&section), value) {
            (Some(Value::Table(existing)), Value::Table(fresh)) => {
                for (key, fresh_val) in fresh {
                    if section == "keymap" && key == "override" {
                        if let Value::Table(fresh_overrides) = fresh_val {
                            match existing.get_mut("override") {
                                Some(Value::Table(existing_overrides)) => {
                                    for (action, chord) in fresh_overrides {
                                        if !existing_overrides.contains_key(&action) {
                                            existing_overrides.insert(action, chord);
                                            changed = true;
                                        }
                                    }
                                }
                                _ => {
                                    existing.insert(key, Value::Table(fresh_overrides));
                                    changed = true;
                                }
                            }
                        }
                    } else if !existing.contains_key(&key) {
                        existing.insert(key, fresh_val);
                        changed = true;
                    }
                }
            }
            (Some(_), value @ Value::Table(_)) | (None, value) => {
                target.insert(section, value);
                changed = true;
            }
            (Some(_), _) => {}
        }
    }
    changed
}

/// Optional `[sidebar]` keys omitted when equal to their defaults; remove stale values
/// on save while still preserving unknown hand-written keys.
const SIDEBAR_OPTIONAL_KEYS: &[&str] = &[
    "order",
    "bottom_order",
    "bookmarks",
    "devices",
    "tags",
    "recents",
    "background_color",
    "accent_color",
    "show_clean",
    "show_trash",
    "show_connect_server",
    "show_capacity",
    "show_device_bars",
    "aliases",
    "hidden_devices",
    "show_hidden_devices",
    "density",
    "show_dividers",
];

/// Optional `[appearance]` keys omitted when unset.
const APPEARANCE_OPTIONAL_KEYS: &[&str] = &[
    "accent",
    "legacy_accent",
    "rose_accent",
    "background_tint",
    "background_image",
];

/// Optional `[toolbar]` keys omitted when equal to their defaults.
const TOOLBAR_OPTIONAL_KEYS: &[&str] = &["items", "labels"];

fn optional_keys(section: &str) -> &'static [&'static str] {
    match section {
        "appearance" => APPEARANCE_OPTIONAL_KEYS,
        "general" => &["startup_folder"],
        "home" => &["new_tab_folder"],
        "sidebar" => SIDEBAR_OPTIONAL_KEYS,
        "toolbar" => TOOLBAR_OPTIONAL_KEYS,
        _ => &[],
    }
}

/// Overlay the known sections/keys on the loaded document, keeping everything else.
fn merge_known(document: &mut Table, known: Table) {
    for (section, value) in known {
        match (document.get_mut(&section), value) {
            (Some(Value::Table(existing)), Value::Table(fresh)) => {
                for &key in optional_keys(&section) {
                    if !fresh.contains_key(key) {
                        existing.remove(key);
                    }
                }
                for (key, value) in fresh {
                    if section == "keymap" && key == "override" {
                        merge_override(existing, value);
                    } else {
                        existing.insert(key, value);
                    }
                }
            }
            (_, value) => {
                document.insert(section, value);
            }
        }
    }
}

/// Merge `[keymap.override]` entry by entry.
///
/// The config map is authoritative for string chords (removed overrides disappear), but
/// hand-written entries that are not strings are kept: they were already reported as
/// issues on load and must not be destroyed by a save.
fn merge_override(section: &mut Table, fresh: Value) {
    let Value::Table(fresh) = fresh else {
        return;
    };
    match section.get_mut("override") {
        Some(Value::Table(existing)) => {
            existing.retain(|_, value| !matches!(value, Value::String(_)));
            for (action, chord) in fresh {
                existing.insert(action, chord);
            }
        }
        Some(other) => *other = Value::Table(fresh),
        None => {
            section.insert("override".to_owned(), Value::Table(fresh));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;

    use super::*;
    use crate::config::schema::Language;

    fn temp_config(source: &str) -> (tempfile::TempDir, ConfigFile) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, source).unwrap();
        let file = ConfigFile::load(&path);
        (dir, file)
    }

    fn lookup<'a>(table: &'a Table, path: &[&str]) -> Option<&'a Value> {
        let (first, rest) = path.split_first()?;
        let mut value = table.get(*first)?;
        for key in rest {
            value = value.as_table()?.get(*key)?;
        }
        Some(value)
    }

    #[test]
    fn missing_file_loads_defaults_without_issues() {
        let dir = tempfile::tempdir().unwrap();
        let file = ConfigFile::load(dir.path().join("config.toml"));
        assert_eq!(*file.config(), Config::default());
        assert!(file.issues().is_empty());
    }

    #[test]
    fn window_opacity_survives_save_and_reload() {
        let (_dir, mut file) = temp_config("[appearance]\nopacity = 5\n");
        assert_eq!(file.config().appearance.opacity, crate::config::OPACITY_MIN);
        let mut config = file.config().clone();
        config.appearance.opacity = 75;
        file.set(config);
        file.save().unwrap();
        let reloaded = ConfigFile::load(file.path());
        assert_eq!(reloaded.config().appearance.opacity, 75);
        assert!(reloaded.issues().is_empty());
    }

    #[test]
    fn a_hand_written_toolbar_keeps_what_it_can() {
        let source = r#"
[toolbar]
items = ["ops.copy", "future.action", 7, "ops.copy", "separator", "ops.cut", "separator"]
labels = "ops.copy"
note = "mine"
"#;
        let (_dir, mut file) = temp_config(source);
        let toolbar = &file.config().toolbar;
        assert_eq!(
            toolbar.items(),
            [
                "ops.copy",
                "future.action",
                "separator",
                "ops.cut",
                "separator"
            ]
        );
        assert!(toolbar.shows_label("command_bar.new"), "default labels");
        let at = |path: &str| {
            file.issues()
                .iter()
                .filter(|i| i.key.as_deref() == Some(path))
                .count()
        };
        assert_eq!(at("toolbar.items"), 2, "wrong type and repeated id");
        assert_eq!(at("toolbar.labels"), 1);
        assert!(!file.has_errors());

        file.config_mut().toolbar.remove("ops.cut");
        file.save().unwrap();
        let mut again = ConfigFile::load(file.path());
        assert_eq!(
            again.config().toolbar.items(),
            ["ops.copy", "future.action", "separator", "separator"]
        );
        again.config_mut().toolbar = Default::default();
        again.save().unwrap();
        let reset = ConfigFile::load(file.path());
        assert!(reset.config().toolbar.is_default());
        let stored = reset.document()["toolbar"].as_table().unwrap();
        assert_eq!(stored.keys().collect::<Vec<_>>(), ["note"]);
    }

    #[test]
    fn unknown_keys_survive_save() {
        let source = "\
[general]
language = \"es\"
hand_written = 42

[custom_section]
keep = \"me\"

[keymap.override]
\"app.quit\" = \"ctrl+q\"
";
        let (_dir, mut file) = temp_config(source);
        assert_eq!(file.config().general.language, Language::Es);
        assert!(file.issues().iter().any(|issue| {
            issue.key.as_deref() == Some("general.hand_written")
                && issue.file.as_deref() == Some(file.path())
        }));
        file.save().unwrap();

        let saved: Table = fs::read_to_string(file.path()).unwrap().parse().unwrap();
        assert_eq!(
            lookup(&saved, &["general", "hand_written"]).and_then(Value::as_integer),
            Some(42)
        );
        assert_eq!(
            lookup(&saved, &["custom_section", "keep"]).and_then(Value::as_str),
            Some("me")
        );
        assert_eq!(
            lookup(&saved, &["general", "language"]).and_then(Value::as_str),
            Some("es")
        );
        assert_eq!(
            lookup(&saved, &["keymap", "override", "app.quit"]).and_then(Value::as_str),
            Some("ctrl+q")
        );
        // Every known key is present after a save, even when the file was partial.
        assert_eq!(
            lookup(&saved, &["appearance", "icon_size"]).and_then(Value::as_integer),
            Some(48)
        );
    }

    #[test]
    fn broken_toml_reports_line_and_keeps_defaults() {
        let (_dir, file) = temp_config("[general\nlanguage = \"es\"\n");
        assert_eq!(*file.config(), Config::default());

        let report = file.report();
        assert!(report.has_errors());
        let issue = &report.issues()[0];
        assert_eq!(issue.file.as_deref(), Some(file.path()));
        assert!(issue.line.is_some());
        assert!(!issue.message.is_empty());
    }

    #[test]
    fn section_with_wrong_type_is_reported_and_replaced_on_save() {
        let (_dir, mut file) = temp_config("general = 5\n");
        assert_eq!(*file.config(), Config::default());
        assert_eq!(file.issues().len(), 1);
        assert!(!file.has_errors());

        file.save().unwrap();
        let saved: Table = fs::read_to_string(file.path()).unwrap().parse().unwrap();
        assert_eq!(
            lookup(&saved, &["general", "language"]).and_then(Value::as_str),
            Some("en")
        );
    }

    #[test]
    fn favorites_survive_a_save_reload_roundtrip() {
        let base = if cfg!(windows) {
            std::path::PathBuf::from(r"C:\tmp")
        } else {
            std::path::PathBuf::from("/tmp")
        };
        let a = base.join("cajonera-fav-a");
        let b = base.join("cajonera-fav-b");
        let (_dir, mut file) = temp_config("");
        file.config_mut().favorites.paths = vec![a.clone(), b.clone()];
        file.save().unwrap();

        let reloaded = ConfigFile::load(file.path());
        assert_eq!(reloaded.config().favorites.paths(), [a, b]);
        let saved: Table = fs::read_to_string(file.path()).unwrap().parse().unwrap();
        assert_eq!(
            lookup(&saved, &["favorites", "paths"])
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(2)
        );
    }

    #[test]
    fn clearing_background_image_and_tint_removes_keys_from_file() {
        let source = "\
[appearance]
background_image = \"/tmp/wallpaper.png\"
background_tint = \"#112233\"
";
        let (_dir, mut file) = temp_config(source);
        assert_eq!(
            file.config().appearance.background_image.as_deref(),
            Some("/tmp/wallpaper.png")
        );
        assert_eq!(
            file.config().appearance.background_tint.as_deref(),
            Some("#112233")
        );

        let mut config = file.config().clone();
        config.appearance.background_image = None;
        config.appearance.background_tint = None;
        file.set(config);
        file.save().unwrap();

        let saved: Table = fs::read_to_string(file.path()).unwrap().parse().unwrap();
        assert_eq!(lookup(&saved, &["appearance", "background_image"]), None);
        assert_eq!(lookup(&saved, &["appearance", "background_tint"]), None);

        let reloaded = ConfigFile::load(file.path());
        assert_eq!(reloaded.config().appearance.background_image, None);
        assert_eq!(reloaded.config().appearance.background_tint, None);
    }

    #[test]
    fn custom_themes_have_independent_accents() {
        use crate::config::Theme;
        for theme in [Theme::DarkLegacy, Theme::LightRose] {
            check_independent_accent(theme);
        }
    }

    fn check_independent_accent(theme: crate::config::Theme) {
        use crate::config::Theme;
        let (_dir, mut file) = temp_config("[appearance]\naccent = '#D70082'\n");
        let mut config = file.config().clone();
        config.appearance.theme = theme;
        assert_eq!(config.appearance.active_accent(), None);
        config.appearance.set_active_accent(Some("#BBAAFF".into()));
        file.set(config);
        file.save().unwrap();
        let reloaded = ConfigFile::load(file.path());
        let mut appearance = reloaded.config().appearance.clone();
        assert_eq!(appearance.theme, theme);
        assert_eq!(appearance.active_accent(), Some("#BBAAFF"));
        appearance.theme = Theme::Light;
        assert_eq!(appearance.active_accent(), Some("#D70082"));
        let mut reset = reloaded.config().clone();
        reset.appearance.set_active_accent(None);
        file.set(reset);
        file.save().unwrap();
        let reset = ConfigFile::load(file.path());
        assert_eq!(reset.config().appearance.active_accent(), None);
        assert_eq!(reset.config().appearance.accent.as_deref(), Some("#D70082"));
    }

    #[test]
    fn set_then_save_persists_changes() {
        let (_dir, mut file) = temp_config("");
        let mut config = file.config().clone();
        config.appearance.icon_size = 64;
        config.appearance.sizes.insert("details".into(), 47);
        config.appearance.file_density = crate::config::FileDensity::Spacious;
        config
            .keymap
            .overrides
            .insert("app.quit".to_owned(), "ctrl+q".to_owned());
        file.set(config);
        file.save().unwrap();

        let reloaded = ConfigFile::load(file.path());
        assert_eq!(reloaded.config().appearance.icon_size, 64);
        assert_eq!(reloaded.config().appearance.sizes.get("details"), Some(&47));
        assert_eq!(
            reloaded.config().appearance.file_density,
            crate::config::FileDensity::Spacious
        );
        assert_eq!(
            reloaded
                .config()
                .keymap
                .overrides
                .get("app.quit")
                .map(String::as_str),
            Some("ctrl+q")
        );
    }

    #[test]
    fn non_string_keymap_entries_survive_save() {
        let (_dir, mut file) =
            temp_config("[keymap.override]\n\"app.quit\" = \"ctrl+q\"\n\"broken\" = 7\n");
        assert_eq!(file.issues().len(), 1);
        assert_eq!(file.config().keymap.overrides.len(), 1);

        file.config_mut().keymap.overrides.clear();
        file.config_mut()
            .keymap
            .overrides
            .insert("app.open".to_owned(), "ctrl+o".to_owned());
        file.save().unwrap();

        let saved: Table = fs::read_to_string(file.path()).unwrap().parse().unwrap();
        // The stale string chord is gone; the non-string hand-written entry is kept.
        assert_eq!(lookup(&saved, &["keymap", "override", "app.quit"]), None);
        assert_eq!(
            lookup(&saved, &["keymap", "override", "broken"]).and_then(Value::as_integer),
            Some(7)
        );
        assert_eq!(
            lookup(&saved, &["keymap", "override", "app.open"]).and_then(Value::as_str),
            Some("ctrl+o")
        );
    }

    #[test]
    fn failed_save_leaves_existing_files_intact() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("blocker");
        fs::write(&blocker, "not a directory").unwrap();

        let mut file = ConfigFile::from_source(
            blocker.join("config.toml"),
            "[general]\nlanguage = \"es\"\n",
        );
        assert!(file.save().is_err());
        assert_eq!(fs::read_to_string(&blocker).unwrap(), "not a directory");
        let entries: Vec<OsString> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![OsString::from("blocker")]);
    }

    #[test]
    fn unreadable_config_reports_an_error_and_uses_defaults() {
        let dir = tempfile::tempdir().unwrap();
        // A directory cannot be read as a file.
        let file = ConfigFile::load(dir.path());
        assert_eq!(*file.config(), Config::default());
        assert!(file.has_errors());
        assert_eq!(file.report().len(), 1);
    }

    #[test]
    fn save_leaves_no_temp_files() {
        let (_dir, mut file) = temp_config("[general]\nlanguage = \"es\"\n");
        file.save().unwrap();

        let entries: Vec<OsString> = fs::read_dir(file.path().parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![OsString::from("config.toml")]);
    }

    #[test]
    fn unchanged_save_leaves_the_file_untouched() {
        let text = toml::to_string_pretty(&Config::default().to_document().unwrap()).unwrap();
        let source = format!("# hand-written comment\n{text}");
        let (_dir, mut file) = temp_config(&source);
        assert!(file.issues().is_empty());

        file.save().unwrap();
        // No write happened, so comments and formatting survive a no-op save.
        assert_eq!(fs::read_to_string(file.path()).unwrap(), source);
    }

    #[test]
    fn a_read_only_file_keeps_changes_in_memory() {
        let source = "[general]\nlanguage = \"es\"\n";
        let (_dir, mut file) = temp_config(source);
        file.set_read_only();
        file.config_mut().appearance.icon_size = 96;

        file.save().unwrap();
        assert_eq!(file.config().appearance.icon_size, 96);
        assert_eq!(file.saved_revision(), 0, "other windows are not told");
        assert_eq!(fs::read_to_string(file.path()).unwrap(), source);
    }

    #[test]
    fn unchanged_save_recreates_a_deleted_file() {
        let text = toml::to_string_pretty(&Config::default().to_document().unwrap()).unwrap();
        let (_dir, mut file) = temp_config(&text);
        fs::remove_file(file.path()).unwrap();

        file.save().unwrap();
        assert!(file.path().is_file());
    }

    #[test]
    fn broken_config_is_backed_up_before_save() {
        let source = "[general\nlanguage = \"es\"\n";
        let (_dir, mut file) = temp_config(source);
        assert!(file.has_errors());

        file.save().unwrap();
        let backup = file.path().parent().unwrap().join("config.toml.bak");
        assert_eq!(fs::read_to_string(&backup).unwrap(), source);
        // The rewritten file is valid again.
        assert!(ConfigFile::load(file.path()).issues().is_empty());
    }

    #[test]
    fn a_repaired_file_is_not_backed_up_again() {
        let (_dir, mut file) = temp_config("not = [ valid");
        file.save().unwrap();
        file.save().unwrap();

        let backups = fs::read_dir(file.path().parent().unwrap())
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains(".bak")
            })
            .count();
        assert_eq!(backups, 1);
    }

    #[test]
    fn saving_over_an_unreadable_path_fails_without_destroying_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut file = ConfigFile::load(dir.path());
        assert!(file.has_errors());

        assert!(file.save().is_err());
        assert!(dir.path().is_dir());
    }

    #[test]
    fn two_instances_editing_distinct_keys_preserve_both_in_either_order() {
        for save_a_first in [true, false] {
            let initial = "\
[general]
language = \"en\"

[appearance]
icon_size = 48
show_hidden = false
";
            let (_dir, mut a) = temp_config(initial);
            let mut b = ConfigFile::load(a.path());

            a.config_mut().general.language = Language::Es;
            b.config_mut().appearance.icon_size = 72;

            if save_a_first {
                a.save().unwrap();
                b.save().unwrap();
            } else {
                b.save().unwrap();
                a.save().unwrap();
            }

            let reloaded = ConfigFile::load(a.path());
            assert_eq!(reloaded.config().general.language, Language::Es);
            assert_eq!(reloaded.config().appearance.icon_size, 72);
            assert!(!reloaded.config().appearance.show_hidden);
        }
    }

    #[test]
    fn second_save_from_stale_instance_keeps_other_instances_changes() {
        let (_dir, mut a) = temp_config("[general]\nlanguage = \"en\"\n");
        let mut b = ConfigFile::load(a.path());

        a.config_mut().general.language = Language::Fr;
        a.save().unwrap();

        b.config_mut().appearance.icon_size = 96;
        b.save().unwrap();

        // `a` still has `icon_size = 48` in memory, and edits a third key.
        a.config_mut().search.recursive_default = true;
        a.save().unwrap();

        let reloaded = ConfigFile::load(a.path());
        assert_eq!(reloaded.config().general.language, Language::Fr);
        assert_eq!(reloaded.config().appearance.icon_size, 96);
        assert!(reloaded.config().search.recursive_default);
    }

    #[test]
    fn the_startup_choice_survives_a_save_and_a_reload() {
        use crate::config::SessionRestore;
        let folder = std::env::temp_dir().join("work");
        for choice in SessionRestore::ALL {
            let (_dir, mut file) = temp_config("");
            assert_eq!(file.config().general.session_restore, SessionRestore::Last);
            file.config_mut().general.session_restore = *choice;
            file.config_mut().general.startup_folder = Some(folder.clone());
            file.save().unwrap();

            let mut reloaded = ConfigFile::load(file.path());
            assert!(reloaded.issues().is_empty(), "{:?}", reloaded.issues());
            assert_eq!(reloaded.config().general, file.config().general);

            reloaded.config_mut().general.startup_folder = None;
            reloaded.save().unwrap();
            let cleared = ConfigFile::load(file.path());
            assert_eq!(cleared.config().general.startup_folder, None);
            assert_eq!(cleared.config().general.session_restore, *choice);
        }
    }

    #[test]
    fn a_broken_startup_choice_falls_back_and_says_why() {
        let source = "[general]\nsession_restore = \"moon\"\nstartup_folder = \"relative\"\n";
        let file = ConfigFile::from_source("config.toml", source);
        assert_eq!(file.config().general, Default::default());
        let keys: Vec<_> = file
            .issues()
            .iter()
            .filter_map(|issue| issue.key.as_deref())
            .collect();
        assert_eq!(keys, ["general.session_restore", "general.startup_folder"]);
    }

    #[test]
    fn reset_and_key_removal_do_not_clobber_concurrent_or_unknown_keys() {
        let folder = if cfg!(windows) { r"C:\\tmp" } else { "/tmp" };
        let initial = format!(
            "\
[appearance]
accent = \"#D70082\"
icon_size = 48

[toolbar]
items = [\"ops.copy\", \"ops.cut\"]
labels = [\"ops.copy\"]
note = \"keep\"

[home]
new_tab = \"folder\"
new_tab_folder = \"{folder}\"

[custom_section]
flag = true
"
        );
        let (_dir, mut a) = temp_config(&initial);
        let mut b = ConfigFile::load(a.path());

        // `b` edits unrelated keys and writes directly to disk.
        b.config_mut().appearance.icon_size = 64;
        b.config_mut().operations.confirm_trash = true;
        b.save().unwrap();

        // `a` explicitly clears accent, new_tab_folder and resets toolbar to defaults.
        a.config_mut().appearance.accent = None;
        a.config_mut().home.new_tab_folder = None;
        a.config_mut().toolbar = Default::default();
        a.save().unwrap();

        let saved: Table = fs::read_to_string(a.path()).unwrap().parse().unwrap();
        assert_eq!(lookup(&saved, &["appearance", "accent"]), None);
        assert_eq!(lookup(&saved, &["home", "new_tab_folder"]), None);
        assert_eq!(lookup(&saved, &["toolbar", "items"]), None);
        assert_eq!(lookup(&saved, &["toolbar", "labels"]), None);
        assert_eq!(
            lookup(&saved, &["toolbar", "note"]).and_then(Value::as_str),
            Some("keep")
        );
        assert_eq!(
            lookup(&saved, &["custom_section", "flag"]).and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            lookup(&saved, &["appearance", "icon_size"]).and_then(Value::as_integer),
            Some(64)
        );
        assert_eq!(
            lookup(&saved, &["operations", "confirm_trash"]).and_then(Value::as_bool),
            Some(true)
        );
    }

    #[test]
    fn keymap_override_merge_preserves_concurrent_and_non_string_entries() {
        let initial = "\
[keymap.override]
\"app.quit\" = \"ctrl+q\"
\"broken\" = 7
";
        let (_dir, mut a) = temp_config(initial);
        let mut b = ConfigFile::load(a.path());

        b.config_mut()
            .keymap
            .overrides
            .insert("app.open".to_owned(), "ctrl+o".to_owned());
        b.save().unwrap();

        a.config_mut().keymap.overrides.remove("app.quit");
        a.save().unwrap();

        let saved: Table = fs::read_to_string(a.path()).unwrap().parse().unwrap();
        assert_eq!(lookup(&saved, &["keymap", "override", "app.quit"]), None);
        assert_eq!(
            lookup(&saved, &["keymap", "override", "app.open"]).and_then(Value::as_str),
            Some("ctrl+o")
        );
        assert_eq!(
            lookup(&saved, &["keymap", "override", "broken"]).and_then(Value::as_integer),
            Some(7)
        );
    }

    #[test]
    fn externally_added_unknown_keys_survive_partial_save() {
        let (_dir, mut file) = temp_config("[general]\nlanguage = \"en\"\n");
        fs::write(
            file.path(),
            "[general]\nlanguage = \"en\"\n[external]\nadded = \"later\"\n",
        )
        .unwrap();

        file.config_mut().general.language = Language::Es;
        file.save().unwrap();

        let saved: Table = fs::read_to_string(file.path()).unwrap().parse().unwrap();
        assert_eq!(
            lookup(&saved, &["general", "language"]).and_then(Value::as_str),
            Some("es")
        );
        assert_eq!(
            lookup(&saved, &["external", "added"]).and_then(Value::as_str),
            Some("later")
        );
    }

    #[test]
    fn file_corrupted_after_load_is_backed_up_and_repaired_on_save() {
        let (_dir, mut file) = temp_config("[general]\nlanguage = \"en\"\n");
        let broken = "[general\nlanguage = \"broken\"";
        fs::write(file.path(), broken).unwrap();

        file.config_mut().general.language = Language::De;
        file.save().unwrap();

        let backup = file.path().parent().unwrap().join("config.toml.bak");
        assert_eq!(fs::read_to_string(&backup).unwrap(), broken);
        let reloaded = ConfigFile::load(file.path());
        assert!(reloaded.issues().is_empty());
        assert_eq!(reloaded.config().general.language, Language::De);
    }

    #[test]
    fn file_deleted_after_load_is_recreated_with_pending_edits() {
        let (_dir, mut file) = temp_config("[general]\nlanguage = \"es\"\n");
        fs::remove_file(file.path()).unwrap();

        file.config_mut().appearance.icon_size = 80;
        file.save().unwrap();

        let reloaded = ConfigFile::load(file.path());
        assert_eq!(reloaded.config().general.language, Language::Es);
        assert_eq!(reloaded.config().appearance.icon_size, 80);
    }

    #[test]
    fn same_key_edited_by_two_instances_uses_last_writer_wins() {
        let (_dir, mut a) = temp_config("[general]\nlanguage = \"en\"\n");
        let mut b = ConfigFile::load(a.path());

        a.config_mut().general.language = Language::Es;
        b.config_mut().general.language = Language::Fr;

        a.save().unwrap();
        b.save().unwrap();

        let reloaded = ConfigFile::load(a.path());
        assert_eq!(reloaded.config().general.language, Language::Fr);
    }

    #[test]
    fn unchanged_save_does_not_overwrite_concurrent_edit_on_partial_file() {
        let (_dir, mut a) = temp_config("[general]\nlanguage = \"en\"\n");
        let mut b = ConfigFile::load(a.path());

        b.config_mut().appearance.icon_size = 112;
        b.save().unwrap();

        // `a` made no edits, so saving must not reset `icon_size` back to 48.
        a.save().unwrap();

        let reloaded = ConfigFile::load(a.path());
        assert_eq!(reloaded.config().appearance.icon_size, 112);
    }

    #[test]
    fn a_marked_key_is_written_over_the_value_saved_by_a_copy() {
        let (_dir, mut file) = temp_config("[operations]\nverify_after_copy = false\n");
        let mut copy = file.clone();
        copy.config_mut().operations.verify_after_copy = true;
        copy.config_mut().appearance.icon_size = 88;
        copy.save().unwrap();

        // Unchanged here, so a plain save leaves the copy's value alone.
        file.save().unwrap();
        let saved = ConfigFile::load(file.path());
        assert!(saved.config().operations.verify_after_copy);

        file.mark_changed("operations", "verify_after_copy");
        file.save().unwrap();
        let saved = ConfigFile::load(file.path());
        assert!(!saved.config().operations.verify_after_copy);
        assert_eq!(saved.config().appearance.icon_size, 88);
    }

    #[test]
    fn concurrent_thread_saves_preserve_all_distinct_keys() {
        let (_dir, seed) = temp_config("[general]\nlanguage = \"en\"\n");
        let path = seed.path().to_path_buf();

        let p1 = path.clone();
        let p2 = path.clone();
        let p3 = path.clone();

        let t1 = std::thread::spawn(move || {
            let mut f = ConfigFile::load(p1);
            f.config_mut().general.language = Language::Es;
            f.save().unwrap();
        });
        let t2 = std::thread::spawn(move || {
            let mut f = ConfigFile::load(p2);
            f.config_mut().appearance.icon_size = 88;
            f.save().unwrap();
        });
        let t3 = std::thread::spawn(move || {
            let mut f = ConfigFile::load(p3);
            f.config_mut().search.recursive_default = true;
            f.save().unwrap();
        });

        t1.join().unwrap();
        t2.join().unwrap();
        t3.join().unwrap();

        let reloaded = ConfigFile::load(&path);
        assert!(reloaded.issues().is_empty());
        assert_eq!(reloaded.config().general.language, Language::Es);
        assert_eq!(reloaded.config().appearance.icon_size, 88);
        assert!(reloaded.config().search.recursive_default);
    }
}
