//! Desktop entry discovery, filtering and "open with" candidates.
//!
//! Entries are parsed by `freedesktop-desktop-entry` from the standard
//! `$XDG_DATA_*/applications` directories. An entry is usable when it is an
//! `Application`, not `Hidden`, its `TryExec` is installed, and `OnlyShowIn` /
//! `NotShowIn` match the current desktop. `NoDisplay` entries stay parsed (they can
//! be the default handler) but are never offered in menus.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use freedesktop_desktop_entry::{
    DesktopEntry, ExecError, Iter, current_desktop, default_paths, get_languages_from_env,
};

use super::mimeapps::MimeApps;
use crate::terminal::find_in_path;

/// One application from a `.desktop` file, with the policy fields pre-resolved.
#[derive(Clone, Debug)]
pub struct AppEntry {
    /// Desktop file id (the file stem, e.g. `org.gnome.Nautilus`).
    pub id: String,
    /// Localized `Name`.
    pub name: String,
    /// Localized `GenericName`, when present.
    pub generic_name: Option<String>,
    /// Localized `Comment`, when present.
    pub comment: Option<String>,
    /// Icon name (freedesktop icon lookup input).
    pub icon: Option<String>,
    /// Raw `Exec` line; expand it with [`DesktopApps::entry_argv`].
    pub exec: Option<String>,
    /// Whether the application wants a terminal.
    pub terminal: bool,
    /// Whether the entry may appear in menus (`NoDisplay`, `OnlyShowIn`...).
    pub visible: bool,
    /// Whether `TryExec` (if any) exists on `PATH`.
    pub installed: bool,
    /// MIME types the entry claims to handle.
    pub mime_types: Vec<String>,
    /// Path of the `.desktop` file.
    pub path: PathBuf,
    entry: DesktopEntry,
}

impl AppEntry {
    /// Build from a parsed entry, applying the menu-visibility rules.
    ///
    /// Returns `None` for entries that are not `Application` type or are `Hidden`
    /// (the spec says `Hidden` means "deleted, ignore it everywhere").
    pub fn from_desktop_entry(
        entry: DesktopEntry,
        locales: &[String],
        desktops: &[String],
        path_env: &str,
    ) -> Option<Self> {
        if entry.type_().is_some_and(|kind| kind != "Application") || entry.hidden() {
            return None;
        }
        let name = entry
            .name(locales)
            .map(|name| name.into_owned())
            .unwrap_or_else(|| entry.id().to_owned());
        let mime_types = entry
            .mime_type()
            .unwrap_or_default()
            .into_iter()
            .filter(|mime| !mime.is_empty())
            .map(str::to_owned)
            .collect();
        Some(Self {
            id: entry.id().to_owned(),
            name,
            generic_name: entry.generic_name(locales).map(|name| name.into_owned()),
            comment: entry.comment(locales).map(|comment| comment.into_owned()),
            icon: entry.icon().map(str::to_owned),
            exec: entry.exec().map(str::to_owned),
            terminal: entry.terminal(),
            visible: visible_in(&entry, desktops),
            installed: try_exec_available(&entry, path_env),
            mime_types,
            path: entry.path.clone(),
            entry,
        })
    }

    /// Whether this entry claims the given MIME type.
    pub fn handles(&self, mime: &str) -> bool {
        self.mime_types.iter().any(|candidate| candidate == mime)
    }

    /// The `.desktop` file id to write into `mimeapps.list`.
    pub fn desktop_id(&self) -> &str {
        &self.id
    }

    /// The parsed entry, for callers that need a field this struct does not expose.
    pub(crate) fn raw(&self) -> &DesktopEntry {
        &self.entry
    }
}

