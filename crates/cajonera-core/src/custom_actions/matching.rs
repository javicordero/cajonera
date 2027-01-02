//! Selection, extension, MIME type and live dependency matching for custom actions.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::OnceLock;

use super::{ActionContext, ActionItem, CustomAction, Dependency, ExtensionToken, SelectionRule};

/// Live check result for one entry in `Dependencies=`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DependencyStatus {
    pub dependency: Dependency,
    pub satisfied: bool,
}

/// Whether `count` satisfies `rule`.
pub fn matches_selection(rule: SelectionRule, count: usize) -> bool {
    match rule {
        SelectionRule::Single => count == 1,
        SelectionRule::Multiple => count >= 2,
        SelectionRule::Any => count >= 1,
        SelectionRule::None => count == 0,
        SelectionRule::Exact(n) => count == n,
        SelectionRule::Range { min, max } => {
            min.is_none_or(|lo| count >= lo) && max.is_none_or(|hi| count <= hi)
        }
    }
}

/// Whether every item in `items` satisfies `tokens`.
///
/// An empty filter or one containing `any` matches everything.
/// When `nodirs` is combined with specific extensions, directories are rejected
/// and non-directories must match at least one of the remaining tokens.
pub fn matches_extensions(tokens: &[ExtensionToken], items: &[ActionItem]) -> bool {
    if tokens.is_empty() || items.is_empty() {
        return true;
    }
    if tokens.contains(&ExtensionToken::Any) {
        return true;
    }

    let has_nodirs = tokens.contains(&ExtensionToken::NoDirs);
    let specific: Vec<&ExtensionToken> = tokens
        .iter()
        .filter(|t| !matches!(t, ExtensionToken::NoDirs))
        .collect();

    items.iter().all(|item| {
        if has_nodirs && item.is_dir {
            return false;
        }
        if specific.is_empty() {
            // Only `nodirs` was specified.
            return !item.is_dir;
        }
        let name = item.path.file_name().unwrap_or_default().to_string_lossy();
        let name = name.to_lowercase();
        specific.iter().any(|token| match token {
            ExtensionToken::Any => true,
            ExtensionToken::Dir => item.is_dir,
            ExtensionToken::NoDirs => !item.is_dir,
            ExtensionToken::NoExtension => !item.is_dir && item.path.extension().is_none(),
            ExtensionToken::Ext(wanted) => {
                // By suffix, so that `tar.gz` works too.
                !item.is_dir
                    && name
                        .strip_suffix(wanted.as_str())
                        .and_then(|rest| rest.strip_suffix('.'))
                        .is_some_and(|stem| !stem.is_empty())
            }
        })
    })
}

/// Whether every item in `items` satisfies `patterns`.
///
/// Supports exact MIME types (`application/pdf`), wildcard subtypes (`image/*`),
/// catch-all wildcards (`*/*`, `*`, KDE `all/all`), regular-file catch-all
/// (`all/allfiles`), and negated exclusions (`!inode/directory`). Directories are
/// matched as `inode/directory`.
pub fn matches_mimetypes(patterns: &[String], items: &[ActionItem]) -> bool {
    if patterns.is_empty() || items.is_empty() {
        return true;
    }

    let mut includes = Vec::new();
    let mut excludes = Vec::new();
    for raw in patterns {
        let trimmed = raw.trim();
        if let Some(neg) = trimmed.strip_prefix('!') {
            if !neg.is_empty() {
                excludes.push(neg);
            }
        } else if !trimmed.is_empty() {
            includes.push(trimmed);
        }
    }

    items.iter().all(|item| {
        let inferred;
        let mime = if item.is_dir {
            "inode/directory"
        } else if let Some(m) = item.mime.as_deref() {
            m
        } else {
            inferred = mime_guess::from_path(&item.path)
                .first_raw()
                .unwrap_or(crate::mime::OCTET_STREAM);
            inferred
        };
        if excludes
            .iter()
            .any(|pattern| mime_matches_pattern(mime, pattern))
        {
            return false;
        }
        includes.is_empty()
            || includes
                .iter()
                .any(|pattern| mime_matches_pattern(mime, pattern))
    })
}

