//! Remembers where each explorer window is and opens it there again.
//!
//! [`WindowGeometry`] keeps the frame the window has while it is neither maximized,
//! minimized nor full screen, in physical pixels with the scale they were read at. Rune
//! converts it to the units of each platform and drops a position no display shows.
use std::time::Duration;

use cajonera_core::{
    WindowGeometry,
    session::{DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH, ScreenBounds, sanitize_geometry},
};
use rune::{Tx, WakeKey, WindowPlacement};

use crate::state::AppState;

/// Moving a window reports many frames; one poll after the last of them saves it.
const SETTLE: Duration = Duration::from_millis(250);
const SETTLE_KEY: WakeKey = WakeKey::new(u64::from_be_bytes(*b"geometry"));

/// How far, in points, a reopened window may stick out before it is moved back. Snapped
/// windows on Windows overhang the work area by their invisible border.
const OVERHANG: f64 = 16.0;

/// The frame one window remembers.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowMemory {
    pub geometry: WindowGeometry,
    /// The window opened at a saved frame that is still to be checked against the displays.
    unchecked: bool,
}

impl WindowMemory {
    pub fn restored(geometry: WindowGeometry) -> Self {
        Self {
            geometry,
            unchecked: is_saved(&geometry),
        }
    }
}

/// Sessions written before geometry was captured hold zeros.
fn is_saved(geometry: &WindowGeometry) -> bool {
    geometry.width > 0 && geometry.height > 0
}

fn valid_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// The frame saved for the first window. It is needed before the window opens, so this only
/// reads that part of the session, whatever `general.session_restore` says about the tabs.
pub fn saved_for_first_window() -> WindowGeometry {
    // Scenes are fixtures: they always open at the same size.
    if std::env::args_os().any(|arg| arg == "--scene") {
        return WindowGeometry::default();
    }
    cajonera_core::config::Paths::discover()
        .ok()
        .and_then(|paths| {
            cajonera_core::config::SessionStore::new(paths.session_file()).load_geometry()
        })
        .unwrap_or_default()
}

/// What Rune needs to open a window at `geometry`; `None` opens it at the default frame.
pub fn placement(geometry: WindowGeometry) -> Option<WindowPlacement> {
    if !is_saved(&geometry) {
        return None;
    }
    let geometry = sanitize_geometry(geometry, None);
    let position = (geometry.x, geometry.y);
    let size = (geometry.width, geometry.height);
    Some(WindowPlacement {
        position,
        content_position: position,
        content_size: size,
        scale: valid_scale(geometry.scale),
        maximized: geometry.maximized,
        ..WindowPlacement::default()
    })
}

/// The frame to remember after `placement`, given the `last` one.
fn remember(last: WindowGeometry, placement: &WindowPlacement) -> WindowGeometry {
    // Neither is a frame to open at, and both end where the window was.
    if placement.minimized || placement.full_screen {
        return last;
    }
    let scale = valid_scale(placement.scale);
    let ((x, y), (width, height)) = match (placement.maximized, placement.restore) {
        (false, _) => (placement.position, placement.content_size),
        (true, Some(restore)) => restore,
        // Only Windows tells the frame under a maximized window.
        (true, None) if is_saved(&last) => {
            return WindowGeometry {
                maximized: true,
                ..last
            };
        }
        (true, None) => (
            placement.position,
            (
                (f64::from(DEFAULT_WINDOW_WIDTH) * scale) as u32,
                (f64::from(DEFAULT_WINDOW_HEIGHT) * scale) as u32,
            ),
        ),
    };
    if width == 0 || height == 0 {
        return last;
    }
    WindowGeometry {
        x,
        y,
        width,
        height,
        maximized: placement.maximized,
        scale,
    }
}

/// Smallest rectangle around every display.
fn union(displays: impl IntoIterator<Item = ScreenBounds>) -> Option<ScreenBounds> {
    let right = |b: &ScreenBounds| i64::from(b.x) + i64::from(b.width);
    let bottom = |b: &ScreenBounds| i64::from(b.y) + i64::from(b.height);
    displays
        .into_iter()
        .filter(|b| b.width > 0 && b.height > 0)
        .reduce(|a, b| {
            let (x, y) = (a.x.min(b.x), a.y.min(b.y));
            ScreenBounds {
                x,
                y,
                width: (right(&a).max(right(&b)) - i64::from(x)) as u32,
                height: (bottom(&a).max(bottom(&b)) - i64::from(y)) as u32,
            }
        })
}

