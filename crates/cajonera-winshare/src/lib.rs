//! Minimal native Windows Share sheet bridge.
//!
//! Both `cajonera` and `cajonera-core` keep `#![forbid(unsafe_code)]`; this crate
//! isolates the Win32/WinRT interop needed for `IDataTransferManagerInterop`.

use std::io;
use std::path::PathBuf;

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
