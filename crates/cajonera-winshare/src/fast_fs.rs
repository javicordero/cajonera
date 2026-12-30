//! Safe wrappers over high-throughput Win32 filesystem APIs.
//!
//! Isolates the FFI calls (`FindFirstFileExW`, `CopyFile2`, `DeleteFileW`,
//! `RemoveDirectoryW`, `MoveFileExW`, `SetFileAttributesW`, `SetFileTime`) so
//! `cajonera-core` keeps `#![forbid(unsafe_code)]`.

use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES,
    ERROR_PATH_NOT_FOUND, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
};
use windows::Win32::Storage::FileSystem::{
    COPY_FILE_FAIL_IF_EXISTS, COPY_FILE_NO_BUFFERING, COPY_FILE_REQUEST_COMPRESSED_TRAFFIC,
    COPYFILE_FLAGS, COPYFILE2_EXTENDED_PARAMETERS, COPYFILE2_MESSAGE, COPYFILE2_MESSAGE_ACTION,
    COPYFILE2_PROGRESS_CANCEL, COPYFILE2_PROGRESS_CONTINUE, CopyFile2, CreateDirectoryW,
    CreateFileW, DeleteFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN,
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic,
    FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, MOVE_FILE_FLAGS, MoveFileExW,
    OPEN_EXISTING, RemoveDirectoryW, SetFileAttributesW, SetFileTime, WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

/// Size threshold above which `COPY_FILE_NO_BUFFERING` is requested.
const NO_BUFFERING_MIN: u64 = 16 * 1024 * 1024;
/// Size threshold above which a progress/cancel callback is wired into `CopyFile2`.
const BIG_FILE_MIN: u64 = 4 * 1024 * 1024;

/// Convert a path to a null-terminated UTF-16 `\\?\` extended path when absolute.
pub fn to_wide(path: &Path) -> Vec<u16> {
    let raw: Vec<u16> = path.as_os_str().encode_wide().collect();
    if raw.starts_with(&[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16])
        || raw.starts_with(&[b'\\' as u16, b'\\' as u16, b'.' as u16, b'\\' as u16])
    {
        let mut out = raw;
        out.push(0);
        return out;
    }
    if raw.len() >= 2 && raw[0] == b'\\' as u16 && raw[1] == b'\\' as u16 {
        let prefix: [u16; 8] = [
            b'\\' as u16,
            b'\\' as u16,
            b'?' as u16,
            b'\\' as u16,
            b'U' as u16,
            b'N' as u16,
            b'C' as u16,
            b'\\' as u16,
        ];
        let mut out = Vec::with_capacity(prefix.len() + raw.len());
        out.extend_from_slice(&prefix);
        for &ch in &raw[2..] {
            out.push(if ch == b'/' as u16 { b'\\' as u16 } else { ch });
        }
        out.push(0);
        return out;
    }
    if raw.len() >= 3
        && (raw[0] as u8).is_ascii_alphabetic()
        && raw[1] == b':' as u16
        && (raw[2] == b'\\' as u16 || raw[2] == b'/' as u16)
    {
        let prefix: [u16; 4] = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
        let mut out = Vec::with_capacity(prefix.len() + raw.len() + 1);
        out.extend_from_slice(&prefix);
        for &ch in &raw {
            out.push(if ch == b'/' as u16 { b'\\' as u16 } else { ch });
        }
        out.push(0);
        return out;
    }
    let mut out = raw;
    out.push(0);
    out
}

fn to_wide_wildcard(dir: &Path) -> Vec<u16> {
    let mut w = to_wide(dir);
    if w.last() == Some(&0) {
        w.pop();
    }
    if w.last() != Some(&(b'\\' as u16)) {
        w.push(b'\\' as u16);
    }
    w.push(b'*' as u16);
    w.push(0);
    w
}

struct FindHandle(HANDLE);

impl Drop for FindHandle {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE && !self.0.is_invalid() {
            // SAFETY: handle was returned by FindFirstFileExW and is owned by FindHandle.
            unsafe {
                let _ = FindClose(self.0);
            }
        }
    }
}

