//! Cajonera: native file manager shell built with Rune.
//!
//! The window is one AppSpec; deferred startup is installed through the App
//! builder because AppSpec has no `on_ready` field at the pinned Rune rev.

#![forbid(unsafe_code)]
// Release builds are GUI programs on Windows: no console window behind the app.
// Debug builds keep the console for logs.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod columns;
mod drawer;
mod files_drag;
mod folder_highlights;
mod folder_sizes;
mod folder_views;
mod geometry;
mod highlight;
mod i18n;
mod picker;
mod poll;
mod preview;
mod preview_worker;
#[cfg(target_os = "linux")]
mod read_ahead;
mod scenes;
mod search_results;
mod show;
mod startup;
mod state;
mod theme;
mod theme_icons;
mod throw;
mod tree;
mod usage;
mod views;
mod windows;

fn main() {
    // First: the listener for Win+E stays for the whole session and needs nothing else.
    #[cfg(windows)]
    if let Some(code) = cajonera_core::desktop::win_e::entry() {
        std::process::exit(code);
    }
    cajonera_core::platform::configure_process_heap();
    #[cfg(target_os = "linux")]
    if let Some(code) = admin_helper_entry() {
        std::process::exit(code);
    }
    #[cfg(target_os = "linux")]
    if let Some(code) = cajonera_core::desktop::show_in_folder::service_entry() {
        std::process::exit(code);
    }
    if let Some(code) = preview_worker::entry() {
        std::process::exit(code);
    }
    // Windows cannot replace the program while the listener runs from it.
    #[cfg(windows)]
    rune_updater::on_replace(
        || {
            let _ = cajonera_core::desktop::win_e::stop();
        },
        || {
            let _ = cajonera_core::desktop::win_e::resume();
        },
    );
    if rune_updater::entry("cajonera", env!("CARGO_PKG_VERSION")) {
        return;
    }
    init_tracing();
    // Window icon (title bar, taskbar, Alt+Tab): Rune does not load the
    // executable's icon on its own, so pass the embedded 256px product PNG
    // before `run` opens any window.
    if let Err(error) =
        rune::set_app_icon(include_bytes!("../../../assets/icons/png/cajonera-256.png").as_slice())
    {
        eprintln!("cajonera: could not apply the application icon: {error}");
    }
    let picker_request = match picker::parse_args(std::env::args_os()) {
        Ok(req) => req,
        Err(error) => {
            eprintln!("cajonera: {error}");
            std::process::exit(2);
        }
    };
    if let Some(request) = picker_request {
        if let Err(error) = picker::prepare_out(&request.out) {
            eprintln!("cajonera: could not write --out: {error}");
            std::process::exit(2);
        }
        picker_app(request).run();
    } else {
        let show = show::Show::from_command_line();
        if !show::keep_launch(&show) {
            return;
        }
        // Start loading config, session and sidebar on a background thread while
        // Rune creates the window and paints the first frame.
        startup::prefetch(std::env::args_os());
        let window = geometry::saved_for_first_window();
        let mut app = explorer_app(true).with_state(state::AppState {
            window_memory: geometry::WindowMemory::restored(window),
            show,
            ..state::AppState::default()
        });
        if let Some(placement) = geometry::placement(window) {
            app = app.window_placement(placement);
        }
        rune_updater::watch_boot!(app).run();
    }
    cajonera_core::network::rclone::shutdown_all();
    report_launch_marks();
}