/// Menu visibility per the Desktop Entry spec (`Hidden` is handled at load).
pub fn visible_in(entry: &DesktopEntry, desktops: &[String]) -> bool {
    if entry.no_display() {
        return false;
    }
    if let Some(only) = entry.only_show_in()
        && !only.is_empty()
        && !desktops.iter().any(|desktop| {
            only.iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(desktop))
        })
    {
        return false;
    }
    if let Some(not) = entry.not_show_in()
        && desktops.iter().any(|desktop| {
            not.iter()
                .any(|candidate| candidate.eq_ignore_ascii_case(desktop))
        })
    {
        return false;
    }
    true
}

/// Whether `TryExec` is installed (`true` when the key is absent).
pub fn try_exec_available(entry: &DesktopEntry, path_env: &str) -> bool {
    match entry.try_exec() {
        Some(program) => find_in_path(program, path_env).is_some(),
        None => true,
    }
}

/// All usable desktop applications of the session.
#[derive(Clone, Debug)]
pub struct DesktopApps {
    entries: Vec<AppEntry>,
    locales: Vec<String>,
    current_desktop: Vec<String>,
    mimeapps: MimeApps,
}

impl DesktopApps {
    /// Load entries and associations from the environment.
    ///
    /// Blocking (reads every application directory and `mimeapps.list`): call it
    /// from a worker.
    pub fn load() -> Self {
        Self::load_from(
            default_paths(),
            get_languages_from_env(),
            current_desktop().unwrap_or_default(),
            MimeApps::from_env(),
        )
    }

    /// Load entries from explicit application directories (in priority order).
    pub fn load_from<I>(
        dirs: I,
        locales: Vec<String>,
        current_desktop: Vec<String>,
        mimeapps: MimeApps,
    ) -> Self
    where
        I: IntoIterator<Item = PathBuf>,
    {
        let path_env = std::env::var("PATH").unwrap_or_default();
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for entry in Iter::new(dirs.into_iter()).entries(Some(locales.as_slice())) {
            if !seen.insert(entry.id().to_owned()) {
                // A higher-priority directory already provided this id.
                continue;
            }
            if let Some(app) =
                AppEntry::from_desktop_entry(entry, &locales, &current_desktop, &path_env)
            {
                entries.push(app);
            }
        }
        // Cache the lowercase keys instead of allocating on every comparison.
        entries.sort_by_cached_key(|entry| (entry.name.to_lowercase(), entry.id.clone()));
        Self {
            entries,
            locales,
            current_desktop,
            mimeapps,
        }
    }

    /// Every parsed application (including `NoDisplay` ones).
    pub fn entries(&self) -> &[AppEntry] {
        &self.entries
    }

    /// Locales used for localized names and `%c` expansion.
    pub fn locales(&self) -> &[String] {
        &self.locales
    }

    /// The desktop names this session reported (`XDG_CURRENT_DESKTOP`).
    pub fn current_desktop(&self) -> &[String] {
        &self.current_desktop
    }

    /// Associations read from `mimeapps.list`.
    pub fn mimeapps(&self) -> &MimeApps {
        &self.mimeapps
    }

    /// Applications that claim `mime`, visible and installed, sorted by name.
    pub fn handlers_for(&self, mime: &str) -> Vec<&AppEntry> {
        self.entries
            .iter()
            .filter(|entry| entry.visible && entry.installed && entry.handles(mime))
            .collect()
    }

    /// Find an entry by desktop id.
    pub fn by_id(&self, id: &str) -> Option<&AppEntry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    /// Resolve the default application for `mime`.
    ///
    /// Order: `[Default Applications]`, `[Added Associations]`, then the first
    /// visible handler that claims the type.
    pub fn default_for(&self, mime: &str) -> Option<&AppEntry> {
        if let Some(id) = self.mimeapps.default_for(mime)
            && let Some(entry) = self.by_id(id)
        {
            return Some(entry);
        }
        for id in self.mimeapps.defaults_for(mime) {
            if let Some(entry) = self.by_id(id) {
                return Some(entry);
            }
        }
        for id in self.mimeapps.added_for(mime) {
            if let Some(entry) = self.by_id(id) {
                return Some(entry);
            }
        }
        self.handlers_for(mime).into_iter().next()
    }

