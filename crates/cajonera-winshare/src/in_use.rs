//! Which processes keep an entry open.
//!
//! Every call here only reads: nothing asks a process to close, restarts it or ends it.

use std::ffi::c_void;
use std::io;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_MORE_DATA,
    ERROR_SHARING_VIOLATION, HANDLE, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, DELETE, FILE_ADD_FILE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_READ_ATTRIBUTES, FILE_READ_DATA, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetFileVersionInfoSizeW, GetFileVersionInfoW, OPEN_EXISTING, VerQueryValueW,
};
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmConsole, RmEndSession, RmExplorer, RmGetList,
    RmMainWindow, RmRegisterResources, RmService, RmStartSession,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::{PCWSTR, PWSTR};

use crate::fast_fs::to_wide;

/// Files that [`users_of_files`] checks in one call.
pub const MAX_FILES: usize = 512;
/// The process id of the Windows kernel.
const SYSTEM_PID: u32 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UserKind {
    /// It has a window or a console the user can close.
    App,
    /// It runs without a window.
    Background,
    Service,
}

/// A process that has an entry open.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct User {
    pub pid: u32,
    /// The name people know it by. `None` when Windows does not let us see it.
    pub name: Option<String>,
    pub kind: UserKind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
    /// Rename, move or delete the entry.
    Remove,
    /// Read the contents of a file.
    Read,
    /// Create something inside a folder.
    AddInside,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Probe {
    Allowed,
    /// Another handle does not share the entry.
    InUse,
    /// The permissions of the entry forbid it.
    Denied,
    Failed,
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateFileW or OpenProcess and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Open the entry itself, never what a link points at, sharing it with everybody.
fn open(path: &Path, access: u32) -> io::Result<Handle> {
    let wide = to_wide(path);
    // SAFETY: `wide` is NUL-terminated UTF-16 and outlives the call.
    unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .map(Handle)
    .map_err(|_| io::Error::last_os_error())
}

/// Whether the entry can be opened for `access` right now. Changes nothing.
pub fn probe(path: &Path, access: Access) -> Probe {
    let rights = match access {
        Access::Remove => DELETE.0,
        Access::Read => FILE_READ_DATA.0,
        Access::AddInside => FILE_ADD_FILE.0,
    };
    match open(path, rights) {
        Ok(_) => Probe::Allowed,
        Err(error) => match error.raw_os_error().map(|code| WIN32_ERROR(code as u32)) {
            Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION) => Probe::InUse,
            Some(ERROR_ACCESS_DENIED) => Probe::Denied,
            _ => Probe::Failed,
        },
    }
}

#[repr(C)]
struct IoStatusBlock {
    status: isize,
    information: usize,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationFile(
        file: *mut c_void,
        io_status_block: *mut IoStatusBlock,
        information: *mut c_void,
        length: u32,
        class: u32,
    ) -> i32;
}

/// `FileProcessIdsUsingFileInformation`: the count followed by one id per process.
const PROCESS_IDS_USING_FILE: u32 = 47;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;

/// The processes with the file or folder open, without this one. Local drives only: a
/// remote file system does not answer. Each call can take a few tenths of a second; for many
/// files, [`users_of_files`] is far cheaper.
pub fn processes_using(path: &Path) -> io::Result<Vec<u32>> {
    let handle = open(path, FILE_READ_ATTRIBUTES.0)?;
    let mut buffer = vec![0usize; 64];
    loop {
        let mut status = IoStatusBlock {
            status: 0,
            information: 0,
        };
        // SAFETY: the handle is open, and the buffer is writable for the length given and
        // aligned for the pointer-sized ids.
        let result = unsafe {
            NtQueryInformationFile(
                handle.0.0,
                &mut status,
                buffer.as_mut_ptr().cast(),
                (buffer.len() * size_of::<usize>()) as u32,
                PROCESS_IDS_USING_FILE,
            )
        };
        if result == STATUS_INFO_LENGTH_MISMATCH && buffer.len() < 64 * 1024 {
            let len = buffer.len() * 4;
            buffer.resize(len, 0);
            continue;
        }
        if result < 0 {
            return Err(io::Error::other(format!("NTSTATUS {result:#010x}")));
        }
        break;
    }
    // The count is a 32-bit field padded to the alignment of the ids.
    let count = (buffer[0] as u32 as usize).min(buffer.len() - 1);
    let own = std::process::id();
    Ok(buffer[1..=count]
        .iter()
        .map(|id| *id as u32)
        .filter(|id| *id != own)
        .collect())
}

struct Session(u32);
impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the session was started and is ended once.
        unsafe {
            let _ = RmEndSession(self.0);
        }
    }
}

fn check(code: WIN32_ERROR) -> io::Result<()> {
    if code.is_ok() {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code.0 as i32))
    }
}

