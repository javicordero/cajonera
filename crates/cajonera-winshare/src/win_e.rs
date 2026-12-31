//! Listener for `Win+E`, for the Windows versions that open File Explorer without asking
//! the registry.
//!
//! A low-level keyboard hook sees every key before the program that has the focus, so its
//! callback only compares key codes: it stores nothing, allocates nothing and leaves the
//! launch to another thread.
//!
//! The E of `Win+E` is swallowed and replaced with a private `Win+`[`PRIVATE_KEY`] hotkey.
//! Windows lets the program that receives a hotkey bring a window to the front, and it does
//! not open the Start menu when the Windows key goes up after another key.
//!
//! Windows does not send the hook the keys pressed in a program that runs as administrator.

use std::cell::Cell;
use std::ffi::{OsStr, OsString, c_void};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, GetCurrentProcess, GetCurrentThread, OpenProcess,
    OpenProcessToken, PROCESS_INFORMATION, PROCESS_SYNCHRONIZE, STARTUPINFOW, SetThreadPriority,
    THREAD_PRIORITY_HIGHEST, WaitForSingleObject,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_KEYUP, MOD_NOREPEAT, MOD_WIN, RegisterHotKey, SendInput, VIRTUAL_KEY, VK_CONTROL,
    VK_E, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, FindWindowExW, GetMessageW, GetWindowThreadProcessId, HC_ACTION, HHOOK,
    HWND_MESSAGE, KBDLLHOOKSTRUCT, MSG, PostMessageW, PostQuitMessage, RegisterClassW,
    SetCoalescableTimer, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CLOSE, WM_DESTROY, WM_HOTKEY, WM_KEYDOWN, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSW,
};
use windows::core::{PCWSTR, PWSTR, w};

/// The hidden window a listener is found and closed by, one per session.
const CLASS: PCWSTR = w!("CajoneraWinEListener");
/// A key code that no keyboard sends.
const PRIVATE_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0x9F);
const HOTKEY_ID: i32 = 1;
const TIMER_ID: usize = 1;
/// Windows drops a hook that once answered late, and says nothing. Installing it again is
/// the only way to be sure it is there.
const REHOOK_MS: u32 = 5 * 60 * 1000;
const REHOOK_TOLERANCE_MS: u32 = 60 * 1000;
/// Longer than the slowest key repeat, so a later press counts as a new one even when the
/// release never arrived, as happens when the session is locked.
const REPEAT_MS: u32 = 1500;

/// What to do with one key event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Verdict {
    Pass,
    Swallow,
    Open,
}

/// An E press that was taken, by the time of its last event.
#[derive(Clone, Copy, Debug, Default)]
struct Combo {
    taken: Option<u32>,
}

impl Combo {
    /// `win` and `other` say whether the Windows key and any other modifier are down.
    fn key(&mut self, key: u16, down: bool, time: u32, win: bool, other: bool) -> Verdict {
        if key != VK_E.0 {
            return Verdict::Pass;
        }
        let taken = self
            .taken
            .take()
            .is_some_and(|last| time.wrapping_sub(last) < REPEAT_MS);
        if !down {
            return if taken {
                Verdict::Swallow
            } else {
                Verdict::Pass
            };
        }
        if !win || other {
            return Verdict::Pass;
        }
        self.taken = Some(time);
        if taken {
            Verdict::Swallow
        } else {
            Verdict::Open
        }
    }
}

thread_local! {
    static COMBO: Cell<Combo> = const { Cell::new(Combo { taken: None }) };
    /// Set by the hook, so the private hotkey does nothing when another program sends it.
    static PENDING: Cell<bool> = const { Cell::new(false) };
    static HOOK: Cell<Option<HHOOK>> = const { Cell::new(None) };
}

fn is_down(key: VIRTUAL_KEY) -> bool {
    // SAFETY: reads the state of one key.
    unsafe { GetAsyncKeyState(i32::from(key.0)) < 0 }
}

fn send_private_key() -> bool {
    let event = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: PRIVATE_KEY,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let events = [event(KEYBD_EVENT_FLAGS(0)), event(KEYEVENTF_KEYUP)];
    // SAFETY: two initialized keyboard events and their size.
    unsafe { SendInput(&events, size_of::<INPUT>() as i32) == events.len() as u32 }
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, Windows passes a valid KBDLLHOOKSTRUCT.
        let event = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if event.vkCode == u32::from(VK_E.0) {
            let down = matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let mut combo = COMBO.get();
            let verdict = combo.key(
                VK_E.0,
                down,
                event.time,
                is_down(VK_LWIN) || is_down(VK_RWIN),
                is_down(VK_CONTROL) || is_down(VK_MENU) || is_down(VK_SHIFT),
            );
            match verdict {
                Verdict::Pass => COMBO.set(combo),
                Verdict::Swallow => {
                    COMBO.set(combo);
                    return LRESULT(1);
                }
                Verdict::Open => {
                    PENDING.set(true);
                    if send_private_key() {
                        COMBO.set(combo);
                        return LRESULT(1);
                    }
                    // File Explorer is better than nothing.
                    PENDING.set(false);
                }
            }
        }
    }
    // SAFETY: passes the event on unchanged.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn module() -> io::Result<HINSTANCE> {
    // SAFETY: the handle of this program, which is not released.
    Ok(unsafe { GetModuleHandleW(None) }?.into())
}