    /// Candidates for an "Open with" menu: default first, then the other handlers.
    pub fn open_with_candidates(&self, mime: &str) -> Vec<&AppEntry> {
        let mut candidates: Vec<&AppEntry> = Vec::new();
        if let Some(default) = self.default_for(mime) {
            candidates.push(default);
        }
        for handler in self.handlers_for(mime) {
            if !candidates.iter().any(|existing| existing.id == handler.id) {
                candidates.push(handler);
            }
        }
        candidates
    }

    /// Expand an entry's `Exec` into an argv vector (never a shell command line).
    pub fn entry_argv(&self, entry: &AppEntry, uris: &[&str]) -> Result<Vec<String>, ExecError> {
        entry.entry.parse_exec_with_uris(uris, &self.locales)
    }
}

/// Expand `Exec` for a single parsed entry without a [`DesktopApps`] instance.
pub fn expand_exec(
    entry: &DesktopEntry,
    uris: &[&str],
    locales: &[String],
) -> Result<Vec<String>, ExecError> {
    entry.parse_exec_with_uris(uris, locales)
}

/// Load one `.desktop` file (used by tests and "properties" views).
pub fn load_entry(path: &Path) -> Option<DesktopEntry> {
    let locales = get_languages_from_env();
    DesktopEntry::from_path(path, Some(locales.as_slice())).ok()
}

#[cfg(test)]
mod tests {
    use freedesktop_desktop_entry::DesktopEntry;

    use super::*;

    fn entry_with(id: &str, fields: &[(&str, &str)]) -> DesktopEntry {
        let mut entry = DesktopEntry::from_appid(id.to_owned());
        entry.add_desktop_entry("Type".into(), "Application".into());
        for (key, value) in fields {
            entry.add_desktop_entry((*key).into(), (*value).into());
        }
        entry
    }

    fn app(id: &str, fields: &[(&str, &str)], desktops: &[String], path_env: &str) -> AppEntry {
        AppEntry::from_desktop_entry(entry_with(id, fields), &[], desktops, path_env).unwrap()
    }

    #[test]
    fn rejects_hidden_and_non_application_entries() {
        let hidden = entry_with("x", &[("Hidden", "true")]);
        assert!(AppEntry::from_desktop_entry(hidden, &[], &[], "").is_none());

        let link = entry_with("x", &[("Type", "Link")]);
        assert!(AppEntry::from_desktop_entry(link, &[], &[], "").is_none());
    }

    #[test]
    fn no_display_is_parsed_but_not_visible() {
        let app = app("x", &[("NoDisplay", "true"), ("Name", "X")], &[], "");
        assert!(!app.visible);
        assert_eq!(app.name, "X");
    }

    #[test]
    fn only_show_in_matches_the_current_desktop() {
        let entry = entry_with("x", &[("OnlyShowIn", "KDE;GNOME;")]);
        assert!(visible_in(&entry, &["KDE".to_owned()]));
        assert!(visible_in(&entry, &["kde".to_owned()]));
        assert!(!visible_in(&entry, &["XFCE".to_owned()]));
        assert!(!visible_in(&entry, &[]));
    }

    #[test]
    fn not_show_in_excludes() {
        let entry = entry_with("x", &[("NotShowIn", "GNOME;")]);
        assert!(!visible_in(&entry, &["GNOME".to_owned()]));
        assert!(visible_in(&entry, &["KDE".to_owned()]));
    }

