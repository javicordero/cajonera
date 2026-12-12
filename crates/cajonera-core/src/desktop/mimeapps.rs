//! Reading and writing `mimeapps.list` associations.
//!
//! The XDG MIME Applications spec defines `mimeapps.list` with
//! `[Default Applications]`, `[Added Associations]` and `[Removed Associations]`.
//! System and user files are layered: the first file (user config) that mentions a
//! MIME type wins.
//!
//! Writing is deliberately narrow: [`set_default_application`] backs up the
//! existing file and only rewrites the `[Default Applications]` key of one MIME
//! type. The UI is responsible for asking the user first - this module performs no
//! prompting and no system-wide changes.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

/// File name of the association file.
pub const MIMEAPPS_FILE: &str = "mimeapps.list";

/// Merged view of every `mimeapps.list` layer.
#[derive(Clone, Debug, Default)]
pub struct MimeApps {
    defaults: HashMap<String, Vec<String>>,
    added: HashMap<String, Vec<String>>,
    removed: HashMap<String, HashSet<String>>,
}

/// Result of writing a default association.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetDefaultOutcome {
    /// The file that was written.
    pub path: PathBuf,
    /// Backup of the previous file, when it existed.
    pub backup: Option<PathBuf>,
    /// The desktop id that was previously the default for this MIME type.
    pub previous: Option<String>,
}

impl MimeApps {
    /// Load the standard layers in XDG MIME Applications spec order.
    ///
    /// Blocking (reads a handful of files): call it from a worker.
    pub fn from_env() -> Self {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP")
            .ok()
            .and_then(|value| value.split(':').next().map(str::to_lowercase));
        let files = search_paths(
            config_home(),
            data_home(),
            &config_dirs(),
            &data_dirs(),
            desktop.as_deref(),
        );
        Self::from_files(files)
    }

    /// Merge the given files, in priority order (first file wins per MIME type).
    pub fn from_files<I, P>(files: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let layers = files
            .into_iter()
            .filter_map(|file| {
                let file = file.as_ref();
                // Lossy on purpose: one stray non-UTF-8 byte must not discard the
                // ASCII associations around it.
                let bytes = std::fs::read(file).ok()?;
                let text = String::from_utf8_lossy(&bytes).into_owned();
                Some((file.to_path_buf(), text))
            })
            .collect::<Vec<_>>();
        Self::from_layers(layers)
    }

    /// Merge already-read layers (origin path, contents), in priority order.
    pub fn from_layers<I>(layers: I) -> Self
    where
        I: IntoIterator<Item = (PathBuf, String)>,
    {
        let mut merged = Self::default();
        for (_, text) in layers {
            let parsed = ParsedMimeApps::parse(&text);
            for (mime, ids) in parsed.defaults {
                merged.defaults.entry(mime).or_insert(ids);
            }
            for (mime, ids) in parsed.added {
                merged.added.entry(mime).or_insert(ids);
            }
            for (mime, ids) in parsed.removed {
                merged.removed.entry(mime).or_default().extend(ids);
            }
        }
        merged
    }

    /// The preferred desktop id for a MIME type, if any file set one.
    pub fn default_for(&self, mime: &str) -> Option<&str> {
        self.defaults.get(mime)?.first().map(String::as_str)
    }

    /// Every id listed under `[Default Applications]` for a MIME type.
    pub fn defaults_for(&self, mime: &str) -> &[String] {
        self.defaults
            .get(mime)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Ids listed under `[Added Associations]` for a MIME type.
    pub fn added_for(&self, mime: &str) -> &[String] {
        self.added.get(mime).map(Vec::as_slice).unwrap_or_default()
    }

    /// Whether an association was explicitly removed by the user.
    pub fn is_removed(&self, mime: &str, desktop_id: &str) -> bool {
        self.removed
            .get(mime)
            .is_some_and(|ids| ids.contains(desktop_id))
    }
}

/// Parse one `mimeapps.list` into its sections.
#[derive(Clone, Debug, Default)]
struct ParsedMimeApps {
    defaults: HashMap<String, Vec<String>>,
    added: HashMap<String, Vec<String>>,
    removed: HashMap<String, HashSet<String>>,
}

impl ParsedMimeApps {
    fn parse(text: &str) -> Self {
        let mut parsed = Self::default();
        let mut section = String::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(name) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                section = name.trim().to_owned();
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().to_owned();
            let ids: Vec<String> = value
                .split(';')
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect();
            match section.as_str() {
                "Default Applications" => {
                    parsed.defaults.entry(key).or_insert(ids);
                }
                "Added Associations" => {
                    parsed.added.entry(key).or_insert(ids);
                }
                "Removed Associations" => {
                    parsed.removed.entry(key).or_default().extend(ids);
                }
                _ => {}
            }
        }
        parsed
    }
}