/// One directory entry read directly from `WIN32_FIND_DATAW`.
pub struct RawDirEntry {
    pub name: OsString,
    pub attrs: u32,
    pub reparse_tag: u32,
    pub size: u64,
    /// Windows FILETIME as 100-ns ticks since 1601-01-01 UTC.
    pub mtime_100ns: u64,
}

impl RawDirEntry {
    #[inline]
    pub fn is_dir(&self) -> bool {
        (self.attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0
    }

    #[inline]
    pub fn is_reparse(&self) -> bool {
        (self.attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0
    }

    #[inline]
    pub fn is_readonly(&self) -> bool {
        (self.attrs & FILE_ATTRIBUTE_READONLY.0) != 0
    }

    #[inline]
    pub fn is_hidden(&self) -> bool {
        (self.attrs & FILE_ATTRIBUTE_HIDDEN.0) != 0
    }
}

/// Enumerate direct children of `dir` using `NtQueryDirectoryFile` with a 256 KiB buffer
/// (`FileFullDirectoryInformation`), falling back to `FindFirstFileExW` if needed.
pub fn read_dir(dir: &Path) -> io::Result<Vec<RawDirEntry>> {
    match read_dir_nt(dir) {
        Ok(entries) => Ok(entries),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
            ) =>
        {
            Err(err)
        }
        Err(_) => read_dir_find_first(dir),
    }
}

#[repr(C)]
struct IoStatusBlock {
    status: i32,
    information: usize,
}

#[repr(C)]
struct FileFullDirInformation {
    next_entry_offset: u32,
    file_index: u32,
    creation_time: i64,
    last_access_time: i64,
    last_write_time: i64,
    change_time: i64,
    end_of_file: i64,
    allocation_size: i64,
    file_attributes: u32,
    file_name_length: u32,
    ea_size: u32,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryDirectoryFile(
        file_handle: *mut c_void,
        event: *mut c_void,
        apc_routine: *const c_void,
        apc_context: *const c_void,
        io_status_block: *mut IoStatusBlock,
        file_information: *mut c_void,
        length: u32,
        file_information_class: u32,
        return_single_entry: u8,
        file_name: *const c_void,
        restart_scan: u8,
    ) -> i32;
}

fn read_dir_nt(dir: &Path) -> io::Result<Vec<RawDirEntry>> {
    const FILE_LIST_DIRECTORY: u32 = 0x0001;
    const FILE_FULL_DIRECTORY_INFORMATION: u32 = 2;
    const STATUS_NO_MORE_FILES: i32 = 0x8000_0006u32 as i32;
    const STATUS_NO_SUCH_FILE: i32 = 0xC000_000Fu32 as i32;
    const FILE_NAME_OFFSET: usize = 68;
    const BUF_LEN: usize = 256 * 1024;

    let wide = to_wide(dir);
    // SAFETY: `wide` is NUL-terminated UTF-16.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(FILE_FLAG_BACKUP_SEMANTICS.0),
            None,
        )
    }
    .map_err(|_| io::Error::last_os_error())?;

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            // SAFETY: handle returned by CreateFileW.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
    let _guard = HandleGuard(handle);

    // 8-byte aligned 256 KiB buffer for NtQueryDirectoryFile.
    let mut buf: Vec<u64> = vec![0u64; BUF_LEN / 8];
    let buf_bytes = buf.len() * 8;
    let mut out = Vec::new();
    let mut restart: u8 = 1;

    loop {
        let mut iosb = IoStatusBlock {
            status: 0,
            information: 0,
        };
        // SAFETY: `handle` is an open directory handle, `buf` is 8-byte aligned and valid for `buf_bytes`.
        let status = unsafe {
            NtQueryDirectoryFile(
                handle.0,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                &mut iosb,
                buf.as_mut_ptr() as *mut c_void,
                buf_bytes as u32,
                FILE_FULL_DIRECTORY_INFORMATION,
                0,
                std::ptr::null(),
                restart,
            )
        };
        restart = 0;

        if status == STATUS_NO_MORE_FILES || status == STATUS_NO_SUCH_FILE {
            break;
        }
        if status < 0 {
            return Err(io::Error::other(format!(
                "NtQueryDirectoryFile failed: 0x{:08x}",
                status as u32
            )));
        }
        let filled = iosb.information.min(buf_bytes);
        if filled < FILE_NAME_OFFSET {
            break;
        }

        let base = buf.as_ptr() as *const u8;
        let mut offset = 0usize;
        loop {
            if offset + FILE_NAME_OFFSET > filled {
                break;
            }
            // SAFETY: `offset` is 8-byte aligned by Windows and within `filled`.
            let info = unsafe { &*(base.add(offset) as *const FileFullDirInformation) };
            let name_bytes = info.file_name_length as usize;
            let name_units = name_bytes / 2;
            if offset + FILE_NAME_OFFSET + name_units * 2 <= filled {
                // SAFETY: `FileName` is UTF-16LE starting at offset 68 (2-byte aligned).
                let slice = unsafe {
                    std::slice::from_raw_parts(
                        base.add(offset + FILE_NAME_OFFSET) as *const u16,
                        name_units,
                    )
                };
                let is_dot = slice == [b'.' as u16] || slice == [b'.' as u16, b'.' as u16];
                if !is_dot {
                    let attrs = info.file_attributes;
                    let reparse_tag = if (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
                        info.ea_size
                    } else {
                        0
                    };
                    out.push(RawDirEntry {
                        name: OsString::from_wide(slice),
                        attrs,
                        reparse_tag,
                        size: info.end_of_file.max(0) as u64,
                        mtime_100ns: info.last_write_time.max(0) as u64,
                    });
                }
            }
            if info.next_entry_offset == 0 {
                break;
            }
            offset = offset.saturating_add(info.next_entry_offset as usize);
        }
    }

    Ok(out)
}

