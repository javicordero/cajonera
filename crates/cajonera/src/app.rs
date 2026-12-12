//! Rune app hooks: core startup, the Wake adapter and the root view.

use std::sync::Arc;

use cajonera_core::config::Paths;
use cajonera_core::{Config, CoreHandle, Wake};
use rune::{Cx, El, Waker};

use crate::state::{AppState, Startup};
use crate::views::shell::{self, ShellView};

/// Bridges the core's Wake contract to Rune's waker.
struct RuneWake(Waker);

impl Wake for RuneWake {
    fn wake(&self) {
        (self.0)();
    }
}

/// AppSpec setup: pick the locale, build the startup shell and start the core.
///
/// Nothing heavy runs here: the core only spawns its (blocked) workers, and config /
/// session files are read from `App::on_ready`, after the first frame.
pub fn setup(state: &mut AppState, waker: Waker) {
    crate::i18n::init(None);
    if state.startup != Startup::Pending {
        // A headless scene already built its shell, home and listing data and
        // marked startup Ready. Do not read user config/session or start core
        // threads: the snapshot must be deterministic and touch nothing personal.
        // English is pinned so the environment's locale never changes a snap.
        crate::i18n::set_language(crate::i18n::Locale::En);
        return;
    }
    state.shell = ShellView::from_state(state);
    state.home = crate::state::home_dir();

    let mut config = Config::default();
    match Paths::discover() {
        Ok(paths) => {
            config.thumb_cache = Some(paths.cache_dir().join("thumbnails"));
            config.state_dir = Some(paths.state_dir().to_path_buf());
            state.paths = Some(paths);
        }
        Err(error) => {
            state.status = format!("using default directories: {error}");
        }
    }

    let wake = Arc::new(RuneWake(waker));
    match CoreHandle::start(config, wake) {
        Ok(core) => state.core = Some(core),
        Err(error) => {
            state.status = format!("core failed to start: {error}");
            state.shell.status.message = Some(state.status.clone());
        }
    }
}

/// Root view: the explorer shell (tabs, sidebar, panes, status bar, overlays).
pub fn view(state: &AppState, cx: &mut Cx<AppState>) -> El {
    // The OS appearance is only reachable from the view context at this Rune rev;
    // ThemeMode::System resolves against it in AppState::appearance.
    state.system_dark.set(cx.system_dark());
    shell::view(state, &state.shell)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn on_big_stack(f: impl FnOnce() + Send + 'static) {
        // Windows debug builds overflow the 1 MiB main-thread stack during headless layout.
        std::thread::Builder::new()
            .name("rune-headless".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(f)
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    #[test]
    fn root_view_is_the_explorer_shell() {
        on_big_stack(|| {
            let state = AppState {
                shell: ShellView::launch(),
                ..AppState::default()
            };
            let mut rt = Runtime::new(state, view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            for key in ["shell", "tab-strip", "sidebar", "toolbar", "status-bar"] {
                assert!(rt.find(key).is_some(), "missing {key}");
            }
        });
    }
}
