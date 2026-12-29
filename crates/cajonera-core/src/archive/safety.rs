//! Path and symlink validation for archive extraction (zip-slip protection).
//!
//! Every entry path read from an untrusted archive must pass [`sanitize_archive_path`]
//! before any filesystem call, and every resolved destination path must pass
//! [`validate_destination_path`]. Symlink entries must pass [`validate_symlink_target`].

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use super::ArchiveError;

/// Sanitize a raw archive entry path into a clean relative [`PathBuf`] containing only
/// normal components.
///
/// Rejects:
/// - empty paths or NUL bytes
/// - leading `/` or `\` (absolute paths)
/// - Windows drive letters (`C:...`) or UNC prefixes (`\\server\share`)
/// - any `..` traversal component
/// - control characters or Windows-illegal device/path tricks
pub fn sanitize_archive_path(raw: &str) -> Result<PathBuf, ArchiveError> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(ArchiveError::ZipSlip {
            path: raw.to_owned(),
        });
    }
    // Reject leading slashes/backslashes (POSIX absolute or UNC).
    if raw.starts_with('/') || raw.starts_with('\\') {
        return Err(ArchiveError::ZipSlip {
            path: raw.to_owned(),
        });
    }
    // Reject Windows drive prefixes like `C:` or `c:/foo` even on Unix hosts so
    // cross-platform archives cannot smuggle drive-relative or absolute paths.
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(ArchiveError::ZipSlip {
            path: raw.to_owned(),
        });
    }

    let mut clean = PathBuf::new();
    for segment in raw.split(['/', '\\']) {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(ArchiveError::ZipSlip {
                path: raw.to_owned(),
            });
        }
        // Double-check with std::path::Path components as defense-in-depth.
        let mut comps = Path::new(segment).components();
        match (comps.next(), comps.next()) {
            (Some(Component::Normal(part)), None) => {
                clean.push(part);
            }
            _ => {
                return Err(ArchiveError::ZipSlip {
                    path: raw.to_owned(),
                });
            }
        }
    }

    if clean.as_os_str().is_empty() {
        return Err(ArchiveError::ZipSlip {
            path: raw.to_owned(),
        });
    }
    Ok(clean)
}

/// Normalize an internal archive directory path (e.g. `""` for root, `"a/b"` for a folder).
/// Empty or `"."` returns an empty [`PathBuf`] representing the archive root.
pub fn normalize_inner_dir(raw: &Path) -> Result<PathBuf, ArchiveError> {
    let text = raw.to_string_lossy();
    let trimmed = text.trim_matches(['/', '\\']);
    if trimmed.is_empty() || trimmed == "." {
        return Ok(PathBuf::new());
    }
    sanitize_archive_path(trimmed)
}

/// Whether `raw` names the archive root itself (`./`), which tar writes for `tar -C dir .`.
pub fn is_root_entry(raw: &str) -> bool {
    !raw.is_empty()
        && !raw.starts_with(['/', '\\'])
        && raw
            .split(['/', '\\'])
            .all(|part| part.is_empty() || part == ".")
}

/// Whether the system would store a file called `name` under that exact name.
pub(super) fn is_storable_name(name: &OsStr) -> bool {
    #[cfg(windows)]
    let safe = windows_safe_name(&name.to_string_lossy());
    #[cfg(not(windows))]
    let safe = true;
    safe && !name.is_empty()
}

/// Whether Windows would store `name` under that exact name. It drops trailing dots and
/// spaces, reads `a:b` as a stream of `a`, and opens a device for `NUL` or `COM1.txt`.
#[cfg(any(windows, test))]
fn windows_safe_name(name: &str) -> bool {
    if name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|c| c < ' ' || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end()
        .to_ascii_uppercase();
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|rest| {
            let mut chars = rest.chars();
            matches!(chars.next(), Some('0'..='9' | '¹' | '²' | '³')) && chars.next().is_none()
        })
    };
    !(matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numbered("COM")
        || numbered("LPT"))
}

/// Verify that `dest_root.join(rel)` stays strictly inside `dest_root` and that no
/// existing ancestor component under `dest_root` is a symlink (which could redirect writes
/// outside `dest_root`).
pub fn validate_destination_path(dest_root: &Path, rel: &Path) -> Result<PathBuf, ArchiveError> {
    if rel.is_absolute() || rel.as_os_str().is_empty() {
        return Err(ArchiveError::ZipSlip {
            path: rel.display().to_string(),
        });
    }
    let mut current = dest_root.to_path_buf();
    for component in rel.components() {
        match component {
            Component::Normal(part) => {
                if !is_storable_name(part) {
                    return Err(ArchiveError::ZipSlip {
                        path: rel.display().to_string(),
                    });
                }
                current.push(part);
                if let Ok(meta) = std::fs::symlink_metadata(&current)
                    && meta.file_type().is_symlink()
                {
                    return Err(ArchiveError::UnsafeSymlink {
                        link: rel.display().to_string(),
                        target: "existing symlink in extraction path".to_owned(),
                    });
                }
            }
            _ => {
                return Err(ArchiveError::ZipSlip {
                    path: rel.display().to_string(),
                });
            }
        }
    }
    Ok(current)
}