/// Fallback enumeration using `FindFirstFileExW` with `FIND_FIRST_EX_LARGE_FETCH`.
fn read_dir_find_first(dir: &Path) -> io::Result<Vec<RawDirEntry>> {
    let pattern = to_wide_wildcard(dir);
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: `pattern` is NUL-terminated UTF-16 and `data` is a valid out-buffer.
    let handle = unsafe {
        FindFirstFileExW(
            PCWSTR(pattern.as_ptr()),
            FindExInfoBasic,
            &mut data as *mut _ as *mut c_void,
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    let handle = match handle {
        Ok(h) if h != INVALID_HANDLE_VALUE => FindHandle(h),
        Ok(_) => return Err(io::Error::last_os_error()),
        Err(err) => {
            let code = err.code().0 as u32 & 0xFFFF;
            if code == ERROR_FILE_NOT_FOUND.0 || code == ERROR_NO_MORE_FILES.0 {
                return Ok(Vec::new());
            }
            return Err(io::Error::from_raw_os_error(code as i32));
        }
    };

    let mut out = Vec::new();
    loop {
        let len = data
            .cFileName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(data.cFileName.len());
        let slice = &data.cFileName[..len];
        let is_dot = slice == [b'.' as u16] || slice == [b'.' as u16, b'.' as u16];
        if !is_dot {
            let size = ((data.nFileSizeHigh as u64) << 32) | (data.nFileSizeLow as u64);
            let mtime_100ns = ((data.ftLastWriteTime.dwHighDateTime as u64) << 32)
                | (data.ftLastWriteTime.dwLowDateTime as u64);
            let reparse_tag = if (data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
                data.dwReserved0
            } else {
                0
            };
            out.push(RawDirEntry {
                name: OsString::from_wide(slice),
                attrs: data.dwFileAttributes,
                reparse_tag,
                size,
                mtime_100ns,
            });
        }
        // SAFETY: `handle.0` is a valid search handle and `data` is valid for writes.
        if unsafe { FindNextFileW(handle.0, &mut data) }.is_err() {
            let err = io::Error::last_os_error();
            let raw = err.raw_os_error().unwrap_or(0) as u32;
            if raw == ERROR_NO_MORE_FILES.0 {
                break;
            }
            return Err(err);
        }
    }
    Ok(out)
}

/// Create one directory using `CreateDirectoryW` with extended `\\?\` path support.
pub fn create_dir(path: &Path) -> io::Result<()> {
    let wide = to_wide(path);
    // SAFETY: `wide` is NUL-terminated UTF-16.
    unsafe { CreateDirectoryW(PCWSTR(wide.as_ptr()), None) }.map_err(|_| io::Error::last_os_error())
}

/// Copy one file with `CopyFile2` (`COPY_FILE_FAIL_IF_EXISTS`), supporting cancellation
/// via `cancel`, `COPY_FILE_NO_BUFFERING` for large files, and SMB compression on shares.
pub fn copy_file2(
    source: &Path,
    target: &Path,
    size: u64,
    dst_is_network: bool,
    cancel: &AtomicBool,
) -> io::Result<()> {
    let src_w = to_wide(source);
    let dst_w = to_wide(target);

    let mut flags = COPY_FILE_FAIL_IF_EXISTS;
    if size >= NO_BUFFERING_MIN {
        flags |= COPY_FILE_NO_BUFFERING;
    }
    if dst_is_network && !is_already_compressed(source) {
        flags |= COPY_FILE_REQUEST_COMPRESSED_TRAFFIC;
    }

    unsafe extern "system" fn progress_cb(
        _message: *const COPYFILE2_MESSAGE,
        context: *const c_void,
    ) -> COPYFILE2_MESSAGE_ACTION {
        if !context.is_null() {
            // SAFETY: `context` points to the caller's `AtomicBool` for the duration of CopyFile2.
            let cancel = unsafe { &*(context as *const AtomicBool) };
            if cancel.load(Ordering::Relaxed) {
                return COPYFILE2_PROGRESS_CANCEL;
            }
        }
        COPYFILE2_PROGRESS_CONTINUE
    }

    let run_copy = |copy_flags: COPYFILE_FLAGS| -> Result<(), windows::core::Error> {
        let params = COPYFILE2_EXTENDED_PARAMETERS {
            dwSize: std::mem::size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
            dwCopyFlags: copy_flags,
            pfCancel: std::ptr::null_mut(),
            pProgressRoutine: if size >= BIG_FILE_MIN {
                Some(progress_cb)
            } else {
                None
            },
            pvCallbackContext: cancel as *const AtomicBool as *mut c_void,
        };
        // SAFETY: `src_w` and `dst_w` are NUL-terminated UTF-16; `params` and `cancel` live for the call.
        unsafe {
            CopyFile2(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                Some(&params),
            )
        }
    };

    let optional = COPY_FILE_NO_BUFFERING | COPY_FILE_REQUEST_COMPRESSED_TRAFFIC;
    match run_copy(flags) {
        Ok(()) => Ok(()),
        Err(_) if (flags & optional) != COPYFILE_FLAGS(0) => {
            run_copy(COPY_FILE_FAIL_IF_EXISTS).map_err(win_err_to_io)
        }
        Err(err) => Err(win_err_to_io(err)),
    }
}

/// Delete a file (clearing `FILE_ATTRIBUTE_READONLY` first if `readonly` is set).
pub fn delete_file(path: &Path, readonly: bool) -> io::Result<()> {
    let wide = to_wide(path);
    if readonly {
        // SAFETY: `wide` is NUL-terminated UTF-16.
        unsafe {
            let _ = SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_NORMAL);
        }
    }
    // SAFETY: `wide` is NUL-terminated UTF-16.
    match unsafe { DeleteFileW(PCWSTR(wide.as_ptr())) } {
        Ok(()) => Ok(()),
        Err(_) => {
            let err = io::Error::last_os_error();
            let raw = err.raw_os_error().unwrap_or(0) as u32;
            if raw == ERROR_FILE_NOT_FOUND.0 || raw == ERROR_PATH_NOT_FOUND.0 {
                return Ok(());
            }
            if !readonly && raw == ERROR_ACCESS_DENIED.0 {
                // Retry once after clearing readonly in case the attribute changed.
                unsafe {
                    let _ = SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_NORMAL);
                    if DeleteFileW(PCWSTR(wide.as_ptr())).is_ok() {
                        return Ok(());
                    }
                }
            }
            Err(err)
        }
    }
}

