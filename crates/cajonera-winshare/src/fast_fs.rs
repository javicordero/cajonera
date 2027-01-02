//! Safe wrappers over high-throughput Win32 filesystem APIs.
//!
//! Isolates the FFI calls (`FindFirstFileExW`, `CopyFile2`, `DeleteFileW`,
//! `RemoveDirectoryW`, `MoveFileExW`, `SetFileAttributesW`, `SetFileTime`) so
//! `cajonera-core` keeps `#![forbid(unsafe_code)]`.

use std::collections::VecDeque;
use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

use windows::Win32::Foundation::{
    CloseHandle, E_INVALIDARG, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_FILES,
    ERROR_PATH_NOT_FOUND, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
};
use windows::Win32::Storage::FileSystem::{
    COPY_FILE_FAIL_IF_EXISTS, COPY_FILE_NO_BUFFERING, COPY_FILE_REQUEST_COMPRESSED_TRAFFIC,
    COPYFILE_FLAGS, COPYFILE2_CALLBACK_CHUNK_FINISHED, COPYFILE2_EXTENDED_PARAMETERS,
    COPYFILE2_EXTENDED_PARAMETERS_V2, COPYFILE2_MESSAGE, COPYFILE2_MESSAGE_ACTION,
    COPYFILE2_PROGRESS_CANCEL, COPYFILE2_PROGRESS_CONTINUE, CopyFile2, CreateDirectoryW,
    CreateFileW, DeleteFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN,
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA, FIND_FIRST_EX_LARGE_FETCH, FindClose,
    FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, FlushFileBuffers,
    GetFileAttributesW, INVALID_FILE_ATTRIBUTES, MOVE_FILE_FLAGS, MOVEFILE_WRITE_THROUGH,
    MoveFileExW, OPEN_EXISTING, RemoveDirectoryW, SetFileAttributesW, SetFileTime,
    WIN32_FIND_DATAW,
};
use windows::core::PCWSTR;

/// Size threshold above which `COPY_FILE_NO_BUFFERING` is requested.
const NO_BUFFERING_MIN: u64 = 8 * 1024 * 1024;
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
    /// Windows creation FILETIME as 100-ns ticks since 1601-01-01 UTC.
    pub ctime_100ns: u64,
    /// Windows last-access FILETIME as 100-ns ticks since 1601-01-01 UTC.
    pub atime_100ns: u64,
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

const FILE_LIST_DIRECTORY: u32 = 0x0001;
const FILE_FULL_DIRECTORY_INFORMATION: u32 = 2;
const STATUS_NO_MORE_FILES: i32 = 0x8000_0006u32 as i32;
const STATUS_NO_SUCH_FILE: i32 = 0xC000_000Fu32 as i32;
const FILE_NAME_OFFSET: usize = 68;