/// Set `mime` to `desktop_id` in `[Default Applications]`, preserving everything else.
///
/// This is a pure text transformation so it can be tested without touching disk.
pub fn set_key_in_text(text: &str, mime: &str, desktop_id: &str) -> String {
    let value = format!("{desktop_id};");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut section_start = None;
    let mut section_end = lines.len();

    for (index, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if section_start.is_some() {
                section_end = index;
                break;
            }
            if trimmed == "[Default Applications]" {
                section_start = Some(index);
            }
        }
    }

    match section_start {
        Some(start) => {
            let key_lines: Vec<usize> = ((start + 1)..section_end)
                .filter(|&index| {
                    lines[index]
                        .trim()
                        .split_once('=')
                        .is_some_and(|(key, _)| key.trim() == mime)
                })
                .collect();
            if key_lines.is_empty() {
                lines.insert(start + 1, format!("{mime}={value}"));
            } else {
                // Rewrite every duplicate so a corrupt file cannot keep an old
                // association after the last one.
                for index in key_lines {
                    lines[index] = format!("{mime}={value}");
                }
            }
        }
        None => {
            if !lines.is_empty() && lines.last().is_some_and(|line| !line.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[Default Applications]".to_owned());
            lines.push(format!("{mime}={value}"));
        }
    }

    let mut out = lines.join("\n");
    if text.ends_with('\n') || !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Read the default association for `mime` from a `mimeapps.list` text.
pub fn default_in_text(text: &str, mime: &str) -> Option<String> {
    ParsedMimeApps::parse(text)
        .defaults
        .get(mime)?
        .first()
        .cloned()
}

/// Write the user default association after backing the file up.
///
/// **The caller must have obtained explicit user confirmation**; this function
/// never prompts. It only writes `$XDG_CONFIG_HOME/mimeapps.list` (never a system
/// path) and leaves the previous contents in `mimeapps.list.bak`.
pub fn set_default_application(
    mime: &str,
    desktop_id: &str,
    config_home: &Path,
) -> std::io::Result<SetDefaultOutcome> {
    let path = config_home.join(MIMEAPPS_FILE);
    // A missing file is the normal first-write case; any other read error (no
    // permission, a directory in the way...) must not be silently overwritten.
    let existing = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error),
    };
    let previous = default_in_text(&existing, mime);

    std::fs::create_dir_all(config_home)?;

    let backup = if path.exists() {
        let backup = config_home.join(format!("{MIMEAPPS_FILE}.bak"));
        std::fs::copy(&path, &backup)?;
        Some(backup)
    } else {
        None
    };

    let updated = set_key_in_text(&existing, mime, desktop_id);
    let mut temp = tempfile::NamedTempFile::new_in(config_home)?;
    temp.write_all(updated.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(&path).map_err(|error| error.error)?;

    Ok(SetDefaultOutcome {
        path,
        backup,
        previous,
    })
}

/// The `mimeapps.list` search order defined by the XDG MIME Applications spec:
/// config home, config dirs, data home and data dirs; the desktop-specific file
/// comes before the generic one in each directory.
pub fn search_paths(
    config_home: Option<PathBuf>,
    data_home: Option<PathBuf>,
    config_dirs: &[PathBuf],
    data_dirs: &[PathBuf],
    desktop: Option<&str>,
) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut push = |dir: &Path, desktop: Option<&str>| {
        if let Some(desktop) = desktop {
            files.push(dir.join(format!("{desktop}-{MIMEAPPS_FILE}")));
        }
        files.push(dir.join(MIMEAPPS_FILE));
    };
    if let Some(dir) = &config_home {
        push(dir, desktop);
    }
    for dir in config_dirs {
        push(dir, desktop);
    }
    if let Some(dir) = &data_home {
        push(&dir.join("applications"), desktop);
    }
    for dir in data_dirs {
        push(&dir.join("applications"), desktop);
    }
    files
}