/// Match a concrete MIME string against a pattern (`image/*`, `text/plain`, `*/*`,
/// `all/all`, `all/allfiles`), respecting shared-mime-info MIME inheritance.
pub fn mime_matches_pattern(mime: &str, pattern: &str) -> bool {
    mime_matches_pattern_with_subclasses(mime, pattern, system_mime_subclasses())
}

/// Match `mime` against `pattern` using an explicit `subclasses` inheritance map
/// (`child -> Vec<parent>`).
pub(super) fn mime_matches_pattern_with_subclasses(
    mime: &str,
    pattern: &str,
    subclasses: &HashMap<String, Vec<String>>,
) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    if pattern == "*" || pattern == "*/*" || pattern.eq_ignore_ascii_case("all/all") {
        return true;
    }
    if pattern.eq_ignore_ascii_case("all/allfiles") {
        return !mime.eq_ignore_ascii_case("inode/directory");
    }
    if direct_mime_matches(mime, pattern) {
        return true;
    }
    for ancestor in mime_ancestors(mime, subclasses) {
        if direct_mime_matches(&ancestor, pattern) {
            return true;
        }
    }
    false
}

fn direct_mime_matches(mime: &str, pattern: &str) -> bool {
    if let Some(prefix) = pattern.strip_suffix("/*") {
        let Some((mime_type, _)) = mime.split_once('/') else {
            return false;
        };
        return mime_type.eq_ignore_ascii_case(prefix);
    }
    mime.eq_ignore_ascii_case(pattern)
}

fn mime_ancestors(mime: &str, subclasses: &HashMap<String, Vec<String>>) -> Vec<String> {
    let start = mime.trim().to_ascii_lowercase();
    let mut visited = HashSet::new();
    visited.insert(start.clone());
    let mut queue = VecDeque::new();
    queue.push_back(start);
    let mut ancestors = Vec::new();

    while let Some(current) = queue.pop_front() {
        let mut parents = Vec::new();
        if let Some(db_parents) = subclasses.get(&current) {
            parents.extend(db_parents.iter().cloned());
        }
        builtin_mime_parents(&current, &mut parents);
        for parent in parents {
            if visited.insert(parent.clone()) {
                ancestors.push(parent.clone());
                queue.push_back(parent);
            }
        }
    }
    ancestors
}

/// Implicit freedesktop shared-mime-info inheritance rules that apply even when
/// `/usr/share/mime/subclasses` is unavailable (e.g. on Windows/macOS or minimal containers).
fn builtin_mime_parents(mime: &str, out: &mut Vec<String>) {
    if mime.starts_with("text/") && mime != "text/plain" {
        out.push("text/plain".to_owned());
    }
    if mime.ends_with("+xml") && mime != "application/xml" {
        out.push("application/xml".to_owned());
    }
    if mime.ends_with("+json") && mime != "application/json" {
        out.push("application/json".to_owned());
    }
    if mime.ends_with("+zip") && mime != "application/zip" {
        out.push("application/zip".to_owned());
    }
    match mime {
        "application/xml"
        | "application/json"
        | "application/javascript"
        | "application/ecmascript"
        | "application/x-shellscript"
        | "application/x-yaml"
        | "application/toml"
        | "application/x-desktop" => out.push("text/plain".to_owned()),
        _ => {}
    }
}

fn system_mime_subclasses() -> &'static HashMap<String, Vec<String>> {
    static SUBCLASSES: OnceLock<HashMap<String, Vec<String>>> = OnceLock::new();
    SUBCLASSES.get_or_init(load_system_mime_subclasses)
}