/// Validate a symlink entry inside an archive: its target must be relative and must not
/// escape `dest_root` when resolved from `link_rel`'s parent directory.
///
/// `..` is only accepted at the start of the target: after a name, that name may be another
/// link and `..` would leave from wherever it points.
pub fn validate_symlink_target(link_rel: &Path, target: &str) -> Result<PathBuf, ArchiveError> {
    if target.is_empty()
        || target.contains('\0')
        || target.starts_with('/')
        || target.starts_with('\\')
    {
        return Err(ArchiveError::UnsafeSymlink {
            link: link_rel.display().to_string(),
            target: target.to_owned(),
        });
    }
    let bytes = target.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(ArchiveError::UnsafeSymlink {
            link: link_rel.display().to_string(),
            target: target.to_owned(),
        });
    }

    // Start from the symlink's parent directory (in relative archive coordinates).
    let mut depth: Vec<String> = link_rel
        .parent()
        .map(|p| {
            p.components()
                .filter_map(|c| match c {
                    Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();

    let mut named = false;
    for segment in target.split(['/', '\\']) {
        match segment {
            "" | "." => {}
            ".." => {
                if named || depth.pop().is_none() {
                    return Err(ArchiveError::UnsafeSymlink {
                        link: link_rel.display().to_string(),
                        target: target.to_owned(),
                    });
                }
            }
            other => {
                named = true;
                depth.push(other.to_owned());
            }
        }
    }

    let mut resolved = PathBuf::new();
    for seg in depth {
        resolved.push(seg);
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_zip_slip_paths() {
        for bad in [
            "",
            "..",
            "../evil.txt",
            "a/../../evil.txt",
            "/etc/passwd",
            "\\Windows\\System32\\evil.dll",
            "C:\\evil.txt",
            "c:/evil.txt",
            "\\\\server\\share\\file",
            "good\0bad.txt",
        ] {
            assert!(
                sanitize_archive_path(bad).is_err(),
                "expected {bad:?} to be rejected"
            );
        }
    }

    #[test]
    fn accepts_and_normalizes_safe_paths() {
        assert_eq!(
            sanitize_archive_path("a/b/c.txt").unwrap(),
            PathBuf::from("a").join("b").join("c.txt")
        );
        assert_eq!(
            sanitize_archive_path("./a//b/./c.txt").unwrap(),
            PathBuf::from("a").join("b").join("c.txt")
        );
        assert_eq!(
            sanitize_archive_path("dir\\sub\\file.txt").unwrap(),
            PathBuf::from("dir").join("sub").join("file.txt")
        );
    }

    #[test]
    fn rejects_escaping_symlinks_and_accepts_contained_ones() {
        // Inside sub/link -> ../ok.txt resolves to ok.txt (inside root)
        assert!(validate_symlink_target(Path::new("sub/link"), "../ok.txt").is_ok());
        // Inside sub/link -> ../../escape.txt escapes root
        assert!(validate_symlink_target(Path::new("sub/link"), "../../escape.txt").is_err());
        // Root link -> ../escape.txt escapes root
        assert!(validate_symlink_target(Path::new("link"), "../escape.txt").is_err());
        // `d` may itself be a link to `..`, so what follows it cannot go up.
        assert!(validate_symlink_target(Path::new("link"), "d/../../etc").is_err());
        assert!(validate_symlink_target(Path::new("sub/link"), "d/../ok").is_err());
        // Absolute targets always rejected
        assert!(validate_symlink_target(Path::new("sub/link"), "/etc/passwd").is_err());
        assert!(validate_symlink_target(Path::new("sub/link"), "C:\\Windows\\win.ini").is_err());
    }

    #[test]
    fn recognizes_the_root_entry_only() {
        for root in [".", "./", "././"] {
            assert!(is_root_entry(root), "{root}");
        }
        for other in ["", "/", "\\", "..", "./a", "a"] {
            assert!(!is_root_entry(other), "{other}");
        }
    }

    #[test]
    fn names_windows_would_change_are_not_safe() {
        for bad in [
            "a:b",
            "note.txt:evil",
            "end.",
            "end ",
            ".. ",
            "NUL",
            "nul.txt",
            "COM1",
            "lpt9.log",
            "what?",
            "a|b",
        ] {
            assert!(!windows_safe_name(bad), "{bad}");
        }
        for good in [
            "a.txt",
            ".hidden",
            "console.log",
            "COM",
            "com10",
            "año 2026",
        ] {
            assert!(windows_safe_name(good), "{good}");
        }
    }
}
