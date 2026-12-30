//! Fast Windows Recycle Bin relocation for local fixed NTFS/ReFS volumes.
//!
//! Writes a standard Windows 10/11 v2 `$I` metadata record and atomically renames the item
//! into `X:\$Recycle.Bin\<user-SID>\$R<id><ext>` in O(1), avoiding per-file Shell traversal
//! on large directory trees. Returns `None` on any unsupported case so the caller falls back
//! to `trash::delete`.

use std::ffi::{OsStr, OsString, c_void};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW, GetFileAttributesW,
    GetVolumeInformationW, INVALID_FILE_ATTRIBUTES,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::{
    SHCNE_DELETE, SHCNE_RMDIR, SHCNE_UPDATEITEM, SHCNF_PATHW, SHChangeNotify,
};
use windows::core::{PCWSTR, PWSTR};

use crate::fast_fs;

const DRIVE_FIXED: u32 = 3;
/// Cloud Files API placeholder attributes (offline, pinned, unpinned, recall).
const CLOUD_ATTRIBUTES: u32 = 0x1000 | 0x4_0000 | 0x8_0000 | 0x10_0000 | 0x40_0000;
/// Windows FILETIME ticks between 1601-01-01 and 1970-01-01.
const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;

static RAND_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Metadata of an item relocated to the Windows Recycle Bin via the fast path.
#[derive(Clone, Debug)]
pub struct FastRecycled {
    /// Parsing path of the `$R` item inside `$Recycle.Bin\<SID>\`.
    pub id: OsString,
    pub name: OsString,
    pub original_parent: PathBuf,
    pub time_deleted: i64,
}

/// Try to move `path` into the current user's Windows Recycle Bin on the same NTFS/ReFS
/// volume in one rename. Returns `None` for any unsupported case (network/removable drive,
/// cloud placeholder, symlink/junction, missing bin directory, or rename failure) so the
/// caller falls back to the Shell engine.
pub fn try_recycle_fast(path: &Path) -> Option<FastRecycled> {
    let abs = normalize_local_path(path)?;
    let drive_letter = drive_letter_of(&abs)?;
    let root = format!("{drive_letter}:\\");

    // 1. Must be a local fixed NTFS or ReFS volume.
    if !is_fixed_ntfs_or_refs(&root) {
        return None;
    }

    // 2. Current user's existing Recycle Bin directory: X:\$Recycle.Bin\<SID>
    let sid = current_user_sid()?;
    let bin_root_lower = format!("{}:\\$recycle.bin", drive_letter.to_ascii_lowercase());
    if abs
        .to_string_lossy()
        .to_ascii_lowercase()
        .starts_with(&bin_root_lower)
    {
        return None;
    }
    let bin_dir = PathBuf::from(format!("{drive_letter}:\\$Recycle.Bin\\{sid}"));
    let bin_attrs = get_attrs(&bin_dir)?;
    if (bin_attrs & FILE_ATTRIBUTE_DIRECTORY.0) == 0
        || (bin_attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0
    {
        return None;
    }

    // 3. Check the item itself: must not be a reparse point or cloud placeholder.
    let item_attrs = get_attrs(&abs)?;
    if (item_attrs & (FILE_ATTRIBUTE_REPARSE_POINT.0 | CLOUD_ATTRIBUTES)) != 0 {
        return None;
    }
    let is_dir = (item_attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0;

    // 4. Compute exact byte size for the `$I` record and verify no cloud/reparse descendants.
    let size_bytes = if is_dir {
        sum_dir_bytes_no_cloud(&abs)?
    } else {
        fs::symlink_metadata(&abs).ok()?.len()
    };

    // 5. Build `$I` v2 header (Windows 10/11 layout).
    let now_unix = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    let time_deleted = now_unix.as_secs() as i64;
    let filetime_utc =
        UNIX_EPOCH_TICKS + now_unix.as_secs() * 10_000_000 + (now_unix.subsec_nanos() as u64 / 100);

    let orig_utf16: Vec<u16> = abs
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let path_units = u32::try_from(orig_utf16.len()).ok()?;

    let mut header = Vec::with_capacity(28 + orig_utf16.len() * 2);
    header.extend_from_slice(&2u64.to_le_bytes());
    header.extend_from_slice(&size_bytes.to_le_bytes());
    header.extend_from_slice(&filetime_utc.to_le_bytes());
    header.extend_from_slice(&path_units.to_le_bytes());
    for u in orig_utf16 {
        header.extend_from_slice(&u.to_le_bytes());
    }

    let ext_suffix: String = if !is_dir {
        abs.extension()
            .and_then(OsStr::to_str)
            .map(|e| format!(".{e}"))
            .unwrap_or_default()
    } else {
        String::new()
    };

    // 6. Pick a unique 6-character `$I` / `$R` pair, write `$I`, then move `abs` -> `$R`.
    for _ in 0..16 {
        let tag = random_tag();
        let i_path = bin_dir.join(format!("$I{tag}{ext_suffix}"));
        let r_path = bin_dir.join(format!("$R{tag}{ext_suffix}"));

        if get_attrs(&r_path).is_some() {
            continue;
        }
        let Ok(mut i_file) = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&i_path)
        else {
            continue;
        };
        if i_file.write_all(&header).is_err() {
            drop(i_file);
            let _ = fs::remove_file(&i_path);
            return None;
        }
        drop(i_file);

        if fast_fs::move_file_no_replace(&abs, &r_path).is_err() {
            let _ = fs::remove_file(&i_path);
            return None;
        }

        // Notify Explorer so the Recycle Bin icon and open views refresh.
        notify_shell(&abs, &bin_dir, is_dir);

        let name = abs.file_name()?.to_os_string();
        let original_parent = abs.parent()?.to_path_buf();
        return Some(FastRecycled {
            id: r_path.into_os_string(),
            name,
            original_parent,
            time_deleted,
        });
    }

    None
}

fn normalize_local_path(path: &Path) -> Option<PathBuf> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let s = abs.to_string_lossy();
    if let Some(stripped) = s.strip_prefix(r"\\?\") {
        if stripped.starts_with("UNC\\") {
            return None;
        }
        return Some(PathBuf::from(stripped));
    }
    if s.starts_with(r"\\") {
        return None;
    }
    Some(abs)
}

