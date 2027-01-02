//! Selection, extension, MIME type and live dependency matching for custom actions.

use std::path::Path;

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
/// `all/all`, `all/allfiles`).
pub fn mime_matches_pattern(mime: &str, pattern: &str) -> bool {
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
    if let Some(prefix) = pattern.strip_suffix("/*") {
        let Some((mime_type, _)) = mime.split_once('/') else {
            return false;
        };
        return mime_type.eq_ignore_ascii_case(prefix);
    }
    mime.eq_ignore_ascii_case(pattern)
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

/// Whether `action` should be offered in the context menu for `ctx`.
pub fn is_applicable(action: &CustomAction, ctx: &ActionContext) -> bool {
    if !action.active || !action.is_valid() {
        return false;
    }
    if !matches_selection(action.selection, ctx.selection.len()) {
        return false;
    }
    if !matches_extensions(&action.extensions, &ctx.selection) {
        return false;
    }
    if !matches_mimetypes(&action.mimetypes, &ctx.selection) {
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
