//! High-throughput Win32 directory enumeration via `FindFirstFileExW`.
//!
//! Uses `FindExInfoBasic` (skips 8.3 short-name generation) and
//! `FIND_FIRST_EX_LARGE_FETCH` (64 KiB kernel buffer per syscall), reusing
//! caller-owned UTF-16 and UTF-8 scratch buffers so each scanned entry performs
//! zero heap allocations.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::{FILETIME, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT,
    FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW,
    FindNextFileW, GetFileAttributesExW, GetFileExInfoStandard, WIN32_FILE_ATTRIBUTE_DATA,
    WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

/// Entry kind flags returned by [`read_dir_fast`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FastEntry {
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_hidden: bool,
}

/// Reusable per-thread scratch buffers to keep `read_dir_fast` allocation-free.
#[derive(Default)]
pub struct ScanScratch {
    wide_pattern: Vec<u16>,
    utf8_name: String,
}

impl ScanScratch {
    pub fn new() -> Self {
        Self {
            wide_pattern: Vec::with_capacity(512),
            utf8_name: String::with_capacity(260),
        }
    }
}

struct FindGuard(HANDLE);

impl Drop for FindGuard {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid handle returned by `FindFirstFileExW`.
        let _ = unsafe { FindClose(self.0) };
    }
}

