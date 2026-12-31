//! Minimal native Windows shell bridges: the Share sheet and shell thumbnails.
//!
//! Both `cajonera` and `cajonera-core` keep `#![forbid(unsafe_code)]`; this crate
//! isolates the Win32/WinRT interop needed for `IDataTransferManagerInterop`.

use std::io;
use std::path::PathBuf;

#[cfg(windows)]
pub mod fast_fs;
#[cfg(windows)]
pub mod fast_recycle;
#[cfg(windows)]
pub mod in_use;

/// Open the native Windows Share sheet for `paths`.
///
/// On Windows, this must be called from the UI thread while Cajonera's window
/// is in the foreground.
#[cfg(windows)]
pub fn share_paths(paths: &[PathBuf]) -> io::Result<()> {
    imp::share_paths(paths)
}

/// Non-Windows stub returning `Unsupported`.
#[cfg(not(windows))]
pub fn share_paths(_paths: &[PathBuf]) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "native share sheet is only available on Windows",
    ))
}

/// Current physical desktop cursor position on Windows, even while dragging
/// outside every application window.
#[cfg(windows)]
pub fn cursor_screen_position() -> Option<(i32, i32)> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pt = POINT::default();
    // SAFETY: `pt` is a valid out-pointer to a stack-allocated `POINT`.
    unsafe { GetCursorPos(&mut pt).ok()? };
    Some((pt.x, pt.y))
}

/// Non-Windows stub (Wayland hides global pointer coordinates).
#[cfg(not(windows))]
pub fn cursor_screen_position() -> Option<(i32, i32)> {
    None
}

/// Make `owner` own `window`, two top-level window handles of this process: the system then
/// keeps `window` above it, and hides it when `owner` is minimized.
#[cfg(windows)]
pub fn set_window_owner(window: isize, owner: isize) -> io::Result<()> {
    use windows::Win32::Foundation::{GetLastError, HWND, SetLastError, WIN32_ERROR};
    use windows::Win32::UI::WindowsAndMessaging::{GWLP_HWNDPARENT, SetWindowLongPtrW};
    // SAFETY: plain calls on window handles, which the system validates. The previous owner
    // may be null, so only the last error tells a failure.
    unsafe {
        SetLastError(WIN32_ERROR(0));
        if SetWindowLongPtrW(HWND(window as *mut _), GWLP_HWNDPARENT, owner) == 0 {
            let error = GetLastError();
            if error != WIN32_ERROR(0) {
                return Err(io::Error::from_raw_os_error(error.0 as i32));
            }
        }
    }
    Ok(())
}

/// Memory committed by this process alone, in bytes.
#[cfg(windows)]
pub fn private_bytes() -> Option<u64> {
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    // SAFETY: the pseudo handle needs no closing, and `counters` is valid for `size` bytes;
    // the extended structure starts with the basic one, as the function documents.
    unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
            size,
        )
        .ok()?;
    }
    Some(counters.PrivateUsage as u64)
}

/// The shell's thumbnail for `path` (the one Explorer shows), as `(width, height, rgba)`
/// fitting a `max_edge` square. Fails when no thumbnail provider handles the file.
///
/// Blocks: call it from a worker thread.
#[cfg(windows)]
pub fn shell_thumbnail(path: &std::path::Path, max_edge: u32) -> io::Result<(u32, u32, Vec<u8>)> {
    thumbnail::shell_thumbnail(path, max_edge, false)
}

/// Fast-path lookup in the Windows shell thumbnail cache (`SIIGBF_INCACHEONLY`).
///
/// Returns immediately if Explorer/Windows already cached a thumbnail for `path`,
/// or fails without invoking slow video/codec extractors.
#[cfg(windows)]
pub fn shell_thumbnail_cached(
    path: &std::path::Path,
    max_edge: u32,
) -> io::Result<(u32, u32, Vec<u8>)> {
    thumbnail::shell_thumbnail(path, max_edge, true)
}

/// The icon the shell shows for `path`, as `(width, height, straight rgba)` in a
/// `max_edge` square; for a shortcut, the icon of its target. Fails for a program without
/// an icon of its own.
///
/// Blocks: call it from a worker thread.
#[cfg(windows)]
pub fn shell_icon(path: &std::path::Path, max_edge: u32) -> io::Result<(u32, u32, Vec<u8>)> {
    thumbnail::shell_icon(path, max_edge)
}