/// `geometry` brought back inside `screen`, or `None` when it already fits.
fn fit(geometry: WindowGeometry, screen: ScreenBounds, overhang: f64) -> Option<WindowGeometry> {
    let over = |start: i32, length: u32, from: i32, room: u32| {
        let before = f64::from(from) - f64::from(start);
        let after = f64::from(start) + f64::from(length) - (f64::from(from) + f64::from(room));
        before.max(after) > overhang
    };
    (over(geometry.x, geometry.width, screen.x, screen.width)
        || over(geometry.y, geometry.height, screen.y, screen.height))
    .then(|| sanitize_geometry(geometry, Some(screen)))
}

/// macOS places windows in points shared by all displays; the rest use physical pixels.
fn desktop_scale(scale: f64) -> f64 {
    if cfg!(target_os = "macos") {
        valid_scale(scale)
    } else {
        1.0
    }
}

/// The displays may be smaller or fewer than when the frame was saved.
fn fit_to_displays(s: &AppState, placement: &WindowPlacement) {
    if placement.maximized || placement.minimized || placement.full_screen {
        return;
    }
    let Some(window) = &s.window else { return };
    let screen = union(rune::displays().iter().map(|display| {
        let unit = desktop_scale(display.scale);
        let ((x, y), (width, height)) = display.work_area();
        ScreenBounds {
            x: (f64::from(x) / unit) as i32,
            y: (f64::from(y) / unit) as i32,
            width: (f64::from(width) / unit) as u32,
            height: (f64::from(height) / unit) as u32,
        }
    }));
    let Some(screen) = screen else { return };
    let scale = valid_scale(placement.scale);
    let unit = desktop_scale(scale);
    let geometry = WindowGeometry {
        x: (f64::from(placement.position.0) / unit) as i32,
        y: (f64::from(placement.position.1) / unit) as i32,
        width: (f64::from(placement.content_size.0) / unit) as u32,
        height: (f64::from(placement.content_size.1) / unit) as u32,
        maximized: false,
        scale,
    };
    // Pixels per point in the units `geometry` is in.
    let density = scale / unit;
    if let Some(fitted) = fit(geometry, screen, OVERHANG * density) {
        window.resize_instant((
            (f64::from(fitted.width) / density) as f32,
            (f64::from(fitted.height) / density) as f32,
        ));
        if cfg!(target_os = "macos") {
            window.set_logical_position((f64::from(fitted.x), f64::from(fitted.y)));
        } else {
            window.set_position((fitted.x, fitted.y));
        }
    }
}

fn store(s: &mut AppState, geometry: WindowGeometry, tx: &mut Tx) {
    if geometry == s.window_memory.geometry {
        return;
    }
    s.window_memory.geometry = geometry;
    // Until the session is loaded there is nothing to save; installing it saves this too.
    if s.startup == crate::state::Startup::Ready {
        s.mark_session_dirty();
        tx.wake_after_key(SETTLE_KEY, SETTLE);
    }
}

/// `App::on_placement`: the window moved, changed size or was maximized. Never redraws.
pub fn on_placement(s: &mut AppState, placement: WindowPlacement, tx: &mut Tx) -> bool {
    if std::mem::take(&mut s.window_memory.unchecked) {
        fit_to_displays(s, &placement);
    }
    let geometry = remember(s.window_memory.geometry, &placement);
    store(s, geometry, tx);
    false
}

