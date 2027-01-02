//! KDE/KIO Service Menu (`.desktop` with `Type=Service`) discovery and parsing.
//!
//! Service menus are discovered on Linux from `$XDG_DATA_HOME/kio/servicemenus`,
//! `$XDG_DATA_DIRS/kio/servicemenus`, and the legacy KDE 5 locations
//! `$XDG_DATA_HOME/kservices5/ServiceMenus` and `$XDG_DATA_DIRS/kservices5/ServiceMenus`.
//! Higher-priority directories shadow lower-priority files of the same filename,
//! including when the higher-priority file sets `Hidden=true` or `NoDisplay=true`.
//!
//! Each `[Desktop Action <id>]` entry referenced by `Actions=` is converted into a
//! read-only [`CustomAction`] with [`ActionSource::KdeServiceMenu`], so it integrates
//! with Cajonera's matching, safe shell-free execution, context menu, command palette,
//! and Settings → Actions.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{ActionSource, CustomAction, Dependency, SelectionRule, parser};

/// Prefix used for stable IDs of actions loaded from KDE Service Menus.
pub const KDE_ID_PREFIX: &str = "kde:";

/// One directory searched for KDE/KIO Service Menu `.desktop` files.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServiceMenuDir {
    pub path: PathBuf,
    /// When true (user-local `$XDG_DATA_HOME` directories on Unix), `.desktop` files must
    /// have the Unix executable bit set (`mode & 0o111 != 0`) to be trusted, matching KDE/KIO.
    pub require_executable: bool,
}

/// Return the standard KDE/KIO Service Menu directories in priority order.
///
/// On non-Linux platforms this returns an empty list.
#[cfg(target_os = "linux")]
pub fn default_service_menu_dirs() -> Vec<ServiceMenuDir> {
    let data_home = non_empty_env("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| crate::platform::home_dir().map(|home| home.join(".local").join("share")));

    let data_dirs: Vec<PathBuf> = non_empty_env("XDG_DATA_DIRS")
        .map(|raw| {
            std::env::split_paths(&raw)
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        })
        .unwrap_or_else(|| {
            vec![
                PathBuf::from("/usr/local/share"),
                PathBuf::from("/usr/share"),
            ]
        });

    let mut bases: Vec<(PathBuf, bool)> = Vec::new();
    let mut seen = HashSet::new();
    if let Some(home) = data_home
        && seen.insert(home.clone())
    {
        bases.push((home, true));
    }
    for base in data_dirs {
        if seen.insert(base.clone()) {
            bases.push((base, false));
        }
    }

    let mut dirs = Vec::with_capacity(bases.len() * 2);
    for (base, require_executable) in &bases {
        dirs.push(ServiceMenuDir {
            path: base.join("kio").join("servicemenus"),
            require_executable: *require_executable,
        });
    }
    for (base, require_executable) in &bases {
        dirs.push(ServiceMenuDir {
            path: base.join("kservices5").join("ServiceMenus"),
            require_executable: *require_executable,
        });
    }
    dirs
}

/// Return the standard KDE/KIO Service Menu directories in priority order.
///
/// On non-Linux platforms this returns an empty list.
#[cfg(not(target_os = "linux"))]
pub fn default_service_menu_dirs() -> Vec<ServiceMenuDir> {
    Vec::new()
}

#[cfg(target_os = "linux")]
fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// Resolve preferred locale tags from environment variables (`LANGUAGE`, `LC_ALL`,
/// `LC_MESSAGES`, `LANG`) in priority order, e.g. `["es_ES", "es"]`.
pub fn system_locales() -> Vec<String> {
    let mut locales = Vec::new();
    let mut push_locale = |raw: &str| {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("C")
            || trimmed.eq_ignore_ascii_case("POSIX")
        {
            return;
        }
        // Strip `.UTF-8` encoding suffix while keeping optional `@modifier`.
        let (without_enc, modifier) = match trimmed.split_once('@') {
            Some((before, mod_part)) => {
                (before.split('.').next().unwrap_or(before), Some(mod_part))
            }
            None => (trimmed.split('.').next().unwrap_or(trimmed), None),
        };
        let without_enc = without_enc.replace('-', "_");
        if let Some(m) = modifier {
            let full = format!("{without_enc}@{m}");
            if !locales.contains(&full) {
                locales.push(full);
            }
        }
        if !without_enc.is_empty() && !locales.contains(&without_enc) {
            locales.push(without_enc.clone());
        }
        if let Some((lang, _country)) = without_enc.split_once('_') {
            if let Some(m) = modifier {
                let lang_mod = format!("{lang}@{m}");
                if !locales.contains(&lang_mod) {
                    locales.push(lang_mod);
                }
            }
            if !lang.is_empty() && !locales.iter().any(|l| l == lang) {
                locales.push(lang.to_owned());
            }
        }
    };

    if let Ok(language) = std::env::var("LANGUAGE") {
        for part in language.split(':') {
            push_locale(part);
        }
    }
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            push_locale(&val);
            break;
        }
    }
    locales
}