struct CloseOnDrop(HANDLE);
impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        // SAFETY: handle returned by CreateFileW.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn read_dir_nt(dir: &Path) -> io::Result<Vec<RawDirEntry>> {
    const BUF_LEN: usize = 1024 * 1024;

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

    let _guard = CloseOnDrop(handle);

    // 8-byte aligned 512 KiB buffer for NtQueryDirectoryFile.
    let mut buf: Vec<u64> = vec![0u64; BUF_LEN / 8];
    let buf_bytes = buf.len() * 8;
    let mut out = Vec::with_capacity(128);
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
                if let Some(trimmed) = trim_nt_name(slice) {
                    let attrs = info.file_attributes;
                    let reparse_tag = if (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
                        info.ea_size
                    } else {
                        0
                    };
                    out.push(RawDirEntry {
                        name: OsString::from_wide(trimmed),
                        attrs,
                        reparse_tag,
                        size: info.end_of_file.max(0) as u64,
                        mtime_100ns: info.last_write_time.max(0) as u64,
                        ctime_100ns: info.creation_time.max(0) as u64,
                        atime_100ns: info.last_access_time.max(0) as u64,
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
            let ctime_100ns = ((data.ftCreationTime.dwHighDateTime as u64) << 32)
                | (data.ftCreationTime.dwLowDateTime as u64);
            let atime_100ns = ((data.ftLastAccessTime.dwHighDateTime as u64) << 32)
                | (data.ftLastAccessTime.dwLowDateTime as u64);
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
                ctime_100ns,
                atime_100ns,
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

/// Files and bytes copied so far, to read from another thread.
#[derive(Default)]
pub struct Copied {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
}

/// One `CopyFile2` call under way: whether to stop it and where to add up its bytes.
struct Watch<'a> {
    cancel: &'a AtomicBool,
    copied: &'a AtomicU64,
    /// Bytes of this file already in `copied`.
    counted: AtomicU64,
    size: u64,
}

impl<'a> Watch<'a> {
    fn new(cancel: &'a AtomicBool, copied: &'a AtomicU64, size: u64) -> Self {
        Self {
            cancel,
            copied,
            counted: AtomicU64::new(0),
            size,
        }
    }

    fn context(&self) -> *mut c_void {
        std::ptr::from_ref(self).cast_mut().cast()
    }

    /// `bytes` of the file are in place. Alternate streams never count beyond its size.
    fn reached(&self, bytes: u64) {
        let bytes = bytes.min(self.size);
        let before = self.counted.fetch_max(bytes, Ordering::Relaxed);
        self.copied
            .fetch_add(bytes.saturating_sub(before), Ordering::Relaxed);
    }

    /// Settle the count with how the attempt ended: a failed one left nothing behind.
    fn ended<T, E>(&self, result: Result<T, E>) -> Result<T, E> {
        if result.is_ok() {
            self.reached(self.size);
        } else {
            let counted = self.counted.swap(0, Ordering::Relaxed);
            self.copied.fetch_sub(counted, Ordering::Relaxed);
        }
        result
    }
}

unsafe extern "system" fn watch_copy(
    message: *const COPYFILE2_MESSAGE,
    context: *const c_void,
) -> COPYFILE2_MESSAGE_ACTION {
    if !context.is_null() {
        // SAFETY: `context` points to the caller's `Watch` for the duration of CopyFile2.
        let watch = unsafe { &*(context as *const Watch<'_>) };
        if watch.cancel.load(Ordering::Relaxed) {
            return COPYFILE2_PROGRESS_CANCEL;
        }
        // SAFETY: CopyFile2 passes a valid message, and its type says which part of the
        // union is set.
        if let Some(message) = unsafe { message.as_ref() }
            && message.Type == COPYFILE2_CALLBACK_CHUNK_FINISHED
        {
            watch.reached(unsafe { message.Info.ChunkFinished.uliTotalBytesTransferred });
        }
    }
    COPYFILE2_PROGRESS_CONTINUE
}

/// Copy one file with `CopyFile2` (`COPY_FILE_FAIL_IF_EXISTS`), supporting cancellation
/// via `cancel`, `COPY_FILE_NO_BUFFERING` for large files, and SMB compression on shares.
/// `copied` grows with the bytes in place, so another thread can report them.
pub fn copy_file2(
    source: &Path,
    target: &Path,
    size: u64,
    dst_is_network: bool,
    cancel: &AtomicBool,
    copied: &AtomicU64,
) -> io::Result<()> {
    let watch = Watch::new(cancel, copied, size);
    let src_w = to_wide(source);
    let dst_w = to_wide(target);

    let mut flags = COPY_FILE_FAIL_IF_EXISTS;
    if size >= NO_BUFFERING_MIN {
        flags |= COPY_FILE_NO_BUFFERING;
    }
    if dst_is_network && !is_already_compressed(source) {
        flags |= COPY_FILE_REQUEST_COMPRESSED_TRAFFIC;
    }

    let run_copy = |copy_flags: COPYFILE_FLAGS| -> Result<(), windows::core::Error> {
        let params = COPYFILE2_EXTENDED_PARAMETERS {
            dwSize: std::mem::size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
            dwCopyFlags: copy_flags,
            pfCancel: std::ptr::null_mut(),
            pProgressRoutine: if size >= BIG_FILE_MIN {
                Some(watch_copy)
            } else {
                None
            },
            pvCallbackContext: watch.context(),
        };
        // SAFETY: `src_w` and `dst_w` are NUL-terminated UTF-16; `params` and `watch` live for the call.
        let result = unsafe {
            CopyFile2(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                Some(&params),
            )
        };
        watch.ended(result)
    };

    let optional = COPY_FILE_NO_BUFFERING | COPY_FILE_REQUEST_COMPRESSED_TRAFFIC;
    match run_copy(flags).map_err(win_err_to_io) {
        // Without the device a second try would only hide the reason of the first.
        Err(err) if (flags & optional) != COPYFILE_FLAGS(0) && !device_gone(&err) => {
            run_copy(COPY_FILE_FAIL_IF_EXISTS).map_err(win_err_to_io)
        }
        result => result,
    }
}

/// Whether an error can only mean that the disk or the share went away. A missing path is
/// not here: it is also what a deleted file answers.
pub fn device_gone(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(
            15 // ERROR_INVALID_DRIVE
            | 21 // ERROR_NOT_READY
            | 51 // ERROR_REM_NOT_LIST
            | 53 // ERROR_BAD_NETPATH
            | 55 // ERROR_DEV_NOT_EXIST
            | 59 // ERROR_UNEXP_NET_ERR
            | 64 // ERROR_NETNAME_DELETED
            | 67 // ERROR_BAD_NET_NAME
            | 121 // ERROR_SEM_TIMEOUT
            | 433 // ERROR_NO_SUCH_DEVICE
            | 1006 // ERROR_FILE_INVALID: the volume was replaced under an open file
            | 1110 // ERROR_MEDIA_CHANGED
            | 1112 // ERROR_NO_MEDIA_IN_DRIVE
            | 1167 // ERROR_DEVICE_NOT_CONNECTED
            | 1203 // ERROR_NO_NET_OR_BAD_PATH
            | 1222 // ERROR_NO_NETWORK
            | 1225 // ERROR_CONNECTION_REFUSED
            | 1231 // ERROR_NETWORK_UNREACHABLE
            | 1232 // ERROR_HOST_UNREACHABLE
            | 1236 // ERROR_CONNECTION_ABORTED
            | 1617 // ERROR_DEVICE_REMOVED
            | 2250 // ERROR_NOT_CONNECTED
        )
    )
}

/// The same, with the errors that a damaged disk answers too. They stop a parallel copy, so
/// its caller can tell one from the other.
fn may_be_gone(error: &io::Error) -> bool {
    // ERROR_GEN_FAILURE, ERROR_IO_DEVICE.
    device_gone(error) || matches!(error.raw_os_error(), Some(31 | 1117))
}

/// How a finished copy takes its final name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Publish {
    /// Write under the final name from the start: only for a volume that cannot go away.
    Direct,
    /// Write under a temporary name and rename the complete file.
    Rename,
    /// The same, with the contents on the device before the rename, so a final name always
    /// means a whole file even when the device is unplugged.
    Durable,
}

/// Give a complete temporary file its final name, never replacing an existing one.
pub fn publish_file(temp: &Path, target: &Path, how: Publish) -> io::Result<()> {
    publish_wide_nul(&to_wide(temp), &to_wide(target), how)
}

fn publish_wide_nul(temp: &[u16], target: &[u16], how: Publish) -> io::Result<()> {
    if how == Publish::Durable {
        flush_wide_nul(temp)?;
    }
    let flags = if how == Publish::Durable {
        MOVEFILE_WRITE_THROUGH
    } else {
        MOVE_FILE_FLAGS(0)
    };
    // SAFETY: both names are NUL-terminated UTF-16.
    unsafe { MoveFileExW(PCWSTR(temp.as_ptr()), PCWSTR(target.as_ptr()), flags) }
        .map_err(win_err_to_io)
}

/// Rename an entry of the same volume and return once the change is on the disk.
pub fn move_durable(source: &Path, target: &Path) -> io::Result<()> {
    let (source, target) = (to_wide(source), to_wide(target));
    // SAFETY: both names are NUL-terminated UTF-16.
    unsafe {
        MoveFileExW(
            PCWSTR(source.as_ptr()),
            PCWSTR(target.as_ptr()),
            MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(win_err_to_io)
}

/// Write what the system still holds of a file to its device. A read-only file only lets
/// itself be flushed without that attribute, so it is taken off meanwhile.
fn flush_wide_nul(path: &[u16]) -> io::Result<()> {
    // SAFETY: `path` is NUL-terminated UTF-16.
    let attributes = unsafe { GetFileAttributesW(PCWSTR(path.as_ptr())) };
    let readonly =
        attributes != INVALID_FILE_ATTRIBUTES && attributes & FILE_ATTRIBUTE_READONLY.0 != 0;
    if readonly {
        // SAFETY: as above.
        unsafe { SetFileAttributesW(PCWSTR(path.as_ptr()), FILE_ATTRIBUTE_NORMAL) }
            .map_err(win_err_to_io)?;
    }
    // SAFETY: as above; the handle is closed before leaving.
    let flushed = unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            FILE_WRITE_DATA.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
        .and_then(|handle| {
            let flushed = FlushFileBuffers(handle);
            let _ = CloseHandle(handle);
            flushed
        })
    };
    if readonly {
        // SAFETY: as above.
        unsafe { SetFileAttributesW(PCWSTR(path.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(attributes)) }
            .map_err(win_err_to_io)?;
    }
    flushed.map_err(win_err_to_io)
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

/// Convert a directory path into a UTF-16 `\\?\` prefix ending with `\` (no trailing NUL).
fn dir_wide_prefix(dir: &Path) -> Vec<u16> {
    let mut w = to_wide(dir);
    if w.last() == Some(&0) {
        w.pop();
    }
    if w.last() != Some(&(b'\\' as u16)) {
        w.push(b'\\' as u16);
    }
    w
}

/// Convert a `\\?\` UTF-16 prefix (ending in `\`) into a NUL-terminated directory path
/// (removing the trailing `\` unless it is a drive root like `\\?\C:\`).
fn prefix_to_dir_wide_nul(prefix: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(prefix.len() + 1);
    if prefix.len() > 7 && prefix.last() == Some(&(b'\\' as u16)) {
        out.extend_from_slice(&prefix[..prefix.len() - 1]);
    } else {
        out.extend_from_slice(prefix);
    }
    out.push(0);
    out
}

/// Build a child UTF-16 NUL-terminated path into `scratch` from `prefix` (ending in `\`) + `name`.
#[inline]
fn build_child_wide_nul(prefix: &[u16], name: &[u16], scratch: &mut Vec<u16>) {
    scratch.clear();
    scratch.reserve(prefix.len() + name.len() + 1);
    scratch.extend_from_slice(prefix);
    scratch.extend_from_slice(name);
    scratch.push(0);
}

/// Build a child directory UTF-16 prefix (ending in `\`, no trailing NUL).
#[inline]
fn build_child_prefix(prefix: &[u16], name: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(prefix.len() + name.len() + 1);
    out.extend_from_slice(prefix);
    out.extend_from_slice(name);
    out.push(b'\\' as u16);
    out
}

/// Convert a NUL-terminated UTF-16 `\\?\` path back into a `PathBuf` (only used on error paths).
fn wide_nul_to_pathbuf(wide: &[u16]) -> PathBuf {
    let slice = match wide.last() {
        Some(&0) => &wide[..wide.len() - 1],
        _ => wide,
    };
    let trimmed = if slice.starts_with(&[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16]) {
        &slice[4..]
    } else {
        slice
    };
    PathBuf::from(OsString::from_wide(trimmed))
}

/// Zero-allocation directory enumeration via `NtQueryDirectoryFile` using a caller-owned buffer.
///
/// Calls `f(name_utf16, attrs, size, mtime_100ns)` for each non-dot entry. Returning `false`
/// from `f` stops enumeration early.
fn for_each_entry_nt(
    dir_wide_nul: &[u16],
    buf: &mut Vec<u64>,
    mut f: impl FnMut(&[u16], u32, u64, u64) -> bool,
) -> io::Result<()> {
    // FILE_LIST_DIRECTORY (0x1) | SYNCHRONIZE (0x0010_0000)
    const DIR_ACCESS: u32 = 0x0010_0001;
    // SAFETY: `dir_wide_nul` is NUL-terminated UTF-16.
    let raw = unsafe {
        CreateFileW(
            PCWSTR(dir_wide_nul.as_ptr()),
            DIR_ACCESS,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(FILE_FLAG_BACKUP_SEMANTICS.0),
            None,
        )
    };
    let handle = match raw {
        Ok(h) if h != INVALID_HANDLE_VALUE => CloseOnDrop(h),
        Ok(_) => return Err(io::Error::last_os_error()),
        Err(e) => return Err(win_err_to_io(e)),
    };

    if buf.is_empty() {
        buf.resize((64 * 1024) / 8, 0u64);
    }
    let buf_bytes = buf.len() * 8;
    let mut restart: u8 = 1;

    loop {
        let mut iosb = IoStatusBlock {
            status: 0,
            information: 0,
        };
        // SAFETY: `handle` is an open directory handle and `buf` is 8-byte aligned.
        let status = unsafe {
            NtQueryDirectoryFile(
                handle.0.0,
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
            let name_units = (info.file_name_length as usize) / 2;
            if offset + FILE_NAME_OFFSET + name_units * 2 <= filled {
                // SAFETY: `FileName` is UTF-16LE starting at offset 68 (2-byte aligned).
                let slice = unsafe {
                    std::slice::from_raw_parts(
                        base.add(offset + FILE_NAME_OFFSET) as *const u16,
                        name_units,
                    )
                };
                if let Some(trimmed) = trim_nt_name(slice) {
                    let keep_going = f(
                        trimmed,
                        info.file_attributes,
                        info.end_of_file.max(0) as u64,
                        info.last_write_time.max(0) as u64,
                    );
                    if !keep_going {
                        return Ok(());
                    }
                }
            }
            if info.next_entry_offset == 0 {
                break;
            }
            offset = offset.saturating_add(info.next_entry_offset as usize);
        }
    }

    Ok(())
}

/// Bounded parallel work-queue helper for directory-tree traversals.
struct DirQueue<T> {
    state: Mutex<(VecDeque<T>, usize)>, // (queue, active_workers)
    cv: Condvar,
}

impl<T> DirQueue<T> {
    fn new(initial: T) -> Self {
        let mut q = VecDeque::with_capacity(256);
        q.push_back(initial);
        Self {
            state: Mutex::new((q, 0)),
            cv: Condvar::new(),
        }
    }

    fn pop(&self, abort: &AtomicBool) -> Option<T> {
        let mut guard = self.state.lock().unwrap();
        loop {
            if abort.load(Ordering::Relaxed) {
                return None;
            }
            if let Some(item) = guard.0.pop_front() {
                guard.1 += 1;
                return Some(item);
            }
            if guard.1 == 0 {
                self.cv.notify_all();
                return None;
            }
            guard = self.cv.wait(guard).unwrap();
        }
    }

    fn finish_and_push(&self, new_items: &mut Vec<T>) {
        let mut guard = self.state.lock().unwrap();
        guard.1 -= 1;
        let pushed = !new_items.is_empty();
        for item in new_items.drain(..) {
            guard.0.push_back(item);
        }
        if pushed || (guard.0.is_empty() && guard.1 == 0) {
            self.cv.notify_all();
        }
    }

    fn abort_all(&self, abort: &AtomicBool) {
        abort.store(true, Ordering::Relaxed);
        let _guard = self.state.lock().unwrap();
        self.cv.notify_all();
    }
}

fn nt_walk_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 8)
}

/// Sum the total byte size of `root` in parallel using zero-allocation `NtQueryDirectoryFile`.
///
/// Returns `None` if any descendant has any attribute bit in `forbidden_attrs` (e.g. reparse
/// point or Cloud Files placeholder) or if any directory cannot be enumerated.
pub fn sum_dir_bytes_nt_checked(root: &Path, forbidden_attrs: u32) -> Option<u64> {
    let queue = DirQueue::new(dir_wide_prefix(root));
    let total_bytes = AtomicU64::new(0);
    let aborted = AtomicBool::new(false);
    let threads = nt_walk_threads();

    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut buf = vec![0u64; (128 * 1024) / 8];
                let mut local_dirs = Vec::with_capacity(32);
                let mut local_bytes: u64 = 0;

                while let Some(prefix) = queue.pop(&aborted) {
                    let dir_nul = prefix_to_dir_wide_nul(&prefix);
                    let mut bad = false;
                    let res = for_each_entry_nt(&dir_nul, &mut buf, |name, attrs, size, _| {
                        if aborted.load(Ordering::Relaxed) {
                            return false;
                        }
                        if (attrs & forbidden_attrs) != 0 {
                            bad = true;
                            return false;
                        }
                        if (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
                            local_dirs.push(build_child_prefix(&prefix, name));
                        } else {
                            local_bytes = local_bytes.saturating_add(size);
                        }
                        true
                    });
                    if bad || res.is_err() {
                        queue.abort_all(&aborted);
                        local_dirs.clear();
                        queue.finish_and_push(&mut local_dirs);
                        break;
                    }
                    queue.finish_and_push(&mut local_dirs);
                }

                if local_bytes > 0 {
                    total_bytes.fetch_add(local_bytes, Ordering::Relaxed);
                }
            });
        }
    });

    if aborted.load(Ordering::Relaxed) {
        None
    } else {
        Some(total_bytes.load(Ordering::Relaxed))
    }
}