/// The path a shortcut (`.lnk`) points to, as it was saved: nothing is searched for when the
/// target moved. Fails for a target without a path, such as the Control Panel.
///
/// Blocks: call it from a worker thread.
#[cfg(windows)]
pub fn shortcut_target(path: &std::path::Path) -> io::Result<std::path::PathBuf> {
    thumbnail::shortcut_target(path)
}

#[cfg(windows)]
mod thumbnail {
    use std::ffi::{OsString, c_void};
    use std::io;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};

    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, GetDIBits, GetObjectW, HBITMAP, HGDIOBJ,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize, IPersistFile, STGM_READ,
    };
    use windows::Win32::UI::Shell::{
        ExtractIconExW, IShellItemImageFactory, IShellLinkW, SHCreateItemFromParsingName, SIIGBF,
        SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_INCACHEONLY, SIIGBF_THUMBNAILONLY, ShellLink,
    };
    use windows::core::{Interface, PCWSTR};

    struct ComGuard(bool);

    impl ComGuard {
        fn init() -> Self {
            // SAFETY: no reserved pointer; a failure (already MTA) is not uninitialized.
            Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: balances the successful CoInitializeEx on this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    thread_local! {
        // Keep COM STA initialized for the lifetime of each thumbnail worker thread so
        // Media Foundation / Shell thumbnail provider DLLs stay loaded across calls.
        static THREAD_COM: ComGuard = ComGuard::init();
    }

    fn ensure_com() {
        THREAD_COM.with(|_| {});
    }

    struct Bitmap(HBITMAP);

    impl Drop for Bitmap {
        fn drop(&mut self) {
            // SAFETY: GetImage transferred ownership of this bitmap to us.
            let _ = unsafe { DeleteObject(HGDIOBJ(self.0.0)) };
        }
    }

    pub(super) fn shell_thumbnail(
        path: &Path,
        max_edge: u32,
        cache_only: bool,
    ) -> io::Result<(u32, u32, Vec<u8>)> {
        // SIIGBF_BIGGERSIZEOK lets the shell return a larger cached thumbnail directly
        // instead of re-extracting or rescaling; the caller downscales to the target class.
        let mut flags = SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK;
        if cache_only {
            flags |= SIIGBF_INCACHEONLY;
        }
        shell_image(&wide(path), max_edge, flags, true)
    }

    pub(super) fn shell_icon(path: &Path, max_edge: u32) -> io::Result<(u32, u32, Vec<u8>)> {
        let name = wide(path);
        let is_program = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("scr"));
        // SAFETY: `name` is NUL-terminated; index -1 without buffers only counts icons.
        if is_program && unsafe { ExtractIconExW(PCWSTR(name.as_ptr()), -1, None, None, 0) } == 0 {
            return Err(io::Error::other("the program has no icon"));
        }
        let (width, height, mut data) = shell_image(&name, max_edge, SIIGBF_ICONONLY, false)?;
        let pixels = data.as_chunks_mut::<4>().0;
        // Old icons carry no alpha at all.
        let opaque = pixels.iter().all(|pixel| pixel[3] == 0);
        for pixel in pixels {
            if opaque {
                pixel[3] = 255;
                continue;
            }
            // The shell returns premultiplied colors.
            let alpha = u16::from(pixel[3]).max(1);
            for channel in &mut pixel[..3] {
                *channel = (u16::from(*channel) * 255 / alpha).min(255) as u8;
            }
        }
        Ok((width, height, data))
    }

    pub(super) fn shortcut_target(path: &Path) -> io::Result<PathBuf> {
        ensure_com();
        let name = wide(path);
        let mut target = [0u16; 1024];
        // SAFETY: `name` is NUL-terminated and outlives the call, `target` is a writable
        // buffer whose length the binding passes, and the find data is optional.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(io::Error::other)?;
            link.cast::<IPersistFile>()
                .and_then(|file| file.Load(PCWSTR(name.as_ptr()), STGM_READ))
                .map_err(io::Error::other)?;
            link.GetPath(&mut target, std::ptr::null_mut(), 0)
                .map_err(io::Error::other)?;
        }
        let end = target.iter().position(|&unit| unit == 0).unwrap_or(0);
        if end == 0 {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(PathBuf::from(OsString::from_wide(&target[..end])))
    }

    fn wide(path: &Path) -> Vec<u16> {
        // The shell rejects verbatim (`\\?\`) names and `/` separators; collecting the
        // components rewrites those as `\`.
        let path: PathBuf = dunce::simplified(path).components().collect();
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    fn shell_image(
        name: &[u16],
        max_edge: u32,
        source: SIIGBF,
        force_opaque: bool,
    ) -> io::Result<(u32, u32, Vec<u8>)> {
        ensure_com();
        let edge = max_edge as i32;
        // SAFETY: `name` is NUL-terminated and outlives the call.
        let factory: IShellItemImageFactory =
            unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None) }
                .map_err(io::Error::other)?;
        // SAFETY: plain by-value arguments.
        let bitmap = Bitmap(
            unsafe { factory.GetImage(SIZE { cx: edge, cy: edge }, source) }
                .map_err(io::Error::other)?,
        );
        pixels(&bitmap, force_opaque)
    }

    fn pixels(bitmap: &Bitmap, force_opaque: bool) -> io::Result<(u32, u32, Vec<u8>)> {
        let mut info = BITMAP::default();
        // SAFETY: the buffer is a BITMAP of exactly the size passed.
        let read = unsafe {
            GetObjectW(
                HGDIOBJ(bitmap.0.0),
                size_of::<BITMAP>() as i32,
                Some((&raw mut info).cast::<c_void>()),
            )
        };
        let (width, height) = (info.bmWidth, info.bmHeight.saturating_abs());
        if read == 0 || !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
            return Err(io::Error::other("unusable thumbnail bitmap"));
        }
        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative height asks for top-down rows.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = vec![0u8; width as usize * height as usize * 4];
        // SAFETY: a memory DC needs no source DC and is deleted below.
        let dc = unsafe { CreateCompatibleDC(None) };
        // SAFETY: `data` holds `height` rows of `width` 32-bit pixels, as `header` asks.
        let lines = unsafe {
            GetDIBits(
                dc,
                bitmap.0,
                0,
                height as u32,
                Some(data.as_mut_ptr().cast::<c_void>()),
                &mut header,
                DIB_RGB_COLORS,
            )
        };
        // SAFETY: created above and no longer used.
        let _ = unsafe { DeleteDC(dc) };
        if lines != height {
            return Err(io::Error::other("could not read thumbnail bitmap"));
        }
        // BGRA to RGBA (and force opaque alpha for video frames whose alpha is often 0).
        if force_opaque {
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
                pixel[3] = 255;
            }
        } else {
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        Ok((width as u32, height as u32, data))
    }
}