/// Remove an empty directory or directory reparse point (junction/symlink).
pub fn remove_dir(path: &Path, readonly: bool) -> io::Result<()> {
    let wide = to_wide(path);
    if readonly {
        // SAFETY: `wide` is NUL-terminated UTF-16.
        unsafe {
            let _ = SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_NORMAL);
        }
    }
    // SAFETY: `wide` is NUL-terminated UTF-16.
    match unsafe { RemoveDirectoryW(PCWSTR(wide.as_ptr())) } {
        Ok(()) => Ok(()),
        Err(_) => {
            let err = io::Error::last_os_error();
            let raw = err.raw_os_error().unwrap_or(0) as u32;
            if raw == ERROR_FILE_NOT_FOUND.0 || raw == ERROR_PATH_NOT_FOUND.0 {
                return Ok(());
            }
            if !readonly && raw == ERROR_ACCESS_DENIED.0 {
                unsafe {
                    let _ = SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_NORMAL);
                    if RemoveDirectoryW(PCWSTR(wide.as_ptr())).is_ok() {
                        return Ok(());
                    }
                }
            }
            Err(err)
        }
    }
}

/// Same-volume rename using `MoveFileExW` with flags=0 (fails if target exists, never copies).
pub fn move_file_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    let src_w = to_wide(source);
    let dst_w = to_wide(target);
    // SAFETY: both buffers are NUL-terminated UTF-16.
    unsafe {
        MoveFileExW(
            PCWSTR(src_w.as_ptr()),
            PCWSTR(dst_w.as_ptr()),
            MOVE_FILE_FLAGS(0),
        )
    }
    .map_err(|_| io::Error::last_os_error())
}