/// Count `(entries, bytes)` in `root` in parallel using zero-allocation `NtQueryDirectoryFile`.
///
/// Includes `root` itself in `entries`. Does not recurse into reparse points.
pub fn count_tree_parallel(root: &Path, cancel: &AtomicBool) -> (u64, u64) {
    let queue = DirQueue::new(dir_wide_prefix(root));
    let total_entries = AtomicU64::new(1); // root itself
    let total_bytes = AtomicU64::new(0);
    let threads = nt_walk_threads();

    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut buf = vec![0u64; (128 * 1024) / 8];
                let mut local_dirs = Vec::with_capacity(32);
                let mut local_entries: u64 = 0;
                let mut local_bytes: u64 = 0;

                while let Some(prefix) = queue.pop(cancel) {
                    let dir_nul = prefix_to_dir_wide_nul(&prefix);
                    let _ = for_each_entry_nt(&dir_nul, &mut buf, |name, attrs, size, _| {
                        if cancel.load(Ordering::Relaxed) {
                            return false;
                        }
                        local_entries += 1;
                        let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0;
                        let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0;
                        if is_dir && !is_reparse {
                            local_dirs.push(build_child_prefix(&prefix, name));
                        } else {
                            local_bytes = local_bytes.saturating_add(size);
                        }
                        true
                    });
                    queue.finish_and_push(&mut local_dirs);
                }

                if local_entries > 0 {
                    total_entries.fetch_add(local_entries, Ordering::Relaxed);
                }
                if local_bytes > 0 {
                    total_bytes.fetch_add(local_bytes, Ordering::Relaxed);
                }
            });
        }
    });

    (
        total_entries.load(Ordering::Relaxed),
        total_bytes.load(Ordering::Relaxed),
    )
}

#[inline]
fn delete_file_wide_nul(wide: &[u16], readonly: bool) -> io::Result<()> {
    if readonly {
        // SAFETY: `wide` is NUL-terminated UTF-16.
        unsafe {
            let _ = SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_NORMAL);
        }
    }
    // SAFETY: `wide` is NUL-terminated UTF-16.
    match unsafe { DeleteFileW(PCWSTR(wide.as_ptr())) } {
        Ok(()) => Ok(()),
        Err(err) => {
            if !readonly {
                // Retry once after clearing read-only in case attributes changed.
                unsafe {
                    let _ = SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_NORMAL);
                }
                if unsafe { DeleteFileW(PCWSTR(wide.as_ptr())) }.is_ok() {
                    return Ok(());
                }
            }
            Err(win_err_to_io(err))
        }
    }
}