fn install_hook() -> io::Result<()> {
    // SAFETY: `on_key` has the signature of the hook and lives as long as the program.
    let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), Some(module()?), 0) }?;
    remove_hook();
    HOOK.set(Some(hook));
    Ok(())
}

fn remove_hook() {
    if let Some(hook) = HOOK.take() {
        // SAFETY: installed by this thread and removed once. It fails if Windows dropped it.
        let _ = unsafe { UnhookWindowsHookEx(hook) };
    }
}

unsafe extern "system" fn on_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TIMER => {
            // The old hook stays when the new one fails.
            let _ = install_hook();
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: ends the loop of this thread.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // WM_CLOSE destroys the window.
        // SAFETY: default handling of the message as it came.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// Starts `program` at each `Win+E` until [`stop`] is called or the session ends.
///
/// Returns at once, without an error, when another listener is running.
pub fn listen(program: &Path) -> io::Result<()> {
    if find().is_some() {
        return Ok(());
    }
    let instance = module()?;
    let class = WNDCLASSW {
        lpfnWndProc: Some(on_message),
        hInstance: instance,
        lpszClassName: CLASS,
        ..Default::default()
    };
    // SAFETY: a message-only window of a class registered here, used by this thread alone.
    // The hotkey, the timer and the hook belong to the thread and end with it.
    unsafe {
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance),
            None,
        )?;
        // Also fails when a second listener started at the same time: only one stays.
        let ready = RegisterHotKey(
            Some(window),
            HOTKEY_ID,
            MOD_WIN | MOD_NOREPEAT,
            u32::from(PRIVATE_KEY.0),
        )
        .map_err(io::Error::from)
        .and_then(|()| install_hook());
        if let Err(error) = ready {
            let _ = DestroyWindow(window);
            return Err(error);
        }
        SetCoalescableTimer(Some(window), TIMER_ID, REHOOK_MS, None, REHOOK_TOLERANCE_MS);
        // Every key of the system waits for this thread.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if message.message == WM_HOTKEY {
                if PENDING.take() {
                    let program = program.to_path_buf();
                    let _ = std::thread::Builder::new().spawn(move || {
                        let _ = open(&program);
                    });
                }
                continue;
            }
            DispatchMessageW(&message);
        }
    }
    remove_hook();
    Ok(())
}

/// The window of the listener that runs in this session.
fn find() -> Option<HWND> {
    // SAFETY: looks for a message-only window by its class.
    unsafe { FindWindowExW(Some(HWND_MESSAGE), None, CLASS, PCWSTR::null()) }
        .ok()
        .filter(|window| !window.is_invalid())
}

/// Whether a listener runs in this session.
pub fn is_running() -> bool {
    find().is_some()
}

/// Closes the listener and waits until its program file can be replaced.
pub fn stop() -> io::Result<()> {
    let Some(window) = find() else {
        return Ok(());
    };
    let mut id = 0;
    // SAFETY: `id` is written during the call. The process handle is closed below.
    unsafe {
        GetWindowThreadProcessId(window, Some(&mut id));
        let process = OpenProcess(PROCESS_SYNCHRONIZE, false, id)?;
        let process = Owned(process);
        PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0))?;
        if WaitForSingleObject(process.0, 5000) != WAIT_OBJECT_0 {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
    }
    Ok(())
}

