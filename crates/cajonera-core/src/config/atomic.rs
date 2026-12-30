//! Crash-safe file replacement: temp file in the same directory, fsync, rename.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Why a configuration or session file could not be written.
#[derive(Debug, thiserror::Error)]
pub enum PersistError {
    #[error("could not serialize TOML: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("could not write {}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// The directory a write goes through: a bare file name has an empty parent, which
/// means the process working directory.
fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Write `contents` to `path` atomically.
///
/// The data goes to a temporary file in the same directory, is flushed and fsynced, and
/// only then renamed over `path`: a crash mid-write leaves the previous file intact.
/// Another thread, window or program reading `path` meanwhile does not make it fail.
pub fn atomic_write(path: &Path, contents: &[u8]) -> io::Result<()> {
    let parent = parent_dir(path);
    fs::create_dir_all(parent)?;

    let mut temp = new_temp_in(parent)?;
    temp.write_all(contents)?;
    temp.as_file().sync_all()?;
    replace_with(temp, path)?;

    // Make the rename durable too (best effort: not every platform can open a directory).
    #[cfg(unix)]
    if let Ok(directory) = fs::File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

#[cfg(not(windows))]
fn new_temp_in(parent: &Path) -> io::Result<tempfile::NamedTempFile> {
    tempfile::NamedTempFile::new_in(parent)
}

/// A plain file: `tempfile` marks its own with the temporary attribute, which a rename
/// would carry over to the saved file.
#[cfg(windows)]
fn new_temp_in(parent: &Path) -> io::Result<tempfile::NamedTempFile> {
    tempfile::Builder::new().make_in(parent, |path| fs::File::create_new(path))
}

#[cfg(not(windows))]
fn replace_with(temp: tempfile::NamedTempFile, path: &Path) -> io::Result<()> {
    temp.persist(path).map(drop).map_err(|error| error.error)
}

/// Rename `temp` over `path` even while other handles have `path` open.
///
/// `NamedTempFile::persist` is refused whenever anyone has the destination open.
/// `fs::rename` replaces it as long as they opened it with delete sharing, as Rust does.
/// Programs that don't share it usually hold it for an instant, so that case is retried
/// for about 150 ms; after that the error is returned and `path` is left untouched.
#[cfg(windows)]
fn replace_with(temp: tempfile::NamedTempFile, path: &Path) -> io::Result<()> {
    replace_waiting(temp, path, std::thread::sleep)
}

/// `replace_with`, calling `wait` between attempts.
#[cfg(windows)]
fn replace_waiting(
    temp: tempfile::NamedTempFile,
    path: &Path,
    mut wait: impl FnMut(std::time::Duration),
) -> io::Result<()> {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;

    // Close our handle; the file is still removed on drop if it was not renamed.
    let temp = temp.into_temp_path();
    let mut waits = [10, 20, 40, 80].into_iter();
    loop {
        let error = match fs::rename(&temp, path) {
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        let busy = matches!(
            error.raw_os_error(),
            Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
        );
        match waits.next() {
            Some(millis) if busy => wait(std::time::Duration::from_millis(millis)),
            _ => return Err(error),
        }
    }
}

/// Copy `path` to a free sibling name (`<file>.bak`, `<file>.bak.1`, ...).
///
/// Called before a save replaces a file that could not be interpreted: a broken or
/// newer-schema file is preserved instead of silently destroyed by the next write.
/// Returns the backup path, or `None` when `path` does not exist.
pub(crate) fn preserve_existing(path: &Path) -> io::Result<Option<PathBuf>> {
    match fs::symlink_metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    }

    let parent = parent_dir(path);
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "backup".to_owned());
    let mut attempt = 0u32;
    loop {
        let candidate = if attempt == 0 {
            parent.join(format!("{name}.bak"))
        } else {
            parent.join(format!("{name}.bak.{attempt}"))
        };
        if !candidate.exists() {
            fs::copy(path, &candidate)?;
            return Ok(Some(candidate));
        }
        attempt = attempt.saturating_add(1);
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::path::Path;

    use super::{atomic_write, parent_dir, preserve_existing};

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        atomic_write(&path, b"one = 1\n").unwrap();
        atomic_write(&path, b"two = 2\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two = 2\n");

        let entries: Vec<OsString> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![OsString::from("config.toml")]);
    }