#[inline]
fn remove_dir_wide_nul(wide: &[u16], readonly: bool) -> io::Result<()> {
    if readonly {
        // SAFETY: `wide` is NUL-terminated UTF-16.
        unsafe {
            let _ = SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_NORMAL);
        }
    }
    // SAFETY: `wide` is NUL-terminated UTF-16.
    match unsafe { RemoveDirectoryW(PCWSTR(wide.as_ptr())) } {
        Ok(()) => Ok(()),
        Err(err) => {
            if !readonly {
                unsafe {
                    let _ = SetFileAttributesW(PCWSTR(wide.as_ptr()), FILE_ATTRIBUTE_NORMAL);
                }
                if unsafe { RemoveDirectoryW(PCWSTR(wide.as_ptr())) }.is_ok() {
                    return Ok(());
                }
            }
            Err(win_err_to_io(err))
        }
    }
}

struct PendingDir {
    wide_nul: Vec<u16>,
    readonly: bool,
    parent: Option<usize>,
    remaining: AtomicUsize,
}

/// Delete a directory tree in parallel in a single pass using `NtQueryDirectoryFile` +
/// per-folder worker ownership (closing the directory handle before deleting its files to
/// avoid NTFS `$I30` enumerator lock contention) and lock-free post-order directory removal.
///
/// Returns `(entries_deleted, bytes_deleted, errors)`.
pub fn delete_tree_parallel(
    root: &Path,
    root_readonly: bool,
    cancel: &AtomicBool,
    deleted: &AtomicU64,
    deleted_bytes: &AtomicU64,
) -> (u64, u64, Vec<(PathBuf, io::Error)>) {
    let root_prefix = dir_wide_prefix(root);
    let queue: DirQueue<(Vec<u16>, bool, Option<usize>)> =
        DirQueue::new((root_prefix, root_readonly, None));
    let pending_dirs: Mutex<Vec<std::sync::Arc<PendingDir>>> = Mutex::new(Vec::new());
    let errors: Mutex<Vec<(PathBuf, io::Error)>> = Mutex::new(Vec::new());

    // Cap at 8 threads: past 8, NTFS journal and real-time antivirus contention slows deletions.
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 8);

    let finish_dir = |parent_opt: Option<usize>,
                      pending_dirs: &Mutex<Vec<std::sync::Arc<PendingDir>>>,
                      deleted: &AtomicU64,
                      errors: &Mutex<Vec<(PathBuf, io::Error)>>| {
        let mut cur = parent_opt;
        while let Some(idx) = cur {
            let node = {
                let guard = pending_dirs.lock().unwrap();
                guard[idx].clone()
            };
            if node.remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
                match remove_dir_wide_nul(&node.wide_nul, node.readonly) {
                    Ok(()) => {
                        deleted.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(e) => {
                        errors
                            .lock()
                            .unwrap()
                            .push((wide_nul_to_pathbuf(&node.wide_nul), e));
                    }
                }
                cur = node.parent;
            } else {
                break;
            }
        }
    };

    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut buf = vec![0u64; (128 * 1024) / 8];
                let mut child_wide = Vec::with_capacity(512);
                let mut name_arena: Vec<u16> = Vec::with_capacity(8192);
                // (name_start, name_len, is_dir_reparse, readonly, size)
                let mut files_to_del: Vec<(usize, usize, bool, bool, u64)> =
                    Vec::with_capacity(128);
                let mut subdirs: Vec<(Vec<u16>, bool)> = Vec::with_capacity(32);
                let mut push_items: Vec<(Vec<u16>, bool, Option<usize>)> = Vec::with_capacity(32);
                let mut local_deleted: u64 = 0;
                let mut local_bytes: u64 = 0;

                while let Some((prefix, readonly, parent_idx)) = queue.pop(cancel) {
                    subdirs.clear();
                    name_arena.clear();
                    files_to_del.clear();

                    let dir_nul = prefix_to_dir_wide_nul(&prefix);
                    // 1. Enumerate directory and immediately close the handle before deleting.
                    let res = for_each_entry_nt(&dir_nul, &mut buf, |name, attrs, size, _| {
                        if cancel.load(Ordering::Relaxed) {
                            return false;
                        }
                        let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0;
                        let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0;
                        let ro = (attrs & FILE_ATTRIBUTE_READONLY.0) != 0;

                        if is_dir && !is_reparse {
                            subdirs.push((build_child_prefix(&prefix, name), ro));
                        } else {
                            let start = name_arena.len();
                            name_arena.extend_from_slice(name);
                            files_to_del.push((start, name.len(), is_dir, ro, size));
                        }
                        true
                    });

                    if let Err(e) = res {
                        errors
                            .lock()
                            .unwrap()
                            .push((wide_nul_to_pathbuf(&dir_nul), e));
                    }

                    // 2. Push subdirectories to other workers right away so they start in parallel!
                    let my_pending_idx = if !subdirs.is_empty() && !cancel.load(Ordering::Relaxed) {
                        let node = std::sync::Arc::new(PendingDir {
                            wide_nul: dir_nul.clone(),
                            readonly,
                            parent: parent_idx,
                            remaining: AtomicUsize::new(subdirs.len() + 1), // +1 for our own file deletions
                        });
                        let my_idx = {
                            let mut guard = pending_dirs.lock().unwrap();
                            let idx = guard.len();
                            guard.push(node);
                            idx
                        };
                        push_items.clear();
                        for (sub_prefix, sub_ro) in subdirs.drain(..) {
                            push_items.push((sub_prefix, sub_ro, Some(my_idx)));
                        }
                        // Push subdirs while keeping ourselves active (we finish after deleting files).
                        {
                            let mut guard = queue.state.lock().unwrap();
                            for item in push_items.drain(..) {
                                guard.0.push_back(item);
                            }
                            queue.cv.notify_all();
                        }
                        Some(my_idx)
                    } else {
                        None
                    };

                    // 3. Delete all files in this directory now that the directory handle is closed.
                    for &(start, len, is_dir, ro, size) in &files_to_del {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let name = &name_arena[start..start + len];
                        build_child_wide_nul(&prefix, name, &mut child_wide);
                        let del_res = if is_dir {
                            remove_dir_wide_nul(&child_wide, ro)
                        } else {
                            delete_file_wide_nul(&child_wide, ro)
                        };
                        match del_res {
                            Ok(()) => {
                                local_deleted += 1;
                                if !is_dir {
                                    local_bytes = local_bytes.saturating_add(size);
                                }
                                // Publish in batches even inside a single large directory.
                                if local_deleted >= 32 {
                                    deleted.fetch_add(
                                        std::mem::take(&mut local_deleted),
                                        Ordering::Relaxed,
                                    );
                                    deleted_bytes.fetch_add(
                                        std::mem::take(&mut local_bytes),
                                        Ordering::Relaxed,
                                    );
                                }
                            }
                            Err(e) => {
                                errors
                                    .lock()
                                    .unwrap()
                                    .push((wide_nul_to_pathbuf(&child_wide), e));
                            }
                        }
                    }

                    if cancel.load(Ordering::Relaxed) {
                        push_items.clear();
                        queue.finish_and_push(&mut push_items);
                        break;
                    }

                    if let Some(my_idx) = my_pending_idx {
                        finish_dir(Some(my_idx), &pending_dirs, deleted, &errors);
                    } else {
                        // Leaf directory: remove immediately while hot in MFT cache.
                        match remove_dir_wide_nul(&dir_nul, readonly) {
                            Ok(()) => local_deleted += 1,
                            Err(e) => {
                                errors
                                    .lock()
                                    .unwrap()
                                    .push((wide_nul_to_pathbuf(&dir_nul), e));
                            }
                        }
                        finish_dir(parent_idx, &pending_dirs, deleted, &errors);
                    }
                    push_items.clear();
                    queue.finish_and_push(&mut push_items);
                }

                if local_deleted > 0 {
                    deleted.fetch_add(local_deleted, Ordering::Relaxed);
                }
                if local_bytes > 0 {
                    deleted_bytes.fetch_add(local_bytes, Ordering::Relaxed);
                }
            });
        }
    });

    (
        deleted.load(Ordering::Relaxed),
        deleted_bytes.load(Ordering::Relaxed),
        errors.into_inner().unwrap(),
    )
}