/// Enumerate direct children of `dir` using `FindFirstFileExW` with
/// `FindExInfoBasic` and `FIND_FIRST_EX_LARGE_FETCH`.
///
/// The callback receives `(utf8_name, entry_flags)` and returns `false` to stop
/// early (e.g., on cancellation). Dots (`.` and `..`) are always skipped.
///
/// Returns the times of `dir` itself as they were when the enumeration started, which come
/// for free with its `.` entry. A drive root has none.
pub fn read_dir_fast(
    dir: &Path,
    scratch: &mut ScanScratch,
    mut on_entry: impl FnMut(&str, FastEntry) -> bool,
) -> io::Result<Option<DirTimes>> {
    build_search_pattern(dir, &mut scratch.wide_pattern);
    let mut own_times = None;

    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: `scratch.wide_pattern` is NUL-terminated UTF-16 and `data` is valid writable memory.
    let handle = unsafe {
        FindFirstFileExW(
            PCWSTR(scratch.wide_pattern.as_ptr()),
            FindExInfoBasic,
            (&raw mut data).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    }
    .map_err(win32_error)?;

    let _guard = FindGuard(handle);

    loop {
        let raw = &data.cFileName;
        let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
        let slice = &raw[..len];

        // Skip "." and ".." without UTF-8 decoding.
        let is_dots = (len == 1 && slice[0] == b'.' as u16)
            || (len == 2 && slice[0] == b'.' as u16 && slice[1] == b'.' as u16);

        if is_dots && len == 1 {
            own_times = Some(DirTimes {
                is_dir: true,
                is_symlink: data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0,
                created: file_time(data.ftCreationTime),
                written: file_time(data.ftLastWriteTime),
            });
        }

        if !is_dots && len > 0 {
            scratch.utf8_name.clear();
            for decoded in char::decode_utf16(slice.iter().copied()) {
                scratch.utf8_name.push(decoded.unwrap_or('\u{FFFD}'));
            }
            let attrs = data.dwFileAttributes;
            let entry = FastEntry {
                is_dir: (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0,
                is_symlink: (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0,
                is_hidden: (attrs & FILE_ATTRIBUTE_HIDDEN.0) != 0,
            };
            if !on_entry(&scratch.utf8_name, entry) {
                break;
            }
        }

        // SAFETY: `handle` is live until `_guard` drops and `data` is valid writable memory.
        if unsafe { FindNextFileW(handle, &mut data) }.is_err() {
            break;
        }
    }

    Ok(own_times)
}

/// `io::Error` does not look inside an `HRESULT`, so a missing folder would have no kind.
fn win32_error(error: windows::core::Error) -> io::Error {
    const FACILITY_WIN32: i32 = 0x8007_0000_u32 as i32;
    match error.code().0 {
        code if code & !0xffff == FACILITY_WIN32 => io::Error::from_raw_os_error(code & 0xffff),
        _ => error.into(),
    }
}

fn file_time(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

/// What tells one state of a directory from another, read without opening a handle.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DirTimes {
    pub is_dir: bool,
    pub is_symlink: bool,
    /// In 100 ns units since 1601, like every Windows file time.
    pub created: u64,
    pub written: u64,
}

pub fn dir_times(dir: &Path, scratch: &mut ScanScratch) -> io::Result<DirTimes> {
    build_search_pattern(dir, &mut scratch.wide_pattern);
    // Drop the `*`; a root keeps the separator it needs, and any other folder may have it.
    let end = scratch.wide_pattern.len() - 2;
    scratch.wide_pattern[end] = 0;
    let mut data = WIN32_FILE_ATTRIBUTE_DATA::default();
    // SAFETY: `scratch.wide_pattern` is NUL-terminated UTF-16 and `data` is writable memory
    // of the type that `GetFileExInfoStandard` asks for.
    unsafe {
        GetFileAttributesExW(
            PCWSTR(scratch.wide_pattern.as_ptr()),
            GetFileExInfoStandard,
            (&raw mut data).cast(),
        )
    }
    .map_err(win32_error)?;
    Ok(DirTimes {
        is_dir: data.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0,
        is_symlink: data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0,
        created: file_time(data.ftCreationTime),
        written: file_time(data.ftLastWriteTime),
    })
}

/// Build `\\?\<dir>\*` (or `<dir>\*` if already verbatim/UNC) into `out`.
fn build_search_pattern(dir: &Path, out: &mut Vec<u16>) {
    out.clear();
    let mut wide = dir.as_os_str().encode_wide().peekable();
    let has_verbatim = {
        let raw: Vec<u16> = dir.as_os_str().encode_wide().take(4).collect();
        raw.len() == 4
            && raw[0] == b'\\' as u16
            && raw[1] == b'\\' as u16
            && raw[2] == b'?' as u16
            && raw[3] == b'\\' as u16
    };
    if !has_verbatim {
        // Add `\\?\` prefix for local drive paths (e.g. `C:\...`) so long paths
        // (> 260 chars) are traversed cleanly without MAX_PATH errors.
        let mut iter = dir.as_os_str().encode_wide();
        let first = iter.next();
        let second = iter.next();
        if first.is_some_and(|c| c < 128 && (c as u8).is_ascii_alphabetic())
            && second == Some(b':' as u16)
        {
            out.extend_from_slice(&[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16]);
        }
    }
    for unit in wide.by_ref() {
        // Normalize forward slashes to backslashes for `\\?\` paths.
        out.push(if unit == b'/' as u16 {
            b'\\' as u16
        } else {
            unit
        });
    }
    if out.last().copied() != Some(b'\\' as u16) {
        out.push(b'\\' as u16);
    }
    out.push(b'*' as u16);
    out.push(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enumerates_temp_directory() {
        let base = std::env::temp_dir().join("cajonera-fast-scan-test");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("sub")).unwrap();
        std::fs::write(base.join("alpha.txt"), b"hi").unwrap();

        let mut scratch = ScanScratch::new();
        let mut names = Vec::new();
        let own = read_dir_fast(&base, &mut scratch, |name, entry| {
            names.push((name.to_owned(), entry.is_dir));
            true
        })
        .unwrap();

        let times = dir_times(&base, &mut scratch).unwrap();
        assert_eq!(own, Some(times));
        assert!(times.is_dir && !times.is_symlink && times.written >= times.created);
        assert!(!dir_times(&base.join("alpha.txt"), &mut scratch).is_ok_and(|t| t.is_dir));
        let missing = dir_times(&base.join("missing"), &mut scratch).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        let missing = read_dir_fast(&base.join("missing/dir"), &mut scratch, |_, _| true);
        assert_eq!(missing.unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(dir_times(Path::new("C:\\"), &mut scratch).unwrap().is_dir);

        names.sort();
        assert_eq!(
            names,
            vec![("alpha.txt".to_owned(), false), ("sub".to_owned(), true)]
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