/// Discover and parse all KDE Service Menu `.desktop` files across `dirs` (priority order).
///
/// Files with the same filename in higher-priority directories shadow lower-priority ones,
/// even if the higher-priority file is `Hidden=true` or `NoDisplay=true`.
/// In directories with `require_executable = true`, non-executable `.desktop` files are
/// ignored on Unix to match KDE/KIO's local service menu authorization rule.
pub fn load_service_menus_from(dirs: &[ServiceMenuDir], locales: &[String]) -> Vec<CustomAction> {
    let mut seen_files: HashSet<String> = HashSet::new();
    let mut actions = Vec::new();

    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir.path) else {
            continue;
        };
        let mut files: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if !path.is_file() || !is_desktop_file(&path) {
                    return None;
                }
                let name = path.file_name()?.to_str()?.to_owned();
                Some((name, path))
            })
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));

        for (file_name, path) in files {
            if dir.require_executable && !is_authorized_local_menu(&path) {
                continue;
            }
            if !seen_files.insert(file_name.clone()) {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            actions.extend(parse_service_menu_str(&content, &file_name, &path, locales));
        }
    }

    actions
}

#[cfg(unix)]
fn is_authorized_local_menu(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_authorized_local_menu(_path: &Path) -> bool {
    true
}

/// Whether `path` has a `.desktop` extension.
pub fn is_desktop_file(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("desktop"))
}

/// Whether `id` identifies a KDE Service Menu action.
pub fn is_kde_action_id(id: &str) -> bool {
    id.starts_with(KDE_ID_PREFIX)
}

#[derive(Default)]
struct IniSection {
    /// Base (unlocalized) keys, stored in original case-insensitive lookup via lowercase key.
    keys: HashMap<String, String>,
    /// Localized keys: `base_key_lowercase -> Vec<(locale, value)>`.
    localized: HashMap<String, Vec<(String, String)>>,
}

impl IniSection {
    fn get(&self, key: &str) -> Option<&str> {
        self.keys.get(&key.to_ascii_lowercase()).map(String::as_str)
    }

    fn get_localized(&self, key: &str, locales: &[String]) -> Option<String> {
        let lower = key.to_ascii_lowercase();
        if let Some(entries) = self.localized.get(&lower) {
            for wanted in locales {
                if let Some((_, val)) = entries
                    .iter()
                    .find(|(loc, _)| loc.eq_ignore_ascii_case(wanted))
                {
                    return Some(unescape_desktop_string(val));
                }
            }
        }
        self.keys
            .get(&lower)
            .map(|val| unescape_desktop_string(val))
    }

    fn get_bool(&self, key: &str) -> Option<bool> {
        let raw = self.get(key)?;
        match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        }
    }

    fn get_usize(&self, key: &str) -> Option<usize> {
        self.get(key)?.trim().parse::<usize>().ok()
    }
}