fn drive_letter_of(path: &Path) -> Option<char> {
    match path.components().next()? {
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(byte) | Prefix::VerbatimDisk(byte) => {
                let ch = (byte as char).to_ascii_uppercase();
                ch.is_ascii_alphabetic().then_some(ch)
            }
            _ => None,
        },
        _ => None,
    }
}

fn get_attrs(path: &Path) -> Option<u32> {
    let wide = fast_fs::to_wide(path);
    // SAFETY: `wide` is NUL-terminated UTF-16.
    let attrs = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
    if attrs == INVALID_FILE_ATTRIBUTES {
        None
    } else {
        Some(attrs)
    }
}

fn is_fixed_ntfs_or_refs(root: &str) -> bool {
    let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated UTF-16.
    let drive_type = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
    if drive_type != DRIVE_FIXED {
        return false;
    }
    let mut fs_name = [0u16; 32];
    // SAFETY: `wide` is NUL-terminated and `fs_name` is a valid mutable slice.
    let ok = unsafe {
        GetVolumeInformationW(
            PCWSTR(wide.as_ptr()),
            None,
            None,
            None,
            None,
            Some(&mut fs_name),
        )
    }
    .is_ok();
    if !ok {
        return false;
    }
    let len = fs_name
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(fs_name.len());
    let name = String::from_utf16_lossy(&fs_name[..len]);
    name.eq_ignore_ascii_case("NTFS") || name.eq_ignore_ascii_case("ReFS")
}

fn current_user_sid() -> Option<&'static str> {
    static SID: OnceLock<Option<String>> = OnceLock::new();
    SID.get_or_init(query_current_user_sid).as_deref()
}