fn config_home() -> Option<PathBuf> {
    non_empty_env("XDG_CONFIG_HOME")
        .or_else(|| non_empty_env("HOME").map(|home| home.join(".config")))
}

fn config_dirs() -> Vec<PathBuf> {
    std::env::var("XDG_CONFIG_DIRS")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/etc/xdg".to_owned())
        .split(':')
        .filter(|part| !part.is_empty())
        .map(PathBuf::from)
        .collect()
}

fn data_home() -> Option<PathBuf> {
    non_empty_env("XDG_DATA_HOME")
        .or_else(|| non_empty_env("HOME").map(|home| home.join(".local/share")))
}

fn data_dirs() -> Vec<PathBuf> {
    std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned())
        .split(':')
        .filter(|part| !part.is_empty())
        .map(PathBuf::from)
        .collect()
}

fn non_empty_env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn parsing_and_editing_never_panic(text in ".*", mime in ".*", id in ".*") {
            let _ = ParsedMimeApps::parse(&text);
            let _ = set_key_in_text(&text, &mime, &id);
        }
    }

    #[test]
    fn parses_sections_and_semicolon_lists() {
        let text = "\
[Default Applications]
text/plain=org.gnome.TextEditor.desktop;
image/png=org.gnome.eog.desktop;gimp.desktop

[Added Associations]
text/markdown=editor.desktop;
";
        let parsed = ParsedMimeApps::parse(text);
        assert_eq!(
            parsed.defaults["text/plain"],
            ["org.gnome.TextEditor.desktop"]
        );
        assert_eq!(
            parsed.defaults["image/png"],
            ["org.gnome.eog.desktop", "gimp.desktop"]
        );
        assert_eq!(parsed.added["text/markdown"], ["editor.desktop"]);
    }

    #[test]
    fn invalid_utf8_does_not_discard_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("mimeapps.list");
        let mut bytes = b"[Default Applications]\ntext/plain=editor.desktop;\n".to_vec();
        bytes.push(0xff);
        std::fs::write(&file, bytes).unwrap();
        let apps = MimeApps::from_files([&file]);
        assert_eq!(apps.default_for("text/plain"), Some("editor.desktop"));
    }

    #[test]
    fn first_layer_wins() {
        let apps = MimeApps::from_layers(vec![
            (
                PathBuf::from("/home/me/.config/mimeapps.list"),
                "[Default Applications]\ntext/plain=mine.desktop\n".to_owned(),
            ),
            (
                PathBuf::from("/usr/share/applications/mimeapps.list"),
                "[Default Applications]\ntext/plain=system.desktop\nimage/png=system.desktop\n"
                    .to_owned(),
            ),
        ]);
        assert_eq!(apps.default_for("text/plain"), Some("mine.desktop"));
        assert_eq!(apps.default_for("image/png"), Some("system.desktop"));
    }

    #[test]
    fn removed_associations_are_merged() {
        let apps = MimeApps::from_layers(vec![(
            PathBuf::from("mimeapps.list"),
            "[Removed Associations]\ntext/plain=boring.desktop;\n".to_owned(),
        )]);
        assert!(apps.is_removed("text/plain", "boring.desktop"));
        assert!(!apps.is_removed("text/plain", "other.desktop"));
    }

    #[test]
    fn replaces_an_existing_key() {
        let text = "[Default Applications]\ntext/plain=old.desktop;\nimage/png=eog.desktop;\n";
        let updated = set_key_in_text(text, "text/plain", "new.desktop");
        assert!(updated.contains("text/plain=new.desktop;"));
        assert!(!updated.contains("old.desktop"));
        assert!(updated.contains("image/png=eog.desktop;"));
    }

    #[test]
    fn inserts_into_an_existing_section() {
        let text = "[Default Applications]\nimage/png=eog.desktop;\n\n[Added Associations]\n";
        let updated = set_key_in_text(text, "text/plain", "editor.desktop");
        let expected = "[Default Applications]\ntext/plain=editor.desktop;\nimage/png=eog.desktop;\n\n[Added Associations]\n";
        assert_eq!(updated, expected);
    }

    #[test]
    fn creates_the_section_when_missing() {
        let text = "[Added Associations]\ntext/plain=editor.desktop;\n";
        let updated = set_key_in_text(text, "text/plain", "editor.desktop");
        assert!(updated.ends_with("[Default Applications]\ntext/plain=editor.desktop;\n"));
        // The original content is preserved.
        assert!(updated.starts_with("[Added Associations]\ntext/plain=editor.desktop;\n"));
    }

    #[test]
    fn key_prefixes_do_not_collide() {
        let text = "[Default Applications]\ntext/plainx=wrong.desktop;\n";
        let updated = set_key_in_text(text, "text/plain", "right.desktop");
        assert!(updated.contains("text/plainx=wrong.desktop;"));
        assert!(updated.contains("text/plain=right.desktop;"));
    }

    #[test]
    fn duplicate_and_spacey_keys_are_all_rewritten() {
        let text = "[Default Applications]\ntext/plain=old.desktop;\ntext/plain = older.desktop;\nimage/png=eog.desktop;\n";
        let updated = set_key_in_text(text, "text/plain", "new.desktop");
        assert!(!updated.contains("old.desktop"));
        assert!(!updated.contains("older.desktop"));
        assert_eq!(updated.matches("text/plain=new.desktop;").count(), 2);
        assert!(updated.contains("image/png=eog.desktop;"));
    }

    #[test]
    fn search_order_matches_the_spec() {
        let paths = search_paths(
            Some(PathBuf::from("/home/me/.config")),
            Some(PathBuf::from("/home/me/.local/share")),
            &[PathBuf::from("/etc/xdg")],
            &[PathBuf::from("/usr/share")],
            Some("kde"),
        );
        assert_eq!(
            paths,
            [
                PathBuf::from("/home/me/.config/kde-mimeapps.list"),
                PathBuf::from("/home/me/.config/mimeapps.list"),
                PathBuf::from("/etc/xdg/kde-mimeapps.list"),
                PathBuf::from("/etc/xdg/mimeapps.list"),
                PathBuf::from("/home/me/.local/share/applications/kde-mimeapps.list"),
                PathBuf::from("/home/me/.local/share/applications/mimeapps.list"),
                PathBuf::from("/usr/share/applications/kde-mimeapps.list"),
                PathBuf::from("/usr/share/applications/mimeapps.list"),
            ]
        );
    }

    #[test]
    fn search_order_without_a_desktop_skips_the_specific_files() {
        let paths = search_paths(None, None, &[], &[PathBuf::from("/usr/share")], None);
        assert_eq!(
            paths,
            [PathBuf::from("/usr/share/applications/mimeapps.list"),]
        );
    }

    #[test]
    fn unreadable_existing_file_is_reported_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        // A directory where the file should be: read_to_string fails.
        std::fs::create_dir_all(config.join("mimeapps.list")).unwrap();
        let error = set_default_application("inode/directory", "x.desktop", &config).unwrap_err();
        assert_ne!(error.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn writes_backs_up_and_reports_the_previous_value() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(
            config.join("mimeapps.list"),
            "[Default Applications]\ninode/directory=dolphin.desktop;\n",
        )
        .unwrap();

        let outcome =
            set_default_application("inode/directory", "cajonera.desktop", &config).unwrap();
        assert_eq!(outcome.previous.as_deref(), Some("dolphin.desktop"));
        let backup = outcome.backup.unwrap();
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            "[Default Applications]\ninode/directory=dolphin.desktop;\n"
        );
        let written = std::fs::read_to_string(&outcome.path).unwrap();
        assert!(written.contains("inode/directory=cajonera.desktop;"));
    }

    #[test]
    fn writes_a_fresh_file_when_none_exists() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config");
        let outcome =
            set_default_application("inode/directory", "cajonera.desktop", &config).unwrap();
        assert_eq!(outcome.backup, None);
        assert_eq!(outcome.previous, None);
        assert_eq!(
            std::fs::read_to_string(&outcome.path).unwrap(),
            "[Default Applications]\ninode/directory=cajonera.desktop;\n"
        );
    }
}