/// Parse a KDE/KIO Service Menu `.desktop` file into zero or more [`CustomAction`] items.
pub fn parse_service_menu_str(
    input: &str,
    file_name: &str,
    path: &Path,
    locales: &[String],
) -> Vec<CustomAction> {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut sections: HashMap<String, IniSection> = HashMap::new();
    let mut current: Option<String> = None;

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let section = section.trim().to_owned();
            sections.entry(section.clone()).or_default();
            current = Some(section);
            continue;
        }
        let Some(ref section_name) = current else {
            continue;
        };
        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        let val = raw_val.trim();
        let Some(section) = sections.get_mut(section_name) else {
            continue;
        };

        if let Some((base_key, rest)) = key.split_once('[')
            && let Some(locale) = rest.strip_suffix(']')
        {
            let base = base_key.trim().to_ascii_lowercase();
            let locale = locale.trim().to_owned();
            if !base.is_empty() && !locale.is_empty() {
                section
                    .localized
                    .entry(base)
                    .or_default()
                    .push((locale, val.to_owned()));
            }
            continue;
        }

        if !key.is_empty() {
            section
                .keys
                .insert(key.to_ascii_lowercase(), val.to_owned());
        }
    }

    let Some(entry) = sections.get("Desktop Entry") else {
        return Vec::new();
    };

    // Must be `Type=Service`.
    if !entry
        .get("Type")
        .is_some_and(|t| t.eq_ignore_ascii_case("Service"))
    {
        return Vec::new();
    }

    // Respect Hidden / NoDisplay at the file level.
    if entry.get_bool("Hidden").unwrap_or(false) || entry.get_bool("NoDisplay").unwrap_or(false) {
        return Vec::new();
    }

    // Validate X-KDE-ServiceTypes / ServiceTypes when present, and extract any legacy MIME types.
    let mut mimetypes = Vec::new();
    let mut seen_mimes = HashSet::new();
    let mut push_mime = |raw: &str| {
        let lower = raw.trim().to_ascii_lowercase();
        if !lower.is_empty() && seen_mimes.insert(lower.clone()) {
            mimetypes.push(lower);
        }
    };

    for key in ["X-KDE-ServiceTypes", "ServiceTypes"] {
        if let Some(raw) = entry.get(key) {
            // Legacy KDE ServiceTypes can be comma- or semicolon-separated.
            let tokens: Vec<String> = raw
                .split([';', ','])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            if !tokens.is_empty() {
                let mut is_popup_menu = false;
                let mut has_mime = false;
                for token in &tokens {
                    if token.eq_ignore_ascii_case("KonqPopupMenu/Plugin") {
                        is_popup_menu = true;
                    } else if is_mime_token(token) {
                        has_mime = true;
                        push_mime(token);
                    }
                }
                if !is_popup_menu && !has_mime {
                    return Vec::new();
                }
            }
        }
    }

    for key in ["MimeType", "X-KDE-MimeType"] {
        if let Some(raw) = entry.get(key) {
            for mime in parser::parse_list(raw) {
                push_mime(&mime);
            }
        }
    }

    for key in ["ExcludeMimeTypes", "X-KDE-ExcludeMimeTypes"] {
        if let Some(raw) = entry.get(key) {
            for mime in parser::parse_list(raw) {
                let clean = mime.trim_start_matches('!');
                if !clean.is_empty() {
                    push_mime(&format!("!{clean}"));
                }
            }
        }
    }

    let action_ids = entry
        .get("Actions")
        .map(parser::parse_list)
        .unwrap_or_default();
    if action_ids.is_empty() {
        return Vec::new();
    }

    let submenu = entry
        .get_localized("X-KDE-Submenu", locales)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let entry_name = entry
        .get_localized("Name", locales)
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let entry_icon = entry
        .get("Icon")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let entry_terminal = entry.get_bool("Terminal").unwrap_or(false);
    let entry_try_exec = entry
        .get("TryExec")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let entry_required = entry.get_usize("X-KDE-RequiredNumberOfUrls");
    let entry_min = entry.get_usize("X-KDE-MinNumberOfUrls");
    let entry_max = entry.get_usize("X-KDE-MaxNumberOfUrls");

    let mut result = Vec::new();
    let mut seen_actions = HashSet::new();

    for action_id in action_ids {
        if action_id.eq_ignore_ascii_case("_SEPARATOR_") || !seen_actions.insert(action_id.clone())
        {
            continue;
        }
        let section_key = format!("Desktop Action {action_id}");
        let Some(action_sec) = sections.get(&section_key) else {
            continue;
        };
        if action_sec.get_bool("Hidden").unwrap_or(false)
            || action_sec.get_bool("NoDisplay").unwrap_or(false)
        {
            continue;
        }

        let Some(raw_exec) = action_sec
            .get("Exec")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let exec = unescape_desktop_exec(raw_exec);

        let name = action_sec
            .get_localized("Name", locales)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| entry_name.clone())
            .unwrap_or_else(|| action_id.clone());

        let icon = action_sec
            .get("Icon")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| entry_icon.clone());

        let terminal = action_sec.get_bool("Terminal").unwrap_or(entry_terminal);

        let mut dependencies = Vec::new();
        if let Some(ref target) = entry_try_exec {
            dependencies.push(Dependency {
                target: target.clone(),
                negated: false,
            });
        }
        if let Some(target) = action_sec
            .get("TryExec")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && entry_try_exec.as_deref() != Some(target)
        {
            dependencies.push(Dependency {
                target: target.to_owned(),
                negated: false,
            });
        }

        let required = action_sec
            .get_usize("X-KDE-RequiredNumberOfUrls")
            .or(entry_required);
        let min_urls = action_sec.get_usize("X-KDE-MinNumberOfUrls").or(entry_min);
        let max_urls = action_sec.get_usize("X-KDE-MaxNumberOfUrls").or(entry_max);
        let selection = selection_rule_for(&exec, required, min_urls, max_urls);

        let mut action = CustomAction::new_draft();
        action.id = format!("{KDE_ID_PREFIX}{file_name}#{action_id}");
        action.source = ActionSource::KdeServiceMenu;
        action.path = path.to_path_buf();
        action.name = name;
        action.exec = exec;
        action.selection = selection;
        action.mimetypes = mimetypes.clone();
        action.dependencies = dependencies;
        action.terminal = terminal;
        action.group = submenu.clone();
        action.icon = icon;
        action.active = true;
        result.push(action);
    }

    result
}

