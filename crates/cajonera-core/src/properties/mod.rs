//! Worker-side operations for the Properties dialog. All paths refer to
//! the selected entry itself. Links and Windows junctions are leaves.
use sha2::{Digest, Sha256};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub mod details;

pub fn is_link(m: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes junctions and other reparse points.
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    m.is_symlink()
}

pub fn allocated(path: &Path, m: &Metadata) -> Option<u64> {
    if is_link(m) {
        return None;
    }
    filesize::file_real_size_fast(path, m).ok()
}

#[derive(Clone, Debug, Default)]
pub struct Totals {
    pub bytes: u64,
    pub disk: Option<u64>,
    pub files: u64,
    pub folders: u64,
    pub skipped: u64,
    pub common_access: Option<u32>,
}

/// Enumerate once. Count selected folders only when there are multiple roots.
pub fn scan(
    paths: &[PathBuf],
    progress: &AtomicU64,
    cancelled: impl Fn() -> bool,
) -> Option<Totals> {
    let mut result = Totals {
        disk: Some(0),
        ..Default::default()
    };
    let mut dirs = Vec::new();
    let mut first = true;
    let mut visit = |path: PathBuf, root: bool| {
        let Ok(m) = fs::symlink_metadata(&path) else {
            result.skipped += 1;
            result.common_access = None;
            first = false;
            return None;
        };
        let link = is_link(&m);
        if root {
            let mode = (!link).then(|| access(&m));
            if first {
                result.common_access = mode;
            } else if result.common_access != mode {
                result.common_access = None;
            }
            first = false;
        }
        if !link && m.is_dir() {
            if !root || paths.len() > 1 {
                result.folders += 1;
            }
            Some(path)
        } else {
            if (!link && m.is_file()) || (root && link) {
                result.files += 1;
                result.bytes = result.bytes.saturating_add(m.len());
                result.disk = result
                    .disk
                    .and_then(|n| n.checked_add(allocated(&path, &m)?));
            }
            None
        }
    };
    for path in paths {
        if cancelled() {
            return None;
        }
        dirs.extend(visit(path.clone(), true));
    }
    let mut failed = 0;
    let mut count = 0;
    while let Some(dir) = dirs.pop() {
        if cancelled() {
            return None;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            failed += 1;
            continue;
        };
        for entry in entries {
            if cancelled() {
                return None;
            }
            match entry {
                Ok(entry) => dirs.extend(visit(entry.path(), false)),
                Err(_) => failed += 1,
            }
            count += 1;
            progress.store(count, Ordering::Relaxed);
        }
    }
    result.skipped += failed;
    Some(result)
}

#[cfg(unix)]
pub fn access(m: &Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o7777
}
#[cfg(not(unix))]
pub fn access(m: &Metadata) -> u32 {
    u32::from(m.permissions().readonly())
}