/// Dedicated file-picker window (`--pick`). Never starts the updater or touches
/// the user's saved session.
fn picker_app(request: picker::PickerRequest) -> rune::App<state::AppState> {
    let spec = rune::AppSpec::<state::AppState> {
        setup: Some(app::setup),
        poll: Some(poll::poll),
        scenes: scenes::ALL,
        ..rune::AppSpec::new(
            "Cajonera",
            (1020.0, 680.0),
            state::AppState::default,
            app::view,
        )
    };
    let app = rune::App::new(spec)
        .cpu_first(startup::launch_renderer())
        .app_id("cajonera")
        .titlebar(rune_settings::integrated_titlebar(
            views::metrics::TAB_STRIP,
        ));
    let handle = app.handle();
    let menus = handle.clone();
    let menus_released = handle.clone();
    let app = app
        .on_window(move |window| {
            let window = window.clone();
            let wake = menus.clone();
            menus.update(move |state, _| {
                state.window = Some(window.clone());
                state.windows.register_window(window.clone());
                state.floating_menu.bind(window, move || wake.wake());
            });
        })
        .on_window_released(move |_| {
            menus_released.update(|state, _| {
                state.windows.unregister_window();
                state.floating_menu.parent_closed();
            });
        })
        .on_window_event(windows::on_window_event)
        .on_focus(|state, focused, _| state.floating_menu.parent_focus_changed(focused))
        .on_close_request(windows::request_close)
        .on_close(windows::closed)
        .on_active_trim(poll::on_active_trim)
        .on_rest(poll::on_rest)
        .on_memory_warning(poll::on_memory_warning);
    app.on_quit(windows::quit).on_ready(move |window| {
        let window = window.clone();
        let req = request.clone();
        let app_for_throw = handle.clone();
        handle.update(move |state, tx| {
            state.window = Some(window);
            state.windows.register(app_for_throw.clone());
            state.throw.app = Some(app_for_throw);
            state.picker = Some(picker::PickerState::new(req.clone()));
            if state.startup == state::Startup::Pending {
                startup::start(state);
                tx.request_poll();
            }
        });
    })
}

/// Dispatch before Rune, the updater, logging or any application threads start.
///
/// Invoked strictly as `pkexec <cajonera> --cajonera-admin-helper` with a single JSON
/// request on stdin and a single JSON response on stdout. Rejects any extra arguments.
#[cfg(target_os = "linux")]
fn admin_helper_entry() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != cajonera_core::fsops::admin::HELPER_FLAG {
        return None;
    }
    if args.next().is_some() {
        return Some(2);
    }
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    Some(cajonera_core::fsops::admin::run_helper_stdio(
        stdin.lock(),
        stdout.lock(),
    ))
}