    #[test]
    fn try_exec_must_be_installed() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([dir.path()])
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let missing = entry_with("x", &[("TryExec", "definitely-not-here")]);
        assert!(!try_exec_available(&missing, &path));
        let absent = entry_with("x", &[]);
        assert!(try_exec_available(&absent, &path));
    }

    #[test]
    fn mime_types_are_split() {
        let app = app("x", &[("MimeType", "text/plain;image/png;")], &[], "");
        assert_eq!(app.mime_types, ["text/plain", "image/png"]);
        assert!(app.handles("image/png"));
        assert!(!app.handles("image/jpeg"));
    }

    fn apps_fixture() -> DesktopApps {
        let path_env = std::env::var("PATH").unwrap_or_default();
        let entries = vec![
            app(
                "editor.desktop",
                &[("Name", "Editor"), ("MimeType", "text/plain;")],
                &[],
                &path_env,
            ),
            app(
                "viewer.desktop",
                &[("Name", "Viewer"), ("MimeType", "text/plain;image/png;")],
                &[],
                &path_env,
            ),
            app(
                "hidden.desktop",
                &[
                    ("Name", "Hidden"),
                    ("NoDisplay", "true"),
                    ("MimeType", "text/plain;"),
                ],
                &[],
                &path_env,
            ),
        ];
        DesktopApps {
            entries,
            locales: Vec::new(),
            current_desktop: Vec::new(),
            mimeapps: MimeApps::from_layers(vec![(
                std::path::PathBuf::from("mimeapps.list"),
                "[Default Applications]\ntext/plain=viewer.desktop;\n".to_owned(),
            )]),
        }
    }

    #[test]
    fn handlers_exclude_invisible_entries() {
        let apps = apps_fixture();
        let handlers = apps.handlers_for("text/plain");
        let ids: Vec<&str> = handlers.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, ["editor.desktop", "viewer.desktop"]);
    }

    #[test]
    fn default_comes_from_mimeapps_list_first() {
        let apps = apps_fixture();
        assert_eq!(apps.default_for("text/plain").unwrap().id, "viewer.desktop");
        // No association: first handler claims it.
        assert_eq!(apps.default_for("image/png").unwrap().id, "viewer.desktop");
        assert!(apps.default_for("application/pdf").is_none());
    }

    #[test]
    fn open_with_lists_default_first_without_duplicates() {
        let apps = apps_fixture();
        let ids: Vec<&str> = apps
            .open_with_candidates("text/plain")
            .iter()
            .map(|e| e.id.as_str())
            .collect();
        assert_eq!(ids, ["viewer.desktop", "editor.desktop"]);
    }

    #[test]
    fn argv_expands_field_codes_and_keeps_quoting() {
        let entry = entry_with(
            "term.desktop",
            &[
                ("Exec", "sh -c \"echo hi\" %f"),
                ("Icon", "utilities-terminal"),
                ("Name", "Term"),
            ],
        );
        let args = expand_exec(&entry, &["/tmp/a b.txt"], &[]).unwrap();
        assert_eq!(args, ["sh", "-c", "echo hi", "/tmp/a b.txt"]);
    }

    #[test]
    fn argv_drops_file_codes_without_uris() {
        let entry = entry_with("x.desktop", &[("Exec", "app --open %f")]);
        assert_eq!(expand_exec(&entry, &[], &[]).unwrap(), ["app", "--open"]);
    }

    #[test]
    fn argv_expands_icon_name_and_desktop_path() {
        let mut entry = entry_with(
            "x.desktop",
            &[
                ("Exec", "app %i %c %k"),
                ("Icon", "my-icon"),
                ("Name", "My App"),
            ],
        );
        entry.path = PathBuf::from("/usr/share/applications/x.desktop");
        let args = expand_exec(&entry, &[], &[]).unwrap();
        assert_eq!(
            args,
            [
                "app",
                "my-icon",
                "My App",
                "/usr/share/applications/x.desktop"
            ]
        );
    }

    #[test]
    fn argv_expands_url_lists() {
        let entry = entry_with("x.desktop", &[("Exec", "browser %U")]);
        let args = expand_exec(&entry, &["https://a.example", "https://b.example"], &[]).unwrap();
        assert_eq!(args, ["browser", "https://a.example", "https://b.example"]);
    }
}
