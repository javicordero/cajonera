//! Drains core events into the UI on a small time budget.
//!
//! \`poll\` is the only place where worker results become UI state. Deferred startup
//! runs from \`App::on_ready\` (see \`main\`), after the first frame; each poll then
//! drains a bounded batch of [\`cajonera_core::UiEvent\`]s and runs the settle phase
//! that coalesces watcher re-lists, hands the session to the saver and requests
//! more frames only when something is left to do.

use std::time::{Duration, Instant};

use cajonera_core::ToastLevel;
use cajonera_core::config::{ConfigFile, SessionStore};
use cajonera_core::nav::History;
use cajonera_core::{Command, Generation, ListingState, OpStatus, PaneId, UiEvent, ViewMode};
use rune::Tx;

use crate::i18n;
use crate::state::{
    AppState, SAVER_DEBOUNCE, SessionSaver, Startup, ThumbCacheUi, sort_from_config,
};
use crate::views::files::{FilesAction, FilesHost};
use crate::views::shell::{PaneLoadState, in_use};
use crate::views::sidebar::{CapacityHint, SidebarGlyph, SidebarRowView, SidebarSectionView};
use crate::views::status::OpProgressView;

/// The UI drains at most a 4 ms budget per frame.
const DRAIN_BUDGET: Duration = Duration::from_millis(4);
/// Hard cap on events applied in one frame, even if they are cheap.
const DRAIN_MAX: usize = 256;

/// AppSpec poll: drain core events with a time budget; returns whether state changed.
///
/// With no core events pending this returns false immediately, so Rune stays idle
/// instead of re-rendering every frame.
pub fn poll(state: &mut AppState, _now: f64, tx: &mut Tx) -> bool {
    crate::views::sizing::finish_preview(state);
    // Deferred startup runs from App::on_ready (see main.rs), after the first
    // frame: AppSpec has no on_ready field, so the app builder installs it.
    let mut changed = crate::startup::poll(state);
    changed |= crate::windows::poll(state, tx);
    changed |= crate::views::shell::network_connect::poll(state, tx);
    changed |= crate::views::shell::batch_rename::poll(state);
    // The clipboard worker wakes us when another application replaces our offer.
    if state
        .clipboard_owner
        .as_ref()
        .is_some_and(|owned| !owned.load(std::sync::atomic::Ordering::Acquire))
    {
        state.clear_clipboard();
        changed = true;
    }
    track_visibility(state, tx);
    changed |= drain_file_actions(state);
    changed |= crate::picker::poll(state, tx);
    changed |= drain(state, tx);
    changed |= settle(state);
    changed |= crate::show::poll(state, tx);
    changed |= state.finish_path_check();
    changed |= crate::views::breadcrumbs::completion::poll(state);
    changed |= crate::views::shell::trash::poll(state);
    changed |= crate::views::shell::clean::poll(state);
    changed |= crate::views::shell::bookmarks::poll(state);
    changed |= crate::views::shell::home::poll(state, tx);
    crate::views::shell::quick_open::poll(state);
    changed |= crate::views::shell::preferences::settle(state);
    changed |= crate::views::shell::preferences::settle_default_file_manager(state);
    changed |= crate::views::shell::preferences::settle_termfilechooser(state);
    changed |= crate::folder_views::poll(state);
    changed |= crate::usage::poll(state);
    changed |= state.poll_backdrop();
    changed |= state.poll_verify_save();
    state.sync_window_transparency();
    changed |= poll_photo_dimensions(state);
    changed |= crate::views::shell::icon_overrides::poll_icon_job(state);
    changed |= crate::views::shell::icon_overrides::poll_folder_icons(state);
    changed |= crate::views::shell::properties::poll(state);
    if state.properties_job.is_some() || state.property_task.is_some() {
        tx.wake_after(std::time::Duration::from_millis(120));
    }
    changed |= crate::views::shell::devices::poll_blocking_job(state);
    changed |= in_use::poll(state);
    changed |= crate::views::shell::devices::poll_open_with(state, tx);
    changed |= crate::views::shell::menu_search::poll_apps(state);
    changed |= crate::views::shell::kdeconnect::poll(state, tx);
    changed |= crate::views::shell::custom_actions::poll(state);
    changed |= crate::views::shell::keys::poll_terminal_job(state);
    changed |= crate::views::shell::preferences::settle_terminal_detection(state);
    changed |= crate::columns::poll(state, tx);
    changed |= crate::tree::poll(state, tx);
    changed |= crate::preview::poll(state, tx.window_visible(), tx.scale());
    changed |= crate::views::shell::media_preview::poll(state, tx);
    changed |= poll_secret_expiry(state, tx);
    changed |= crate::files_drag::poll(state, tx);
    changed |= crate::views::shell::sidebar_sections::poll_spring(state, tx);
    if state
        .tab_dock
        .dragging
        .is_some_and(|d| d.window == state.windows.id)
    {
        let copy = tx.mods().ctrl || tx.mods().cmd;
        if state.tab_dock.copy != copy {
            state.tab_dock.copy = copy;
            state.windows.set_tab_drag_copy(
                copy,
                copy || state.workspace.total_tab_count() > 1,
                state.appearance(),
            );
            changed = true;
        }
        crate::windows::poll_tear_out_ghost(state, tx);
    }
    changed |= crate::drawer::poll(state, tx);
    changed |= crate::folder_highlights::poll(state, tx);
    #[cfg(target_os = "linux")]
    crate::read_ahead::poll(state, tx);
    let toasts = &mut state.shell.overlays.toasts;
    if !toasts.is_empty() {
        let (now, before) = (Instant::now(), toasts.len());
        toasts.retain(|toast| toast.until > now);
        changed |= toasts.len() != before;
        if let Some(next) = toasts.iter().map(|toast| toast.until).min() {
            tx.wake_after(next - now);
        }
    }
    let sizes_changed = crate::folder_sizes::poll(state, tx);
    if sizes_changed {
        let panes: Vec<_> = state.files.keys().copied().collect();
        for pane in panes {
            state.apply_folder_size_sort(pane);
        }
    }
    changed |= sizes_changed;
    changed |= crate::views::shell::floating_menu::poll(state, tx);
    // Queuing background thumbnail commands does not alter rendered UI state;
    // avoid forcing an extra layout+paint frame until `ThumbReady` actually arrives.
    if state.search.is_some() {
        let _ = request_visible_search_thumbnails(state, tx);
    } else {
        let _ = request_visible_thumbnails(state, tx);
    }
    let _ = request_inspector_thumbnail(state, tx);
    trim_thumb_cache(state, tx);
    // The window title follows the active pane's folder (Alt-Tab/taskbar);
    // sync_window_title only calls set_title when the folder actually changed.
    state.sync_window_title(tx);
    changed
}

// ---- file view actions ---------------------------------------------------------------

/// Applies the actions the mounted file views requested in the last frame.
fn drain_file_actions(state: &mut AppState) -> bool {
    let mut pending: Vec<(PaneId, FilesAction)> = Vec::new();
    for (pane, files) in &mut state.files {
        for action in files.take_actions() {
            pending.push((*pane, action));
        }
    }
    let mut changed = false;
    for (pane, action) in pending {
        changed |= apply_file_action(state, pane, action);
    }
    changed
}

/// One file view action, turned into navigation, launching or a new sort.
fn apply_file_action(state: &mut AppState, pane: PaneId, action: FilesAction) -> bool {
    match action {
        FilesAction::Open(path) => {
            // Decide from the listing in memory; a file is launched by the operations
            // worker, as opening it can block on a portal round trip.
            let is_dir = state.entry_kind(&path) == Some(cajonera_core::EntryKind::Dir);
            if !is_dir && state.is_picker() {
                crate::picker::activate_file(state, path)
            } else {
                state.open_item(pane, &path, is_dir)
            }
        }
        FilesAction::OpenParent => {
            let Some(parent) = state
                .pane(pane)
                .and_then(|pane| pane.nav.current.parent_location())
            else {
                return false;
            };
            state.open_path(pane, parent, true);
            true
        }
        FilesAction::Retry => {
            let Some(current) = state.pane(pane).map(|pane| pane.nav.current.clone()) else {
                return false;
            };
            state.start_listing(pane, current);
            true
        }
        FilesAction::Sort { by, reverse } => {
            let sort = cajonera_core::SortSpec {
                by,
                reverse,
                ..Default::default()
            };
            // One authoritative path: pane model, mounted view and core stay in sync.
            state.request_sort(pane, sort);
            true
        }
    }
}
// ---- deferred startup ---------------------------------------------------------------

pub(crate) fn install(state: &mut AppState, launch: crate::startup::Launch) {
    let crate::startup::Launch {
        core,
        home,
        paths,
        config,
        recovery,
        restored,
        outcome,
        devices,
        windows,
        notices,
        places,
        bookmarks,
        tags,
        recents,
        folder_views,
        recent_files,
        recent_actions,
        usage,
        custom_actions,
        kdeconnect_available,
        picker,
    } = launch;
    if let (Some(state), Some(start)) = (state.picker.as_mut(), picker) {
        state.picker_dirs_path = paths.as_ref().map(|paths| paths.picker_dirs_file());
        state.initial_select = start.select;
        if state.save_name.text.is_empty() {
            state.suggest_name(start.save_name);
        }
    }
    if let Some(core) = core {
        state.core = Some(core);
    }
    state.kdeconnect_available = kdeconnect_available;
    state.visible = None;
    state.home = Some(home.clone());
    state.paths = paths;
    for notice in notices {
        state.push_toast(ToastLevel::Warning, notice);
    }
    if let Some(file) = &config {
        apply_language(file);
        if state.windows.use_config_hidden() {
            state.show_hidden = file.config().appearance.show_hidden;
        }
    }
    state.config = config;
    state.sync_keymap();
    crate::views::shell::icon_overrides::refresh_folder_icons(state);
    if let Some(recovery) = recovery {
        state.install_journal_recovery(recovery);
    }
    for issue in outcome.report {
        if let cajonera_core::session::RestoreIssue::DeferredNetwork { original, .. } = &issue {
            state.startup_deferred_paths.insert(original.clone());
        } else {
            state.push_toast(ToastLevel::Warning, issue.to_string());
        }
    }
    state.workspace = outcome.workspace;
    state.shell.sidebar = places;
    crate::views::shell::bookmarks::install(state, bookmarks);
    crate::views::shell::tags::install(state, tags, recents);
    crate::folder_views::install(state, folder_views);
    crate::views::shell::home::install(state, recent_files);
    if devices && let Some(pane) = state.active_pane_id() {
        crate::views::shell::home::show_disks_first(state, pane);
    }
    state.palette.recent = recent_actions;
    state.usage.log = std::sync::Arc::new(usage);
    state.custom_actions.library = custom_actions;
    crate::views::shell::sidebar_sections::ensure_defaults_and_rebuild(state);
    state.shell.localize_sidebar();
    state.shell.sidebar.width = outcome.sidebar.width;
    state.shell.sidebar_collapsed = !outcome.sidebar.visible;
    state.shell.sidebar.collapsed = state.shell.sidebar_collapsed;
    if state.windows.primary()
        && !state.is_picker()
        && let Some(paths) = &state.paths
    {
        state.windows.set_saver(SessionSaver::start(
            SessionStore::new(paths.session_file()),
            SAVER_DEBOUNCE,
        ));
    }
    if state.workspace.is_empty() {
        state.workspace.open_tab(&home, ViewMode::Details);
    }
    if !restored {
        apply_config_defaults(state);
    }
    apply_runtime_options(state);
    apply_theme(state);

    // Build the per-pane history stacks from the restored navigation state.
    let panes: Vec<(PaneId, cajonera_core::NavigationState)> = state
        .workspace
        .root()
        .map(pane_states)
        .unwrap_or_default()
        .into_iter()
        .map(|pane| (pane.id, pane.nav.clone()))
        .collect();
    for (id, navigation) in panes {
        state
            .histories
            .entry(id)
            .or_insert_with(|| History::from_navigation_state(navigation));
    }

    state.send(Command::SetShowHidden {
        show_hidden: state.show_hidden,
    });
    state.send(Command::RefreshVolumes);
    if state.kdeconnect_available {
        crate::views::shell::kdeconnect::start_listener_and_refresh(state);
    }

    state.sync_shell();
    state.activate_visible_panes();
    state.startup = Startup::Ready;
    state.mark_session_dirty();
    for window in windows {
        crate::windows::restore(state, window);
    }
    state.schedule_session_save();
}

fn pane_states(node: &cajonera_core::PaneNode) -> Vec<&cajonera_core::PaneState> {
    match node {
        cajonera_core::PaneNode::Leaf(group) => group.tabs.iter().map(|tab| &tab.pane).collect(),
        cajonera_core::PaneNode::Split { first, second, .. } => {
            let mut states = pane_states(first);
            states.extend(pane_states(second));
            states
        }
    }
}

fn apply_config_defaults(state: &mut AppState) {
    let Some(config_file) = &state.config else {
        return;
    };
    let config = config_file.config();
    let view = state.default_view();
    let sort = sort_from_config(config);
    let hidden = config.appearance.show_hidden;
    let panes: Vec<PaneId> = state.workspace.all_pane_ids();
    for pane in panes {
        if let Some(pane) = state.pane_mut(pane) {
            pane.view = view;
            pane.dir.sort = sort;
            pane.dir.show_hidden = hidden;
        }
    }
}

/// Options applied on every launch, restored session or not.
fn apply_runtime_options(state: &mut AppState) {
    let Some(config_file) = state.config.as_ref() else {
        return;
    };
    let config = config_file.config();
    let icon_size = config.appearance.icon_size;
    let recursive = config.search.recursive_default;
    let default_layout_action = config.views.default_layout_action;
    let verify_after_copy = config.operations.verify_after_copy;
    let appearance = config.appearance.clone();
    crate::views::sizing::load(state, &appearance);
    state.set_icon_size(icon_size);
    state.recursive_search = recursive;
    state.default_layout_action = default_layout_action;
    state.verify_after_copy = verify_after_copy;
}

/// Apply `general.language` only when the user wrote it: the schema default (English)
/// would otherwise override the system locale negotiated at setup.
fn apply_language(config: &ConfigFile) {
    if let Some(tag) = language_setting(config) {
        i18n::init(Some(tag));
    }
}

fn language_setting(config: &ConfigFile) -> Option<&'static str> {
    config.document().get("general")?.get("language")?;
    Some(config.config().general.language.name())
}

pub(crate) fn apply_theme(state: &mut AppState) {
    state.theme_mode = state
        .config
        .as_ref()
        .map(|file| file.config().appearance.theme.into())
        .unwrap_or_default();
    crate::theme::set_custom(state.active_theme_custom());
}