/// Each explorer owns a Rune state and event queue, even after its opener closes.
fn explorer_app(primary: bool) -> rune::App<state::AppState> {
    let spec = rune::AppSpec::<state::AppState> {
        setup: Some(app::setup),
        poll: Some(poll::poll),
        scenes: scenes::ALL,
        ..rune::AppSpec::new(
            "Cajonera",
            (1100.0, 720.0),
            state::AppState::default,
            app::view,
        )
    };
    let app = rune::App::new(spec)
        // Resolved once from `--renderer auto|gpu|cpu` or `appearance.renderer`
        // (`RUNE_CPU_FIRST` still overrides inside Rune). Defaults to `Auto`.
        .cpu_first(startup::launch_renderer())
        .on_frame_presented(|_| {
            // Windowed runs exit through the platform quit path, so the marks printed
            // after `run()` never appear there: print them once on the first frame.
            static PRINTED: std::sync::atomic::AtomicBool =
                std::sync::atomic::AtomicBool::new(false);
            if !PRINTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                #[cfg(target_os = "macos")]
                if std::env::var_os("CAJONERA_LAUNCH_MARKS").is_some() {
                    eprintln!("cajonera-first-frame");
                }
                report_launch_marks();
            }
        })
        .app_id("cajonera")
        .titlebar(rune_settings::integrated_titlebar(
            views::metrics::TAB_STRIP,
        ));
    let app = app
        .on_placement(geometry::on_placement)
        .on_open_args(show::on_launch);
    // It asks for the size on every idle turn, so only where `on_placement` cannot run.
    #[cfg(target_os = "linux")]
    let app = if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty()) {
        app.on_window_geometry(geometry::on_wayland_geometry)
    } else {
        app
    };
    let handle = app.handle();
    let menus = handle.clone();
    let menus_released = handle.clone();
    let app = app
        // Runs again whenever a transparency change rebuilds the native window.
        .on_window(move |window| {
            let window = window.clone();
            let wake = menus.clone();
            menus.update(move |state, _| {
                state.window = Some(window.clone());
                state.windows.register_window(window.clone());
                windows::attach_picker(state);
                state.floating_menu.bind(window, move || wake.wake());
                state.raise_settings();
            });
        })
        .on_window_released(move |_| {
            menus_released.update(|state, _| {
                state.windows.unregister_window();
                state.floating_menu.parent_closed();
            });
        })
        .on_window_event(windows::on_window_event)
        .on_focus(|state, focused, _| {
            state.floating_menu.parent_focus_changed(focused);
            if focused {
                state.windows.note_focus();
                windows::focus_picker(state, false);
            }
        })
        .on_modifiers(|state, mods, tx| {
            if state
                .tab_dock
                .dragging
                .is_some_and(|d| d.window == state.windows.id)
            {
                let copy = mods.ctrl || mods.cmd;
                if state.tab_dock.copy != copy {
                    state.tab_dock.copy = copy;
                    state.windows.set_tab_drag_copy(
                        copy,
                        copy || state.workspace.total_tab_count() > 1,
                        state.appearance(),
                    );
                    tx.instant();
                }
            }
        })
        .on_close_request(windows::request_close)
        .on_close(windows::closed)
        .on_active_trim(poll::on_active_trim)
        .on_rest(poll::on_rest)
        .on_memory_warning(poll::on_memory_warning);
    // Runs once after the first frame: config, session and the thumbnail pool
    // never gate the window opening.
    let updates = handle.clone();
    app.on_quit(windows::quit).on_ready(move |window| {
        let window = window.clone();
        if primary {
            let updates = updates.clone();
            rune_updater::start(move || updates.update(|_, _| {}));
            #[cfg(windows)]
            let _ = std::thread::Builder::new().name("win-e".into()).spawn(|| {
                if let Err(error) = cajonera_core::desktop::win_e::refresh() {
                    tracing::warn!("Win+E does not open Cajonera: {error}");
                }
            });
        }
        let app_for_throw = handle.clone();
        handle.update(move |state, tx| {
            state.window = Some(window);
            state.windows.register(app_for_throw.clone());
            state.throw.app = Some(app_for_throw);
            if state.startup == state::Startup::Pending {
                startup::start(state);
                tx.request_poll();
            }
        });
    })
}

/// Install the local log subscriber: `RUST_LOG` when set, `warn` otherwise.
///
/// Logs go to stderr; nothing is sent off the machine and no file sink is opened.
/// The filter is parsed once at startup and disabled callsites cost a branch.
fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

/// `CAJONERA_LAUNCH_MARKS=1`: print Rune's launch marks and startup spans, in ms since
/// process start, on the first presented frame and again when the app exits. Off by
/// default; scripts/measure.sh reads the output.
///
/// Marks are the first time each launch step was reached (`frame.first.presented`,
/// `text.complete`, `input.ready`, ...); spans are the opt-in `RUNE_STARTUP_SPANS=1`
/// begin/end pairs around post-first-frame work. `process_age` places both from the
/// process's start, so the time before `main` is included.
fn report_launch_marks() {
    if std::env::var_os("CAJONERA_LAUNCH_MARKS").is_none() {
        return;
    }
    let Some(age) = rune::process_age() else {
        return;
    };
    let now = std::time::Instant::now();
    for (name, at) in rune::marks::marks() {
        let ms = age
            .saturating_sub(now.saturating_duration_since(at))
            .as_secs_f64()
            * 1000.0;
        println!("cajonera-mark {name} {ms:.3}");
    }
    for span in rune::marks::spans() {
        println!(
            "cajonera-span {} {:.3}",
            span.name,
            span.duration().as_secs_f64() * 1000.0
        );
    }
    for (key, value) in rune::marks::notes() {
        println!("cajonera-note {key} {value}");
    }
}