/// `App::on_window_geometry`, for Wayland: it hides positions, so `on_placement` never runs
/// there and only the size and the maximized state can be remembered.
#[cfg(target_os = "linux")]
pub fn on_wayland_geometry(s: &mut AppState, window: rune::WindowGeometry, tx: &mut Tx) -> bool {
    // Before it is on an output the window has neither its scale nor its size.
    if window.has_output {
        let last = s.window_memory.geometry;
        let placement = WindowPlacement {
            position: (last.x, last.y),
            content_size: window.physical_size,
            scale: window.scale_factor,
            maximized: window.maximized,
            full_screen: window.full_screen,
            ..WindowPlacement::default()
        };
        store(s, remember(last, &placement), tx);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Startup;
    use cajonera_core::{
        ViewMode,
        config::SessionStore,
        session::{SessionRestoreMode, restore},
    };

    const SCREEN: ScreenBounds = ScreenBounds {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
    };

    fn at(x: i32, y: i32, width: u32, height: u32) -> WindowGeometry {
        WindowGeometry {
            x,
            y,
            width,
            height,
            maximized: false,
            scale: 1.0,
        }
    }

    fn live(position: (i32, i32), content_size: (u32, u32)) -> WindowPlacement {
        WindowPlacement {
            position,
            content_size,
            scale: 1.0,
            ..WindowPlacement::default()
        }
    }

    #[test]
    fn a_session_without_geometry_opens_at_the_default_frame() {
        assert_eq!(placement(WindowGeometry::default()), None);
        assert!(!WindowMemory::restored(WindowGeometry::default()).unchecked);
    }

    #[test]
    fn a_remembered_frame_opens_at_the_same_place() {
        let mut window = live((-1500, 80), (1337, 777));
        window.scale = 1.5;
        let saved = remember(WindowGeometry::default(), &window);
        let opened = placement(saved).unwrap();
        assert_eq!(opened.position, window.position);
        assert_eq!(opened.content_size, window.content_size);
        assert_eq!(opened.scale, 1.5);
        assert!(!opened.maximized);
    }

    #[test]
    fn maximizing_keeps_the_frame_underneath() {
        let last = at(100, 50, 1200, 800);
        let mut window = live((-8, -8), (1920, 1040));
        window.maximized = true;
        let maximized = WindowGeometry {
            maximized: true,
            ..last
        };
        assert_eq!(remember(last, &window), maximized);
        assert!(placement(maximized).unwrap().maximized);
        // Windows reports that frame itself.
        window.restore = Some(((300, 200), (900, 600)));
        assert_eq!(
            remember(last, &window),
            WindowGeometry {
                maximized: true,
                ..at(300, 200, 900, 600)
            }
        );
        // Nothing known: never the size of the maximized window.
        window.restore = None;
        let unknown = remember(WindowGeometry::default(), &window);
        assert_eq!(
            (unknown.width, unknown.height),
            (DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT)
        );
    }

    #[test]
    fn minimized_and_full_screen_windows_change_nothing() {
        let last = at(100, 50, 1200, 800);
        let mut window = live((-32000, -32000), (0, 0));
        assert_eq!(remember(last, &window), last);
        window.minimized = true;
        assert_eq!(remember(last, &window), last);
        window = live((0, 0), (1920, 1080));
        window.full_screen = true;
        assert_eq!(remember(last, &window), last);
    }

    #[test]
    fn a_smaller_screen_shrinks_and_moves_the_window() {
        let fitted = fit(at(2000, 900, 2400, 1300), SCREEN, OVERHANG).unwrap();
        assert_eq!((fitted.width, fitted.height), (1920, 1040));
        assert_eq!((fitted.x, fitted.y), (0, 0));
        let moved = fit(at(1500, 700, 1100, 720), SCREEN, OVERHANG).unwrap();
        assert_eq!((moved.x, moved.y), (820, 320));
        assert_eq!((moved.width, moved.height), (1100, 720));
    }

    #[test]
    fn a_window_that_fits_stays_even_when_snapped_or_across_displays() {
        assert_eq!(fit(at(100, 50, 1200, 800), SCREEN, OVERHANG), None);
        // Snapped to the left half, with the invisible border outside.
        assert_eq!(fit(at(-7, 0, 960, 1040), SCREEN, OVERHANG), None);
        let left = ScreenBounds { x: -1920, ..SCREEN };
        let both = union([SCREEN, left]).unwrap();
        assert_eq!((both.x, both.width), (-1920, 3840));
        assert_eq!(fit(at(-600, 50, 1200, 800), both, OVERHANG), None);
        assert!(union([]).is_none());
    }

    #[test]
    fn moving_the_window_saves_it_for_either_restore_mode() {
        let root = tempfile::tempdir().unwrap();
        let mut s = AppState::default();
        s.workspace.open_tab(root.path(), ViewMode::Details);
        let store = SessionStore::new(root.path().join("session.toml"));
        s.windows.set_saver(crate::state::SessionSaver::start(
            store.clone(),
            Duration::ZERO,
        ));
        let mut tx = Tx::default();
        // While the session loads, the frame is only kept.
        assert!(!on_placement(&mut s, live((5, 5), (1000, 700)), &mut tx));
        assert!(!s.session_dirty);
        s.startup = Startup::Ready;
        assert!(!on_placement(&mut s, live((40, 60), (1000, 700)), &mut tx));
        assert!(s.session_dirty);
        s.schedule_session_save();
        // The same frame again writes nothing.
        on_placement(&mut s, live((40, 60), (1000, 700)), &mut tx);
        assert!(!s.session_dirty);
        drop(s);

        let saved = at(40, 60, 1000, 700);
        assert_eq!(store.load_geometry(), Some(saved));
        let session = store.load().snapshot.unwrap();
        for mode in [SessionRestoreMode::Last, SessionRestoreMode::Home] {
            assert_eq!(restore(&session, mode, root.path()).window, saved);
        }
    }
}