/// Fast `CopyFile2` directly on pre-built NUL-terminated UTF-16 `\\?\` paths (zero path allocs).
fn copy_file2_wide_nul(
    src_wide: &[u16],
    dst_wide: &[u16],
    size: u64,
    dst_is_network: bool,
    compressed_ext: bool,
    cancel_flag: &AtomicBool,
    copied: &AtomicU64,
) -> io::Result<()> {
    let watch = Watch::new(cancel_flag, copied, size);
    let mut flags = COPY_FILE_FAIL_IF_EXISTS;
    if size >= NO_BUFFERING_MIN {
        flags |= COPY_FILE_NO_BUFFERING;
    }
    if dst_is_network && !compressed_ext {
        flags |= COPY_FILE_REQUEST_COMPRESSED_TRAFFIC;
    }

    const BIG_BLOCK_MIN: u64 = 64 * 1024 * 1024;
    const BIG_BLOCK_SIZE: u32 = 16 * 1024 * 1024;

    let try_copy = |f: COPYFILE_FLAGS| -> windows::core::Result<()> {
        let progress = if size >= BIG_FILE_MIN {
            Some(watch_copy as _)
        } else {
            None
        };
        let ctx = if size >= BIG_FILE_MIN {
            watch.context()
        } else {
            std::ptr::null_mut()
        };
        // On Windows 11+, request 16 MiB IO chunks for large local files (>= 64 MiB),
        // falling back cleanly to V1 on Windows 10 (which returns E_INVALIDARG).
        if !dst_is_network && size >= BIG_BLOCK_MIN {
            let params_v2 = COPYFILE2_EXTENDED_PARAMETERS_V2 {
                dwSize: std::mem::size_of::<COPYFILE2_EXTENDED_PARAMETERS_V2>() as u32,
                dwCopyFlags: f,
                pfCancel: std::ptr::null_mut(),
                pProgressRoutine: progress,
                pvCallbackContext: ctx,
                ioDesiredSize: BIG_BLOCK_SIZE,
                ..Default::default()
            };
            // SAFETY: `src_wide` and `dst_wide` are NUL-terminated UTF-16 and `params_v2` outlives
            // the call. `CopyFile2` inspects `dwSize` to accept `COPYFILE2_EXTENDED_PARAMETERS_V2`.
            let r = unsafe {
                CopyFile2(
                    PCWSTR(src_wide.as_ptr()),
                    PCWSTR(dst_wide.as_ptr()),
                    Some((&raw const params_v2).cast()),
                )
            };
            if !r.as_ref().is_err_and(|e| e.code() == E_INVALIDARG) {
                return watch.ended(r);
            }
        }
        let params = COPYFILE2_EXTENDED_PARAMETERS {
            dwSize: std::mem::size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
            dwCopyFlags: f,
            pfCancel: std::ptr::null_mut(),
            pProgressRoutine: progress,
            pvCallbackContext: ctx,
        };
        // SAFETY: `src_wide` and `dst_wide` are NUL-terminated UTF-16 and `params` is valid.
        let result = unsafe {
            CopyFile2(
                PCWSTR(src_wide.as_ptr()),
                PCWSTR(dst_wide.as_ptr()),
                Some(&params),
            )
        };
        watch.ended(result)
    };

    let optional = COPY_FILE_NO_BUFFERING.0 | COPY_FILE_REQUEST_COMPRESSED_TRAFFIC.0;
    match try_copy(flags).map_err(win_err_to_io) {
        Err(err) if flags.0 & optional != 0 && !device_gone(&err) => {
            try_copy(COPY_FILE_FAIL_IF_EXISTS).map_err(win_err_to_io)
        }
        result => result,
    }
}

/// Outcome of a fast zero-allocation parallel directory copy.
#[derive(Default)]
pub struct FastTreeCopy {
    pub files_done: u64,
    pub bytes_done: u64,
    pub errors: Vec<(PathBuf, io::Error)>,
    /// The error that stopped the copy because a device went away. Nothing after it was
    /// tried; the same call with `resume` goes on.
    pub interrupted: Option<(PathBuf, io::Error)>,
    /// Temporary files that could not be deleted because their device went away.
    pub leftovers: Vec<PathBuf>,
    /// While resuming: entries whose target is neither missing nor the same file, as
    /// `(source, target)`. They were left alone.
    pub differing: Vec<(PathBuf, PathBuf)>,
}

/// What a parallel directory copy needs to know besides its two folders.
pub struct TreeCopy<'a> {
    pub root_mtime_100ns: u64,
    pub preserve_metadata: bool,
    pub dst_is_network: bool,
    pub publish: Publish,
    /// Start of the temporary names, unique to this call.
    pub temp_prefix: &'a str,
    /// The folder is a copy that was interrupted: complete what is missing in it.
    pub resume: bool,
    /// Whether both folders still answer, asked when an entry fails for a reason that could
    /// also be a device that left.
    pub still_here: &'a (dyn Fn() -> bool + Sync),
    pub cancel: &'a AtomicBool,
}

/// Largest difference between two modification times that are the same: FAT keeps them in
/// steps of two seconds.
const MTIME_TOLERANCE_100NS: u64 = 2 * 10_000_000;

/// Whether `target` is already the complete copy of a file with this size and time. `None`
/// when there is nothing there.
fn already_copied(target: &[u16], size: u64, mtime_100ns: u64) -> Option<bool> {
    use std::os::windows::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(wide_nul_to_pathbuf(target)).ok()?;
    Some(
        meta.is_file()
            && meta.file_size() == size
            && meta.last_write_time().abs_diff(mtime_100ns) <= MTIME_TOLERANCE_100NS,
    )
}

/// Create a folder of the copy; one that a resumed copy already made counts as created.
fn create_tree_dir(dst: &[u16], resume: bool) -> bool {
    // SAFETY: `dst` is NUL-terminated UTF-16.
    unsafe { CreateDirectoryW(PCWSTR(dst.as_ptr()), None) }.is_ok()
        || (resume
            && std::fs::symlink_metadata(wide_nul_to_pathbuf(dst)).is_ok_and(|meta| meta.is_dir()))
}

