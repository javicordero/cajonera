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
pub fn atomic_write(path: &Path, contents: &[u8]) -> io::Result<()> {
    let parent = parent_dir(path);
    fs::create_dir_all(parent)?;

    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(contents)?;
    temp.as_file().sync_all()?;
    temp.persist(path).map_err(|error| error.error)?;

    // Make the rename durable too (best effort: not every platform can open a directory).
    #[cfg(unix)]
    if let Ok(directory) = fs::File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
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