#[cfg(target_os = "linux")]
fn load_system_mime_subclasses() -> HashMap<String, Vec<String>> {
    let mut dirs = Vec::new();
    if let Some(home) = std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
        dirs.push(std::path::PathBuf::from(home));
    } else if let Some(home) = crate::platform::home_dir() {
        dirs.push(home.join(".local").join("share"));
    }
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    dirs.extend(
        data_dirs
            .split(':')
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from),
    );

    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    for dir in dirs {
        let path = dir.join("mime").join("subclasses");
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        parse_subclasses_into(&text, &mut map);
    }
    map
}

#[cfg(not(target_os = "linux"))]
fn load_system_mime_subclasses() -> HashMap<String, Vec<String>> {
    HashMap::new()
}

#[cfg(any(target_os = "linux", test))]
pub(super) fn parse_subclasses_into(text: &str, map: &mut HashMap<String, Vec<String>>) {
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(child), Some(parent)) = (parts.next(), parts.next()) else {
            continue;
        };
        let child = child.to_ascii_lowercase();
        let parent = parent.to_ascii_lowercase();
        let entry = map.entry(child).or_default();
        if !entry.contains(&parent) {
            entry.push(parent);
        }
    }
}

/// Check every dependency against the live environment `PATH` and filesystem.
pub fn dependency_statuses(deps: &[Dependency]) -> Vec<DependencyStatus> {
    let path_env = std::env::var("PATH").unwrap_or_default();
    dependency_statuses_with_path(deps, &path_env)
}

/// Check every dependency against an explicit `path_env` (injectable for tests).
pub fn dependency_statuses_with_path(deps: &[Dependency], path_env: &str) -> Vec<DependencyStatus> {
    deps.iter()
        .map(|dep| {
            let exists = dependency_exists(&dep.target, path_env);
            DependencyStatus {
                dependency: dep.clone(),
                satisfied: if dep.negated { !exists } else { exists },
            }
        })
        .collect()
}

/// Whether all dependencies are currently satisfied in the live environment.
pub fn check_dependencies(deps: &[Dependency]) -> bool {
    let path_env = std::env::var("PATH").unwrap_or_default();
    check_dependencies_with_path(deps, &path_env)
}

/// Whether all dependencies are satisfied against an explicit `path_env`.
pub fn check_dependencies_with_path(deps: &[Dependency], path_env: &str) -> bool {
    dependency_statuses_with_path(deps, path_env)
        .into_iter()
        .all(|status| status.satisfied)
}

/// Effective selection items when evaluating or executing `action` in `ctx`.
///
/// For KDE Service Menus invoked on an empty folder background (no items selected),
/// Dolphin targets the current folder as a single `inode/directory` item unless the
/// action explicitly requires zero URLs (`SelectionRule::None`).
pub(super) fn effective_selection(action: &CustomAction, ctx: &ActionContext) -> Vec<ActionItem> {
    if action.is_kde_service_menu()
        && ctx.selection.is_empty()
        && action.selection != SelectionRule::None
    {
        return vec![ActionItem {
            path: ctx.current_dir.clone(),
            is_dir: true,
            mime: Some("inode/directory".to_owned()),
        }];
    }
    ctx.selection.clone()
}

/// Whether `action` should be offered in the context menu for `ctx`.
pub fn is_applicable(action: &CustomAction, ctx: &ActionContext) -> bool {
    if !action.active || !action.is_valid() {
        return false;
    }
    let items = effective_selection(action, ctx);
    if !matches_selection(action.selection, items.len()) {
        return false;
    }
    if !matches_extensions(&action.extensions, &items) {
        return false;
    }
    if !matches_mimetypes(&action.mimetypes, &items) {
        return false;
    }
    check_dependencies(&action.dependencies)
}

fn dependency_exists(target: &str, path_env: &str) -> bool {
    let target = target.trim();
    if target.is_empty() {
        return false;
    }
    if target.contains('/') || target.contains('\\') || Path::new(target).is_absolute() {
        return Path::new(target).exists();
    }
    if crate::terminal::find_in_path(target, path_env).is_some() {
        return true;
    }
    #[cfg(windows)]
    if super::exec::resolve_program(target, path_env).is_some() {
        return true;
    }
    false
}