/// Copy a brand-new directory tree `source` into `target` (which must not exist yet) using
/// parallel `NtQueryDirectoryFile` walking, per-folder worker ownership (eliminating NTFS
/// `$I30` contention), and reusable UTF-16 buffers with `CopyFile2`.
///
/// Returns `None` if any entry is a reparse point/symlink or if the tree cannot be walked cleanly,
/// signaling the caller to fall back to the sequential copier. `copied` grows as files are
/// copied, so another thread can report them.
pub fn copy_tree_parallel(
    source: &Path,
    target: &Path,
    options: &TreeCopy<'_>,
    copied: &Copied,
) -> Option<FastTreeCopy> {
    let &TreeCopy {
        root_mtime_100ns,
        preserve_metadata,
        dst_is_network,
        publish,
        resume,
        cancel,
        ..
    } = options;
    if cancel.load(Ordering::Relaxed) {
        return Some(FastTreeCopy::default());
    }

    // 1. Parallel zero-alloc walk to verify no reparse points and collect directories + per-dir files.
    struct DirBucket {
        src_prefix: Vec<u16>,
        dst_prefix: Vec<u16>,
        dst_dir_nul: Vec<u16>,
        mtime_100ns: u64,
        depth: usize,
        name_arena: Vec<u16>,
        // (start, len, size, attrs, mtime_100ns)
        files: Vec<(usize, usize, u64, u32, u64)>,
    }

    let walk_queue: DirQueue<(Vec<u16>, Vec<u16>, u64, usize)> = DirQueue::new((
        dir_wide_prefix(source),
        dir_wide_prefix(target),
        root_mtime_100ns,
        0,
    ));
    let aborted = AtomicBool::new(false);
    let buckets: Mutex<Vec<DirBucket>> = Mutex::new(Vec::with_capacity(256));
    let walk_threads = nt_walk_threads();

    std::thread::scope(|s| {
        for _ in 0..walk_threads {
            s.spawn(|| {
                let mut buf = vec![0u64; (128 * 1024) / 8];
                let mut local_next: Vec<(Vec<u16>, Vec<u16>, u64, usize)> = Vec::with_capacity(32);
                let mut local_buckets: Vec<DirBucket> = Vec::with_capacity(64);

                while let Some((src_prefix, dst_prefix, mtime_100ns, depth)) =
                    walk_queue.pop(&aborted)
                {
                    if cancel.load(Ordering::Relaxed) {
                        walk_queue.abort_all(&aborted);
                        local_next.clear();
                        walk_queue.finish_and_push(&mut local_next);
                        break;
                    }
                    let src_nul = prefix_to_dir_wide_nul(&src_prefix);
                    let dst_nul = prefix_to_dir_wide_nul(&dst_prefix);
                    let mut name_arena = Vec::new();
                    let mut files = Vec::new();
                    let mut bad = false;

                    let res = for_each_entry_nt(&src_nul, &mut buf, |name, attrs, size, mtime| {
                        if aborted.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                            return false;
                        }
                        if (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
                            bad = true;
                            return false;
                        }
                        if (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
                            local_next.push((
                                build_child_prefix(&src_prefix, name),
                                build_child_prefix(&dst_prefix, name),
                                mtime,
                                depth + 1,
                            ));
                        } else {
                            let start = name_arena.len();
                            name_arena.extend_from_slice(name);
                            files.push((start, name.len(), size, attrs, mtime));
                        }
                        true
                    });

                    if bad || res.is_err() {
                        walk_queue.abort_all(&aborted);
                        local_next.clear();
                        walk_queue.finish_and_push(&mut local_next);
                        break;
                    }

                    local_buckets.push(DirBucket {
                        src_prefix,
                        dst_prefix,
                        dst_dir_nul: dst_nul,
                        mtime_100ns,
                        depth,
                        name_arena,
                        files,
                    });
                    walk_queue.finish_and_push(&mut local_next);
                }

                if !local_buckets.is_empty() && !aborted.load(Ordering::Relaxed) {
                    buckets.lock().unwrap().extend(local_buckets);
                }
            });
        }
    });

    if aborted.load(Ordering::Relaxed) {
        if cancel.load(Ordering::Relaxed) {
            return Some(FastTreeCopy::default());
        }
        return None;
    }

    let mut buckets = buckets.into_inner().unwrap();
    // Schedule largest directories first (LPT) so no worker trails at the end.
    buckets.sort_unstable_by_key(|a| std::cmp::Reverse(a.files.len()));

    let max_depth = buckets.iter().map(|b| b.depth).max().unwrap_or(0);
    let mut by_depth: Vec<Vec<usize>> = vec![Vec::new(); max_depth + 1];
    for (idx, b) in buckets.iter().enumerate() {
        by_depth[b.depth].push(idx);
    }

    // Up to 16 workers on local NVMe/SSD (4 on network): combined with round-robin folder
    // spreading below, 16 concurrent CopyFile2 calls saturate NVMe queues and amortize AV scans
    // without colliding on the same destination folder's NTFS `$I30` lock.
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(4, if dst_is_network { 4 } else { 16 });

    // 2. Create directories level by level.
    let mut dirs_created: u64 = 0;
    for level in &by_depth {
        if cancel.load(Ordering::Relaxed) {
            return Some(FastTreeCopy {
                files_done: dirs_created,
                ..Default::default()
            });
        }
        if level.len() <= 16 {
            for &bi in level {
                if !create_tree_dir(&buckets[bi].dst_dir_nul, resume) {
                    return None;
                }
                dirs_created += 1;
            }
        } else {
            let failed = AtomicBool::new(false);
            let idx = AtomicUsize::new(0);
            std::thread::scope(|s| {
                let n = threads.min(level.len());
                for _ in 0..n {
                    s.spawn(|| {
                        while !failed.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
                            let i = idx.fetch_add(1, Ordering::Relaxed);
                            if i >= level.len() {
                                break;
                            }
                            let dst = &buckets[level[i]].dst_dir_nul;
                            if !create_tree_dir(dst, resume) {
                                failed.store(true, Ordering::Relaxed);
                                break;
                            }
                        }
                    });
                }
            });
            if failed.load(Ordering::Relaxed) {
                return None;
            }
            dirs_created += level.len() as u64;
        }
    }

    // 3. Copy files: schedule large files first, then interleave small files round-robin across
    // directory buckets so concurrent workers spread writes across different NTFS `$I30` locks
    // while keeping zero-allocation reusable UTF-16 path buffers and full `CopyFile2` fidelity.
    let total_files: usize = buckets.iter().map(|b| b.files.len()).sum();
    let mut big_jobs: Vec<(u32, u32)> = Vec::new();
    let mut small_by_bucket: Vec<(u32, Vec<u32>)> = Vec::with_capacity(buckets.len());
    for (bi, b) in buckets.iter().enumerate() {
        let mut small = Vec::new();
        for (fi, &(_, _, size, _, _)) in b.files.iter().enumerate() {
            if size >= BIG_FILE_MIN {
                big_jobs.push((bi as u32, fi as u32));
            } else {
                small.push(fi as u32);
            }
        }
        if !small.is_empty() {
            small_by_bucket.push((bi as u32, small));
        }
    }
    let mut jobs: Vec<(u32, u32)> = Vec::with_capacity(total_files);
    jobs.extend_from_slice(&big_jobs);
    let max_small = small_by_bucket
        .iter()
        .map(|(_, v)| v.len())
        .max()
        .unwrap_or(0);
    for round in 0..max_small {
        for (bi, list) in &small_by_bucket {
            if let Some(&fi) = list.get(round) {
                jobs.push((*bi, fi));
            }
        }
    }

    let next_job = AtomicUsize::new(0);
    copied.files.store(dirs_created, Ordering::Relaxed);
    let errors: Mutex<Vec<(PathBuf, io::Error)>> = Mutex::new(Vec::new());
    let interrupted: Mutex<Option<(PathBuf, io::Error)>> = Mutex::new(None);
    let stop = AtomicBool::new(false);
    let leftovers: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    let differing: Mutex<Vec<(PathBuf, PathBuf)>> = Mutex::new(Vec::new());

    std::thread::scope(|s| {
        let n = threads.min(jobs.len().max(1));
        for _ in 0..n {
            s.spawn(|| {
                let mut src_wide = Vec::with_capacity(512);
                let mut dst_wide = Vec::with_capacity(512);
                let mut temp_wide = Vec::with_capacity(512);

                while !cancel.load(Ordering::Relaxed) && !stop.load(Ordering::Relaxed) {
                    let ji = next_job.fetch_add(1, Ordering::Relaxed);
                    let Some(&(bi, fi)) = jobs.get(ji) else {
                        break;
                    };
                    let b = &buckets[bi as usize];
                    let &(start, len, size, attrs, mtime_100ns) = &b.files[fi as usize];
                    let name = &b.name_arena[start..start + len];
                    build_child_wide_nul(&b.src_prefix, name, &mut src_wide);
                    build_child_wide_nul(&b.dst_prefix, name, &mut dst_wide);

                    if resume {
                        match already_copied(&dst_wide, size, mtime_100ns) {
                            Some(true) => {
                                copied.files.fetch_add(1, Ordering::Relaxed);
                                copied.bytes.fetch_add(size, Ordering::Relaxed);
                                continue;
                            }
                            Some(false) => {
                                differing.lock().unwrap().push((
                                    wide_nul_to_pathbuf(&src_wide),
                                    wide_nul_to_pathbuf(&dst_wide),
                                ));
                                continue;
                            }
                            None => {}
                        }
                    }

                    let compressed = dst_is_network && is_already_compressed_wide(name);
                    let written = if publish == Publish::Direct {
                        &dst_wide
                    } else {
                        let temp = format!("{}{ji}.tmp", options.temp_prefix);
                        let temp: Vec<u16> = temp.encode_utf16().collect();
                        build_child_wide_nul(&b.dst_prefix, &temp, &mut temp_wide);
                        &temp_wide
                    };
                    let res = copy_file2_wide_nul(
                        &src_wide,
                        written,
                        size,
                        dst_is_network,
                        compressed,
                        cancel,
                        &copied.bytes,
                    )
                    .and_then(|()| match publish {
                        Publish::Direct => Ok(()),
                        how => publish_wide_nul(written, &dst_wide, how),
                    });
                    match res {
                        Ok(()) => {
                            copied.files.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(e) => {
                            // CopyFile2 deletes what it leaves half written; this covers a
                            // rename that failed and a device that did not let it.
                            if publish != Publish::Direct && attrs & FILE_ATTRIBUTE_READONLY.0 != 0
                            {
                                // SAFETY: `written` is NUL-terminated UTF-16.
                                let _ = unsafe {
                                    SetFileAttributesW(
                                        PCWSTR(written.as_ptr()),
                                        FILE_ATTRIBUTE_NORMAL,
                                    )
                                };
                            }
                            // SAFETY: as above.
                            if publish != Publish::Direct
                                && let Err(kept) = unsafe { DeleteFileW(PCWSTR(written.as_ptr())) }
                                && kept.code() != ERROR_FILE_NOT_FOUND.to_hresult()
                            {
                                leftovers.lock().unwrap().push(wide_nul_to_pathbuf(written));
                            }
                            let failed = (wide_nul_to_pathbuf(&src_wide), e);
                            let cancelled = cancel.load(Ordering::Relaxed);
                            if !cancelled && (may_be_gone(&failed.1) || !(options.still_here)()) {
                                stop.store(true, Ordering::Relaxed);
                                interrupted.lock().unwrap().get_or_insert(failed);
                            } else {
                                errors.lock().unwrap().push(failed);
                            }
                        }
                    }
                }
            });
        }
    });

    // 4. Restore directory modified times bottom-up in parallel.
    let interrupted = interrupted.into_inner().unwrap();
    if preserve_metadata && interrupted.is_none() && !cancel.load(Ordering::Relaxed) {
        for level in by_depth.iter().rev() {
            if level.len() <= 16 {
                for &bi in level {
                    set_dir_mtime_wide_nul(&buckets[bi].dst_dir_nul, buckets[bi].mtime_100ns);
                }
            } else {
                let idx = AtomicUsize::new(0);
                std::thread::scope(|s| {
                    let n = threads.min(level.len());
                    for _ in 0..n {
                        s.spawn(|| {
                            loop {
                                let i = idx.fetch_add(1, Ordering::Relaxed);
                                if i >= level.len() {
                                    break;
                                }
                                let b = &buckets[level[i]];
                                set_dir_mtime_wide_nul(&b.dst_dir_nul, b.mtime_100ns);
                            }
                        });
                    }
                });
            }
        }
    }

    Some(FastTreeCopy {
        files_done: copied.files.load(Ordering::Relaxed),
        bytes_done: copied.bytes.load(Ordering::Relaxed),
        errors: errors.into_inner().unwrap(),
        interrupted,
        leftovers: leftovers.into_inner().unwrap(),
        differing: differing.into_inner().unwrap(),
    })
}

