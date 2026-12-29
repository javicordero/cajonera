//! High-throughput Win32 directory enumeration via `FindFirstFileExW`.
//!
//! Uses `FindExInfoBasic` (skips 8.3 short-name generation) and
//! `FIND_FIRST_EX_LARGE_FETCH` (64 KiB kernel buffer per syscall), reusing
//! caller-owned UTF-16 and UTF-8 scratch buffers so each scanned entry performs
//! zero heap allocations.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_REPARSE_POINT,
    FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW,
    FindNextFileW, WIN32_FIND_DATAW,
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
pub fn read_dir_fast(
    dir: &Path,
    scratch: &mut ScanScratch,
    mut on_entry: impl FnMut(&str, FastEntry) -> bool,
) -> io::Result<()> {
    build_search_pattern(dir, &mut scratch.wide_pattern);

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
    .map_err(io::Error::from)?;

    let _guard = FindGuard(handle);

    loop {
        let raw = &data.cFileName;
        let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
        let slice = &raw[..len];

        // Skip "." and ".." without UTF-8 decoding.
        let is_dots = (len == 1 && slice[0] == b'.' as u16)
            || (len == 2 && slice[0] == b'.' as u16 && slice[1] == b'.' as u16);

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

    Ok(())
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
        read_dir_fast(&base, &mut scratch, |name, entry| {
            names.push((name.to_owned(), entry.is_dir));
            true
        })
        .unwrap();

        names.sort();
        assert_eq!(
            names,
            vec![("alpha.txt".to_owned(), false), ("sub".to_owned(), true)]
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
