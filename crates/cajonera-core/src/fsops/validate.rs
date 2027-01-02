//! Request validation: sources, destinations and names are checked before any byte is
//! written or any entry removed.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::events::{Destination, FsOpRequest, OpKind};

use super::create;
use super::{FsOpsError, Plan, PlanPair};

pub fn validate(request: &FsOpRequest) -> Result<Plan, FsOpsError> {
    let kind = request.kind;
    if matches!(
        kind,
        OpKind::Copy
            | OpKind::Move
            | OpKind::Duplicate
            | OpKind::Trash
            | OpKind::Delete
            | OpKind::RestoreTrash
            | OpKind::Rename
    ) && request.sources.is_empty()
    {
        return Err(FsOpsError::InvalidRequest("no sources given".to_owned()));
    }

    // The records of a Secret Folder find its files by their stored names.
    if matches!(
        kind,
        OpKind::Move | OpKind::Trash | OpKind::Delete | OpKind::Rename
    ) && let Some(entry) = request
        .sources
        .iter()
        .find(|source| crate::secret::is_vault_entry(source))
    {
        return Err(FsOpsError::SecretFolder(entry.clone()));
    }

    let mut pairs = Vec::new();
    match kind {
        OpKind::Trash | OpKind::Delete => {
            for source in &request.sources {
                if source.parent().is_none() {
                    return Err(FsOpsError::InvalidRequest(format!(
                        "refusing to operate on a filesystem root: {}",
                        source.display()
                    )));
                }
                fs::symlink_metadata(source).map_err(|source_err| FsOpsError::SourceMissing {
                    path: source.clone(),
                    source: source_err,
                })?;
                pairs.push(PlanPair {
                    source: source.clone(),
                    target: source.clone(),
                    entries: 1,
                    bytes: 0,
                });
            }
        }
        OpKind::RestoreTrash => {
            for source in &request.sources {
                pairs.push(PlanPair {
                    source: source.clone(),
                    target: source.clone(),
                    entries: 1,
                    bytes: 0,
                });
            }
        }
        OpKind::Copy | OpKind::Move | OpKind::Duplicate => {
            match &request.destination {
                Destination::IntoDir(dir) => ensure_destination(dir)?,
                Destination::Replace(target) => {
                    if request.sources.len() != 1 {
                        return Err(FsOpsError::InvalidRequest(
                            "a replace destination needs exactly one source".to_owned(),
                        ));
                    }
                    validate_name_opt(target.file_name())?;
                    let parent = target.parent().unwrap_or_else(|| Path::new("."));
                    ensure_destination(parent)?;
                }
                Destination::Targets(_) => {
                    return Err(FsOpsError::InvalidRequest(
                        "per-item targets are only supported for rename".to_owned(),
                    ));
                }
            }
            #[cfg(windows)]
            let parent_cache: Option<
                std::collections::HashMap<std::ffi::OsString, (bool, u64)>,
            > = if request.sources.len() > 16 {
                request.sources[0].parent().and_then(|p| {
                    if request.sources.iter().all(|s| s.parent() == Some(p)) {
                        cajonera_winshare::fast_fs::read_dir(p).ok().map(|entries| {
                            entries
                                .into_iter()
                                .map(|e| {
                                    let info = (e.is_dir(), e.size);
                                    (e.name, info)
                                })
                                .collect()
                        })
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            for source in &request.sources {
                let name = source.file_name().ok_or_else(|| {
                    FsOpsError::InvalidRequest(format!(
                        "source has no file name: {}",
                        source.display()
                    ))
                })?;
                #[cfg(windows)]
                let cached = parent_cache.as_ref().and_then(|map| map.get(name).copied());
                #[cfg(not(windows))]
                let cached: Option<(bool, u64)> = None;
                let target = match &request.destination {
                    Destination::IntoDir(dir) => dir.join(name),
                    Destination::Replace(target) => target.clone(),
                    Destination::Targets(_) => unreachable!(),
                };
                let (is_dir, byte_len) = if let Some(pair) = cached {
                    pair
                } else {
                    match fs::symlink_metadata(source) {
                        Ok(meta) => (meta.is_dir(), meta.len()),
                        Err(source_err)
                            if kind == OpKind::Move
                                && request.options.finish_move
                                && source_err.kind() == std::io::ErrorKind::NotFound
                                && fs::symlink_metadata(&target).is_ok() =>
                        {
                            // The source was already removed right before the device left.
                            (false, 0)
                        }
                        Err(source_err) => {
                            return Err(FsOpsError::SourceMissing {
                                path: source.clone(),
                                source: source_err,
                            });
                        }
                    }
                };
                if is_dir {
                    let source_canonical = canonicalize_lenient(source);
                    let target_canonical = canonicalize_lenient(&target);
                    // A copy onto its own path is named beside the original, not inside it.
                    let beside = kind != OpKind::Move && target_canonical == source_canonical;
                    if !beside && target_canonical.starts_with(&source_canonical) {
                        return Err(FsOpsError::DestinationInsideSource {
                            source_path: source.clone(),
                            destination: target,
                        });
                    }
                }
                pairs.push(PlanPair {
                    source: source.clone(),
                    target,
                    entries: 1,
                    bytes: byte_len,
                });
            }
        }
        OpKind::Rename => match &request.destination {
            Destination::Targets(targets) => {
                if request.sources.len() != targets.len() {
                    return Err(FsOpsError::InvalidRequest(
                        "batch rename requires one target per source".to_owned(),
                    ));
                }
                let sources: HashSet<&Path> =
                    request.sources.iter().map(PathBuf::as_path).collect();
                if sources.len() != request.sources.len() {
                    return Err(FsOpsError::InvalidRequest(
                        "the same entry is listed twice".to_owned(),
                    ));
                }
                let mut parents = HashSet::new();
                let mut names = HashSet::new();
                for (source, target) in request.sources.iter().zip(targets) {
                    let meta = fs::symlink_metadata(source).map_err(|source_err| {
                        FsOpsError::SourceMissing {
                            path: source.clone(),
                            source: source_err,
                        }
                    })?;
                    validate_name_opt(target.file_name())?;
                    let parent = source.parent();
                    if parent.is_none() || parent != target.parent() {
                        return Err(FsOpsError::InvalidRequest(format!(
                            "a batch rename keeps every entry in its folder: {}",
                            source.display()
                        )));
                    }
                    if let Some(parent) = parent
                        && parents.insert(parent)
                    {
                        // Renaming a folder would change the path of the entries inside it
                        // half way through the batch.
                        if let Some(outer) = parent.ancestors().find(|dir| sources.contains(dir)) {
                            return Err(FsOpsError::InvalidRequest(format!(
                                "{} is inside another renamed folder: {}",
                                source.display(),
                                outer.display()
                            )));
                        }
                    }
                    if !names.insert(target) {
                        return Err(FsOpsError::InvalidRequest(format!(
                            "duplicate rename target: {}",
                            target.display()
                        )));
                    }
                    pairs.push(PlanPair {
                        source: source.clone(),
                        target: target.clone(),
                        entries: 1,
                        bytes: meta.len(),
                    });
                }
            }
            Destination::Replace(_) | Destination::IntoDir(_) => {
                if request.sources.len() != 1 {
                    return Err(FsOpsError::InvalidRequest(
                        "rename needs exactly one source".to_owned(),
                    ));
                }
                let source = &request.sources[0];
                let meta = fs::symlink_metadata(source).map_err(|source_err| {
                    FsOpsError::SourceMissing {
                        path: source.clone(),
                        source: source_err,
                    }
                })?;
                let target = match &request.destination {
                    Destination::Replace(target) => target.clone(),
                    Destination::IntoDir(dir) => dir.join(source.file_name().ok_or_else(|| {
                        FsOpsError::InvalidRequest("source has no file name".to_owned())
                    })?),
                    Destination::Targets(_) => unreachable!(),
                };
                validate_name_opt(target.file_name())?;
                let parent = target.parent().unwrap_or_else(|| Path::new("."));
                ensure_destination(parent)?;
                if meta.is_dir() {
                    let source_canonical = canonicalize_lenient(source);
                    let target_canonical = canonicalize_lenient(&target);
                    if target_canonical.starts_with(&source_canonical)
                        && target_canonical != source_canonical
                    {
                        return Err(FsOpsError::DestinationInsideSource {
                            source_path: source.clone(),
                            destination: target,
                        });
                    }
                }
                pairs.push(PlanPair {
                    source: source.clone(),
                    target,
                    entries: 1,
                    bytes: meta.len(),
                });
            }
        },
        OpKind::CreateDir | OpKind::CreateFile => {
            let target = match &request.destination {
                Destination::Replace(target) => target.clone(),
                Destination::IntoDir(dir) => {
                    let name = request
                        .sources
                        .first()
                        .and_then(|source| source.file_name())
                        .ok_or_else(|| {
                            FsOpsError::InvalidRequest("create needs a name".to_owned())
                        })?;
                    dir.join(name)
                }
                Destination::Targets(_) => {
                    return Err(FsOpsError::InvalidRequest(
                        "per-item targets are only supported for rename".to_owned(),
                    ));
                }
            };
            validate_name_opt(target.file_name())?;
            let parent = target.parent().unwrap_or_else(|| Path::new("."));
            ensure_destination(parent)?;
            pairs.push(PlanPair {
                source: target.clone(),
                target,
                entries: 1,
                bytes: 0,
            });
        }
        OpKind::ExtractArchive | OpKind::CompressArchive => {
            return Err(FsOpsError::InvalidRequest(
                "archive operations must run via archive::extract or archive::compress".to_owned(),
            ));
        }
    }

    Ok(Plan {
        kind,
        options: request.options,
        pairs,
    })
}

fn validate_name_opt(name: Option<&std::ffi::OsStr>) -> Result<(), FsOpsError> {
    let name = name.ok_or_else(|| FsOpsError::InvalidRequest("missing file name".to_owned()))?;
    create::validate_name(name).map_err(|error| FsOpsError::InvalidName {
        name: name.to_os_string(),
        reason: error.to_string(),
    })
}

/// Ensure `dir` exists and is writable, or that its nearest existing ancestor is.
pub(crate) fn ensure_destination(dir: &Path) -> Result<(), FsOpsError> {
    crate::secret::check_destination(dir).map_err(FsOpsError::SecretFolder)?;
    let mut probe = dir;
    loop {
        match fs::metadata(probe) {
            Ok(meta) if meta.is_dir() => return check_writable_dir(probe, &meta),
            Ok(_) => return Err(FsOpsError::NotADirectory(probe.to_path_buf())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                match probe.parent() {
                    Some(parent) if !parent.as_os_str().is_empty() => probe = parent,
                    _ => return Ok(()), // relative root: nothing to check
                }
            }
            Err(error) => {
                return Err(FsOpsError::Io {
                    path: probe.to_path_buf(),
                    source: error,
                });
            }
        }
    }
}

fn check_writable_dir(path: &Path, meta: &fs::Metadata) -> Result<(), FsOpsError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o222 == 0 {
            return Err(FsOpsError::ReadOnlyDestination(path.to_path_buf()));
        }
    }
    #[cfg(windows)]
    {
        // The read-only attribute on a directory does not prevent writing inside it;
        // the operation itself reports a real access denial.
        let _ = (path, meta);
    }
    Ok(())
}

/// Canonicalize as much of `path` as exists and normalize the rest lexically, so a
/// not-yet-created destination can still be compared with an existing source.
pub fn canonicalize_lenient(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };

    let mut existing = absolute.as_path();
    let mut rest: Vec<OsString> = Vec::new();
    let prefix = loop {
        if let Ok(canonical) = existing.canonicalize() {
            break canonical;
        }
        match existing.parent() {
            Some(parent) => {
                rest.push(existing.file_name().unwrap_or_default().to_os_string());
                existing = parent;
            }
            None => break absolute.clone(),
        }
    };

    let mut out = prefix;
    for component in rest.iter().rev() {
        let component_path = Path::new(component);
        match component_path.components().next() {
            Some(Component::ParentDir) => {
                out.pop();
            }
            Some(Component::CurDir) | None => {}
            _ => out.push(component),
        }
    }
    out
}