fn set_dir_mtime_wide_nul(wide: &[u16], mtime_100ns: u64) {
    if mtime_100ns == 0 {
        return;
    }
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

fn is_already_compressed_wide(name: &[u16]) -> bool {
    let Some(dot) = name.iter().rposition(|&c| c == b'.' as u16) else {
        return false;
    };
    let ext_u16 = &name[dot + 1..];
    if ext_u16.is_empty() || ext_u16.len() > 5 {
        return false;
    }
    let mut buf = [0u8; 5];
    for (i, &c) in ext_u16.iter().enumerate() {
        if c > 0x7F {
            return false;
        }
        buf[i] = (c as u8).to_ascii_lowercase();
    }
    matches!(
        &buf[..ext_u16.len()],
        b"zip"
            | b"gz"
            | b"zst"
            | b"xz"
            | b"7z"
            | b"rar"
            | b"jpg"
            | b"jpeg"
            | b"png"
            | b"webp"
            | b"avif"
            | b"heic"
            | b"mp4"
            | b"mkv"
            | b"mov"
            | b"mp3"
            | b"aac"
            | b"ogg"
            | b"opus"
            | b"flac"
            | b"pdf"
    )
}

/// Strip trailing NUL code units that some redirectors (notably Windows WebClient /
/// `mrxdav.sys`) include in `FileFullDirectoryInformation.FileNameLength`, and skip
/// empty, `.` and `..` entries.
fn trim_nt_name(mut slice: &[u16]) -> Option<&[u16]> {
    while slice.last() == Some(&0) {
        slice = &slice[..slice.len() - 1];
    }
    if slice.is_empty() || slice == [b'.' as u16] || slice == [b'.' as u16, b'.' as u16] {
        return None;
    }
    Some(slice)
}

/// One matched entry produced by [`search_tree_nt`].
#[derive(Debug)]
pub struct SearchNtHit {
    pub path: PathBuf,
    pub name: OsString,
    pub parent: PathBuf,
    pub attrs: u32,
    pub size: u64,
    pub mtime_100ns: u64,
    pub score: u32,
}

/// Summary returned by [`search_tree_nt`].
#[derive(Clone, Copy, Debug, Default)]
pub struct SearchNtStats {
    pub scanned: u64,
    pub errors: u32,
}

/// Options for [`search_tree_nt`].
#[derive(Clone, Copy, Debug, Default)]
pub struct SearchNtOptions {
    pub max_depth: Option<usize>,
    pub show_hidden: bool,
    pub early_flush_at: u64,
}

/// Parallel zero-allocation `NtQueryDirectoryFile` recursive search on Windows.
///
/// Walks `root` across up to 6 worker threads (never following symlinks/junctions below
/// `root`), calling `make_matcher()` once per worker so each thread owns its own matcher
/// scratch state. `matcher(name_utf8)` is called on every visited entry without allocating
/// a `PathBuf`; full paths are only constructed when `matcher` returns `Some(score)`.
/// `on_hit` is invoked from worker threads and returns `false` to stop early (e.g. cap
/// reached or receiver closed).
pub fn search_tree_nt<M, F, H>(
    root: &Path,
    opts: SearchNtOptions,
    cancel: &AtomicBool,
    scanned_live: &AtomicU64,
    make_matcher: F,
    on_hit: H,
) -> SearchNtStats
where
    M: FnMut(&str) -> Option<u32>,
    F: Fn() -> M + Sync,
    H: Fn(Option<SearchNtHit>) -> bool + Sync,
{
    let SearchNtOptions {
        max_depth,
        show_hidden,
        early_flush_at,
    } = opts;
    if cancel.load(Ordering::Relaxed) {
        return SearchNtStats::default();
    }
    let root_prefix = dir_wide_prefix(root);
    let queue: DirQueue<(Vec<u16>, usize)> = DirQueue::new((root_prefix, 1));
    let aborted = AtomicBool::new(false);
    let early_sent = AtomicBool::new(early_flush_at == 0);
    let scanned = AtomicU64::new(0);
    let errors = std::sync::atomic::AtomicU32::new(0);
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 6);

    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut matcher = make_matcher();
                let mut buf = vec![0u64; (128 * 1024) / 8];
                let mut name_utf8 = String::with_capacity(256);
                let mut child_wide = Vec::with_capacity(512);
                let mut local_next: Vec<(Vec<u16>, usize)> = Vec::with_capacity(32);
                let mut local_scanned: u64 = 0;
                let mut local_errors: u32 = 0;

                while let Some((dir_prefix, depth)) = queue.pop(&aborted) {
                    if cancel.load(Ordering::Relaxed) || aborted.load(Ordering::Relaxed) {
                        local_next.clear();
                        queue.finish_and_push(&mut local_next);
                        break;
                    }
                    let dir_nul = prefix_to_dir_wide_nul(&dir_prefix);
                    let mut parent_cache: Option<PathBuf> = None;
                    let can_descend = max_depth.is_none_or(|m| depth < m);

                    let res =
                        for_each_entry_nt(&dir_nul, &mut buf, |name_u16, attrs, size, mtime| {
                            if cancel.load(Ordering::Relaxed) || aborted.load(Ordering::Relaxed) {
                                return false;
                            }
                            let is_hidden = (attrs & FILE_ATTRIBUTE_HIDDEN.0) != 0
                                || name_u16.first() == Some(&(b'.' as u16));
                            if is_hidden && !show_hidden {
                                return true;
                            }
                            let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0;
                            let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0;

                            // Decode UTF-16 name into reusable UTF-8 scratch buffer (zero alloc).
                            name_utf8.clear();
                            let mut ascii = true;
                            for &u in name_u16 {
                                if u < 0x80 {
                                    name_utf8.push(u as u8 as char);
                                } else {
                                    ascii = false;
                                    break;
                                }
                            }
                            if !ascii {
                                name_utf8.clear();
                                for c in std::char::decode_utf16(name_u16.iter().copied()) {
                                    name_utf8.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
                                }
                            }

                            // Skip trash and Windows system volume info directories.
                            if is_dir
                                && (name_utf8.eq_ignore_ascii_case("$Recycle.Bin")
                                    || name_utf8.eq_ignore_ascii_case("System Volume Information")
                                    || name_utf8 == ".Trash"
                                    || name_utf8.starts_with(".Trash-"))
                            {
                                return true;
                            }

                            local_scanned += 1;
                            if local_scanned & 63 == 0 {
                                let prev = scanned_live.fetch_add(64, Ordering::Relaxed);
                                if !early_sent.load(Ordering::Relaxed)
                                    && prev + 64 >= early_flush_at
                                    && !early_sent.swap(true, Ordering::AcqRel)
                                    && !on_hit(None)
                                {
                                    aborted.store(true, Ordering::Relaxed);
                                    return false;
                                }
                            }

                            if let Some(score) = matcher(&name_utf8) {
                                build_child_wide_nul(&dir_prefix, name_u16, &mut child_wide);
                                let path = wide_nul_to_pathbuf(&child_wide);
                                let parent = parent_cache
                                    .get_or_insert_with(|| wide_nul_to_pathbuf(&dir_nul))
                                    .clone();
                                let hit = SearchNtHit {
                                    path,
                                    name: OsString::from_wide(name_u16),
                                    parent,
                                    attrs,
                                    size,
                                    mtime_100ns: mtime,
                                    score,
                                };
                                if !on_hit(Some(hit)) {
                                    aborted.store(true, Ordering::Relaxed);
                                    return false;
                                }
                            }

                            if is_dir && !is_reparse && can_descend {
                                local_next
                                    .push((build_child_prefix(&dir_prefix, name_u16), depth + 1));
                            }
                            true
                        });

                    if res.is_err() {
                        local_errors = local_errors.saturating_add(1);
                    }
                    queue.finish_and_push(&mut local_next);
                }

                let rem = local_scanned & 63;
                if rem > 0 {
                    scanned_live.fetch_add(rem, Ordering::Relaxed);
                }
                if local_scanned > 0 {
                    scanned.fetch_add(local_scanned, Ordering::Relaxed);
                }
                if local_errors > 0 {
                    errors.fetch_add(local_errors, Ordering::Relaxed);
                }
            });
        }
    });

    SearchNtStats {
        scanned: scanned.load(Ordering::Relaxed),
        errors: errors.load(Ordering::Relaxed),
    }
}