    #[test]
    fn atomic_write_replaces_a_file_that_is_being_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "one = 1\n").unwrap();

        let reader = fs::File::open(&path).unwrap();
        atomic_write(&path, b"two = 2\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two = 2\n");
        drop(reader);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// Open `path` like a program that doesn't let others delete or replace it.
    #[cfg(windows)]
    fn open_unshared(path: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn atomic_write_waits_for_a_reader_that_blocks_it_briefly() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "one = 1\n").unwrap();

        let mut temp = super::new_temp_in(dir.path()).unwrap();
        std::io::Write::write_all(&mut temp, b"two = 2\n").unwrap();
        // The reader leaves during the first wait, however busy the machine is.
        let mut reader = Some(open_unshared(&path));
        super::replace_waiting(temp, &path, |time| {
            drop(reader.take());
            std::thread::sleep(time);
        })
        .unwrap();
        assert!(reader.is_none(), "the first attempt was not blocked");
        assert_eq!(fs::read_to_string(&path).unwrap(), "two = 2\n");
    }

    #[cfg(windows)]
    #[test]
    fn a_blocked_atomic_write_fails_and_keeps_the_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "one = 1\n").unwrap();

        let reader = open_unshared(&path);
        atomic_write(&path, b"two = 2\n").unwrap_err();
        drop(reader);
        assert_eq!(fs::read_to_string(&path).unwrap(), "one = 1\n");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn atomic_write_respects_read_only_and_leaves_no_temporary_attribute() {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_TEMPORARY: u32 = 0x100;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        atomic_write(&path, b"one = 1\n").unwrap();
        let attributes = fs::metadata(&path).unwrap().file_attributes();
        assert_eq!(attributes & FILE_ATTRIBUTE_TEMPORARY, 0);

        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        atomic_write(&path, b"two = 2\n").unwrap_err();
        assert_eq!(fs::read_to_string(&path).unwrap(), "one = 1\n");

        // Windows-only: clears FILE_ATTRIBUTE_READONLY so the directory can be removed.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
    }

    #[test]
    fn empty_parent_resolves_to_the_working_directory() {
        // A bare file name would be written into the process CWD, so tests never call
        // atomic_write with one: only the resolution is asserted.
        assert_eq!(parent_dir(Path::new("session.toml")), Path::new("."));
        assert_eq!(
            parent_dir(Path::new("state/session.toml")),
            Path::new("state")
        );
    }

    #[test]
    fn atomic_write_creates_missing_directories() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("state").join("session.toml");
        atomic_write(&path, b"schema = 1\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "schema = 1\n");
    }

    #[test]
    fn preserve_existing_copies_to_a_free_backup_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(preserve_existing(&path).unwrap(), None);

        fs::write(&path, "broken = [").unwrap();
        let first = preserve_existing(&path).unwrap().unwrap();
        assert_eq!(first, dir.path().join("config.toml.bak"));
        assert_eq!(fs::read_to_string(&first).unwrap(), "broken = [");

        // A second preservation never overwrites the first backup.
        let second = preserve_existing(&path).unwrap().unwrap();
        assert_eq!(second, dir.path().join("config.toml.bak.1"));
        assert_eq!(fs::read_to_string(&first).unwrap(), "broken = [");
        assert_eq!(fs::read_to_string(&second).unwrap(), "broken = [");
        // The original is left in place; the caller replaces it afterwards.
        assert_eq!(fs::read_to_string(&path).unwrap(), "broken = [");
    }
}
