use crate::crypto::hybrid::is_xyris_file;
use crate::error::{Result, XyrisError};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub path: PathBuf,
    pub relative_path: PathBuf,
    pub size: u64,
    pub is_encrypted: bool,
    /// True when `path` itself is a symlink. The entry is the link, not
    /// its target: `size` is the target-path length and `link_target`
    /// holds the raw target. Folder encryption preserves these as links
    /// (the target bytes become the encrypted placeholder's plaintext);
    /// they are never followed when `follow_symlinks` is false.
    pub is_symlink: bool,
    pub link_target: Option<PathBuf>,
}

/// Scan a directory tree. Returns (files, relative directory paths).
/// Directories (including empty and hidden ones) are reported so callers
/// can mirror them instead of silently dropping them. Hidden files and
/// directories are included: encrypting a folder must not leave dotfiles
/// (e.g. `.git` trees, `.bashrc`) behind in plaintext. The legacy
/// plaintext rename-map files are the only exception — they are
/// metadata, removed by the operations layer after use.
pub fn scan_directory(
    root: &Path,
    follow_symlinks: bool,
) -> Result<(Vec<FileEntry>, Vec<PathBuf>)> {
    let root = fs::canonicalize(root)?;
    let mut entries = Vec::new();
    let mut dirs = Vec::new();
    scan_dir_recursive(&root, &root, &mut entries, &mut dirs, follow_symlinks)?;
    Ok((entries, dirs))
}

fn scan_dir_recursive(
    root: &Path,
    current: &Path,
    entries: &mut Vec<FileEntry>,
    dirs: &mut Vec<PathBuf>,
    follow_symlinks: bool,
) -> Result<()> {
    let read_dir = fs::read_dir(current)?;

    for entry in read_dir {
        let entry = entry?;
        let path = entry.path();

        // Legacy plaintext rename maps are metadata, not user files.
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name == ".ciphernest_map" || name == ".xyris_map" {
                continue;
            }
        }

        let file_type = entry.file_type()?;

        if file_type.is_symlink() {
            let relative = path
                .strip_prefix(root)
                .map_err(|_| XyrisError::InvalidFormat("Path prefix mismatch".into()))?
                .to_path_buf();
            if follow_symlinks {
                // Resolve through the link as a regular path.
                let target_meta = fs::metadata(&path).ok();
                match target_meta {
                    Some(m) if m.is_dir() => {
                        dirs.push(relative.clone());
                        scan_dir_recursive(root, &path, entries, dirs, follow_symlinks)?;
                    }
                    Some(m) if m.is_file() => {
                        entries.push(FileEntry {
                            path: path.clone(),
                            relative_path: relative,
                            size: m.len(),
                            is_encrypted: is_xyris_file(&path),
                            is_symlink: false,
                            link_target: None,
                        });
                    }
                    _ => {} // broken link with follow=true: nothing to scan
                }
            } else {
                // Record the link itself; never follow it (targets may be
                // outside the tree or nonexistent).
                let target = fs::read_link(&path)?;
                let size = target.as_os_str().len() as u64;
                entries.push(FileEntry {
                    path,
                    relative_path: relative,
                    size,
                    is_encrypted: false,
                    is_symlink: true,
                    link_target: Some(target),
                });
            }
            continue;
        }

        if file_type.is_dir() {
            if let Ok(relative) = path.strip_prefix(root) {
                dirs.push(relative.to_path_buf());
            }
            scan_dir_recursive(root, &path, entries, dirs, follow_symlinks)?;
        } else if file_type.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|_| XyrisError::InvalidFormat("Path prefix mismatch".into()))?
                .to_path_buf();

            let metadata = entry.metadata()?;
            let is_encrypted = is_xyris_file(&path);

            entries.push(FileEntry {
                path,
                relative_path: relative,
                size: metadata.len(),
                is_encrypted,
                is_symlink: false,
                link_target: None,
            });
        }
    }

    Ok(())
}

pub fn filter_encryptable(entries: &[FileEntry]) -> Vec<FileEntry> {
    entries
        .iter()
        .filter(|e| !e.is_encrypted)
        .cloned()
        .collect()
}

pub fn filter_decryptable(entries: &[FileEntry]) -> Vec<FileEntry> {
    entries.iter().filter(|e| e.is_encrypted).cloned().collect()
}