/// Ask the Windows process heap to coalesce and decommit free pages after large transient
/// allocations (e.g. a 100k-entry directory listing).
/// Trims front-end SegmentHeap/NT-heap LFH & VS caches across all eligible
/// process heaps (`HeapOptimizeResources`) and compacts the default process
/// heap (`HeapCompact`), returning freed 4 KiB pages to Windows.
///
/// Guarded by an `AtomicBool` so overlapping calls from workers and the UI
/// thread never contend on heap locks.
pub fn trim_process_heap() {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            RUNNING.store(false, Ordering::Release);
        }
    }
    let _guard = Guard;

    #[repr(C)]
    struct HeapOptimizeResourcesInfo {
        version: u32,
        flags: u32,
    }
    const HEAP_OPTIMIZE_RESOURCES: i32 = 3;
    const HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION: u32 = 1;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcessHeap() -> *mut c_void;
        fn HeapCompact(heap: *mut c_void, flags: u32) -> usize;
        fn HeapSetInformation(
            heap: *mut c_void,
            info_class: i32,
            info: *const c_void,
            info_len: usize,
        ) -> i32;
    }
    let info = HeapOptimizeResourcesInfo {
        version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION,
        flags: 0,
    };
    // SAFETY: Passing a null handle with `HeapOptimizeResources` (3) is the
    // documented Win32 form to trim front-end LFH/VS allocation caches across
    // all eligible process heaps; `info` has version 1 and its exact byte size.
    // `GetProcessHeap` returns the default process heap, which is thread-safe
    // to compact with flags == 0.
    unsafe {
        let _ = HeapSetInformation(
            std::ptr::null_mut(),
            HEAP_OPTIMIZE_RESOURCES,
            (&raw const info).cast(),
            std::mem::size_of::<HeapOptimizeResourcesInfo>(),
        );
        let heap = GetProcessHeap();
        if !heap.is_null() {
            let _ = HeapCompact(heap, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_adds_up_the_bytes_left_in_place() {
        const SIZE: u64 = 20 * 1024 * 1024;
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source");
        std::fs::create_dir(&source).unwrap();
        let file = source.join("large.bin");
        std::fs::File::create(&file).unwrap().set_len(SIZE).unwrap();
        let (go, copied) = (AtomicBool::new(false), AtomicU64::new(0));

        let target = root.path().join("copy.bin");
        copy_file2(&file, &target, SIZE, false, &go, &copied).unwrap();
        assert_eq!(copied.load(Ordering::Relaxed), SIZE);

        // The target exists now: nothing is copied and nothing is counted.
        assert!(copy_file2(&file, &target, SIZE, false, &go, &copied).is_err());
        assert_eq!(copied.load(Ordering::Relaxed), SIZE);

        let tree = Copied::default();
        let copy = root.path().join("tree");
        let done = copy_tree_parallel(
            &source,
            &copy,
            &TreeCopy {
                root_mtime_100ns: 0,
                preserve_metadata: true,
                dst_is_network: false,
                publish: Publish::Direct,
                temp_prefix: ".cajonera-test-",
                resume: false,
                still_here: &|| true,
                cancel: &go,
            },
            &tree,
        )
        .unwrap();
        assert_eq!((done.files_done, done.bytes_done), (2, SIZE));
        assert_eq!(tree.bytes.load(Ordering::Relaxed), SIZE);
    }

    #[test]
    fn a_failed_attempt_gives_its_bytes_back() {
        let (go, copied) = (AtomicBool::new(false), AtomicU64::new(7));
        let watch = Watch::new(&go, &copied, 100);
        watch.reached(40);
        watch.reached(30);
        assert_eq!(copied.load(Ordering::Relaxed), 47);
        assert!(watch.ended::<(), ()>(Err(())).is_err());
        assert_eq!(copied.load(Ordering::Relaxed), 7);
        // Alternate streams make the system count more than the size of the file.
        watch.reached(120);
        assert!(watch.ended::<(), ()>(Ok(())).is_ok());
        assert_eq!(copied.load(Ordering::Relaxed), 107);
    }

    #[test]
    fn trim_nt_name_strips_trailing_nuls_and_filters_dots() {
        let with_nul: Vec<u16> = "123\0".encode_utf16().collect();
        assert_eq!(
            trim_nt_name(&with_nul).map(OsString::from_wide),
            Some(OsString::from("123"))
        );

        let cyrillic: Vec<u16> = "Документы\0".encode_utf16().collect();
        assert_eq!(
            trim_nt_name(&cyrillic).map(OsString::from_wide),
            Some(OsString::from("Документы"))
        );

        let dot: Vec<u16> = ".\0".encode_utf16().collect();
        let dotdot: Vec<u16> = "..\0".encode_utf16().collect();
        assert_eq!(trim_nt_name(&dot), None);
        assert_eq!(trim_nt_name(&dotdot), None);
        assert_eq!(trim_nt_name(&[0]), None);
    }
}