/// Lock Secret Folder panes whose idle or absolute timeout elapsed.
/// Activity is recorded on navigation/open in the pane; the engine's
/// own clocks are deliberately generous (see `secret::unlock_session`).
fn poll_secret_expiry(state: &mut AppState, tx: &mut Tx) -> bool {
    if state.secret_activity.is_empty() {
        return false;
    }
    let (idle, absolute) = state
        .config
        .as_ref()
        .map(|file| {
            let secret = &file.config().secret;
            (
                std::time::Duration::from_secs(60 * u64::from(secret.idle_timeout_minutes)),
                std::time::Duration::from_secs(60 * u64::from(secret.absolute_timeout_minutes)),
            )
        })
        .unwrap_or((
            std::time::Duration::from_secs(15 * 60),
            std::time::Duration::from_secs(8 * 60 * 60),
        ));
    let now = Instant::now();
    let expired: Vec<PaneId> = state
        .secret_activity
        .iter()
        .filter(|(_, activity)| {
            now.duration_since(activity.last_activity) >= idle
                || now.duration_since(activity.unlocked_at) >= absolute
        })
        .map(|(pane, _)| *pane)
        .collect();
    let mut changed = false;
    for pane in expired {
        state.secret_activity.remove(&pane);
        state.send(cajonera_core::Command::SecretLock { pane });
        state.push_toast(
            cajonera_core::ToastLevel::Info,
            crate::i18n::t("secret.locked_timeout"),
        );
        changed = true;
    }
    // An idle window does not poll by itself, which is when the session must end.
    let next = state
        .secret_activity
        .values()
        .map(|activity| (activity.last_activity + idle).min(activity.unlocked_at + absolute));
    if let Some(next) = next.min() {
        tx.wake_after(next.saturating_duration_since(now));
    }
    changed
}

/// Probes image headers in the background for any pane currently in `ViewMode::Photos`
/// so the wall knows each picture's exact aspect ratio before thumbnails decode.
fn poll_photo_dimensions(state: &mut AppState) -> bool {
    let mut changed = false;
    if let Some(result) = state.photo_probe_job.as_mut().and_then(|job| job.take()) {
        state.photo_probe_job = None;
        if let Ok((pane, dims)) = result
            && let Some(files) = state.files.get_mut(&pane)
        {
            let mut pane_changed = false;
            for (path, w, h) in dims {
                pane_changed |= files.files_mut().photos.record_dimensions(&path, w, h);
            }
            if pane_changed {
                files.files_mut().mark_visible_dirty();
                changed = true;
            }
        }
    }
    if state.photo_probe_job.is_some() {
        return changed;
    }
    let mut next_batch: Option<(PaneId, Vec<std::path::PathBuf>)> = None;
    for (&pane_id, files) in &mut state.files {
        if files.mode() != ViewMode::Photos {
            continue;
        }
        let (fs, entries) = files.split_mut();
        let visible = fs.visible.clone();
        let batch = fs.photos.take_unprobed(entries, visible, 128);
        if !batch.is_empty() {
            next_batch = Some((pane_id, batch));
            break;
        }
    }
    if let Some((pane_id, paths)) = next_batch
        && let Ok(job) = rune::task::spawn_reply("photo-probe", state.wake.clone(), move || {
            let results = cajonera_core::thumb::probe_image_dimensions_batch(&paths);
            (pane_id, results)
        })
    {
        state.photo_probe_job = Some(job);
    }
    changed
}

fn track_visibility(state: &mut AppState, tx: &mut Tx) {
    let visible = tx.window_visible();
    if state.visible == Some(visible) {
        return;
    }
    let was_hidden = state.visible == Some(false);
    let first = state.visible.is_none();
    state.visible = Some(visible);
    if was_hidden && visible {
        for files in state.files.values_mut() {
            files.files_mut().mark_visible_dirty();
        }
    }
    // The first observation matches the watcher's default (active); only an actual
    // change - or a window that starts hidden - needs to reach the core.
    if !first || !visible {
        state.send(Command::SetVisible { visible });
    }
}

/// Releases decoded thumbnails no longer referenced by any active viewport after the
/// idle window (or immediately when the window is hidden), scheduling a single wakeup
/// only while off-viewport entries remain.
fn trim_thumb_cache(state: &mut AppState, tx: &mut Tx) {
    let max_age = if state.visible == Some(false) {
        Duration::ZERO
    } else {
        ThumbCacheUi::IDLE_RELEASE
    };
    if let Some(delay) = trim_thumb_cache_with_age(state, max_age) {
        tx.wake_after(delay);
    }
}

fn trim_thumb_cache_with_age(state: &mut AppState, max_age: Duration) -> Option<Duration> {
    let shared = ThumbCacheUi::shared();
    let mut thumbs = shared.lock().unwrap();
    let (removed, next_due) = thumbs.trim_off_viewport(Instant::now(), max_age);
    if removed > 0 {
        for files in state.files.values_mut() {
            files.files_mut().prune_stale_thumb_keys(&thumbs);
        }
    }
    drop(thumbs);
    next_due
}

/// Rune `TrimUnused` hook (~30 s during sustained active use): trims stale off-viewport
/// thumbnails without touching visible panes or interrupting scrolling.
pub fn on_active_trim(state: &mut AppState, _tx: &mut Tx) -> bool {
    let _ = trim_thumb_cache_with_age(state, ThumbCacheUi::IDLE_RELEASE);
    cajonera_core::platform::trim_process_heap();
    false
}

/// Rune `GiveBackUnused` hook (idle rest): releases off-viewport thumbnails, idle folder
/// hover highlights, unused Details row-text caches and the idle folder-size worker.
pub fn on_rest(state: &mut AppState, _tx: &mut Tx) -> bool {
    let _ = trim_thumb_cache_with_age(state, Duration::ZERO);
    state.folder_highlights.trim_idle();
    let hidden = state.visible == Some(false);
    for files in state.files.values_mut() {
        if hidden || files.mode() != ViewMode::Details {
            files.files_mut().details.clear_cache();
        }
    }
    if hidden {
        state.folder_sizes.drop_idle_worker();
    }
    cajonera_core::platform::trim_process_heap();
    false
}

/// Rune low-memory hook: aggressively drops all non-visible UI and worker caches.
pub fn on_memory_warning(state: &mut AppState, _tx: &mut Tx) -> bool {
    let _ = trim_thumb_cache_with_age(state, Duration::ZERO);
    state.folder_highlights.clear_all();
    for files in state.files.values_mut() {
        files.files_mut().details.clear_cache();
    }
    state.folder_sizes.drop_idle_worker();
    if !state.quick_open.open {
        state.quick_open.reset_results();
        state.send(Command::CloseGlobalSearch);
    }
    cajonera_core::platform::trim_process_heap();
    false
}

// ---- event drain --------------------------------------------------------------------

fn drain(state: &mut AppState, tx: &mut Tx) -> bool {
    let mut changed = false;
    let (_, more) = drain_batches(DRAIN_BUDGET, DRAIN_MAX, || {
        let event = state.core.as_ref()?.events.try_recv().ok()?;
        changed |= apply_event(state, event);
        Some(())
    });
    if more {
        tx.request_poll();
    }
    changed
}

// Budget includes applying each event, not just removing it from the channel.
fn drain_batches<T>(
    budget: Duration,
    max: usize,
    mut next: impl FnMut() -> Option<T>,
) -> (usize, bool) {
    let deadline = Instant::now() + budget;
    for count in 0..max {
        if Instant::now() >= deadline {
            return (count, true);
        }
        if next().is_none() {
            return (count, false);
        }
    }
    (max, true)
}