/// Who has any of these files open, this process included. Folders are not accepted, and
/// neither are more than [`MAX_FILES`] files.
pub fn users_of_files(files: &[PathBuf]) -> io::Result<Vec<User>> {
    if files.len() > MAX_FILES {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut session = 0;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: both out-pointers are writable, and `key` has the documented length.
    check(unsafe { RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())) })?;
    let session = Session(session);

    let wide: Vec<Vec<u16>> = files.iter().map(|path| to_wide(path)).collect();
    let names: Vec<PCWSTR> = wide.iter().map(|name| PCWSTR(name.as_ptr())).collect();
    // SAFETY: every name is NUL-terminated and outlives the call.
    check(unsafe { RmRegisterResources(session.0, Some(&names), None, None) })?;

    let mut found: Vec<RM_PROCESS_INFO> = vec![RM_PROCESS_INFO::default(); 16];
    // Processes come and go between two calls, so the size asked for can fall short again.
    for _ in 0..4 {
        let mut needed = 0;
        let mut count = found.len() as u32;
        let mut reasons = 0;
        // SAFETY: `found` holds `count` entries and the other pointers are writable.
        let code = unsafe {
            RmGetList(
                session.0,
                &mut needed,
                &mut count,
                Some(found.as_mut_ptr()),
                &mut reasons,
            )
        };
        if code == ERROR_MORE_DATA {
            found.resize(needed as usize + 8, RM_PROCESS_INFO::default());
            continue;
        }
        check(code)?;
        found.truncate(count as usize);
        return Ok(found.iter().map(user_from).collect());
    }
    Err(io::Error::from_raw_os_error(ERROR_MORE_DATA.0 as i32))
}

fn user_from(info: &RM_PROCESS_INFO) -> User {
    let pid = info.Process.dwProcessId;
    let given = text(&info.strAppName);
    if info.ApplicationType == RmService {
        return User {
            pid,
            name: given,
            kind: UserKind::Service,
        };
    }
    let kind = if [RmMainWindow, RmConsole, RmExplorer].contains(&info.ApplicationType) {
        UserKind::App
    } else {
        UserKind::Background
    };
    User {
        pid,
        name: process_name(pid).or(given),
        kind,
    }
}

/// Describe a process by its id alone.
pub fn describe(pid: u32) -> User {
    User {
        pid,
        name: process_name(pid),
        kind: UserKind::App,
    }
}

fn process_name(pid: u32) -> Option<String> {
    if pid == SYSTEM_PID {
        return Some("Windows".to_owned());
    }
    let program = program_path(pid)?;
    file_description(&program).or_else(|| {
        program
            .file_stem()
            .map(|name| name.to_string_lossy().into_owned())
    })
}

fn program_path(pid: u32) -> Option<PathBuf> {
    // SAFETY: plain call; the handle is closed by its guard.
    let process =
        Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let mut buffer = vec![0u16; 32 * 1024];
    let mut len = buffer.len() as u32;
    // SAFETY: the buffer is writable for `len` units.
    unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
    }
    .ok()?;
    text(&buffer[..len as usize]).map(PathBuf::from)
}

/// The description a program carries, such as "Microsoft Word" for `WINWORD.EXE`.
fn file_description(program: &Path) -> Option<String> {
    let wide = to_wide(program);
    // SAFETY: `wide` is NUL-terminated.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), None) };
    if size == 0 {
        return None;
    }
    // Aligned for the structures inside.
    let mut block = vec![0u32; size.div_ceil(4) as usize];
    // SAFETY: the block is writable for `size` bytes.
    unsafe { GetFileVersionInfoW(PCWSTR(wide.as_ptr()), None, size, block.as_mut_ptr().cast()) }
        .ok()?;

    let languages: &[[u16; 2]] = query(&block, r"\VarFileInfo\Translation").unwrap_or_default();
    // English (US) with Unicode, for programs that do not declare their language.
    let languages = languages.iter().copied().chain([[0x0409, 0x04B0]]);
    for [language, page] in languages {
        let key = format!(r"\StringFileInfo\{language:04x}{page:04x}\FileDescription");
        if let Some(name) = query::<u16>(&block, &key).and_then(text) {
            return Some(name);
        }
    }
    None
}

/// Plain values a version block holds: any bit pattern is valid for them.
trait VersionValue {
    /// Strings are measured in characters and every other value in bytes.
    const UNIT: usize;
}
impl VersionValue for u16 {
    const UNIT: usize = 1;
}
impl VersionValue for [u16; 2] {
    const UNIT: usize = size_of::<[u16; 2]>();
}

fn query<'a, T: VersionValue>(block: &'a [u32], key: &str) -> Option<&'a [T]> {
    let key: Vec<u16> = key.encode_utf16().chain([0]).collect();
    let mut value: *mut c_void = std::ptr::null_mut();
    let mut len = 0;
    // SAFETY: the block came from GetFileVersionInfoW and the key is NUL-terminated.
    let found = unsafe {
        VerQueryValueW(
            block.as_ptr().cast(),
            PCWSTR(key.as_ptr()),
            &mut value,
            &mut len,
        )
    };
    let count = len as usize / T::UNIT;
    if !found.as_bool() || value.is_null() || count == 0 {
        return None;
    }
    let range = block.as_ptr_range();
    let (start, end) = (range.start as usize, range.end as usize);
    let at = value as usize;
    if at < start || at + count * size_of::<T>() > end || !at.is_multiple_of(align_of::<T>()) {
        return None;
    }
    // SAFETY: the value is aligned and lies inside the block, which outlives the result.
    Some(unsafe { std::slice::from_raw_parts(value.cast::<T>(), count) })
}

/// UTF-16 up to the first NUL. `None` when nothing is left.
fn text(units: &[u16]) -> Option<String> {
    let len = units.iter().position(|unit| *unit == 0);
    let text = String::from_utf16_lossy(&units[..len.unwrap_or(units.len())]);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