fn open_entry(path: &Path, edit: bool) -> io::Result<File> {
    let mut opt = OpenOptions::new();
    opt.read(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        #[cfg(target_os = "linux")]
        if edit {
            opt.custom_flags((OFlags::PATH | OFlags::NOFOLLOW).bits() as i32);
        } else {
            opt.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
        }
        #[cfg(not(target_os = "linux"))]
        opt.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opt.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
        if edit {
            opt.access_mode(0x180);
        } // FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES
    }
    let file = opt.open(path)?;
    let m = file.metadata()?;
    if is_link(&m) || !(m.is_file() || edit && m.is_dir() && cfg!(unix)) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

/// Keep an identity for comparison; never chmod a substituted entry or a link.
#[derive(Clone, Debug)]
pub struct Access {
    pub mode: u32,
    id: file_id::FileId,
}

impl Access {
    pub fn snapshot(_path: &Path, m: &Metadata) -> Option<Self> {
        if is_link(m) || !(m.is_file() || cfg!(unix) && m.is_dir()) {
            return None;
        }
        Some(Self {
            mode: access(m),
            #[cfg(unix)]
            id: {
                use std::os::unix::fs::MetadataExt;
                file_id::FileId::new_inode(m.dev(), m.ino())
            },
            #[cfg(windows)]
            id: file_id::get_file_id(_path).ok()?,
        })
    }
    pub fn apply(&self, path: &Path, mode: u32) -> io::Result<()> {
        // Darwin requires read access to reopen the verified descriptor for a later edit.
        // Never fall back to a path-based chmod, which could target a replacement.
        #[cfg(target_os = "macos")]
        if self.mode & 0o400 != 0 && mode & 0o400 == 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let f = open_entry(path, true)?;
        let m = f.metadata()?;
        #[cfg(unix)]
        let same = {
            use std::os::unix::fs::MetadataExt;
            self.id == file_id::FileId::new_inode(m.dev(), m.ino())
        };
        #[cfg(windows)]
        let same = file_id::get_file_id(path)? == self.id
            && same_file::Handle::from_file(f.try_clone()?)? == same_file::Handle::from_path(path)?;
        if !same || access(&m) != self.mode {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut permissions = m.permissions();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode((self.mode & 0o7000) | (mode & 0o777));
        }
        #[cfg(windows)]
        permissions.set_readonly(mode != 0);
        #[cfg(target_os = "linux")]
        {
            // O_PATH lets the owner restore read access even after chmod 000.
            use std::os::fd::AsRawFd;
            fs::set_permissions(format!("/proc/self/fd/{}", f.as_raw_fd()), permissions)
        }
        #[cfg(not(target_os = "linux"))]
        f.set_permissions(permissions)
    }
}

/// Read in bounded chunks and reject a result if the file changed during hashing.
pub fn sha256(
    path: &Path,
    progress: &AtomicU64,
    cancelled: impl Fn() -> bool,
) -> io::Result<String> {
    let mut f = open_entry(path, false)?;
    let before = f.metadata()?;
    let mut digest = Sha256::new();
    let mut buf = vec![0; 256 * 1024];
    let mut sum = 0;
    loop {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
        sum += n as u64;
        progress.store(sum, Ordering::Relaxed);
        if sum > before.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    let after = f.metadata()?;
    if sum != before.len()
        || sum != after.len()
        || before.modified()? != after.modified()?
        || same_file::Handle::from_file(f)? != same_file::Handle::from_path(path)?
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(format!("{:x}", digest.finalize()))
}

#[cfg(windows)]
pub fn windows_default(path: &Path) -> Option<String> {
    use windows_registry::{CLASSES_ROOT, CURRENT_USER};
    let ext = path.extension()?.to_str()?;
    let id = CURRENT_USER
        .open(format!(
            r"Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.{ext}\UserChoice"
        ))
        .and_then(|k| k.get_string("ProgId"))
        .or_else(|_| CLASSES_ROOT.open(format!(".{ext}"))?.get_string(""))
        .ok()?;
    Some(
        CLASSES_ROOT
            .open(format!(r"{id}\Application"))
            .and_then(|k| k.get_string("ApplicationName"))
            .ok()
            .filter(|s| !s.starts_with('@'))
            .unwrap_or(id),
    )
}

#[cfg(windows)]
pub fn windows_open_with(path: &Path, defaults: bool) -> io::Result<()> {
    use std::process::Command;
    let system = PathBuf::from(std::env::var_os("SystemRoot").ok_or(io::ErrorKind::NotFound)?);
    let mut cmd = if defaults {
        let mut cmd = Command::new(system.join("explorer.exe"));
        cmd.arg("ms-settings:defaultapps");
        cmd
    } else {
        let mut cmd = Command::new(system.join("System32/OpenWith.exe"));
        cmd.arg(path);
        cmd
    };
    cmd.spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn properties_hash_tracks_bytes_and_cancels() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        fs::write(&file, b"abc").unwrap();
        let count = AtomicU64::default();
        assert_eq!(
            sha256(&file, &count, || false).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(count.load(Ordering::Relaxed), 3);
        assert_eq!(
            sha256(&file, &count, || true).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert!(sha256(dir.path(), &count, || false).is_err());
    }

    #[test]
    fn properties_access_applies_to_original_file_only() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("original");
        fs::write(&file, []).unwrap();
        let snapshot = || Access::snapshot(&file, &file.symlink_metadata().unwrap()).unwrap();
        let original = snapshot();
        #[cfg(target_os = "macos")]
        let mode = {
            assert_eq!(
                original.apply(&file, 0).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
            assert_eq!(snapshot().mode, original.mode);
            original.mode ^ 0o200
        };
        #[cfg(not(target_os = "macos"))]
        let mode = if cfg!(windows) { 1 } else { 0 };
        original.apply(&file, mode).unwrap();
        let changed = snapshot();
        assert_eq!(changed.mode, mode);
        assert!(original.apply(&file, mode).is_err());
        changed.apply(&file, original.mode).unwrap();
        fs::rename(&file, dir.path().join("moved")).unwrap();
        fs::write(&file, []).unwrap();
        assert!(original.apply(&file, mode).is_err());
    }

    #[test]
    fn properties_scan_keeps_partial_counts() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub/data"), [0; 7]).unwrap();
        let totals = scan(
            &[dir.path().into(), dir.path().join("missing")],
            &AtomicU64::default(),
            || false,
        )
        .unwrap();
        assert_eq!(
            (totals.bytes, totals.files, totals.folders, totals.skipped),
            (7, 1, 2, 1)
        );
        assert!(totals.common_access.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn properties_symlinks_are_never_hashed_or_edited() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("target");
        let link = dir.path().join("link");
        fs::write(&file, b"abc").unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(Access::snapshot(&link, &link.symlink_metadata().unwrap()).is_none());
        let access = Access::snapshot(&file, &file.metadata().unwrap()).unwrap();
        assert!(access.apply(&link, 0).is_err());
        assert!(sha256(&link, &AtomicU64::default(), || false).is_err());
    }

    #[test]
    fn properties_dimensions_without_decoding_pixels() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("image.png");
        image::RgbImage::new(32, 18).save(&path).unwrap();
        let rows = details::media(&path, "image/png", || false).unwrap();
        assert!(rows.contains(&("dimensions", "32 × 18 px".into())));
        assert!(rows.contains(&("ratio", "16:9".into())));
    }
}
