//! Read-only maps of files that never change once written.
//!
//! A map is only sound while nobody modifies or shortens the file: a changed byte breaks
//! Rust's aliasing rules, and reading past a shortened end raises `SIGBUS` on Unix. This
//! crate therefore refuses files it cannot expect to stay as they are:
//!
//! - **Windows** opens the file without write sharing and keeps that handle for as long as
//!   the map lives, so the system rejects any writer.
//! - **Unix** has no mandatory lock. It only accepts a regular file without write
//!   permission for anyone ([`freeze`] sets that), which stops every accidental writer but
//!   not the owner restoring the permission or root. [`FileMap::is_intact`] lets callers
//!   notice a shortened file before reading it.
//!
//! Replace such a file by writing another one under a new name, never in place.

use std::fs::File;
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};

/// The whole contents of an immutable file.
pub struct FileMap {
    map: memmap2::Mmap,
    #[cfg_attr(windows, allow(dead_code))]
    path: PathBuf,
    /// Denies writers while mapped. Declared after `map`, so it closes last.
    #[cfg(windows)]
    _guard: File,
}

impl FileMap {
    /// Map `path`, or fail when the file is empty or could still be written.
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = open_immutable(path)?;
        // SAFETY: `open_immutable` only returns files that writers cannot open: Windows
        // enforces it through the share mode of `_guard`, and Unix through the missing
        // write permission. See the crate documentation for the limits of the latter.
        let map = unsafe { memmap2::Mmap::map(&file)? };
        Ok(Self {
            map,
            path: path.to_path_buf(),
            #[cfg(windows)]
            _guard: file,
        })
    }

    /// Whether the file still has every mapped byte. A deleted file does: its contents
    /// live until the last map goes away.
    pub fn is_intact(&self) -> bool {
        #[cfg(windows)]
        {
            true
        }
        #[cfg(not(windows))]
        {
            std::fs::metadata(&self.path).map_or(true, |meta| meta.len() >= self.map.len() as u64)
        }
    }
}

impl Deref for FileMap {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.map
    }
}

/// Mark a finished file as immutable, so [`FileMap::open`] accepts it. Windows needs no
/// mark, and a read-only attribute would only get in the way of deleting the file.
pub fn freeze(file: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o400))
    }
    #[cfg(not(unix))]
    {
        let _ = file;
        Ok(())
    }
}

#[cfg(windows)]
fn open_immutable(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_DELETE: u32 = 4;
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)
}

#[cfg(unix)]
fn open_immutable(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::PermissionsExt;
    let file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.permissions().mode() & 0o222 != 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the file can still be written",
        ));
    }
    Ok(file)
}

/// Configure the process allocator and memory policy at startup on Linux.
///
/// Caps glibc arena proliferation (`M_ARENA_MAX = 4`), keeps the mmap/trim
/// thresholds bounded so large temporary buffers (shader compilation, 100k
/// listings) are returned promptly to the kernel, and disables Transparent
/// Huge Pages (`PR_SET_THP_DISABLE`) so `THP=always` systems do not inflate
/// small anonymous mappings to 2 MiB pages.
///
/// No-op on non-Linux targets. Isolated here because the rest of the workspace
/// forbids `unsafe`.
pub fn configure_process_heap() {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn prctl(
                option: std::ffi::c_int,
                arg2: std::ffi::c_ulong,
                arg3: std::ffi::c_ulong,
                arg4: std::ffi::c_ulong,
                arg5: std::ffi::c_ulong,
            ) -> std::ffi::c_int;
        }
        const PR_SET_THP_DISABLE: std::ffi::c_int = 41;
        // SAFETY: `PR_SET_THP_DISABLE` takes no pointers and only updates the
        // calling process's THP policy flag.
        unsafe {
            let _ = prctl(PR_SET_THP_DISABLE, 1, 0, 0, 0);
        }
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn mallopt(param: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int;
        }
        const M_TRIM_THRESHOLD: std::ffi::c_int = -1;
        const M_MMAP_THRESHOLD: std::ffi::c_int = -3;
        const M_ARENA_MAX: std::ffi::c_int = -8;
        // SAFETY: `mallopt` takes integer tuning parameters only and is safe to
        // call at process startup before worker threads spawn.
        unsafe {
            let _ = mallopt(M_ARENA_MAX, 4);
            let _ = mallopt(M_TRIM_THRESHOLD, 128 * 1024);
            let _ = mallopt(M_MMAP_THRESHOLD, 128 * 1024);
        }
    }
}

/// Ask glibc to return unused heap arenas back to the OS on Linux.
///
/// No-op on non-glibc targets. Isolated here because the rest of the workspace
/// forbids `unsafe`.
pub fn trim_process_heap() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        // SAFETY: `malloc_trim(0)` is thread-safe in glibc and takes no pointers.
        unsafe {
            let _ = malloc_trim(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_frozen_files_and_keeps_writers_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("frozen");
        std::fs::write(&path, b"contents").unwrap();
        #[cfg(unix)]
        assert!(FileMap::open(&path).is_err(), "still writable");
        freeze(&File::open(&path).unwrap()).unwrap();

        let map = FileMap::open(&path).unwrap();
        assert_eq!(&*map, b"contents");
        assert!(map.is_intact());
        assert_eq!(&*FileMap::open(&path).unwrap(), b"contents");
        #[cfg(windows)]
        assert!(File::options().write(true).open(&path).is_err());

        // A replacement gets another name; the map outlives the old one where the
        // system lets a mapped file be deleted.
        let _ = std::fs::remove_file(&path);
        assert!(map.is_intact());
        assert_eq!(&*map, b"contents");
    }

    #[cfg(unix)]
    #[test]
    fn notices_a_shortened_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("short");
        std::fs::write(&path, b"contents").unwrap();
        freeze(&File::open(&path).unwrap()).unwrap();
        let map = FileMap::open(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(2)
            .unwrap();
        assert!(!map.is_intact());
    }
}