fn query_current_user_sid() -> Option<String> {
    let mut token = HANDLE::default();
    // SAFETY: pseudo-handle from GetCurrentProcess needs no closing.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()? };
    struct TokenGuard(HANDLE);
    impl Drop for TokenGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
    let _guard = TokenGuard(token);

    let mut needed: u32 = 0;
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut needed) };
    if needed == 0 {
        return None;
    }
    let mut buf = vec![0u8; needed as usize];
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buf.as_mut_ptr() as *mut c_void),
            needed,
            &mut needed,
        )
        .ok()?;
    }
    let user = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
    let mut sid_str = PWSTR::null();
    unsafe { ConvertSidToStringSidW(user.User.Sid, &mut sid_str).ok()? };
    if sid_str.is_null() {
        return None;
    }
    let result = unsafe { sid_str.to_string().ok() };
    unsafe {
        let _ = LocalFree(Some(HLOCAL(sid_str.0 as *mut c_void)));
    }
    result
}

fn sum_dir_bytes_no_cloud(root: &Path) -> Option<u64> {
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    let first = fast_fs::read_dir(root).ok()?;
    let mut total = 0u64;
    let mut subdirs = Vec::new();
    for entry in first {
        if (entry.attrs & (FILE_ATTRIBUTE_REPARSE_POINT.0 | CLOUD_ATTRIBUTES)) != 0 {
            return None;
        }
        if entry.is_dir() {
            subdirs.push(root.join(&entry.name));
        } else {
            total = total.saturating_add(entry.size);
        }
    }
    if subdirs.len() <= 4 {
        let mut stack = subdirs;
        while let Some(dir) = stack.pop() {
            let entries = fast_fs::read_dir(&dir).ok()?;
            for entry in entries {
                if (entry.attrs & (FILE_ATTRIBUTE_REPARSE_POINT.0 | CLOUD_ATTRIBUTES)) != 0 {
                    return None;
                }
                if entry.is_dir() {
                    stack.push(dir.join(&entry.name));
                } else {
                    total = total.saturating_add(entry.size);
                }
            }
        }
        return Some(total);
    }

    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 8)
        .min(subdirs.len());
    let next_idx = AtomicUsize::new(0);
    let aborted = AtomicBool::new(false);
    let acc = AtomicU64::new(total);

    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut local_total = 0u64;
                let mut stack = Vec::new();
                while !aborted.load(Ordering::Relaxed) {
                    let i = next_idx.fetch_add(1, Ordering::Relaxed);
                    if i >= subdirs.len() {
                        break;
                    }
                    stack.push(subdirs[i].clone());
                    while let Some(dir) = stack.pop() {
                        if aborted.load(Ordering::Relaxed) {
                            break;
                        }
                        let Ok(entries) = fast_fs::read_dir(&dir) else {
                            aborted.store(true, Ordering::Relaxed);
                            break;
                        };
                        for entry in entries {
                            if (entry.attrs & (FILE_ATTRIBUTE_REPARSE_POINT.0 | CLOUD_ATTRIBUTES))
                                != 0
                            {
                                aborted.store(true, Ordering::Relaxed);
                                break;
                            }
                            if entry.is_dir() {
                                stack.push(dir.join(&entry.name));
                            } else {
                                local_total = local_total.saturating_add(entry.size);
                            }
                        }
                    }
                }
                acc.fetch_add(local_total, Ordering::Relaxed);
            });
        }
    });

    if aborted.load(Ordering::Relaxed) {
        None
    } else {
        Some(acc.load(Ordering::Relaxed))
    }
}

fn random_tag() -> String {
    const ALPHABET: &[u8; 36] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let c = RAND_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut x = t ^ c.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut out = String::with_capacity(6);
    for _ in 0..6 {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        let idx = (x.wrapping_mul(0x2545_F491_4F6C_DD1D) % 36) as usize;
        out.push(ALPHABET[idx] as char);
    }
    out
}

fn notify_shell(removed: &Path, bin_dir: &Path, is_dir: bool) {
    let rem_w: Vec<u16> = removed
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let bin_w: Vec<u16> = bin_dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let event = if is_dir { SHCNE_RMDIR } else { SHCNE_DELETE };
    // SAFETY: both buffers are NUL-terminated UTF-16 paths.
    unsafe {
        SHChangeNotify(
            event,
            SHCNF_PATHW,
            Some(rem_w.as_ptr() as *const c_void),
            None,
        );
        SHChangeNotify(
            SHCNE_UPDATEITEM,
            SHCNF_PATHW,
            Some(bin_w.as_ptr() as *const c_void),
            None,
        );
    }
}