/// Waits until a listener that was just started answers, for up to `limit`.
pub fn wait_until_running(limit: Duration) -> bool {
    let start = std::time::Instant::now();
    while !is_running() {
        if start.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

/// Whether this process runs as administrator. A listener started from it would open
/// Cajonera as administrator too.
pub fn is_elevated() -> bool {
    let mut elevation = TOKEN_ELEVATION::default();
    let mut size = 0;
    process_token().is_ok_and(|token| {
        // SAFETY: the buffer has the size of the structure that is asked for.
        unsafe {
            GetTokenInformation(
                token.0,
                TokenElevation,
                Some((&raw mut elevation).cast()),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut size,
            )
        }
        .is_ok()
            && elevation.TokenIsElevated != 0
    })
}

/// A handle that is closed when it goes.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: owned here and closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn process_token() -> io::Result<Owned> {
    let mut token = HANDLE::default();
    // SAFETY: the handle is written during the call and owned from then on.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }?;
    Ok(Owned(token))
}

/// The environment a program started from the desktop gets now. The listener runs for the
/// whole session, and the variables it started with can be old.
struct Environment(*mut c_void);

impl Environment {
    fn current() -> io::Result<Self> {
        let mut block = std::ptr::null_mut();
        // SAFETY: the block is written during the call and owned from then on.
        unsafe { CreateEnvironmentBlock(&mut block, Some(process_token()?.0), false) }?;
        Ok(Self(block))
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        // SAFETY: made by CreateEnvironmentBlock and released once.
        let _ = unsafe { DestroyEnvironmentBlock(self.0) };
    }
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// Starts `program` with the arguments `args`, which must need no quotes, and lets it come to
/// the front.
fn start(program: &Path, args: &str, folder: Option<PathBuf>) -> io::Result<()> {
    let mut command = OsString::from("\"");
    command.push(program);
    command.push("\"");
    if !args.is_empty() {
        command.push(" ");
        command.push(args);
    }
    let mut command = wide(&command);
    let program = wide(program.as_os_str());
    let folder = folder.map(|folder| wide(folder.as_os_str()));
    let environment = Environment::current()?;
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: the strings end in zero and outlive the call, and the command line is writable.
    // Both handles are owned from then on.
    unsafe {
        CreateProcessW(
            PCWSTR(program.as_ptr()),
            Some(PWSTR(command.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_UNICODE_ENVIRONMENT,
            Some(environment.0),
            folder
                .as_ref()
                .map_or(PCWSTR::null(), |folder| PCWSTR(folder.as_ptr())),
            &startup,
            &mut process,
        )?;
        let _process = Owned(process.hProcess);
        let _thread = Owned(process.hThread);
        let _ = AllowSetForegroundWindow(process.dwProcessId);
    }
    Ok(())
}

fn open(program: &Path) -> io::Result<()> {
    start(
        program,
        "",
        std::env::var_os("USERPROFILE").map(PathBuf::from),
    )
}

/// Starts `program` as a listener, apart from this process: it inherits no handle and keeps no
/// folder of the user in use.
pub fn start_listener(program: &Path, args: &str) -> io::Result<()> {
    start(
        program,
        args,
        std::env::var_os("SystemRoot").map(PathBuf::from),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const E: u16 = VK_E.0;

    #[test]
    fn takes_win_e_once_with_its_repeats_and_its_release() {
        let mut combo = Combo::default();
        assert_eq!(combo.key(E, true, 100, true, false), Verdict::Open);
        assert_eq!(combo.key(E, true, 600, true, false), Verdict::Swallow);
        assert_eq!(combo.key(E, true, 630, true, false), Verdict::Swallow);
        assert_eq!(combo.key(E, false, 700, true, false), Verdict::Swallow);
        assert_eq!(combo.key(E, true, 800, true, false), Verdict::Open);
    }

    #[test]
    fn leaves_every_other_key_alone() {
        let mut combo = Combo::default();
        assert_eq!(combo.key(E, true, 1, false, false), Verdict::Pass);
        assert_eq!(combo.key(E, false, 2, false, false), Verdict::Pass);
        assert_eq!(combo.key(E, true, 3, true, true), Verdict::Pass);
        assert_eq!(combo.key(b'D'.into(), true, 4, true, false), Verdict::Pass);
    }

    #[test]
    fn typing_goes_on_after_the_windows_key_goes_up_first() {
        let mut combo = Combo::default();
        assert_eq!(combo.key(E, true, 100, true, false), Verdict::Open);
        assert_eq!(combo.key(E, true, 600, false, false), Verdict::Pass);
        assert_eq!(combo.key(E, false, 700, false, false), Verdict::Pass);
        assert_eq!(combo.key(E, true, 800, false, false), Verdict::Pass);
    }

    #[test]
    fn a_lost_release_does_not_eat_the_next_press() {
        let mut combo = Combo::default();
        assert_eq!(combo.key(E, true, 100, true, false), Verdict::Open);
        assert_eq!(combo.key(E, true, 9000, true, false), Verdict::Open);
        assert_eq!(combo.key(E, true, 20_000, false, false), Verdict::Pass);
        // The clock of the events wraps around.
        let mut combo = Combo::default();
        assert_eq!(
            combo.key(E, true, u32::MAX - 10, true, false),
            Verdict::Open
        );
        assert_eq!(combo.key(E, true, 20, true, false), Verdict::Swallow);
    }
}