/// Restore a directory's modified timestamp from a Windows 100-ns FILETIME value.
pub fn set_dir_mtime(path: &Path, mtime_100ns: u64) {
    let wide = to_wide(path);
    let mtime = FILETIME {
        dwLowDateTime: mtime_100ns as u32,
        dwHighDateTime: (mtime_100ns >> 32) as u32,
    };
    // SAFETY: `wide` is NUL-terminated UTF-16.
    let Ok(handle) = (unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_WRITE_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(FILE_FLAG_BACKUP_SEMANTICS.0),
            None,
        )
    }) else {
        return;
    };
    // SAFETY: `handle` was just opened by CreateFileW.
    unsafe {
        let _ = SetFileTime(handle, None, None, Some(&mtime));
        let _ = CloseHandle(handle);
    }
}

fn win_err_to_io(err: windows::core::Error) -> io::Error {
    let raw = err.code().0 as u32;
    let code = if (raw & 0xFFFF_0000) == 0x8007_0000 {
        (raw & 0xFFFF) as i32
    } else {
        raw as i32
    };
    if code as u32 == ERROR_ACCESS_DENIED.0 {
        io::Error::new(io::ErrorKind::PermissionDenied, err)
    } else if code as u32 == ERROR_FILE_NOT_FOUND.0 || code as u32 == ERROR_PATH_NOT_FOUND.0 {
        io::Error::new(io::ErrorKind::NotFound, err)
    } else {
        io::Error::from_raw_os_error(code)
    }
}

fn is_already_compressed(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(OsStr::to_str) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "zip"
            | "gz"
            | "zst"
            | "xz"
            | "7z"
            | "rar"
            | "jpg"
            | "jpeg"
            | "png"
            | "webp"
            | "avif"
            | "heic"
            | "mp4"
            | "mkv"
            | "mov"
            | "mp3"
            | "aac"
            | "ogg"
            | "opus"
            | "flac"
            | "pdf"
    )
}