/// Applies one event. Every pane-tagged event is checked against the pane's latest
/// generation before touching state.
pub fn apply_event(state: &mut AppState, event: UiEvent) -> bool {
    state.events_applied += 1;
    match event {
        UiEvent::ListingBatch {
            pane,
            generation,
            entries,
        } => apply_listing_batch(state, pane, generation, entries),
        UiEvent::MetadataBatch {
            pane,
            generation,
            updates,
        } => {
            if state.pane_generations.get(&pane) != Some(&generation) {
                return false;
            }
            if updates.is_empty() {
                return false;
            }
            let Some(files) = state.files.get_mut(&pane) else {
                return false;
            };
            let refreshing = files.is_refreshing();
            files.update_metadata(updates);
            !refreshing
        }
        UiEvent::Sorted {
            pane,
            generation,
            order,
        } => {
            if state.pane_generations.get(&pane) != Some(&generation) {
                return false;
            }
            let applied = state
                .files
                .get_mut(&pane)
                .is_some_and(|files| files.apply_order(&order));
            let dirs_sorted = state.apply_folder_size_sort(pane);
            let selected = if let Some(target) = state.pending_select.get(&pane).cloned() {
                let in_same_folder = state
                    .pane(pane)
                    .and_then(|p| p.nav.current.folder())
                    .is_some_and(|dir| target.parent() == Some(dir));
                if !in_same_folder {
                    state.pending_select.remove(&pane);
                    false
                } else if let Some(files) = state.files.get_mut(&pane) {
                    if files.entries().iter().any(|e| e.path() == target) {
                        state.pending_select.remove(&pane);
                        files.files_mut().selection.select_only(&target);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            };
            if applied || selected {
                state.refresh_pane_content(pane);
            }
            applied || dirs_sorted || selected
        }
        UiEvent::ListingDone {
            pane,
            generation,
            stats,
        } => {
            if state.pane_generations.get(&pane) != Some(&generation) {
                return false;
            }
            let refreshing = state
                .files
                .get(&pane)
                .is_some_and(crate::views::files::FilesPane::is_refreshing);
            if let Some(pane_state) = state.pane_mut(pane) {
                pane_state.dir.state = ListingState::Complete;
                pane_state.dir.stats = stats;
            }
            if let Some(files) = state.files.get_mut(&pane) {
                files.finish_stream();
            }
            crate::folder_sizes::remember(state, pane, stats);
            crate::usage::listed(state, pane);
            if let Some((pending_generation, path)) = state.pending_recent.remove(&pane)
                && pending_generation == generation
            {
                crate::views::shell::tags::record_recent(state, &path);
            }
            if !refreshing {
                state.refresh_pane_content(pane);
            }
            // The display order is authoritative: read_dir order is not sorted.
            let sort = state
                .pane(pane)
                .map(|pane| pane.dir.sort)
                .unwrap_or_default();
            state.send(Command::SortDir {
                pane,
                generation,
                sort,
            });
            // Thumbnails for the visible window are requested in poll() after
            // the drain, once the mounted view has the final entries.
            !refreshing
        }
        UiEvent::ListingFailed {
            pane,
            generation,
            error,
        } => {
            if state
                .pending_recent
                .get(&pane)
                .is_some_and(|(pending, _)| *pending == generation)
            {
                state.pending_recent.remove(&pane);
            }
            if state.pane_generations.get(&pane) != Some(&generation) {
                return false;
            }
            if let Some(pane_state) = state.pane_mut(pane) {
                pane_state.dir.state = ListingState::Failed;
                pane_state.dir.error = Some(error);
            }
            if let Some(files) = state.files.get_mut(&pane) {
                files.cancel_refresh();
                files.finish_stream();
            }
            // The pane itself says why; a toast would only repeat it.
            state.refresh_pane_content(pane);
            true
        }
        UiEvent::DirChanged { pane, path, event } => {
            use cajonera_core::FsEvent;
            match event {
                FsEvent::Created(p) | FsEvent::Modified(p) | FsEvent::Removed(p) => {
                    state.folder_sizes.changed(&p);
                    state.folder_highlights.invalidate_path(pane, &p);
                    if let Some(files) = state.files.get_mut(&pane) {
                        files.invalidate_thumb(&p);
                    }
                }
                FsEvent::Renamed { from, to } => {
                    state.folder_sizes.changed(&from);
                    state.folder_sizes.changed(&to);
                    state.folder_highlights.invalidate_path(pane, &from);
                    state.folder_highlights.invalidate_path(pane, &to);
                    if let Some(files) = state.files.get_mut(&pane) {
                        files.invalidate_thumb(&from);
                        files.invalidate_thumb(&to);
                    }
                }
                FsEvent::Rescan | FsEvent::Overflow => {
                    state.folder_sizes.changed(&path);
                    state.folder_highlights.invalidate_pane(pane);
                }
            }
            // Coalesced: settle() sends one re-listing per pane after the drain.
            if state.pane_generations.contains_key(&pane) {
                state.dirty_panes.insert(pane);
            }
            false
        }
        UiEvent::OpProgress(progress) => {
            crate::views::shell::clean::on_op_progress(state, &progress);
            // Refresh the watcher suppression window: a long operation must keep
            // its own events out of the listing queue.
            if let Some(roots) = state.op_roots.get(&progress.id.0).cloned() {
                state.send(Command::RegisterOpRoots {
                    id: progress.id,
                    roots,
                });
            }
            let label = crate::views::shell::undo::running_label(state, progress.id.0)
                .or_else(|| {
                    let kind = state.ops.get(&progress.id.0).copied();
                    kind.map(AppState::op_label)
                })
                .unwrap_or_else(|| i18n::t("app.name"));
            // One large file is a single item: only its bytes tell how far a copy is.
            let bytes = matches!(
                state.ops.get(&progress.id.0),
                Some(
                    cajonera_core::OpKind::Copy
                        | cajonera_core::OpKind::Duplicate
                        | cajonera_core::OpKind::Move
                        | cajonera_core::OpKind::ExtractArchive
                        | cajonera_core::OpKind::CompressArchive
                )
            )
            .then_some(progress.bytes_total)
            .flatten()
            .filter(|total| *total > 0)
            .map(|total| (progress.bytes_done.min(total), total));
            let counted = match bytes {
                Some((done, total)) => (done, Some(total)),
                None => (progress.files_done, progress.files_total),
            };
            let percent = match counted {
                (done, Some(total)) if total > 0 => {
                    Some(((done.saturating_mul(100) / total).min(100)) as u32)
                }
                _ => None,
            };
            if !state.is_quiet_op(progress.id.0) {
                let waiting = state
                    .waiting_ops
                    .get(&progress.id.0)
                    .and_then(|op| op.waiting.clone());
                let view = OpProgressView {
                    id: progress.id.0,
                    operation: label,
                    done: progress.files_done,
                    total: progress.files_total,
                    percent,
                    bytes,
                    pace: progress.pace,
                    current: Some(progress.current.display().to_string()),
                    cancellable: true,
                    waiting,
                };
                if state.waiting_ops.contains_key(&progress.id.0) {
                    state.waiting_ops.insert(progress.id.0, view.clone());
                }
                state.shell.status.operation = Some(view);
                state.shell.status.tasks = state.visible_tasks();
            }
            true
        }
        UiEvent::OpWaiting(waiting) => {
            if state.is_quiet_op(waiting.id.0) {
                return false;
            }
            let wait_view = crate::views::status::OpWaitingView {
                device: waiting.device,
                root: waiting.root.clone(),
                another: waiting.another,
            };
            let mut view = state
                .waiting_ops
                .get(&waiting.id.0)
                .cloned()
                .or_else(|| {
                    state
                        .shell
                        .status
                        .operation
                        .as_ref()
                        .filter(|op| op.id == waiting.id.0)
                        .cloned()
                })
                .unwrap_or_else(|| {
                    let label = crate::views::shell::undo::running_label(state, waiting.id.0)
                        .or_else(|| {
                            state
                                .ops
                                .get(&waiting.id.0)
                                .copied()
                                .map(AppState::op_label)
                        })
                        .unwrap_or_else(|| i18n::t("app.name"));
                    OpProgressView {
                        id: waiting.id.0,
                        operation: label,
                        cancellable: true,
                        ..Default::default()
                    }
                });
            view.waiting = Some(wait_view);
            state.waiting_ops.insert(waiting.id.0, view.clone());
            state.shell.status.waiting_tasks = state.waiting_ops.len() as u32;
            let show = state
                .shell
                .status
                .operation
                .as_ref()
                .is_none_or(|op| op.id == waiting.id.0 || op.waiting.is_some());
            if show {
                state.shell.status.operation = Some(view);
            }
            state.shell.status.tasks = state.visible_tasks();
            state.device_left(&waiting.root);
            true
        }
        UiEvent::OpResumed(id) => {
            let removed = state.waiting_ops.remove(&id.0);
            state.shell.status.waiting_tasks = state.waiting_ops.len() as u32;
            if let Some(waiting) = removed.as_ref().and_then(|op| op.waiting.as_ref()) {
                state.device_answered(&waiting.root);
            }
            if let Some(op) = state.shell.status.operation.as_mut()
                && op.id == id.0
            {
                op.waiting = None;
            } else if let Some(mut view) = removed {
                view.waiting = None;
                state.shell.status.operation = Some(view);
            }
            true
        }
        UiEvent::ArchivePassword(ask) => {
            let mut password = rune::TextEdit::default();
            password.set_secure(true);
            state
                .archive_passwords
                .push_back(crate::state::ArchivePasswordUi {
                    wait: ask.wait,
                    archive: ask.archive,
                    wrong: ask.wrong,
                    password,
                });
            true
        }
        UiEvent::ArchivePasswordClosed { wait } => {
            state.archive_passwords.retain(|prompt| prompt.wait != wait);
            true
        }
        UiEvent::OpConflict(conflict) => {
            // The operation is blocked until the dialog answers: never resolve
            // silently here. One operation runs at a time, so one slot is enough.
            let source_kind = conflict.metadata.source_kind;
            let destination_kind = conflict.metadata.destination_kind;
            let multiple_in_progress = state
                .shell
                .status
                .operation
                .as_ref()
                .and_then(|op| op.total)
                .is_some_and(|total| total > 1);
            let multiple = state.op_multi.contains(&conflict.id.0)
                || (!source_kind.is_some_and(cajonera_core::EntryKind::is_dir)
                    && multiple_in_progress);
            state.conflict = Some(crate::state::ConflictUi {
                id: conflict.id,
                source: conflict.source,
                destination: conflict.destination,
                source_kind,
                destination_kind,
                metadata: conflict.metadata,
                multiple,
                from_batch: false,
            });
            state.conflict_apply_to_all = false;
            true
        }
        UiEvent::OpenFolder { pane, path } => {
            if state.pane(pane).is_none() {
                return false;
            }
            if state.active_pane_id() == Some(pane) {
                state.clear_search();
            }
            state.open_path(pane, path, true);
            true
        }
        UiEvent::ClipboardImageSaved { id, path } => {
            state.created_image_paths.insert(id.0, path.clone());
            if let Some(pane) = state.active_pane_id()
                && state
                    .pane(pane)
                    .and_then(|p| p.nav.current.folder())
                    .is_some_and(|dir| path.parent() == Some(dir))
            {
                state.pending_select.insert(pane, path);
            }
            false
        }
        UiEvent::OpConflictBatch(mut batch) => {
            if batch.conflicts.len() == 1 && !batch.truncated {
                let conflict = batch.conflicts.remove(0);
                let source_kind = conflict.metadata.source_kind;
                let destination_kind = conflict.metadata.destination_kind;
                state.conflict = Some(crate::state::ConflictUi {
                    id: batch.id,
                    source: conflict.source,
                    destination: conflict.destination,
                    source_kind,
                    destination_kind,
                    metadata: conflict.metadata,
                    multiple: false,
                    from_batch: true,
                });
                state.conflict_apply_to_all = false;
            } else {
                state.conflict_batch = Some(crate::state::ConflictBatchUi {
                    id: batch.id,
                    conflicts: batch.conflicts,
                    truncated: batch.truncated,
                });
            }
            true
        }
        UiEvent::OpFinished(outcome) => {
            let created_image = state.created_image_paths.remove(&outcome.id.0);
            crate::views::shell::clean::on_op_finished(state, &outcome);
            crate::drawer::on_op_finished(state, &outcome);
            if let Some(roots) = state.op_roots.get(&outcome.id.0) {
                for root in roots {
                    state.folder_sizes.changed(root);
                    for files in state.files.values_mut() {
                        files.invalidate_thumb(root);
                    }
                }
            } else {
                state.folder_sizes.invalidate();
            }
            let quiet = state.is_quiet_op(outcome.id.0);
            if state.op_roots.remove(&outcome.id.0).is_some() {
                state.send(Command::UnregisterOpRoots { id: outcome.id });
            }
            if state
                .conflict
                .as_ref()
                .is_some_and(|conflict| conflict.id == outcome.id)
            {
                state.conflict = None;
            }
            if state
                .conflict_batch
                .as_ref()
                .is_some_and(|batch| batch.id == outcome.id)
            {
                state.conflict_batch = None;
            }
            let op_kind = state.ops.get(&outcome.id.0).copied();
            let label = op_kind
                .map(AppState::op_label)
                .unwrap_or_else(|| i18n::t("app.name"));
            let original_request = state.op_requests.remove(&outcome.id.0);
            // A suppressed watcher event cannot be relied on for reconciliation.
            if state.ops.contains_key(&outcome.id.0) {
                state.dirty_panes.extend(state.visible_panes());
            }
            state.finish_op(outcome.id.0);
            if outcome.status != OpStatus::Completed || !outcome.errors.is_empty() {
                if outcome.errors.is_empty() {
                    for files in state.files.values_mut() {
                        files.clear_omitted();
                    }
                } else {
                    let failed: Vec<_> = outcome
                        .errors
                        .iter()
                        .map(|error| error.path.clone())
                        .collect();
                    for files in state.files.values_mut() {
                        files.restore_paths(&failed);
                    }
                }
            }
            if !outcome.errors.is_empty() {
                let retry_requests = original_request
                    .as_ref()
                    .map(|req| cajonera_core::fsops::admin::build_normal_retry(req, &outcome))
                    .unwrap_or_default();
                let admin_plan = if cajonera_core::fsops::admin::pkexec_available() {
                    original_request.as_ref().and_then(|req| {
                        cajonera_core::fsops::admin::build_admin_retry(req, &outcome)
                    })
                } else {
                    None
                };
                let mut errors = in_use::entries(&outcome.errors);
                for (entry, raw) in errors.iter_mut().zip(&outcome.errors) {
                    if let cajonera_core::FsError::Disconnected { device, .. } = &raw.error {
                        entry.message =
                            i18n::t_args("ops.error.disconnected", &[("device", device.clone())]);
                    }
                }
                let lookup = in_use::look_up(state, op_kind, &outcome.errors, &mut errors);
                state.shell.overlays.op_error_summary = Some(crate::views::shell::OpErrorSummary {
                    operation: label.clone(),
                    completed: outcome.files_done,
                    errors,
                    retry_requests,
                    admin_plan,
                    lookup,
                });
            }
            if !quiet {
                if state
                    .shell
                    .status
                    .operation
                    .as_ref()
                    .is_some_and(|op| op.id == outcome.id.0)
                {
                    state.shell.status.operation = state.waiting_ops.values().next().cloned();
                }
                state.shell.status.tasks = state.visible_tasks();
            }
            let level = match outcome.status {
                OpStatus::Completed if outcome.errors.is_empty() => ToastLevel::Success,
                OpStatus::Completed => ToastLevel::Warning,
                OpStatus::Cancelled => ToastLevel::Info,
                OpStatus::Failed => ToastLevel::Error,
            };
            let message = match outcome.status {
                OpStatus::Completed if outcome.errors.is_empty() && created_image.is_some() => {
                    let name = created_image
                        .as_deref()
                        .and_then(std::path::Path::file_name)
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    i18n::t_args("ops.image_pasted", &[("name", name)])
                }
                OpStatus::Completed => i18n::t_args(
                    "ops.progress.done",
                    &[
                        ("completed", outcome.files_done.to_string()),
                        ("failed", outcome.errors.len().to_string()),
                    ],
                ),
                OpStatus::Cancelled => i18n::t_args(
                    "ops.progress.cancelled",
                    &[
                        ("completed", outcome.files_done.to_string()),
                        ("failed", outcome.errors.len().to_string()),
                    ],
                ),
                OpStatus::Failed => {
                    let (name, detail) = outcome
                        .errors
                        .first()
                        .map(|error| {
                            let name = error.path.display().to_string();
                            (name, in_use::error_text(&error.error))
                        })
                        .unwrap_or_else(|| (String::new(), i18n::t("ops.error.unknown")));
                    format!(
                        "{}: {detail}",
                        i18n::t_args("ops.error.title", &[("operation", label), ("name", name)])
                    )
                }
            };
            // Throw-to-trash is intentionally silent on success or cancellation;
            // only real errors/partial failures still surface.
            let silent =
                quiet && !matches!(outcome.status, OpStatus::Failed) && outcome.errors.is_empty();
            if !silent {
                state.push_toast(level, message);
                crate::views::shell::undo::offer(state, outcome.id);
            }
            true
        }
        UiEvent::AdminOpFinished { id, result } => {
            if let Some(roots) = state.op_roots.remove(&id.0) {
                for root in &roots {
                    state.folder_sizes.changed(root);
                    for files in state.files.values_mut() {
                        files.invalidate_thumb(root);
                    }
                }
                state.send(Command::UnregisterOpRoots { id });
            }
            let label = state
                .finish_admin_op(id.0)
                .unwrap_or_else(|| i18n::t("app.name"));
            state.dirty_panes.extend(state.visible_panes());
            match result {
                Ok(response) => {
                    let outcome = cajonera_core::fsops::admin::response_to_op_outcome(
                        id,
                        &response,
                        Duration::ZERO,
                    );
                    if outcome.errors.is_empty() {
                        state.push_toast(
                            ToastLevel::Success,
                            i18n::t_args(
                                "ops.admin.done",
                                &[("completed", outcome.files_done.to_string())],
                            ),
                        );
                    } else {
                        let level = if outcome.files_done > 0 {
                            ToastLevel::Warning
                        } else {
                            ToastLevel::Error
                        };
                        state.push_toast(
                            level,
                            i18n::t_args(
                                "ops.progress.done",
                                &[
                                    ("completed", outcome.files_done.to_string()),
                                    ("failed", outcome.errors.len().to_string()),
                                ],
                            ),
                        );
                        let errors = in_use::entries(&outcome.errors);
                        state.shell.overlays.op_error_summary =
                            Some(crate::views::shell::OpErrorSummary {
                                operation: label,
                                completed: outcome.files_done,
                                errors,
                                retry_requests: Vec::new(),
                                admin_plan: None,
                                lookup: None,
                            });
                    }
                }
                Err(cajonera_core::fsops::admin::AdminInvokeError::Cancelled) => {
                    state.push_toast(ToastLevel::Info, i18n::t("ops.admin.cancelled"));
                }
                Err(cajonera_core::fsops::admin::AdminInvokeError::NotAuthorized { .. }) => {
                    state.push_toast(ToastLevel::Error, i18n::t("ops.admin.not_authorized"));
                }
                Err(error) => {
                    state.push_toast(
                        ToastLevel::Error,
                        i18n::t_args("ops.admin.failed", &[("error", error.to_string())]),
                    );
                }
            }
            true
        }
        UiEvent::FilesMoved(moves) => {
            crate::usage::moved(state, &moves);
            crate::views::shell::tags::paths_moved(state, &moves)
        }
        UiEvent::FoldersMoved(moves) => {
            crate::usage::moved(state, &moves);
            let views_changed = crate::folder_views::folders_moved(state, &moves);
            let tags_changed = crate::views::shell::tags::paths_moved(state, &moves);
            views_changed || tags_changed
        }
        UiEvent::UndoHistory(history) => {
            crate::views::shell::undo::on_history(state, history);
            true
        }
        UiEvent::UndoFinished(outcome) => {
            crate::views::shell::undo::on_finished(state, &outcome);
            true
        }
        UiEvent::ThumbReady {
            generation,
            key,
            width,
            height,
            rgba,
            ..
        } => {
            if crate::views::shell::clean::duplicates::wants_thumb(state, generation) {
                return crate::views::shell::clean::duplicates::accept_thumb(
                    state, generation, width, height, rgba,
                );
            }
            // The result carries the request generation, not the path: route it
            // back to the entry that asked for it (a path may be pending in more
            // than one pane, so deliver to every pane that wants it).
            let mut buffer = Some(rgba);
            let mut delivered = false;
            for files in state.files.values_mut() {
                if let Some(path) = files.files().pending_path(generation) {
                    delivered |= files.files_mut().accept_shared_thumb(
                        generation,
                        &path,
                        key,
                        width,
                        height,
                        &mut buffer,
                    );
                }
            }
            if delivered {
                return true;
            }
            let Some(rgba) = buffer else { return false };
            if state.drawer.expects_thumb(generation) {
                return state.drawer.accept_thumb(generation, width, height, rgba);
            }
            state
                .folder_highlights
                .accept_thumb(generation, width, height, rgba)
        }
        UiEvent::SearchBatch {
            id,
            generation,
            hits,
        } => {
            let had = !hits.is_empty();
            state.push_search_hits(id, generation, hits);
            had
        }
        UiEvent::SearchDone {
            id,
            generation,
            outcome,
        } => {
            state.finish_search(id, generation, outcome);
            true
        }
        UiEvent::GlobalIndexProgress(status) => {
            crate::views::shell::quick_open::on_index_progress(state, status);
            state.quick_open.open
        }
        UiEvent::GlobalSearchResults { generation, result } => {
            crate::views::shell::quick_open::on_results(state, generation, result);
            state.quick_open.open
        }
        UiEvent::CleanScanProgress {
            id,
            generation,
            progress,
        } => crate::views::shell::clean::on_progress(state, id, generation, progress),
        UiEvent::CleanScanItem {
            id,
            generation,
            item,
        } => crate::views::shell::clean::on_item(state, id, generation, item),
        UiEvent::CleanScanDone {
            id,
            generation,
            outcome,
        } => crate::views::shell::clean::on_done(state, id, generation, outcome),
        UiEvent::HeavyScanItem {
            id,
            generation,
            item,
        } => crate::views::shell::clean::on_heavy_item(state, id, generation, item),
        UiEvent::HeavyScanDone {
            id,
            generation,
            outcome,
        } => crate::views::shell::clean::on_heavy_done(state, id, generation, outcome),
        UiEvent::DuplicateProgress {
            id,
            generation,
            progress,
        } => crate::views::shell::clean::duplicates::on_progress(state, id, generation, progress),
        UiEvent::DuplicateSetFound {
            id,
            generation,
            set,
        } => crate::views::shell::clean::duplicates::on_set(state, id, generation, set),
        UiEvent::DuplicateScanDone {
            id,
            generation,
            summary,
        } => crate::views::shell::clean::duplicates::on_done(state, id, generation, summary),
        UiEvent::DuplicatesChecked {
            id,
            generation,
            check,
        } => crate::views::shell::clean::duplicates::on_checked(state, id, generation, check),
        UiEvent::DiskUsageProgress {
            id,
            generation,
            progress,
        } => crate::views::shell::clean::disk_usage::on_progress(state, id, generation, progress),
        UiEvent::DiskUsageDone {
            id,
            generation,
            outcome,
        } => crate::views::shell::clean::disk_usage::on_done(state, id, generation, outcome),
        UiEvent::VolumesChanged(volumes) => {
            state.folder_sizes.invalidate();
            apply_volumes(state, &volumes);
            state.sync_shell();
            true
        }
        UiEvent::SecretUnlocked { pane } => {
            let root = state.secret_prompts.remove(&pane).map(|prompt| prompt.root);
            if let Some(root) = root {
                let now = Instant::now();
                state.secret_activity.insert(
                    pane,
                    crate::views::shell::secret::SecretActivity {
                        root,
                        unlocked_at: now,
                        last_activity: now,
                    },
                );
            }
            if let Some(location) = state.pane(pane).map(|p| p.nav.current.clone()) {
                state.open_path(pane, location, false);
            }
            true
        }
        UiEvent::SecretUnlockFailed { pane, message } => {
            if let Some(prompt) = state.secret_prompts.get_mut(&pane) {
                prompt.busy = false;
                prompt.error = Some(message);
            }
            true
        }
        UiEvent::SecretLocked { pane, root } => {
            state.secret_activity.remove(&pane);
            state.secret_prompts.remove(&pane);
            state.pending_secret_preview.remove(&pane);
            if state.pane(pane).is_some() {
                state.open_path(pane, root, true);
            }
            true
        }
        UiEvent::SecretSetupDone { ok, message } => {
            state.secret_setup_running = false;
            if ok {
                state.secret_setup_stage = crate::views::shell::secret::SecretSetupStage::Intro;
                state.secret_setup_show_password = false;
                state.secret_setup_show_confirm = false;
            }
            state.secret_setup_status = Some((ok, message.clone()));
            state.push_toast(
                if ok {
                    cajonera_core::ToastLevel::Success
                } else {
                    cajonera_core::ToastLevel::Error
                },
                if ok {
                    crate::i18n::t("secret.setup.done")
                } else {
                    message
                },
            );
            true
        }
        UiEvent::SecretEntryReady {
            pane,
            path,
            original,
            preview,
        } => {
            if preview && state.pending_secret_preview.get(&pane) == Some(&original) {
                state.pending_secret_preview.remove(&pane);
                state.quick_preview = Some(path);
                state.preview_zoom = Default::default();
                state.preview_pan = None;
                return true;
            }
            true
        }
        UiEvent::SecretEntryFailed { pane, message } => {
            state.pending_secret_preview.remove(&pane);
            state.push_toast(cajonera_core::ToastLevel::Error, message);
            true
        }
        UiEvent::SecretOpProgress {
            current,
            total,
            path,
            ..
        } => {
            let label = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            state.set_status(if total > 0 {
                format!(
                    "{label}: {:.1}% ({current}/{total} bytes)",
                    current as f64 * 100.0 / total as f64
                )
            } else {
                format!("{label}: {current} bytes")
            });
            true
        }
        UiEvent::SecretOpFinished {
            path,
            success,
            message,
            ..
        } => {
            state.push_toast(
                if success {
                    cajonera_core::ToastLevel::Success
                } else {
                    cajonera_core::ToastLevel::Error
                },
                message,
            );
            if success {
                // Refresh panes showing the transformed folder (locked
                // panes were already navigated by SecretLocked).
                let panes: Vec<(PaneId, cajonera_core::nav::Location)> = state
                    .workspace
                    .groups()
                    .iter()
                    .flat_map(|group| group.tabs.iter())
                    .filter_map(|tab| {
                        let loc = &tab.pane.nav.current;
                        (loc.folder() == Some(path.as_path())
                            || loc.secret().is_some_and(|(r, _)| r == path.as_path()))
                        .then(|| (tab.pane.id, loc.clone()))
                    })
                    .collect();
                for (pane, location) in panes {
                    state.open_path(pane, location, false);
                }
            }
            true
        }
        UiEvent::SecretVaultDecrypted { root } => {
            let panes = state.panes_with_secret_root(&root);
            for pane in panes {
                state.open_path(pane, root.clone(), false);
            }
            true
        }
        UiEvent::Toast(toast) => {
            state.push_toast(toast.level, toast.message);
            true
        }
    }
}

fn apply_listing_batch(
    state: &mut AppState,
    pane: PaneId,
    generation: Generation,
    entries: Vec<cajonera_core::FileEntry>,
) -> bool {
    if state.pane_generations.get(&pane) != Some(&generation) {
        return false;
    }
    let limit = if crate::folder_views::applied(state, pane) {
        crate::folder_views::BUFFERED_ROWS
    } else {
        4096
    };
    if let Some(files) = state.files.get_mut(&pane)
        && files.is_refreshing()
    {
        files.append_entries(entries);
        if !files.release_large_listing(generation, limit) {
            return false;
        }
        if let Some(pane_state) = state.pane_mut(pane) {
            pane_state.dir.state = ListingState::Streaming;
        }
        state.refresh_pane_content(pane);
        return true;
    }
    let Some(pane_state) = state.pane_mut(pane) else {
        return false;
    };
    pane_state.dir.state = ListingState::Streaming;
    if let Some(view) = state.shell.panes.iter_mut().find(|view| view.id == pane.0) {
        view.content.state = PaneLoadState::Loading;
    }
    let active = state.active_pane_id() == Some(pane);
    if let Some(files) = state.files.get_mut(&pane) {
        files.begin_stream(generation);
        files.append_entries(entries);
        if active {
            state.shell.status.items = files.entries().len() as u64;
        }
    }
    true
}

/// Queues thumbnails for the visible entries of every visible pane.
///
/// Each request gets its own generation, remembered in the pane: the core derives
/// the thumbnail key from metadata on its worker and echoes the generation back,
/// which is what maps a ready thumbnail to its entry without a UI-thread stat.
/// Requests are bounded per scan and deduplicated by path.
fn request_visible_thumbnails(state: &mut AppState, tx: &mut Tx) -> bool {
    if !tx.window_visible() {
        return false;
    }
    let scale = tx.scale();
    let active_pane = state.active_pane_id();
    let inspector_pending = state
        .shell
        .inspector_open
        .then(|| {
            state
                .preview
                .image_request()
                .map(|(generation, _, _)| generation)
        })
        .flatten();
    let panes = state.visible_panes();
    let mut batches = Vec::new();
    let mut cancel = false;
    for &pane in &panes {
        let pinned = (Some(pane) == active_pane)
            .then_some(inspector_pending)
            .flatten();
        let due = match state.files.get_mut(&pane) {
            Some(files) => files.files_mut().thumb_scan_due_preserving(scale, pinned),
            None => continue,
        };
        // The files of an archive or an unlocked Secret Folder are not on disk.
        if !due || state.is_archive_pane(pane) || state.pane_is_secret(pane) {
            continue;
        }
        let (class, wanted, cancel_stale) = match state.files.get_mut(&pane) {
            Some(files) => {
                let class = files.files().wanted_thumb_class(scale);
                let wanted = files.plan_thumb_requests_preserving(
                    crate::views::files::THUMB_REQUEST_LIMIT,
                    pinned,
                );
                let cancel_stale = files.files_mut().take_thumb_cancel_needed();
                (class, wanted, cancel_stale)
            }
            None => continue,
        };
        cancel |= cancel_stale;
        if !wanted.is_empty() {
            batches.push((pane, class, wanted));
        }
    }
    // A split may join a request from a previous frame. The worker drops
    // queued duplicates, so all subscribers must share the original generation.
    let mut requests = std::collections::HashMap::new();
    if panes.len() > 1 && (cancel || !batches.is_empty()) {
        for pane in &panes {
            if let Some(files) = state.files.get(pane) {
                requests.extend(files.files().pending_visible_thumbs());
            }
        }
    }
    // Cancellation is global. Preserve requests still needed by another pane.
    if cancel && requests.is_empty() {
        let floor = state.generations.next();
        state.send(Command::CancelThumbsBefore { generation: floor });
        state.drawer.thumbs_cancelled();
        state.clean.duplicates.thumbs_cancelled();
    }
    let mut queued = false;
    for (pane, class, wanted) in batches {
        // Push in reverse so ThumbQueue's LIFO visible pop decodes top-of-viewport
        // entries first while newer scrolls still preempt older ones.
        for source in wanted.into_iter().rev() {
            let mut enqueue = || {
                queued = true;
                let generation = state.generations.next();
                state.send(Command::ThumbPath {
                    source: source.clone(),
                    class,
                    generation,
                });
                generation
            };
            let generation = if panes.len() == 1 {
                enqueue()
            } else {
                *requests
                    .entry((source.clone(), class))
                    .or_insert_with(enqueue)
            };
            if let Some(files) = state.files.get_mut(&pane) {
                files
                    .files_mut()
                    .track_thumb_request(generation, source, Some(class));
            }
        }
    }
    queued
}

/// Queues thumbnails for visible image hits in the categorized search results list.
///
/// Reuses the active pane's thumbnail cache and pending-generation routing so
/// `UiEvent::ThumbReady` automatically delivers decoded previews to `search_hit_row`.
fn request_visible_search_thumbnails(state: &mut AppState, tx: &mut Tx) -> bool {
    let Some(pane) = state.active_pane_id() else {
        return false;
    };
    if !tx.window_visible() || state.pane_is_secret(pane) {
        return false;
    }
    let Some(search) = state.search.as_mut() else {
        return false;
    };
    if !search.take_visible_dirty() {
        return false;
    }
    let len = search.rows.len();
    let range = search.visible_rows.start.min(len)..search.visible_rows.end.min(len);
    if range.is_empty() {
        return false;
    }
    let slot = if search.has_nested_hits { 28.0 } else { 22.0 };
    let class = crate::views::files::thumb_class(slot * tx.scale());
    let image_paths: Vec<std::path::PathBuf> = search.rows[range]
        .iter()
        .filter_map(|row| match *row {
            crate::search_results::SearchRow::Hit {
                hit_index,
                category: crate::search_results::SearchCategory::Images,
            } => search.hits.get(hit_index).map(|hit| hit.path.clone()),
            _ => None,
        })
        .collect();
    if image_paths.is_empty() {
        return false;
    }
    let wanted = match state.files.get_mut(&pane) {
        Some(files) => files.files_mut().plan_thumb_paths(
            image_paths.iter().map(std::path::PathBuf::as_path),
            crate::views::files::THUMB_REQUEST_LIMIT,
        ),
        None => return false,
    };
    if wanted.is_empty() {
        return false;
    }
    for source in wanted.into_iter().rev() {
        let generation = state.generations.next();
        if let Some(files) = state.files.get_mut(&pane) {
            files
                .files_mut()
                .note_thumb_request(generation, source.clone());
        }
        state.send(Command::ThumbPath {
            source,
            class,
            generation,
        });
    }
    true
}

/// The thumbnail class that covers the inspector panel at scale: the
/// smallest class whose long edge covers the panel inner width (its clamped
/// width minus the 12pt padding on both sides), capped at the largest class
/// by thumb_class itself. None for a non-finite width, where no rendition
/// can be sized.
fn inspector_need_class(width: f32, scale: f32) -> Option<cajonera_core::ThumbClass> {
    if !width.is_finite() {
        return None;
    }
    let inner = width.clamp(
        crate::views::metrics::INSPECTOR_MIN,
        crate::views::metrics::INSPECTOR_MAX,
    ) - 24.0;
    Some(crate::views::files::thumb_class(inner * scale))
}

/// Queues a panel-sized thumbnail rendition for the selected image while the
/// inspector is open or the Columns view shows its details.
///
/// The file view requests the class covering its icon slot (20pt rows, or the
/// grid icon), but the inspector draws the same pixels across the panel width
/// (default 320pt, so about 296pt of image), stretching a 128px icon thumbnail
/// until it blurs. Requesting the class that covers the panel at the current
/// scale through the same thumbnail service gives the inspector a sharp
/// rendition under its own cache key (the class is part of the key), without
/// changing the visible-row requests or their class. The request tracked in
/// Preview prevents re-issuing every frame; a rendition that already arrived
/// (or was evicted, or whose key a class change cleared) is told apart
/// through the pane pending map and thumbnail cache.
fn request_inspector_thumbnail(state: &mut AppState, tx: &mut Tx) -> bool {
    if !tx.window_visible() {
        return false;
    }
    let panel = state
        .shell
        .inspector_open
        .then_some(state.shell.inspector_width);
    let column = crate::columns::preview_width(state);
    let quick = state.quick_preview.as_ref().map(|_| 512.0);
    let Some(width) = panel
        .into_iter()
        .chain(column)
        .chain(quick)
        .reduce(f32::max)
    else {
        return false;
    };
    let Some(pane) = state.active_pane_id() else {
        return false;
    };
    let Some(entry) = state.selected_entry() else {
        return false;
    };
    if entry.kind != cajonera_core::EntryKind::File
        || state.is_archive_pane(pane)
        || state.pane_is_secret(pane)
        || !crate::views::files::has_thumbnail(entry)
    {
        return false;
    }
    let scale = tx.scale();
    let Some(need) = inspector_need_class(width, scale) else {
        return false;
    };
    let Some(files) = state.files.get(&pane) else {
        return false;
    };
    if files.files().requests_thumbnail(entry)
        && need.long_edge() <= files.files().wanted_thumb_class(scale).long_edge()
    {
        return false;
    }
    let path = entry.path();
    if let Some((generation, requested_path, requested_class)) = state.preview.image_request()
        && requested_path == path
        && requested_class == need
        && (files.files().pending_path(generation).is_some()
            || files.files().thumbnail(entry).is_some())
    {
        return false;
    }
    let generation = state.generations.next();
    if let Some(files) = state.files.get_mut(&pane) {
        files
            .files_mut()
            .note_thumb_request(generation, path.clone());
    }
    state
        .preview
        .note_image_request(generation, path.clone(), need);
    state.send(Command::ThumbPath {
        source: path,
        class: need,
        generation,
    });
    true
}

pub(crate) fn format_volume_tooltip(volume: &cajonera_core::Volume) -> Option<String> {
    let health = volume.health.as_ref()?;
    let mut lines = Vec::new();
    if let Some(model) = &health.model {
        lines.push(model.clone());
    }
    if let Some(status) = health.status {
        use cajonera_core::mounts::smart::SmartStatus;
        let status_key = match status {
            SmartStatus::Ok => "dialog.properties.smart_ok",
            SmartStatus::Warning => "dialog.properties.smart_warning",
            SmartStatus::Failing => "dialog.properties.smart_failing",
        };
        lines.push(format!(
            "{}: {}",
            i18n::t("dialog.properties.smart_status"),
            i18n::t(status_key)
        ));
    }
    if let Some(temp) = health.temperature_c {
        lines.push(format!(
            "{}: {} °C",
            i18n::t("dialog.properties.temperature"),
            temp
        ));
    }
    if let Some(hours) = health.power_on_hours {
        lines.push(format!(
            "{}: {} h",
            i18n::t("dialog.properties.power_on_hours"),
            hours
        ));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

pub(crate) fn apply_volumes(state: &mut AppState, volumes: &[cajonera_core::Volume]) {
    state.volumes = volumes.to_vec();
    crate::views::shell::network_connect::refresh_saved_connections(state);
    let sidebar_cfg = state.config.as_ref().map(|file| &file.config().sidebar);
    let show_hidden_devices = sidebar_cfg.is_some_and(|cfg| cfg.show_hidden_devices);
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum RowBucket {
        Device,
        Cloud,
        Network,
    }
    let mut rows: Vec<(RowBucket, SidebarRowView)> = volumes
        .iter()
        .filter_map(|volume| {
            let cloud = cajonera_core::mounts::cloud::is_cloud(volume);
            let network = !cloud && cajonera_core::mounts::network::is_network(volume);
            let bucket = if cloud {
                RowBucket::Cloud
            } else if network {
                RowBucket::Network
            } else {
                RowBucket::Device
            };
            let remote = cloud || network;
            if network
                && state.kdeconnect_devices.iter().any(|device| {
                    device.has_sftp
                        && device.sftp_mount_point.as_deref() == Some(volume.mount_point.as_path())
                })
            {
                return None;
            }
            let icon_key = if remote {
                cajonera_core::mounts::network::preference_key(&volume.mount_point)
            } else {
                crate::views::shell::icon_overrides::device_icon_key(
                    volume.uuid.as_deref(),
                    &volume.mount_point,
                )
            };
            let is_hidden = sidebar_cfg.is_some_and(|cfg| cfg.is_device_hidden(&icon_key));
            if is_hidden && !show_hidden_devices {
                return None;
            }
            let capacity_ratio = match (remote, volume.free_bytes, volume.total_bytes) {
                (false, Some(free), Some(total)) if total > 0 => {
                    let used = total.saturating_sub(free) as f32 / total as f32;
                    Some(used.clamp(0.0, 1.0))
                }
                _ => None,
            };
            let custom_icon =
                crate::views::shell::icon_overrides::load_override_pixels(state, &icon_key)
                    .map(crate::views::sidebar::RowIcon);
            let saved_label = if remote {
                state.network_label_for(&volume.mount_point)
            } else {
                None
            };
            let owned = state
                .network_runtime
                .owned_connections
                .values()
                .any(|path| path == &volume.mount_point);
            let disconnectable = if cloud {
                cajonera_core::mounts::cloud::is_disconnectable(volume) || owned
            } else if network {
                cajonera_core::mounts::network::is_disconnectable(volume) || owned
            } else {
                false
            };
            Some((
                bucket,
                SidebarRowView {
                    id: volume.mount_point.display().to_string(),
                    label: saved_label.unwrap_or_else(|| {
                        if volume.label.trim().is_empty() {
                            volume.mount_point.display().to_string()
                        } else {
                            volume.label.clone()
                        }
                    }),
                    glyph: match bucket {
                        RowBucket::Cloud => SidebarGlyph::Cloud,
                        RowBucket::Network => SidebarGlyph::Network,
                        RowBucket::Device => SidebarGlyph::Drive,
                    },
                    ejectable: if remote {
                        disconnectable
                    } else {
                        volume.removable
                    },
                    disabled: volume.fs_type.as_deref()
                        == Some(cajonera_core::mounts::network::PENDING),
                    detail: if volume.fs_type.as_deref()
                        == Some(cajonera_core::mounts::network::PENDING)
                    {
                        Some(i18n::t("nav.network.inactive"))
                    } else if remote {
                        None
                    } else {
                        volume.free_bytes.map(i18n::size)
                    },
                    tooltip: if remote {
                        None
                    } else {
                        format_volume_tooltip(volume)
                    },
                    custom_icon,
                    icon_key: Some(icon_key),
                    device_source: volume.source.clone(),
                    capacity_ratio,
                    health_status: if remote {
                        None
                    } else {
                        volume.health.as_ref().and_then(|h| h.status)
                    },
                    hidden_dimmed: is_hidden,
                    ..SidebarRowView::default()
                },
            ))
        })
        .collect();
    let mut cloud_rows = Vec::new();
    let mut network_rows = Vec::new();
    let mut device_rows = Vec::new();
    for (bucket, row) in rows.drain(..) {
        match bucket {
            RowBucket::Cloud => cloud_rows.push(row),
            RowBucket::Network => network_rows.push(row),
            RowBucket::Device => device_rows.push(row),
        }
    }
    device_rows.extend(crate::views::shell::kdeconnect::sidebar_rows(state));
    state.shell.sidebar.sections.retain(|section| {
        section.id != "devices" && section.id != "cloud" && section.id != "network"
    });
    if !device_rows.is_empty() {
        let icon = crate::views::shell::sidebar_sections::resolved_view_icon(state, "devices");
        let color = crate::views::shell::sidebar_sections::section_color(state, "devices");
        let hidden = crate::views::shell::sidebar_sections::is_view_hidden(state, "devices");
        let collapsed = crate::views::shell::sidebar_sections::is_view_collapsed(state, "devices");
        state.shell.sidebar.sections.push(SidebarSectionView {
            id: "devices".to_owned(),
            title: i18n::t("nav.sidebar.devices"),
            icon,
            custom_icon: None,
            color,
            hidden,
            collapsed,
            rows: device_rows,
        });
    }
    if !cloud_rows.is_empty() {
        state.shell.sidebar.sections.push(SidebarSectionView {
            id: "cloud".to_owned(),
            title: i18n::t("nav.sidebar.cloud"),
            icon: crate::views::shell::sidebar_sections::resolved_view_icon(state, "cloud"),
            custom_icon: None,
            color: crate::views::shell::sidebar_sections::section_color(state, "cloud"),
            hidden: crate::views::shell::sidebar_sections::is_view_hidden(state, "cloud"),
            collapsed: crate::views::shell::sidebar_sections::is_view_collapsed(state, "cloud"),
            rows: cloud_rows,
        });
    }
    if !network_rows.is_empty() {
        state.shell.sidebar.sections.push(SidebarSectionView {
            id: "network".to_owned(),
            title: i18n::t("nav.sidebar.network"),
            icon: crate::views::shell::sidebar_sections::resolved_view_icon(state, "network"),
            custom_icon: None,
            color: crate::views::shell::sidebar_sections::section_color(state, "network"),
            hidden: crate::views::shell::sidebar_sections::is_view_hidden(state, "network"),
            collapsed: crate::views::shell::sidebar_sections::is_view_collapsed(state, "network"),
            rows: network_rows,
        });
    }
    crate::views::shell::sidebar_sections::apply_section_order(state);
    if let Some(volume) = volumes.iter().find(|volume| {
        !cajonera_core::mounts::network::is_network(volume)
            && !cajonera_core::mounts::cloud::is_cloud(volume)
            && volume.total_bytes.is_some()
    }) && let (Some(free), Some(total)) = (volume.free_bytes, volume.total_bytes)
    {
        state.shell.sidebar.capacity = Some(CapacityHint { free, total });
    }
}

// ---- settle -------------------------------------------------------------------------

/// Work that waits for the event drain: coalesced re-lists and the session snapshot.
fn settle(state: &mut AppState) -> bool {
    let mut changed = false;
    if state.visible.unwrap_or(true) && !state.dirty_panes.is_empty() {
        let mut dirty: Vec<PaneId> = state.dirty_panes.drain().collect();
        dirty.sort_by_key(|pane| pane.0);
        for pane in dirty {
            if let Some(location) = state.pane(pane).map(|pane| pane.nav.current.clone()) {
                state.start_listing(pane, location);
                changed = true;
            }
        }
    }
    state.schedule_session_save();
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_to_a_folder_opens_in_the_pane_that_asked() {
        let mut state = AppState::default();
        let root = std::env::temp_dir();
        state.workspace.open_tab(root.clone(), ViewMode::Details);
        let pane = state.active_pane_id().unwrap();
        let path = root.join("target");
        let gone = PaneId(pane.0 + 100);
        assert!(!apply_event(
            &mut state,
            UiEvent::OpenFolder {
                pane: gone,
                path: path.clone(),
            },
        ));
        assert_eq!(state.active_folder(), Some(root.as_path()));
        apply_event(
            &mut state,
            UiEvent::OpenFolder {
                pane,
                path: path.clone(),
            },
        );
        assert_eq!(state.active_folder(), Some(path.as_path()));
    }
    use cajonera_core::MetaUpdate;
    use std::path::PathBuf;

    use crate::views::files::FilesHost;

    use cajonera_core::session::Workspace;
    use cajonera_core::{EntryKind, FileEntry, Generation};

    fn entry(id: u32, name: &str) -> FileEntry {
        FileEntry {
            readonly: false,
            id,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(name)),
            ))
            .0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(name)),
            ))
            .1,
            kind: EntryKind::File,
            hidden: false,
            size: None,
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: cajonera_core::MetaState::Pending,
            extra: None,
        }
    }

    fn state_with_pane() -> AppState {
        let mut workspace = Workspace::new();
        workspace.open_tab(PathBuf::from("C:/work"), ViewMode::Details);
        let pane = workspace.active_pane().map(|pane| pane.id).unwrap();
        let mut state = AppState {
            workspace,
            ..AppState::default()
        };
        state.pane_generations.insert(pane, Generation(1));
        state.files_pane_mut();
        // Keep the source ahead of the manually installed generation.
        state.generations.next();
        state.shell.panes = vec![crate::views::shell::PaneView {
            id: pane.0,
            ..Default::default()
        }];
        state
    }

    #[test]
    fn password_prompts_wait_their_turn_and_only_their_own_end_closes_them() {
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        for wait in [1, 2, 3] {
            let ask = cajonera_core::archive::password::PasswordAsk {
                wait,
                archive: PathBuf::from(format!("{wait}.zip")),
                wrong: false,
            };
            apply_event(&mut state, UiEvent::ArchivePassword(ask));
        }
        let waits = |state: &AppState| -> Vec<u64> {
            let prompts = state.archive_passwords.iter();
            prompts.map(|prompt| prompt.wait).collect()
        };
        // A folder that cannot be listed has nothing to do with them.
        let generation = state.pane_generations.get(&pane).copied().unwrap();
        apply_event(
            &mut state,
            UiEvent::ListingFailed {
                pane,
                generation,
                error: cajonera_core::FsError::NoSpace,
            },
        );
        assert_eq!(waits(&state), [1, 2, 3]);
        apply_event(&mut state, UiEvent::ArchivePasswordClosed { wait: 2 });
        assert_eq!(waits(&state), [1, 3]);
        // Nothing typed: the prompt stays.
        state.submit_archive_password();
        assert_eq!(waits(&state), [1, 3]);
        state.cancel_archive_password();
        assert_eq!(waits(&state), [3]);
    }

    #[test]
    fn stale_listing_batches_are_dropped() {
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        assert!(!apply_event(
            &mut state,
            UiEvent::ListingBatch {
                pane,
                generation: Generation(0),
                entries: vec![entry(0, "stale.txt")],
            }
        ));

        assert!(state.files_pane().unwrap().entries().is_empty());

        assert!(apply_event(
            &mut state,
            UiEvent::ListingBatch {
                pane,
                generation: Generation(1),
                entries: vec![entry(0, "fresh.txt")],
            }
        ));
        assert_eq!(state.files_pane().unwrap().entries().len(), 1);
        assert_eq!(state.files_pane().unwrap().entries()[0].name(), "fresh.txt");
    }

    #[test]
    fn metadata_updates_rows_before_sorting() {
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        apply_event(
            &mut state,
            UiEvent::ListingBatch {
                pane,
                generation: Generation(1),
                entries: vec![entry(0, "a.txt")],
            },
        );
        apply_event(
            &mut state,
            UiEvent::MetadataBatch {
                pane,
                generation: Generation(1),
                updates: vec![MetaUpdate {
                    readonly: false,
                    id: 0,
                    size: Some(42),
                    modified: None,
                    mime: None,
                    icon: None,
                    meta: cajonera_core::MetaState::Ready,
                    extra: None,
                }],
            },
        );
        assert_eq!(state.files_pane().unwrap().entries()[0].size, Some(42));
    }

    #[test]
    fn sorted_order_reorders_the_rows() {
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        apply_event(
            &mut state,
            UiEvent::ListingBatch {
                pane,
                generation: Generation(1),
                entries: vec![entry(0, "b.txt"), entry(1, "a.txt")],
            },
        );
        apply_event(
            &mut state,
            UiEvent::Sorted {
                pane,
                generation: Generation(1),
                order: vec![1, 0],
            },
        );
        let names: Vec<&str> = state
            .files_pane()
            .unwrap()
            .entries()
            .iter()
            .map(|row| row.name().to_str().unwrap())
            .collect();
        assert_eq!(names, ["a.txt", "b.txt"]);
    }

    #[test]
    fn watcher_events_coalesce_into_one_relisting() {
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        let generation = state.pane_generations[&pane];
        state.visible = Some(true);
        assert!(!apply_event(
            &mut state,
            UiEvent::DirChanged {
                pane,
                path: PathBuf::from("C:/work"),
                event: cajonera_core::FsEvent::Created(PathBuf::from("C:/work/a.txt")),
            }
        ));
        assert!(!apply_event(
            &mut state,
            UiEvent::DirChanged {
                pane,
                path: PathBuf::from("C:/work"),
                event: cajonera_core::FsEvent::Modified(PathBuf::from("C:/work/a.txt")),
            }
        ));
        assert_eq!(state.dirty_panes.len(), 1);
        assert!(settle(&mut state));
        assert!(state.dirty_panes.is_empty());
        assert!(state.pane_generations[&pane] > generation);
    }

    struct TestWake;

    impl cajonera_core::Wake for TestWake {
        fn wake(&self) {}
    }

    /// Self-cleaning directory under the OS temp root.
    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new(tag: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let mut path = std::env::temp_dir();
            path.push(format!(
                "cajonera-{tag}-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).expect("temp root");
            Self(path)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn deferred_startup_lists_the_home_directory_through_the_core() {
        let root = TempRoot::new("startup");
        let home = root.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("alpha.txt"), b"a").unwrap();
        std::fs::write(home.join("beta.txt"), b"bb").unwrap();
        let paths = cajonera_core::config::Paths::with_roots(
            root.path().join("config"),
            root.path().join("state"),
            root.path().join("cache"),
        );

        let mut state = AppState {
            core: Some(
                cajonera_core::CoreHandle::start(
                    cajonera_core::Config::default(),
                    std::sync::Arc::new(TestWake),
                )
                .expect("core starts"),
            ),
            paths: Some(paths),
            home: Some(home),
            shell: crate::views::shell::ShellView::launch(),
            ..AppState::default()
        };
        let launch = crate::startup::load_fixture(&state);
        install(&mut state, launch);
        assert_eq!(state.startup, Startup::Ready);

        let mut sorted = false;
        for _ in 0..200 {
            let event = state
                .core
                .as_ref()
                .unwrap()
                .events
                .recv_timeout(Duration::from_secs(10))
                .expect("core event");
            if matches!(event, UiEvent::Sorted { .. }) {
                sorted = true;
            }
            apply_event(&mut state, event);
            if sorted {
                break;
            }
        }
        assert!(sorted, "the listing never produced a sorted order");
        let names: Vec<&str> = state
            .files_pane()
            .unwrap()
            .entries()
            .iter()
            .map(|row| row.name().to_str().unwrap())
            .collect();
        assert!(names.contains(&"alpha.txt"), "rows: {names:?}");
        assert!(names.contains(&"beta.txt"), "rows: {names:?}");
    }

    #[test]
    fn hidden_window_defers_relisting() {
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        let generation = state.pane_generations[&pane];
        state.visible = Some(false);
        state.dirty_panes.insert(pane);
        assert!(!settle(&mut state));
        assert_eq!(state.pane_generations[&pane], generation);
        assert_eq!(state.dirty_panes.len(), 1);
    }

    #[test]
    fn drain_keeps_polling_when_the_deadline_expires() {
        let mut queue = std::collections::VecDeque::from([UiEvent::VolumesChanged(Vec::new())]);
        let (events, more) = drain_batches(Duration::ZERO, DRAIN_MAX, || queue.pop_front());
        assert!(
            events == 0,
            "the deadline is checked before the first event"
        );
        assert!(more, "an exhausted budget must request another poll");
        assert_eq!(queue.len(), 1, "the event is left for the next poll");
    }

    #[test]
    fn drain_stops_at_the_hard_cap_and_keeps_polling() {
        let mut queue: std::collections::VecDeque<UiEvent> = (0..DRAIN_MAX + 10)
            .map(|_| UiEvent::VolumesChanged(Vec::new()))
            .collect();
        let (events, more) =
            drain_batches(Duration::from_secs(60), DRAIN_MAX, || queue.pop_front());
        assert_eq!(events, DRAIN_MAX);
        assert!(more);
        assert_eq!(queue.len(), 10);
    }

    #[test]
    fn empty_queue_does_not_keep_polling() {
        let (events, more) = drain_batches(Duration::from_secs(60), DRAIN_MAX, || None::<()>);
        assert!(events == 0);
        assert!(!more);
    }

    #[test]
    fn grid_navigation_publishes_only_sorted_rows() {
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        state.pane_mut(pane).unwrap().view = ViewMode::Grid;
        state.start_listing(pane, PathBuf::from("C:/downloads"));
        let generation = state.pane_generations[&pane];
        for (id, name) in [(0, "z.txt"), (1, "a.txt")] {
            apply_event(
                &mut state,
                UiEvent::ListingBatch {
                    pane,
                    generation,
                    entries: vec![entry(id, name)],
                },
            );
            assert!(state.files_pane().unwrap().entries().is_empty());
        }
        apply_event(
            &mut state,
            UiEvent::ListingDone {
                pane,
                generation,
                stats: Default::default(),
            },
        );
        assert!(state.files_pane().unwrap().entries().is_empty());
        apply_event(
            &mut state,
            UiEvent::Sorted {
                pane,
                generation,
                order: vec![1, 0],
            },
        );
        let rows = state.files_pane().unwrap().entries();
        assert_eq!((rows[0].id, rows[1].id), (1, 0));
    }

    #[test]
    fn large_grid_releases_the_buffer_and_keeps_streaming() {
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        state.pane_mut(pane).unwrap().view = ViewMode::Grid;
        state.start_listing(pane, PathBuf::from("C:/large"));
        let generation = state.pane_generations[&pane];
        for range in [0..4097, 4097..4100] {
            let count = range.end as usize;
            let entries = range.map(|id| entry(id, &format!("{id}.txt"))).collect();
            assert!(apply_event(
                &mut state,
                UiEvent::ListingBatch {
                    pane,
                    generation,
                    entries
                }
            ));
            assert_eq!(state.files_pane().unwrap().entries().len(), count);
        }
    }

    #[test]
    fn streaming_batches_reach_the_mounted_view_as_they_arrive() {
        use crate::views::files::FilesHost;

        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        // The shell mounts the active file view on its first frame.
        let _ = state.files_pane_mut();
        let mut version = None;
        for (index, name) in ["a.txt", "b.txt", "c.txt"].iter().enumerate() {
            assert!(apply_event(
                &mut state,
                UiEvent::ListingBatch {
                    pane,
                    generation: Generation(1),
                    entries: vec![entry(index as u32, name)],
                }
            ));
            assert_eq!(state.files_pane().unwrap().entries().len(), index + 1);
            assert_eq!(state.shell.panes[0].content.state, PaneLoadState::Loading);
            assert_eq!(
                state.files_pane().unwrap().entries().len(),
                index + 1,
                "the mounted view streams with the batch, not at ListingDone"
            );
            let current = state.files_pane().unwrap().files().rows_version;
            match version {
                None => version = current,
                // The first batch of a generation resets the rows; later ones append.
                Some(version) => assert_eq!(
                    current,
                    Some(version),
                    "a pure append keeps the append-only fast path"
                ),
            }
        }
        apply_event(
            &mut state,
            UiEvent::ListingDone {
                pane,
                generation: Generation(1),
                stats: Default::default(),
            },
        );
        assert_eq!(state.pane(pane).unwrap().dir.state, ListingState::Complete);
        assert_eq!(state.files_pane().unwrap().entries().len(), 3);
        assert!(
            state
                .files_pane()
                .unwrap()
                .files()
                .pending_generations()
                .is_empty(),
            "text entries request no thumbnails"
        );
    }

    #[test]
    fn new_tab_in_the_same_folder_seeds_rows_and_buffers_the_refresh() {
        let mut state = state_with_pane();
        let old = state.active_pane_id().unwrap();
        let path = state.active_folder().unwrap().to_path_buf();
        let seed = vec![entry(0, "a.txt"), entry(1, "b.txt")];
        state
            .files
            .get_mut(&old)
            .unwrap()
            .change_directory(path, seed);
        state.pane_mut(old).unwrap().dir.state = ListingState::Complete;
        let names = |state: &AppState| -> Vec<String> {
            state
                .files_pane()
                .unwrap()
                .entries()
                .iter()
                .map(|entry| entry.name().to_string_lossy().into_owned())
                .collect()
        };

        let tab = state.workspace.active_tab().unwrap().id.0.to_string();
        state.duplicate_tab(&tab);
        let fresh = state.active_pane_id().unwrap();
        assert_ne!(fresh, old);
        let generation = state.pane_generations[&fresh];
        assert_eq!(names(&state), ["a.txt", "b.txt"]);
        assert!(state.files_pane().unwrap().is_refreshing());
        assert_eq!(state.shell.panes[0].content.state, PaneLoadState::Ready);

        // The new listing arrives unsorted; it stays off-screen until Sorted swaps
        // the final order in atomically, so the visible rows never jump.
        let unsorted = vec![entry(0, "b.txt"), entry(1, "a.txt")];
        assert!(!apply_event(
            &mut state,
            UiEvent::ListingBatch {
                pane: fresh,
                generation,
                entries: unsorted,
            }
        ));
        assert_eq!(names(&state), ["a.txt", "b.txt"]);
        assert!(state.files_pane().unwrap().is_refreshing());
        assert_eq!(state.shell.panes[0].content.state, PaneLoadState::Ready);

        assert!(!apply_event(
            &mut state,
            UiEvent::ListingDone {
                pane: fresh,
                generation,
                stats: Default::default(),
            }
        ));
        assert_eq!(names(&state), ["a.txt", "b.txt"]);

        assert!(apply_event(
            &mut state,
            UiEvent::Sorted {
                pane: fresh,
                generation,
                order: vec![1, 0],
            }
        ));
        assert!(!state.files_pane().unwrap().is_refreshing());
        assert_eq!(names(&state), ["a.txt", "b.txt"]);
    }

    #[test]
    fn a_new_listing_generation_replaces_rows_instead_of_duplicating() {
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        let _ = state.files_pane_mut();
        for name in ["a.txt", "b.txt"] {
            apply_event(
                &mut state,
                UiEvent::ListingBatch {
                    pane,
                    generation: Generation(1),
                    entries: vec![entry(0, name)],
                },
            );
        }
        assert_eq!(state.files_pane().unwrap().entries().len(), 2);
        // A watcher re-list reuses the paths under a new generation.
        state.pane_generations.insert(pane, Generation(2));
        for name in ["a.txt", "b.txt"] {
            apply_event(
                &mut state,
                UiEvent::ListingBatch {
                    pane,
                    generation: Generation(2),
                    entries: vec![entry(0, name)],
                },
            );
        }
        assert_eq!(
            state.files_pane().unwrap().entries().len(),
            2,
            "the first batch of a generation starts from scratch"
        );
    }

    fn image_entry(id: u32, name: &str) -> FileEntry {
        let mut entry = entry(id, name);
        entry.mime = Some(cajonera_core::MimeInfo {
            mime: "image/png".into(),
            source: cajonera_core::MimeSource::Extension,
        });
        entry
    }

    #[test]
    fn throw_operation_progress_and_completion_stay_out_of_the_ui() {
        use cajonera_core::{OpId, OpOutcome, OpPhase, OpProgress, OpStatus};
        let mut state = state_with_pane();
        let id = 41u64;
        state.ops.insert(id, cajonera_core::OpKind::Trash);
        state.quiet_ops.insert(id);

        let progress = |done| {
            UiEvent::OpProgress(OpProgress {
                id: OpId(id),
                phase: OpPhase::Running,
                files_done: done,
                files_total: Some(1),
                bytes_done: 0,
                bytes_total: None,
                current: PathBuf::from("a.txt"),
                errors: 0,
                pace: Default::default(),
            })
        };
        apply_event(&mut state, progress(0));
        assert!(state.shell.status.operation.is_none());
        assert_eq!(state.shell.status.tasks, 0);

        let finished = |status, done, errors| {
            UiEvent::OpFinished(OpOutcome {
                id: OpId(id),
                status,
                files_done: done,
                bytes_done: 0,
                errors,
                elapsed: std::time::Duration::from_millis(1),
            })
        };
        apply_event(&mut state, finished(OpStatus::Completed, 1, Vec::new()));
        assert!(state.toasts.is_empty(), "toasts: {:?}", state.toasts);
        assert!(state.shell.overlays.toasts.is_empty());
        assert!(state.ops.is_empty());
        assert!(state.quiet_ops.is_empty());

        // Normal operations retain their usual completion toast.
        state.ops.insert(42, cajonera_core::OpKind::Trash);
        apply_event(
            &mut state,
            UiEvent::OpFinished(OpOutcome {
                id: OpId(42),
                status: OpStatus::Completed,
                files_done: 1,
                bytes_done: 0,
                errors: Vec::new(),
                elapsed: std::time::Duration::from_millis(1),
            }),
        );
        assert!(!state.toasts.is_empty());
    }

    #[test]
    fn visible_search_image_thumbnails_are_requested_and_routed_back() {
        use crate::state::SearchUi;
        use cajonera_core::{EntryKind, SearchHit, SearchId};
        use std::path::PathBuf;

        let mut state = state_with_pane();
        let _ = state.files_pane_mut();
        let root = PathBuf::from("/tmp/root");
        let img = root.join("sub/photo.png");
        let doc = root.join("sub/notes.pdf");
        let mut search = SearchUi::with_hits(
            SearchId(1),
            Generation(1),
            "sub".into(),
            root,
            vec![
                SearchHit {
                    metadata: None,
                    hidden: false,
                    path: img.clone(),
                    name: "photo.png".into(),
                    kind: EntryKind::File,
                    score: 10,
                },
                SearchHit {
                    metadata: None,
                    hidden: false,
                    path: doc,
                    name: "notes.pdf".into(),
                    kind: EntryKind::File,
                    score: 10,
                },
            ],
            true,
        );
        search.set_visible_rows(0..search.rows.len());
        state.search = Some(search);

        let mut tx = Tx::default();
        assert!(request_visible_search_thumbnails(&mut state, &mut tx));
        let generations = state.files_pane().unwrap().files().pending_generations();
        assert_eq!(
            generations.len(),
            1,
            "only visible image hits request thumbnails"
        );
        assert!(
            !request_visible_search_thumbnails(&mut state, &mut tx),
            "a second poll without scroll/batch changes requests nothing"
        );

        let generation = generations[0];
        apply_event(
            &mut state,
            UiEvent::ThumbReady {
                generation,
                key: cajonera_core::ThumbKey(generation.0),
                width: 1,
                height: 1,
                rgba: vec![0, 0, 0, 0],
                size: 1,
            },
        );
        let entry = cajonera_core::FileEntry {
            readonly: false,
            id: 0,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(&(img))).0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(&(img))).1,
            kind: EntryKind::File,
            hidden: false,
            size: None,
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: cajonera_core::MetaState::Ready,
            extra: None,
        };
        assert!(
            state
                .files_pane()
                .unwrap()
                .files()
                .thumbnail(&entry)
                .is_some(),
            "decoded thumbnail is ready for search_hit_row"
        );
    }

    #[test]
    fn split_panes_share_a_request_and_suspending_one_preserves_the_other() {
        for delayed in [false, true] {
            let mut state = state_with_pane();
            assert!(state.split_pane(cajonera_core::SplitAxis::Horizontal));
            let panes = state.visible_panes();
            assert_eq!(panes.len(), 2);
            let entry = image_entry(0, "shared.png");
            for pane in &panes {
                if delayed && *pane == panes[1] {
                    assert!(request_visible_thumbnails(&mut state, &mut Tx::default()));
                }
                let files = state.files.get_mut(pane).unwrap();
                files.set_entries(vec![entry.clone()]);
                files.files_mut().set_visible(0..1);
            }
            assert_eq!(
                request_visible_thumbnails(&mut state, &mut Tx::default()),
                !delayed
            );
            let pending = state.files[&panes[0]].files().pending_generations();
            assert_eq!(pending.len(), 1);
            assert_eq!(
                pending,
                state.files[&panes[1]].files().pending_generations()
            );
            assert!(apply_event(
                &mut state,
                UiEvent::ThumbReady {
                    generation: pending[0],
                    key: cajonera_core::ThumbKey(42),
                    width: 1,
                    height: 1,
                    rgba: vec![0; 4],
                    size: 1,
                }
            ));
            for pane in &panes {
                let files = state.files[pane].files();
                assert!(files.pending_generations().is_empty());
                assert!(files.thumbnail(&entry).is_some());
            }
            state.files.get_mut(&panes[0]).unwrap().suspend();
            assert!(state.files[&panes[1]].files().thumbnail(&entry).is_some());
        }
    }

    #[test]
    fn visible_thumbnails_are_requested_once_and_routed_back() {
        let mut state = state_with_pane();
        {
            let files = state.files_pane_mut();
            files.set_entries(vec![
                image_entry(0, "a.png"),
                image_entry(1, "b.png"),
                image_entry(2, "c.png"),
            ]);
            files.files_mut().set_visible(0..2);
        }
        let mut tx = Tx::default();
        assert!(request_visible_thumbnails(&mut state, &mut tx));
        let generations = state.files_pane().unwrap().files().pending_generations();
        assert_eq!(
            generations.len(),
            2,
            "only the visible images are requested"
        );
        assert!(
            !request_visible_thumbnails(&mut state, &mut tx),
            "a frame without a window change requests nothing"
        );

        for generation in generations {
            apply_event(
                &mut state,
                UiEvent::ThumbReady {
                    generation,
                    key: cajonera_core::ThumbKey(generation.0),
                    width: 1,
                    height: 1,
                    rgba: vec![0, 0, 0, 0],
                    size: 1,
                },
            );
        }
        let files = state.files_pane().unwrap();
        assert!(
            files.files().pending_generations().is_empty(),
            "every result routed"
        );
        assert!(files.files().thumbnail(&files.entries()[0]).is_some());
        assert!(files.files().thumbnail(&files.entries()[1]).is_some());
        assert!(
            files.files().thumbnail(&files.entries()[2]).is_none(),
            "an off-screen entry got nothing"
        );
        // The real app host (`AppState`) does not override `thumbnail`: the trait
        // default resolves it from the mounted file state.
        let first = files.entries()[0].clone();
        assert!(state.thumbnail(&first).is_some());

        // Scrolling opens a new window: only the newly visible entry is asked for.
        state.files_pane_mut().files_mut().set_visible(2..3);
        assert!(request_visible_thumbnails(&mut state, &mut tx));
        assert_eq!(
            state
                .files_pane()
                .unwrap()
                .files()
                .pending_generations()
                .len(),
            1
        );
    }

    #[test]
    fn deferred_startup_reports_interrupted_journals() {
        let root = TempRoot::new("journal");
        let home = root.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let paths = cajonera_core::config::Paths::with_roots(
            root.path().join("config"),
            root.path().join("state"),
            root.path().join("cache"),
        );
        {
            let mut journal =
                cajonera_core::fsops::Journal::open(paths.state_dir(), cajonera_core::OpId(7))
                    .expect("journal");
            let request = cajonera_core::FsOpRequest {
                sources: vec![home.join("a.txt")],
                destination: cajonera_core::Destination::IntoDir(home.clone()),
                kind: cajonera_core::OpKind::Copy,
                options: Default::default(),
            };
            journal.record(&cajonera_core::fsops::JournalRecord::start(
                cajonera_core::OpId(7),
                &request.kind,
                &request,
                None,
                None,
            ));
        }

        let mut state = AppState {
            core: Some(
                cajonera_core::CoreHandle::start(
                    cajonera_core::Config::default(),
                    std::sync::Arc::new(TestWake),
                )
                .expect("core starts"),
            ),
            paths: Some(paths),
            home: Some(home),
            shell: crate::views::shell::ShellView::launch(),
            ..AppState::default()
        };
        let launch = crate::startup::load_fixture(&state);
        install(&mut state, launch);
        assert_eq!(state.next_op, 8, "the recovered id is never reused");
        assert_eq!(state.recovered_operations().len(), 1);
        assert!(
            state
                .shell
                .overlays
                .toasts
                .iter()
                .any(|toast| toast.action == Some(crate::views::shell::ToastAction::ReviewJournal)),
            "toasts: {:?}",
            state.shell.overlays.toasts
        );
    }

    #[test]
    fn language_is_applied_only_when_configured() {
        let base = std::env::temp_dir().join("cajonera-language-test");
        let plain = ConfigFile::load(base.join("missing.toml"));
        assert_eq!(language_setting(&plain), None);
        let configured =
            ConfigFile::from_source(base.join("config.toml"), "[general]\nlanguage = \"es\"\n");
        assert_eq!(language_setting(&configured), Some("es"));
    }

    #[test]
    fn runtime_options_reach_the_view_state() {
        use crate::views::files::FilesHost;

        let mut state = state_with_pane();
        let _ = state.files_pane_mut();
        state.config = Some(ConfigFile::from_source(
            "config.toml",
            "[appearance]\nicon_size = 128\n[search]\nrecursive_default = true\n",
        ));

        apply_runtime_options(&mut state);

        assert_eq!(state.icon_size, 128);
        assert!(
            state.recursive_search,
            "search.recursive_default must reach the search field"
        );
        assert_eq!(
            state.files_pane().unwrap().files().grid.icon_size.px(),
            128.0,
            "icon_size must reach an already mounted view"
        );
    }

    #[test]
    fn inspector_rendition_class_covers_the_panel_at_scale() {
        use cajonera_core::ThumbClass;
        // Default panel (320pt): 296pt of image needs the 512 class at 1x and 2x.
        assert_eq!(inspector_need_class(320.0, 1.0), Some(ThumbClass::Px512));
        assert_eq!(inspector_need_class(320.0, 2.0), Some(ThumbClass::Px512));
        // Minimum panel at 1x: 216pt of image fits the 256 class.
        assert_eq!(inspector_need_class(240.0, 1.0), Some(ThumbClass::Px256));
        // Maximum panel at 1x is capped by the largest class.
        assert_eq!(inspector_need_class(520.0, 1.0), Some(ThumbClass::Px512));
        assert_eq!(inspector_need_class(f32::NAN, 1.0), None);
    }

    #[test]
    fn scrolling_away_preserves_pending_inspector_thumbnail() {
        let mut state = state_with_pane();
        state.shell.inspector_open = true;
        state.shell.inspector_width = 320.0;
        let entries: Vec<FileEntry> = (0..120)
            .map(|i| image_entry(i, &format!("photo-{i}.png")))
            .collect();
        let selected_path = entries[0].path();
        {
            let files = state.files_pane_mut();
            files.set_entries(entries);
            let (fs, entries) = files.split_mut();
            fs.selection
                .click(&selected_path, Default::default(), entries);
            fs.set_visible(0..10);
        }

        let mut tx = Tx::default();
        assert!(request_inspector_thumbnail(&mut state, &mut tx));
        let (inspector_gen, inspector_path, _) =
            state.preview.image_request().expect("inspector request");
        assert_eq!(inspector_path, selected_path);
        assert_eq!(
            state
                .files_pane()
                .unwrap()
                .files()
                .pending_path(inspector_gen),
            Some(selected_path.clone())
        );

        // Scroll far beyond the overscan margin of row 0.
        state.files_pane_mut().files_mut().set_visible(100..110);
        assert!(request_visible_thumbnails(&mut state, &mut tx));
        assert_eq!(
            state
                .files_pane()
                .unwrap()
                .files()
                .pending_path(inspector_gen),
            Some(selected_path),
            "inspector's pending 512px request must survive scrolling away"
        );
    }

    #[test]
    fn device_rows_carry_uuid_icon_key_and_source() {
        use std::path::PathBuf as PB;
        let volume =
            |mount: &str, uuid: Option<&str>, source: Option<&str>| cajonera_core::Volume {
                id: mount.to_owned(),
                label: "USB".to_owned(),
                mount_point: PB::from(mount),
                fs_type: Some("vfat".to_owned()),
                total_bytes: Some(100),
                free_bytes: Some(40),
                removable: true,
                uuid: uuid.map(str::to_owned),
                source: source.map(PB::from),
                health: None,
            };
        let volumes = vec![
            volume("/run/media/me/USB", Some("AB12-CD34"), Some("/dev/sdb1")),
            volume("/run/media/me/TMP", None, None),
        ];
        let mut state = AppState::default();
        apply_volumes(&mut state, &volumes);
        let section = state
            .shell
            .sidebar
            .sections
            .iter()
            .find(|section| section.id == "devices")
            .expect("devices section");
        assert_eq!(section.rows[0].icon_key.as_deref(), Some("uuid:AB12-CD34"));
        assert_eq!(
            section.rows[0].device_source.as_deref(),
            Some(std::path::Path::new("/dev/sdb1"))
        );
        assert_eq!(
            section.rows[1].icon_key.as_deref(),
            Some("mount:/run/media/me/TMP")
        );
    }

    #[test]
    fn cloud_rows_are_separate_and_disconnectable_when_mounted() {
        let local = cajonera_core::Volume {
            id: "/".into(),
            label: "Local".into(),
            mount_point: "/".into(),
            fs_type: Some("ext4".into()),
            total_bytes: Some(100),
            free_bytes: Some(50),
            removable: false,
            uuid: None,
            source: None,
            health: None,
        };
        let provider = cajonera_core::Volume {
            id: "/cloud/gdrive".into(),
            label: "Google Drive".into(),
            mount_point: "/cloud/gdrive".into(),
            fs_type: Some(cajonera_core::mounts::cloud::CLOUD_PROVIDER.into()),
            total_bytes: None,
            free_bytes: None,
            removable: false,
            uuid: None,
            source: None,
            health: None,
        };
        let mounted = cajonera_core::Volume {
            id: "/mnt/rclone-gdrive".into(),
            label: "gdrive".into(),
            mount_point: "/mnt/rclone-gdrive".into(),
            fs_type: Some(cajonera_core::mounts::cloud::RCLONE_FS.into()),
            total_bytes: None,
            free_bytes: None,
            removable: false,
            uuid: None,
            source: Some("gdrive:".into()),
            health: None,
        };
        let mut state = AppState {
            config: Some(ConfigFile::from_source(
                std::env::temp_dir().join("cloud-ui-config.toml"),
                "",
            )),
            ..AppState::default()
        };
        apply_volumes(&mut state, &[local, provider, mounted]);
        let section = state
            .shell
            .sidebar
            .sections
            .iter()
            .find(|s| s.id == "cloud")
            .expect("cloud section must exist");
        assert_eq!(section.rows.len(), 2);
        assert_eq!(section.rows[0].label, "Google Drive");
        assert_eq!(section.rows[0].glyph, SidebarGlyph::Cloud);
        assert!(!section.rows[0].ejectable);
        assert_eq!(section.rows[1].label, "gdrive");
        assert_eq!(section.rows[1].glyph, SidebarGlyph::Cloud);
        assert!(section.rows[1].ejectable);
    }
    #[test]
    fn network_rows_are_separate_and_honor_visibility_preferences() {
        let local = cajonera_core::Volume {
            id: "/".into(),
            label: "Local".into(),
            mount_point: "/".into(),
            fs_type: Some("ext4".into()),
            total_bytes: Some(100),
            free_bytes: Some(50),
            removable: false,
            uuid: None,
            source: None,
            health: None,
        };
        let network = cajonera_core::Volume {
            id: "/mnt/nas".into(),
            label: "nas".into(),
            mount_point: "/mnt/nas".into(),
            fs_type: Some("cifs".into()),
            total_bytes: None,
            free_bytes: None,
            removable: false,
            uuid: None,
            source: None,
            health: None,
        };
        let mut state = AppState {
            config: Some(ConfigFile::from_source(
                std::env::temp_dir().join("network-ui-config.toml"),
                "",
            )),
            ..AppState::default()
        };
        apply_volumes(&mut state, &[local.clone(), network.clone()]);
        let section = state
            .shell
            .sidebar
            .sections
            .iter()
            .find(|s| s.id == "network")
            .unwrap();
        assert_eq!(section.rows.len(), 1);
        assert!(!section.rows[0].ejectable);
        assert_eq!(section.rows[0].capacity_ratio, None);
        assert_eq!(section.rows[0].glyph, SidebarGlyph::Network);
        assert!(!section.rows[0].disabled);
        let mut pending = network.clone();
        pending.fs_type = Some(cajonera_core::mounts::network::PENDING.into());
        apply_volumes(&mut state, &[local.clone(), pending]);
        let row = &state
            .shell
            .sidebar
            .sections
            .iter()
            .find(|s| s.id == "network")
            .unwrap()
            .rows[0];
        assert!(row.disabled);
        assert!(!row.ejectable);
        assert_eq!(row.detail, Some(i18n::t("nav.network.inactive")));
        let gvfs = cajonera_core::Volume {
            id: "/run/user/1000/gvfs/smb-share:server=nas,share=media".into(),
            label: "media — nas".into(),
            mount_point: "/run/user/1000/gvfs/smb-share:server=nas,share=media".into(),
            fs_type: Some(cajonera_core::mounts::network::GVFS_NETWORK.into()),
            total_bytes: None,
            free_bytes: None,
            removable: false,
            uuid: None,
            source: None,
            health: None,
        };
        apply_volumes(&mut state, &[local.clone(), gvfs]);
        let gvfs_row = &state
            .shell
            .sidebar
            .sections
            .iter()
            .find(|s| s.id == "network")
            .unwrap()
            .rows[0];
        assert!(gvfs_row.ejectable);
        assert!(!gvfs_row.disabled);
        assert_eq!(gvfs_row.glyph, SidebarGlyph::Network);
        assert!(
            state
                .shell
                .sidebar
                .sections
                .iter()
                .any(|s| s.id == "devices")
        );
        state
            .config
            .as_mut()
            .unwrap()
            .config_mut()
            .sidebar
            .hide_device("mount:/mnt/nas");
        apply_volumes(&mut state, &[local.clone(), network.clone()]);
        assert!(
            !state
                .shell
                .sidebar
                .sections
                .iter()
                .any(|s| s.id == "network")
        );
        state
            .config
            .as_mut()
            .unwrap()
            .config_mut()
            .sidebar
            .set_show_hidden_devices(true);
        apply_volumes(&mut state, &[local, network]);
        let section = state
            .shell
            .sidebar
            .sections
            .iter()
            .find(|s| s.id == "network")
            .unwrap();
        assert!(section.rows[0].hidden_dimmed);
        apply_volumes(&mut state, &[]);
        assert!(
            !state
                .shell
                .sidebar
                .sections
                .iter()
                .any(|s| s.id == "network")
        );
    }
    #[test]
    fn navigation_records_recents_only_after_a_successful_listing() {
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        let missing = std::env::temp_dir().join("cajonera-unavailable-network-fixture");
        state.navigate(missing.display().to_string());
        let generation = state.pane_generations[&pane];
        assert!(state.tags.recents.paths().is_empty());
        assert!(state.pending_recent.contains_key(&pane));
        apply_event(
            &mut state,
            UiEvent::ListingDone {
                pane,
                generation,
                stats: Default::default(),
            },
        );
        assert_eq!(state.tags.recents.paths(), &[missing]);
        assert!(!state.pending_recent.contains_key(&pane));
    }
    #[test]
    fn restored_network_pane_waits_for_explicit_retry() {
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        let path = PathBuf::from("/mnt/offline");
        state.pane_generations.clear();
        state.startup_deferred_paths.insert(path.clone());
        state.pane_mut(pane).unwrap().nav.current = path.clone().into();
        state.activate_visible_panes();
        assert!(state.deferred_network_panes.contains(&pane));
        assert_eq!(state.pane(pane).unwrap().dir.state, ListingState::Failed);
        state.start_listing(pane, path);
        assert!(!state.deferred_network_panes.contains(&pane));
        assert_eq!(state.pane(pane).unwrap().dir.state, ListingState::Loading);
    }

    #[test]
    fn volume_tooltip_and_health_dot_propagate_and_degrade_cleanly() {
        use cajonera_core::mounts::smart::{DiskHealth, SmartStatus};
        let mut state = state_with_pane();
        let plain = cajonera_core::Volume {
            id: "C:\\".into(),
            label: "OS".into(),
            mount_point: "C:\\".into(),
            fs_type: Some("NTFS".into()),
            total_bytes: Some(1000),
            free_bytes: Some(500),
            removable: false,
            uuid: None,
            source: None,
            health: None,
        };
        let hot = cajonera_core::Volume {
            id: "/".into(),
            label: "Root".into(),
            mount_point: "/".into(),
            fs_type: Some("ext4".into()),
            total_bytes: Some(1000),
            free_bytes: Some(400),
            removable: false,
            uuid: None,
            source: Some("/dev/nvme0n1p2".into()),
            health: Some(DiskHealth {
                model: Some("Samsung SSD 980 PRO".into()),
                temperature_c: Some(61),
                power_on_hours: Some(1200),
                status: Some(SmartStatus::Warning),
            }),
        };
        assert_eq!(format_volume_tooltip(&plain), None);
        let tip = format_volume_tooltip(&hot).expect("tooltip present");
        assert!(tip.contains("Samsung SSD 980 PRO"));
        assert!(tip.contains("61 °C"));
        assert!(tip.contains("1200 h"));

        // Without a SMART reading only the model is shown, never a health claim.
        let mut model_only = hot.clone();
        model_only.health = Some(DiskHealth {
            model: Some("Kingston DataTraveler".into()),
            ..DiskHealth::default()
        });
        assert_eq!(
            format_volume_tooltip(&model_only).as_deref(),
            Some("Kingston DataTraveler")
        );

        apply_volumes(&mut state, &[plain, hot]);
        let devices = state
            .shell
            .sidebar
            .sections
            .iter()
            .find(|s| s.id == "devices")
            .expect("devices section");
        assert_eq!(devices.rows[0].tooltip, None);
        assert_eq!(devices.rows[0].health_status, None);
        assert!(devices.rows[1].tooltip.is_some());
        assert_eq!(devices.rows[1].health_status, Some(SmartStatus::Warning));
    }

    #[test]
    fn clipboard_image_saved_toasts_filename_and_selects_on_sort() {
        use cajonera_core::{OpId, OpOutcome};
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        let dir = state.active_folder().unwrap().to_path_buf();
        let created = dir.join("clipboard-20261229-160000.png");
        state.start_listing(pane, dir.clone());
        let generation = state.pane_generations[&pane];

        assert!(!apply_event(
            &mut state,
            UiEvent::ClipboardImageSaved {
                id: OpId(7),
                path: created.clone(),
            },
        ));
        assert_eq!(state.pending_select.get(&pane), Some(&created));

        assert!(apply_event(
            &mut state,
            UiEvent::OpFinished(OpOutcome {
                id: OpId(7),
                status: OpStatus::Completed,
                files_done: 1,
                bytes_done: 42,
                errors: Vec::new(),
                elapsed: std::time::Duration::from_millis(1),
            }),
        ));
        let toast = state.toasts.last().expect("toast emitted");
        assert!(
            toast.contains("clipboard-20261229-160000.png"),
            "unexpected toast: {toast}"
        );

        let mut e0 = entry(0, "a.txt");
        e0.set_path(&dir.join("a.txt"));
        let mut e1 = entry(1, "clipboard-20261229-160000.png");
        e1.set_path(&created);
        apply_event(
            &mut state,
            UiEvent::ListingBatch {
                pane,
                generation,
                entries: vec![e0, e1],
            },
        );
        assert!(apply_event(
            &mut state,
            UiEvent::Sorted {
                pane,
                generation,
                order: vec![0, 1],
            },
        ));
        assert!(!state.pending_select.contains_key(&pane));
        let selected: Vec<_> = state
            .files
            .get(&pane)
            .unwrap()
            .files()
            .selection
            .selected()
            .collect();
        assert_eq!(selected, vec![created.as_path()]);
    }

    #[test]
    fn admin_op_cancelled_shows_info_toast() {
        let mut state = state_with_pane();
        let id = cajonera_core::OpId(77);
        state.admin_ops.insert(id.0, "Copy".to_owned());
        apply_event(
            &mut state,
            UiEvent::AdminOpFinished {
                id,
                result: Err(cajonera_core::fsops::admin::AdminInvokeError::Cancelled),
            },
        );
        assert!(!state.admin_ops.contains_key(&id.0));
        let toast = state.shell.overlays.toasts.last().expect("toast");
        assert_eq!(toast.level, ToastLevel::Info);
        assert_eq!(toast.message, i18n::t("ops.admin.cancelled"));
    }

    #[test]
    fn admin_op_success_shows_success_toast() {
        let mut state = state_with_pane();
        let id = cajonera_core::OpId(78);
        state.admin_ops.insert(id.0, "Delete".to_owned());
        apply_event(
            &mut state,
            UiEvent::AdminOpFinished {
                id,
                result: Ok(cajonera_core::fsops::admin::AdminResponse {
                    version: cajonera_core::fsops::admin::PROTOCOL_VERSION,
                    results: vec![cajonera_core::fsops::admin::AdminItemResult {
                        index: 0,
                        path: PathBuf::from("/etc/protected"),
                        ok: true,
                        entries: 1,
                        error_kind: None,
                        error_message: None,
                    }],
                }),
            },
        );
        let toast = state.shell.overlays.toasts.last().expect("toast");
        assert_eq!(toast.level, ToastLevel::Success);
        assert!(state.shell.overlays.op_error_summary.is_none());
    }

    #[test]
    fn op_finished_with_permission_error_opens_error_summary() {
        let mut state = state_with_pane();
        let id = cajonera_core::OpId(79);
        let src = if cfg!(windows) {
            PathBuf::from(r"C:\src\file.txt")
        } else {
            PathBuf::from("/src/file.txt")
        };
        let dst = if cfg!(windows) {
            PathBuf::from(r"C:\dst")
        } else {
            PathBuf::from("/dst")
        };
        state.ops.insert(id.0, cajonera_core::OpKind::Copy);
        state.op_requests.insert(
            id.0,
            cajonera_core::FsOpRequest {
                sources: vec![src.clone()],
                destination: cajonera_core::Destination::IntoDir(dst),
                kind: cajonera_core::OpKind::Copy,
                options: cajonera_core::OpOptions::default(),
            },
        );
        apply_event(
            &mut state,
            UiEvent::OpFinished(cajonera_core::OpOutcome {
                id,
                status: OpStatus::Failed,
                files_done: 0,
                bytes_done: 0,
                errors: vec![cajonera_core::OpError::new(
                    src.clone(),
                    cajonera_core::FsError::PermissionDenied { path: src.clone() },
                )],
                elapsed: Duration::from_millis(1),
            }),
        );
        let summary = state
            .shell
            .overlays
            .op_error_summary
            .as_ref()
            .expect("error summary dialog");
        assert_eq!(summary.errors.len(), 1);
        assert_eq!(summary.errors[0].path, src);
        assert_eq!(summary.retry_requests.len(), 1);
        #[cfg(not(target_os = "linux"))]
        assert!(summary.admin_plan.is_none());
    }

    #[cfg(windows)]
    const HOLD: &str = "CAJONERA_UI_TEST_HOLD";

    /// Not a test of its own: the next one starts this program again to be the other process.
    #[cfg(windows)]
    #[test]
    fn hold_a_file_for_the_summary_test() {
        use std::io::Read;
        use std::os::windows::fs::OpenOptionsExt;
        let Some(path) = std::env::var_os(HOLD) else {
            return;
        };
        let _file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .unwrap();
        println!("\nholding");
        let _ = std::io::stdin().read(&mut [0]);
    }

    /// A real move against a file that another process has open: the summary names the
    /// program, and what its Retry button runs finishes the move.
    #[cfg(windows)]
    #[test]
    fn the_summary_names_the_program_and_retry_moves_what_is_left() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};

        let dir = tempfile::tempdir().unwrap();
        let (locked, free) = (dir.path().join("locked.txt"), dir.path().join("free.txt"));
        let there = dir.path().join("there");
        std::fs::write(&locked, "locked").unwrap();
        std::fs::write(&free, "free").unwrap();
        std::fs::create_dir(&there).unwrap();
        let mut other = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "--nocapture"])
            .arg("poll::tests::hold_a_file_for_the_summary_test")
            .env(HOLD, &locked)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(other.stdout.take().unwrap()).lines();
        let ready = lines
            .by_ref()
            .map_while(Result::ok)
            .any(|line| line == "holding");
        assert!(ready);

        let perform = |request: cajonera_core::FsOpRequest| {
            let mut resolver = cajonera_core::fsops::ScriptedResolver::new([]);
            let mut progress = |_: cajonera_core::OpProgress| {};
            let mut ctx = cajonera_core::fsops::OpContext::new(
                cajonera_core::OpId(80),
                Default::default(),
                &mut resolver,
                &mut progress,
            );
            cajonera_core::fsops::run(request, &mut ctx)
        };
        let request = cajonera_core::FsOpRequest {
            sources: vec![locked.clone(), free.clone()],
            destination: cajonera_core::Destination::IntoDir(there.clone()),
            kind: cajonera_core::OpKind::Move,
            options: Default::default(),
        };
        let mut state = AppState::default();
        state.ops.insert(80, request.kind);
        state.op_requests.insert(80, request.clone());
        let outcome = perform(request);
        assert!(there.join("free.txt").exists());
        apply_event(&mut state, UiEvent::OpFinished(outcome));

        let entry = |state: &AppState| {
            let summary = state.shell.overlays.op_error_summary.as_ref().unwrap();
            assert_eq!(summary.errors.len(), 1);
            summary.errors[0].clone()
        };
        let waiting = entry(&state);
        assert_eq!(waiting.message, i18n::t("ops.error.locked"));
        assert_eq!(waiting.note, Some(i18n::t("ops.in_use.searching")));
        let started = std::time::Instant::now();
        while !in_use::poll(&mut state) {
            assert!(started.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(10));
        }
        let answered = entry(&state);
        assert_eq!(answered.path, locked);
        assert!(answered.message.starts_with("cajonera"), "{answered:?}");
        assert!(answered.message.ends_with(" is using it"), "{answered:?}");
        assert_eq!(answered.note, None);

        drop(other.stdin.take());
        other.wait().unwrap();
        let summary = state.shell.overlays.op_error_summary.take().unwrap();
        assert_eq!(summary.retry_requests.len(), 1);
        for request in summary.retry_requests {
            assert_eq!(request.sources, std::slice::from_ref(&locked));
            assert!(perform(request).errors.is_empty());
        }
        assert!(!locked.exists() && there.join("locked.txt").exists());
    }

    #[test]
    fn a_pane_on_an_awaited_disk_waits_with_the_operation() {
        use crate::views::files::ListingUi;
        let (root, folder) = if cfg!(windows) {
            (PathBuf::from("E:\\"), PathBuf::from("E:\\Backup"))
        } else {
            (
                PathBuf::from("/media/usb"),
                PathBuf::from("/media/usb/Backup"),
            )
        };
        let mut state = state_with_pane();
        let pane = state.active_pane_id().unwrap();
        state.pane_mut(pane).unwrap().nav.current = folder.clone().into();
        let listing = |state: &AppState| state.files[&pane].files().listing.clone();
        let fail = |state: &mut AppState| {
            apply_event(
                state,
                UiEvent::ListingFailed {
                    pane,
                    generation: Generation(1),
                    error: cajonera_core::FsError::NotFound {
                        path: folder.clone(),
                    },
                },
            );
        };
        let id = cajonera_core::OpId(92);
        state.ops.insert(id.0, cajonera_core::OpKind::Copy);
        let wait = UiEvent::OpWaiting(cajonera_core::OpWaiting {
            id,
            device: "USB".into(),
            root,
            another: false,
        });

        // The folder can fail before the operation notices that the disk left.
        fail(&mut state);
        assert!(matches!(listing(&state), ListingUi::Failed { reason, .. }
            if reason == i18n::t("view.error.missing")));
        assert!(state.shell.overlays.toasts.is_empty());
        apply_event(&mut state, wait);
        let away = ListingUi::Away {
            device: "USB".into(),
        };
        assert_eq!(listing(&state), away);
        // Or fail again while it waits.
        fail(&mut state);
        assert_eq!(listing(&state), away);

        // The disk is back: the folder is listed and lost thumbnails are asked for again.
        let photo = folder.join("a.jpg");
        let files = state.files.get_mut(&pane).unwrap().files_mut();
        assert_eq!(files.plan_thumb_paths([photo.as_path()], 8).len(), 1);
        assert!(files.plan_thumb_paths([photo.as_path()], 8).is_empty());
        apply_event(&mut state, UiEvent::OpResumed(id));
        assert!(state.dirty_panes.contains(&pane));
        let files = state.files.get_mut(&pane).unwrap().files_mut();
        assert_eq!(files.plan_thumb_paths([photo.as_path()], 8).len(), 1);
    }

    #[test]
    fn waiting_and_resuming_events_update_status_and_retry_summary() {
        let mut state = state_with_pane();
        let id = cajonera_core::OpId(91);
        let src = if cfg!(windows) {
            PathBuf::from(r"C:\src\trip.jpg")
        } else {
            PathBuf::from("/src/trip.jpg")
        };
        let dst = if cfg!(windows) {
            PathBuf::from(r"E:\Backup")
        } else {
            PathBuf::from("/media/usb/Backup")
        };
        state.ops.insert(id.0, cajonera_core::OpKind::Copy);
        state.op_requests.insert(
            id.0,
            cajonera_core::FsOpRequest {
                sources: vec![src.clone()],
                destination: cajonera_core::Destination::IntoDir(dst),
                kind: cajonera_core::OpKind::Copy,
                options: cajonera_core::OpOptions::default(),
            },
        );
        assert!(apply_event(
            &mut state,
            UiEvent::OpWaiting(cajonera_core::OpWaiting {
                id,
                device: "Disco USB".into(),
                root: if cfg!(windows) { "E:\\" } else { "/media/usb" }.into(),
                another: false,
            }),
        ));
        assert_eq!(state.waiting_ops.len(), 1);
        assert_eq!(state.shell.status.waiting_tasks, 1);
        let waiting = state
            .shell
            .status
            .operation
            .as_ref()
            .and_then(|op| op.waiting.as_ref())
            .expect("waiting status shown");
        assert_eq!(waiting.device, "Disco USB");
        assert!(!waiting.another);

        // Requesting close while waiting shows a confirmation dialog instead of blocking forever.
        let mut tx = rune::Tx::default();
        assert!(matches!(
            crate::windows::request_close(&mut state, &mut tx),
            rune::CloseResponse::Defer
        ));
        let confirm = state
            .shell
            .overlays
            .confirm
            .as_ref()
            .expect("close confirmation dialog");
        assert_eq!(confirm.action, crate::views::shell::ConfirmCmd::CloseWindow);

        // Resuming clears the waiting state.
        assert!(apply_event(&mut state, UiEvent::OpResumed(id)));
        assert!(state.waiting_ops.is_empty());
        assert_eq!(state.shell.status.waiting_tasks, 0);
        assert!(
            state
                .shell
                .status
                .operation
                .as_ref()
                .is_some_and(|op| op.waiting.is_none())
        );

        // Finishing early with a Disconnected error builds a retry summary.
        apply_event(
            &mut state,
            UiEvent::OpFinished(cajonera_core::OpOutcome {
                id,
                status: OpStatus::Completed,
                files_done: 2,
                bytes_done: 1024,
                errors: vec![cajonera_core::OpError::new(
                    src.clone(),
                    cajonera_core::FsError::Disconnected {
                        path: src.clone(),
                        device: "Disco USB".into(),
                    },
                )],
                elapsed: Duration::from_millis(5),
            }),
        );
        let summary = state
            .shell
            .overlays
            .op_error_summary
            .as_ref()
            .expect("pending summary dialog");
        assert_eq!(summary.errors.len(), 1);
        assert!(summary.errors[0].message.contains("Disco USB"));
        assert_eq!(summary.retry_requests.len(), 1);
    }
}