fn selection_rule_for(
    exec: &str,
    required: Option<usize>,
    min_urls: Option<usize>,
    max_urls: Option<usize>,
) -> SelectionRule {
    if let Some(n) = required {
        return if n == 0 {
            SelectionRule::None
        } else if n == 1 {
            SelectionRule::Single
        } else {
            SelectionRule::Exact(n)
        };
    }
    match (min_urls, max_urls) {
        (Some(0), Some(0)) => return SelectionRule::None,
        (Some(1), Some(1)) | (None, Some(1)) => return SelectionRule::Single,
        (Some(n), Some(m)) if n == m && n > 1 => return SelectionRule::Exact(n),
        (Some(2), None) => return SelectionRule::Multiple,
        (Some(min), max) => {
            return SelectionRule::Range {
                min: Some(min),
                max,
            };
        }
        (None, Some(max)) => {
            return SelectionRule::Range {
                min: Some(1),
                max: Some(max),
            };
        }
        (None, None) => {}
    }

    // Infer cardinality from freedesktop placeholders when no explicit count is set.
    let mut has_single = false;
    let mut has_multi = false;
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%'
            && let Some(&next) = chars.peek()
        {
            chars.next();
            match next {
                'f' | 'u' | 'd' | 'n' => has_single = true,
                'F' | 'U' | 'D' | 'N' => has_multi = true,
                _ => {}
            }
        }
    }
    if has_single && !has_multi {
        SelectionRule::Single
    } else {
        SelectionRule::Any
    }
}

/// Whether `token` looks like a MIME type (e.g. `image/png`, `all/allfiles`, `*/*`)
/// rather than a PascalCase KDE ServiceType (e.g. `KParts/ReadOnlyPart`).
fn is_mime_token(token: &str) -> bool {
    let Some((major, minor)) = token.split_once('/') else {
        return false;
    };
    if major.is_empty() || minor.is_empty() || minor.contains('/') {
        return false;
    }
    if major == "*" {
        return true;
    }
    major
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
}

/// Unescape Desktop Entry spec string escapes (`\s`, `\n`, `\t`, `\r`, `\\`).
fn unescape_desktop_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('s') => out.push(' '),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Unescape only `\s` (space) in `Exec=` values so shell/quote escapes remain intact
/// for `tokenize_exec`.
fn unescape_desktop_exec(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('s') => out.push(' '),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}