#[cfg(windows)]
mod imp {
    use std::cell::RefCell;
    use std::io;
    use std::path::PathBuf;

    use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::{IStorageItem, StorageFile, StorageFolder};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::UI::Shell::IDataTransferManagerInterop;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    use windows::core::{HSTRING, Interface};
    use windows_collections::IIterable;

    thread_local! {
        static REGISTRATION: RefCell<Option<(DataTransferManager, i64)>> = const { RefCell::new(None) };
    }

    fn share_title(paths: &[PathBuf]) -> String {
        if paths.len() == 1 {
            paths[0]
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| paths[0].to_string_lossy().into_owned())
        } else {
            format!("{} items", paths.len())
        }
    }

    fn own_foreground_window() -> io::Result<HWND> {
        // SAFETY: Win32 query functions take no borrowed memory and return handles/ids by value.
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.0.is_null() {
            return Err(io::Error::other("no active foreground window"));
        }
        let mut pid = 0u32;
        // SAFETY: `pid` is a valid out-pointer for the duration of the call.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid != std::process::id() {
            return Err(io::Error::other(
                "foreground window does not belong to Cajonera",
            ));
        }
        Ok(hwnd)
    }

    fn resolve_storage_items(paths: &[PathBuf]) -> Vec<Option<IStorageItem>> {
        let mut items = Vec::with_capacity(paths.len());
        for path in paths {
            let clean = dunce::simplified(path);
            let hpath = HSTRING::from(clean.as_os_str());
            let is_dir = std::fs::metadata(clean).is_ok_and(|meta| meta.is_dir());
            let item = if is_dir {
                StorageFolder::GetFolderFromPathAsync(&hpath)
                    .and_then(|op| op.join())
                    .and_then(|folder| folder.cast::<IStorageItem>())
            } else {
                StorageFile::GetFileFromPathAsync(&hpath)
                    .and_then(|op| op.join())
                    .and_then(|file| file.cast::<IStorageItem>())
            };
            if let Ok(item) = item {
                items.push(Some(item));
            }
        }
        items
    }

    pub(super) fn share_paths(paths: &[PathBuf]) -> io::Result<()> {
        if paths.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "no items selected to share",
            ));
        }

        let hwnd = own_foreground_window()?;
        let owned_paths = paths.to_vec();
        let title = share_title(&owned_paths);

        // SAFETY: Called on the UI thread that owns `hwnd`; `CoUninitialize` is skipped
        // when the thread is already initialized in another apartment.
        let init_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let interop: IDataTransferManagerInterop =
            windows::core::factory::<DataTransferManager, IDataTransferManagerInterop>()
                .map_err(|e| io::Error::other(e.to_string()))?;

        // SAFETY: `hwnd` was verified to belong to this process and `interop` is valid.
        let manager: DataTransferManager =
            unsafe { interop.GetForWindow(hwnd) }.map_err(|e| io::Error::other(e.to_string()))?;

        REGISTRATION.with(|slot| {
            if let Some((prev_manager, prev_token)) = slot.borrow_mut().take() {
                let _ = prev_manager.RemoveDataRequested(prev_token);
            }
        });

        let handler = TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(
            move |_sender, args| {
                let Some(args) = args.as_ref() else {
                    return Ok(());
                };
                let request = args.Request()?;
                let data = request.Data()?;
                data.Properties()?
                    .SetTitle(&HSTRING::from(title.as_str()))?;
                let deferral = request.GetDeferral()?;
                let paths = owned_paths.clone();
                std::thread::spawn(move || {
                    // SAFETY: Dedicated worker thread initialized as MTA for WinRT storage queries.
                    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                    let items = resolve_storage_items(&paths);
                    if !items.is_empty() {
                        let iterable: IIterable<IStorageItem> = items.into();
                        let _ = data.SetStorageItemsReadOnly(&iterable);
                    } else {
                        let _ = request.FailWithDisplayText(&HSTRING::from(
                            "Could not access the selected items to share.",
                        ));
                    }
                    let _ = deferral.Complete();
                    if hr.is_ok() {
                        // SAFETY: Balances the successful `CoInitializeEx` on this thread.
                        unsafe { CoUninitialize() };
                    }
                });
                Ok(())
            },
        );

        let token = manager
            .DataRequested(&handler)
            .map_err(|e| io::Error::other(e.to_string()))?;

        REGISTRATION.with(|slot| {
            *slot.borrow_mut() = Some((manager.clone(), token));
        });

        // SAFETY: `hwnd` belongs to this process and its DataTransferManager has our handler.
        let show_result = unsafe { interop.ShowShareUIForWindow(hwnd) };
        if let Err(error) = show_result {
            REGISTRATION.with(|slot| {
                if let Some((prev_manager, prev_token)) = slot.borrow_mut().take() {
                    let _ = prev_manager.RemoveDataRequested(prev_token);
                }
            });
            if init_hr.is_ok() {
                // SAFETY: Balances the successful `CoInitializeEx` above on failure.
                unsafe { CoUninitialize() };
            }
            return Err(io::Error::other(error.to_string()));
        }

        // Balance `CoInitializeEx` only when we incremented the ref count.
        // Note: winit already initialized OLE/COM on the UI thread, so this is typically S_FALSE.
        if init_hr.is_ok() {
            // SAFETY: Balances the successful `CoInitializeEx` on this thread.
            unsafe { CoUninitialize() };
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn share_title_handles_single_and_multiple_paths() {
            assert_eq!(
                share_title(&[PathBuf::from(r"C:\tmp\report.pdf")]),
                "report.pdf"
            );
            assert_eq!(
                share_title(&[
                    PathBuf::from(r"C:\tmp\a.txt"),
                    PathBuf::from(r"C:\tmp\b.txt"),
                ]),
                "2 items"
            );
        }

        #[test]
        fn empty_selection_is_rejected() {
            let err = share_paths(&[]).expect_err("empty paths must error");
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        }
    }
}

/// Network and drive metadata from Win32, isolated from the safe core.
#[cfg(windows)]
pub mod volumes;

/// High-throughput `FindFirstFileExW` directory enumeration for global search.
#[cfg(windows)]
pub mod fast_scan;

/// `Win+E` listener.
#[cfg(windows)]
pub mod win_e;

/// Native Windows SMB connections, Credential Manager, and WNet discovery.
#[cfg(windows)]
pub mod network;

/// Tell the Windows shell that per-user file associations changed.
#[cfg(windows)]
pub fn notify_associations_changed() {
    use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
    // SAFETY: association notifications require no item pointers.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}
