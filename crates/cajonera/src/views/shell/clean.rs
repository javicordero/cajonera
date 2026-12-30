//! Free Up Space (Smart Clean) view and state.
//!
//! Three clear tabs:
//! 1. **Safe Caches**: scans a curated allowlist of regenerable cache/temp targets
//!    off the UI thread via `Command::StartCleanScan` and cleans their contents
//!    through `cajonera-core::fsops` (moving to Trash by default, or confirming
//!    before permanent removal / emptying Trash).
//! 2. **Heavy Items**: read-only discovery of stale project build folders (`target/`,
//!    `node_modules/` untouched for 30+ days) and large files in Downloads (100 MiB+).
//!    Nothing is ever pre-selected; each row can be revealed in its folder or
//!    explicitly selected for cleanup via `fsops`.
//! 3. **Duplicates**: files with identical content under one folder ([`duplicates`]).

use std::collections::HashSet;
use std::path::PathBuf;

use cajonera_core::clean::{
    CleanItem, CleanMode, CleanPolicy, CleanScanOutcome, CleanScanProgress, CleanTargetKind,
    HeavyItem,
};
use cajonera_core::{
    CleanScanId, Command, Destination, FsOpRequest, Generation, OpId, OpKind, OpOptions, OpOutcome,
    OpProgress,
};
use rune::task::Reply;
use rune::{El, ScrollSpec, Tx, col, el, row};
use rune_kit::ScrollBar as _;

use super::folder_picker::Wanted;
use super::layout::text_button;
use super::*;

pub(crate) mod disk_usage;
pub(crate) mod duplicates;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CleanTab {
    #[default]
    Caches,
    Heavy,
    Duplicates,
    DiskUsage,
}

#[derive(Default)]
pub struct CleanUi {
    pub open: bool,
    pub tab: CleanTab,

    // --- Safe Caches tab ---
    pub scanning: bool,
    pub scan_id: Option<CleanScanId>,
    pub scan_generation: Option<Generation>,
    pub progress: Option<CleanScanProgress>,
    pub items: Vec<CleanItem>,
    pub selected: HashSet<String>,

    // --- Heavy Items tab (never pre-selected) ---
    pub heavy_scanning: bool,
    pub heavy_scanned: bool,
    pub heavy_scan_id: Option<CleanScanId>,
    pub heavy_scan_generation: Option<Generation>,
    pub heavy_items: Vec<HeavyItem>,
    pub heavy_selected: HashSet<String>,

    pub duplicates: duplicates::DuplicatesUi,
    pub disk_usage: disk_usage::DiskUsageUi,

    // --- Shared policy & cleanup state ---
    pub mode: CleanMode,
    pub confirm_open: bool,
    pub active_op: Option<OpId>,
    pub op_progress: Option<OpProgress>,
    pending_targets: Vec<PathBuf>,
    trash_job: Option<Reply<Result<(), String>>>,
    pub error: Option<String>,
    next_scan: u64,
}

impl CleanUi {
    pub fn total_reclaimable_bytes(&self) -> u64 {
        match self.tab {
            CleanTab::Caches => self
                .items
                .iter()
                .fold(0u64, |acc, item| acc.saturating_add(item.bytes)),
            CleanTab::Heavy => self
                .heavy_items
                .iter()
                .fold(0u64, |acc, item| acc.saturating_add(item.bytes)),
            CleanTab::Duplicates => self.duplicates.reclaimable(),
            CleanTab::DiskUsage => self.disk_usage.focused_bytes(),
        }
    }

    pub fn selected_totals(&self) -> (u64, u64) {
        match self.tab {
            CleanTab::Caches => self
                .items
                .iter()
                .filter(|item| self.selected.contains(&item.id))
                .fold((0u64, 0u64), |(bytes, count), item| {
                    (
                        bytes.saturating_add(item.bytes),
                        count.saturating_add(item.item_count),
                    )
                }),
            CleanTab::Heavy => self
                .heavy_items
                .iter()
                .filter(|item| self.heavy_selected.contains(&item.id))
                .fold((0u64, 0u64), |(bytes, count), item| {
                    (
                        bytes.saturating_add(item.bytes),
                        count.saturating_add(item.item_count),
                    )
                }),
            CleanTab::Duplicates => self.duplicates.selected_totals(),
            CleanTab::DiskUsage => (0, 0),
        }
    }

    pub fn has_selection(&self) -> bool {
        match self.tab {
            CleanTab::Caches => !self.selected.is_empty(),
            CleanTab::Heavy => !self.heavy_selected.is_empty(),
            CleanTab::Duplicates => self.duplicates.has_selection(),
            CleanTab::DiskUsage => self.disk_usage.has_selection(),
        }
    }

    pub fn selection_needs_confirmation(&self) -> bool {
        match self.tab {
            CleanTab::Caches => self
                .items
                .iter()
                .filter(|item| self.selected.contains(&item.id))
                .any(|item| {
                    item.kind == CleanTargetKind::Trash
                        || item.is_irreversible()
                        || self.mode == CleanMode::PermanentDelete
                }),
            CleanTab::Heavy => self.mode == CleanMode::PermanentDelete,
            CleanTab::Duplicates | CleanTab::DiskUsage => false,
        }
    }

    fn is_active_scanning(&self) -> bool {
        match self.tab {
            CleanTab::Caches => self.scanning,
            CleanTab::Heavy => self.heavy_scanning,
            CleanTab::Duplicates => self.duplicates.is_scanning(),
            CleanTab::DiskUsage => self.disk_usage.is_scanning(),
        }
    }

    fn is_cleaning(&self) -> bool {
        self.active_op.is_some() || self.trash_job.is_some()
    }
}

/// Choose the folder a tab works on, in a window that starts at `current`, or at the folder
/// on screen.
fn pick_folder(
    s: &AppState,
    current: Option<PathBuf>,
    title: String,
    then: impl FnOnce(&mut AppState, PathBuf) + Send + 'static,
) {
    let ask = crate::windows::Ask {
        wanted: Wanted::Folder,
        start: current
            .or_else(|| s.active_folder().map(std::path::Path::to_path_buf))
            .or_else(|| s.home.clone()),
        title,
        button: t("picker.action.choose"),
        over_settings: false,
    };
    crate::windows::pick(s, ask, move |s, folder, _| then(s, folder));
}

pub fn open(s: &mut AppState) {
    s.clean.open = true;
    s.clean.confirm_open = false;
    s.clean.error = None;
    if !s.clean.scanning && !s.clean.is_cleaning() {
        start_scan(s);
    }
}

pub fn close(s: &mut AppState) {
    if let Some(id) = s.clean.scan_id.take() {
        s.send(Command::CancelCleanScan { id });
    }
    if let Some(id) = s.clean.heavy_scan_id.take() {
        s.send(Command::CancelHeavyScan { id });
    }
    duplicates::cancel(s);
    disk_usage::cancel(s);
    s.clean.scanning = false;
    s.clean.heavy_scanning = false;
    s.clean.open = false;
    s.clean.confirm_open = false;
}

pub fn set_tab(s: &mut AppState, tab: CleanTab) {
    if s.clean.tab == tab {
        return;
    }
    s.clean.tab = tab;
    s.clean.confirm_open = false;
    s.clean.error = None;
    if tab == CleanTab::Heavy && !s.clean.heavy_scanned && !s.clean.heavy_scanning {
        start_heavy_scan(s);
    }
    // Opened straight on another tab, the caches have not been scanned yet.
    if tab == CleanTab::Caches && s.clean.scan_id.is_none() && s.clean.items.is_empty() {
        start_scan(s);
    }
    if tab == CleanTab::Duplicates {
        duplicates::prepare(s);
    }
    if tab == CleanTab::DiskUsage {
        disk_usage::prepare(s);
    }
}

pub fn start_scan(s: &mut AppState) {
    if let Some(id) = s.clean.scan_id.take() {
        s.send(Command::CancelCleanScan { id });
    }
    s.clean.next_scan = s.clean.next_scan.saturating_add(1);
    let id = CleanScanId(s.clean.next_scan);
    let generation = s.generations.next();
    s.clean.scan_id = Some(id);
    s.clean.scan_generation = Some(generation);
    s.clean.scanning = true;
    s.clean.progress = None;
    s.clean.items.clear();
    s.clean.selected.clear();
    s.clean.confirm_open = false;
    s.clean.error = None;
    s.send(Command::StartCleanScan { id, generation });
}

pub fn start_heavy_scan(s: &mut AppState) {
    if let Some(id) = s.clean.heavy_scan_id.take() {
        s.send(Command::CancelHeavyScan { id });
    }
    s.clean.next_scan = s.clean.next_scan.saturating_add(1);
    let id = CleanScanId(s.clean.next_scan);
    let generation = s.generations.next();
    s.clean.heavy_scan_id = Some(id);
    s.clean.heavy_scan_generation = Some(generation);
    s.clean.heavy_scanning = true;
    s.clean.heavy_scanned = true;
    s.clean.heavy_items.clear();
    s.clean.heavy_selected.clear();
    s.clean.confirm_open = false;
    s.clean.error = None;
    s.send(Command::StartHeavyScan { id, generation });
}

pub fn rescan_active(s: &mut AppState) {
    match s.clean.tab {
        CleanTab::Caches => start_scan(s),
        CleanTab::Heavy => start_heavy_scan(s),
        CleanTab::Duplicates => duplicates::start(s),
        CleanTab::DiskUsage => disk_usage::start(s),
    }
}

pub fn cancel_active_scan(s: &mut AppState) {
    match s.clean.tab {
        CleanTab::Caches => {
            if let Some(id) = s.clean.scan_id.take() {
                s.send(Command::CancelCleanScan { id });
            }
            s.clean.scanning = false;
        }
        CleanTab::Heavy => {
            if let Some(id) = s.clean.heavy_scan_id.take() {
                s.send(Command::CancelHeavyScan { id });
            }
            s.clean.heavy_scanning = false;
        }
        CleanTab::Duplicates => duplicates::cancel(s),
        CleanTab::DiskUsage => disk_usage::cancel(s),
    }
}

pub fn toggle_item(s: &mut AppState, id: &str) {
    if !s.clean.selected.remove(id) {
        s.clean.selected.insert(id.to_owned());
    }
}

pub fn toggle_heavy_item(s: &mut AppState, id: &str) {
    if !s.clean.heavy_selected.remove(id) {
        s.clean.heavy_selected.insert(id.to_owned());
    }
}

pub fn toggle_select_all(s: &mut AppState) {
    match s.clean.tab {
        CleanTab::Caches => {
            if s.clean.selected.len() == s.clean.items.len() {
                s.clean.selected.clear();
            } else {
                s.clean.selected = s.clean.items.iter().map(|item| item.id.clone()).collect();
            }
        }
        CleanTab::Heavy => {
            if s.clean.heavy_selected.len() == s.clean.heavy_items.len() {
                s.clean.heavy_selected.clear();
            } else {
                s.clean.heavy_selected = s
                    .clean
                    .heavy_items
                    .iter()
                    .map(|item| item.id.clone())
                    .collect();
            }
        }
        // Choosing every copy is never offered.
        CleanTab::Duplicates | CleanTab::DiskUsage => {}
    }
}

/// Open the heavy item's parent folder in the active pane and close the modal
/// so the user can inspect it directly before deciding.
pub fn reveal_heavy_item(s: &mut AppState, path: &Path) {
    let target_dir = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| path.to_path_buf());
    close(s);
    if let Some(pane) = s.active_pane_id() {
        s.open_path(pane, target_dir, true);
    }
}

pub fn request_clean(s: &mut AppState) {
    if s.clean.is_active_scanning() || s.clean.is_cleaning() || !s.clean.has_selection() {
        return;
    }
    if s.clean.selection_needs_confirmation() {
        s.clean.confirm_open = true;
        return;
    }
    execute_clean(s);
}

pub fn confirm_clean(s: &mut AppState) {
    s.clean.confirm_open = false;
    execute_clean(s);
}

pub fn cancel_clean(s: &mut AppState) {
    if let Some(id) = s.clean.active_op {
        s.send(Command::CancelOp { id });
    }
}

fn execute_clean(s: &mut AppState) {
    s.clean.error = None;

    if s.clean.tab == CleanTab::Heavy {
        let sources: Vec<PathBuf> = s
            .clean
            .heavy_items
            .iter()
            .filter(|item| s.clean.heavy_selected.contains(&item.id))
            .map(|item| item.path.clone())
            .collect();
        if !sources.is_empty() {
            dispatch_heavy_clean(s, sources);
        }
        return;
    }

    let mut trash_selected = false;
    let mut cache_targets = Vec::new();

    for item in &s.clean.items {
        if !s.clean.selected.contains(&item.id) {
            continue;
        }
        if item.kind == CleanTargetKind::Trash {
            trash_selected = true;
        } else {
            cache_targets.push(item.path.clone());
        }
    }

    if trash_selected {
        s.clean.pending_targets = cache_targets;
        match rune::task::spawn_reply("clean-empty-trash", s.wake.clone(), || {
            let snapshot = cajonera_core::fsops::bin::list()?;
            cajonera_core::fsops::bin::empty(snapshot)
        }) {
            Ok(job) => {
                s.clean.trash_job = Some(job);
            }
            Err(error) => {
                s.clean.error = Some(error.to_string());
                s.clean.pending_targets.clear();
            }
        }
        return;
    }

    if !cache_targets.is_empty() {
        dispatch_cache_clean(s, cache_targets);
    }
}

fn dispatch_cache_clean(s: &mut AppState, targets: Vec<PathBuf>) {
    let id = OpId(s.allocate_operation());
    let kind = match s.clean.mode {
        CleanMode::MoveToTrash => OpKind::Trash,
        CleanMode::PermanentDelete => OpKind::Delete,
    };
    s.track_operation(id.0, kind);
    s.clean.active_op = Some(id);
    s.clean.op_progress = None;
    s.send(Command::CleanTargets {
        id,
        targets,
        mode: s.clean.mode,
    });
}

fn dispatch_heavy_clean(s: &mut AppState, sources: Vec<PathBuf>) {
    let id = OpId(s.allocate_operation());
    let kind = match s.clean.mode {
        CleanMode::MoveToTrash => OpKind::Trash,
        CleanMode::PermanentDelete => OpKind::Delete,
    };
    s.track_operation(id.0, kind);
    s.clean.active_op = Some(id);
    s.clean.op_progress = None;
    s.send(Command::FsOp {
        id,
        request: FsOpRequest {
            sources,
            destination: Destination::IntoDir(PathBuf::new()),
            kind,
            options: OpOptions {
                follow_symlinks: false,
                ..OpOptions::default()
            },
        },
    });
}

pub fn on_progress(
    s: &mut AppState,
    id: CleanScanId,
    generation: Generation,
    progress: CleanScanProgress,
) -> bool {
    if s.clean.scan_id != Some(id) || s.clean.scan_generation != Some(generation) {
        return false;
    }
    s.clean.progress = Some(progress);
    true
}

pub fn on_item(s: &mut AppState, id: CleanScanId, generation: Generation, item: CleanItem) -> bool {
    if s.clean.scan_id != Some(id) || s.clean.scan_generation != Some(generation) {
        return false;
    }
    // Pre-select safe reversible cache targets; leave irreversible Trash unchecked by default.
    if !item.is_irreversible() {
        s.clean.selected.insert(item.id.clone());
    }
    s.clean.items.push(item);
    s.clean.items.sort_by_key(|a| std::cmp::Reverse(a.bytes));
    true
}

pub fn on_done(
    s: &mut AppState,
    id: CleanScanId,
    generation: Generation,
    outcome: CleanScanOutcome,
) -> bool {
    if s.clean.scan_id != Some(id) || s.clean.scan_generation != Some(generation) {
        return false;
    }
    s.clean.scanning = false;
    s.clean.progress = None;
    let _ = outcome;
    true
}

pub fn on_heavy_item(
    s: &mut AppState,
    id: CleanScanId,
    generation: Generation,
    item: HeavyItem,
) -> bool {
    if s.clean.heavy_scan_id != Some(id) || s.clean.heavy_scan_generation != Some(generation) {
        return false;
    }
    // Never pre-select heavy items: the user must explicitly review and choose them.
    s.clean.heavy_items.push(item);
    s.clean
        .heavy_items
        .sort_by_key(|a| std::cmp::Reverse(a.bytes));
    true
}

pub fn on_heavy_done(
    s: &mut AppState,
    id: CleanScanId,
    generation: Generation,
    outcome: CleanScanOutcome,
) -> bool {
    if s.clean.heavy_scan_id != Some(id) || s.clean.heavy_scan_generation != Some(generation) {
        return false;
    }
    s.clean.heavy_scanning = false;
    let _ = outcome;
    true
}

pub fn on_op_progress(s: &mut AppState, progress: &OpProgress) -> bool {
    if s.clean.active_op != Some(progress.id) {
        return false;
    }
    s.clean.op_progress = Some(progress.clone());
    true
}

pub fn on_op_finished(s: &mut AppState, outcome: &OpOutcome) -> bool {
    if s.clean.active_op != Some(outcome.id) {
        return false;
    }
    s.clean.active_op = None;
    s.clean.op_progress = None;
    let handled_in_place = duplicates::on_trashed(s, outcome) || disk_usage::on_trashed(s, outcome);
    if !handled_in_place && s.clean.open {
        rescan_active(s);
    }
    true
}

pub fn poll(s: &mut AppState) -> bool {
    duplicates::poll(s) | disk_usage::poll(s) | poll_trash(s)
}

fn poll_trash(s: &mut AppState) -> bool {
    let Some(reply) = s.clean.trash_job.as_mut().and_then(Reply::take) else {
        return false;
    };
    s.clean.trash_job = None;
    match reply.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(()) => {
            let remaining = std::mem::take(&mut s.clean.pending_targets);
            if !remaining.is_empty() {
                dispatch_cache_clean(s, remaining);
            } else {
                s.push_toast(ToastLevel::Success, t("clean.done"));
                if s.clean.open {
                    start_scan(s);
                }
            }
        }
        Err(error) => {
            s.clean.pending_targets.clear();
            if s.clean.open {
                s.clean.error = Some(error);
            } else {
                s.push_toast(ToastLevel::Error, error);
            }
        }
    }
    true
}

// Reserve space for the heading, controls and footer even on short windows.
fn list_height(s: &AppState, reserved: f32) -> f32 {
    let height = s.window_size.get().1;
    if height > 0.0 {
        (height - reserved).clamp(96.0, 320.0)
    } else {
        320.0
    }
}

pub(super) fn view(s: &AppState, a: theme::Appearance) -> El {
    let p = a.palette();
    let clean = &s.clean;
    let total_bytes = clean.total_reclaimable_bytes();
    let (selected_bytes, selected_items) = clean.selected_totals();
    let cleaning = clean.is_cleaning();
    let active_scanning = clean.is_active_scanning();
    let subtitle = match clean.tab {
        CleanTab::Caches => t("clean.subtitle"),
        CleanTab::Heavy => t("clean.heavy.subtitle"),
        CleanTab::Duplicates => t("clean.duplicates.subtitle"),
        CleanTab::DiskUsage => t("clean.disk_usage.subtitle"),
    };
    let card_width = if clean.tab == CleanTab::DiskUsage {
        disk_usage::card_width(s)
    } else {
        680.0
    };
    let header_size = if clean.tab == CleanTab::DiskUsage {
        t_args(
            "clean.disk_usage.total_size",
            &[("size", i18n::size(total_bytes))],
        )
    } else {
        t_args("clean.reclaimable", &[("size", i18n::size(total_bytes))])
    };

    let mut card = col()
        .key("clean")
        .w(card_width)
        .padding(20.0)
        .gap(12.0)
        .radius(theme::RADIUS_XL)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("dialog")
        .label(t("clean.title"))
        .modal(true, close)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(glyph(&icons::CLEAN, 18.0, p.accent.ink()))
                .child(txt(t("clean.title"), TYPE_HEADING, p.text_primary.ink()).grow(1.0))
                .child(mono(header_size, TYPE_MONO, p.accent.ink())),
        )
        .child(
            row()
                .key("clean/tabs")
                .padding(3.0)
                .gap(4.0)
                .radius(theme::RADIUS_MD)
                .fill(p.surface_inset.ink())
                .border(1.0, p.border_subtle.ink())
                .child(tab_button(
                    "clean/tab/caches",
                    t("clean.tab.caches"),
                    clean.tab == CleanTab::Caches,
                    a,
                    |s, _| set_tab(s, CleanTab::Caches),
                ))
                .child(tab_button(
                    "clean/tab/heavy",
                    t("clean.tab.heavy"),
                    clean.tab == CleanTab::Heavy,
                    a,
                    |s, _| set_tab(s, CleanTab::Heavy),
                ))
                .child(tab_button(
                    "clean/tab/duplicates",
                    t("clean.tab.duplicates"),
                    clean.tab == CleanTab::Duplicates,
                    a,
                    |s, _| set_tab(s, CleanTab::Duplicates),
                ))
                .child(tab_button(
                    "clean/tab/disk-usage",
                    t("clean.tab.disk_usage"),
                    clean.tab == CleanTab::DiskUsage,
                    a,
                    |s, tx| {
                        set_tab(s, CleanTab::DiskUsage);
                        disk_usage::focus(tx);
                    },
                )),
        )
        .child(
            txt(subtitle, TYPE_SMALL, p.text_secondary.ink())
                .w_full()
                .wrap(),
        );

    if clean.tab == CleanTab::Duplicates {
        card = duplicates::body(card, s, a);
    } else if clean.tab == CleanTab::DiskUsage {
        card = disk_usage::body(card, s, a);
    } else if clean.confirm_open {
        let confirm_msg = t_args(
            &i18n::plural_key("clean.confirm.message", selected_items),
            &[
                ("size", i18n::size(selected_bytes)),
                ("count", selected_items.to_string()),
            ],
        );
        card = card
            .child(hairline(p.border_subtle.ink()))
            .child(
                col()
                    .key("clean/confirm")
                    .w_full()
                    .padding(14.0)
                    .gap(8.0)
                    .radius(theme::RADIUS_MD)
                    .fill(p.danger_muted.ink())
                    .border(1.0, p.danger.ink())
                    .child(txt(
                        t("clean.confirm.title"),
                        TYPE_BODY_MEDIUM,
                        p.text_primary.ink(),
                    ))
                    .child(txt(confirm_msg, TYPE_BODY, p.danger.ink()).wrap()),
            )
            .child(
                row()
                    .w_full()
                    .justify_end()
                    .gap(10.0)
                    .child(
                        text_button(t("common.cancel"), a, false, |s, _| {
                            s.clean.confirm_open = false;
                        })
                        .key("clean/confirm-cancel")
                        .autofocus()
                        .default_button(),
                    )
                    .child(
                        super::layout::danger_style(
                            text_button(t("clean.confirm.action"), a, true, |s, _| {
                                confirm_clean(s)
                            }),
                            a,
                        )
                        .key("clean/confirm-accept"),
                    ),
            );
    } else {
        // Controls strip: subtle policy pill + ghost select-all link.
        let mode_label = match clean.mode {
            CleanMode::MoveToTrash => t("clean.mode.trash"),
            CleanMode::PermanentDelete => t("clean.mode.permanent"),
        };
        let mode_dot = match clean.mode {
            CleanMode::MoveToTrash => p.success,
            CleanMode::PermanentDelete => p.warning,
        };
        let mut controls = row().w_full().center_y().gap(8.0).child(
            row()
                .key("clean/mode-toggle")
                .h(26.0)
                .px(10.0)
                .gap(6.0)
                .center_y()
                .radius(theme::RADIUS_PILL)
                .focusable(true)
                .role("button")
                .cursor(rune::Cursor::Pointer)
                .label(mode_label.clone())
                .fill(p.surface.ink())
                .border(1.0, p.border_subtle.ink())
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                .on_press(|s: &mut AppState, _: &mut Tx| {
                    s.clean.mode = match s.clean.mode {
                        CleanMode::MoveToTrash => CleanMode::PermanentDelete,
                        CleanMode::PermanentDelete => CleanMode::MoveToTrash,
                    };
                })
                .child(
                    el().size(7.0, 7.0)
                        .radius(theme::RADIUS_PILL)
                        .fill(mode_dot.ink()),
                )
                .child(txt(mode_label, TYPE_SMALL_MEDIUM, p.text_secondary.ink())),
        );
        controls = controls.child(el().grow(1.0));
        let (has_items, all_selected) = match clean.tab {
            CleanTab::Caches => (
                !clean.items.is_empty(),
                clean.selected.len() == clean.items.len(),
            ),
            CleanTab::Heavy => (
                !clean.heavy_items.is_empty(),
                clean.heavy_selected.len() == clean.heavy_items.len(),
            ),
            CleanTab::Duplicates | CleanTab::DiskUsage => (false, false),
        };
        if has_items && !cleaning {
            controls = controls.child(
                ghost_button(
                    if all_selected {
                        t("clean.deselect_all")
                    } else {
                        t("clean.select_all")
                    },
                    p.accent,
                    a,
                    |s, _| toggle_select_all(s),
                )
                .key("clean/select-all"),
            );
        }
        card = card.child(controls).child(hairline(p.border_subtle.ink()));

        if let Some(error) = &clean.error {
            card = card.child(txt(error.clone(), TYPE_BODY, p.danger.ink()).wrap());
        }

        if cleaning {
            card = card.child(running(clean, a));
        } else {
            card = match clean.tab {
                CleanTab::Caches => render_caches_body(card, clean, a, list_height(s, 310.0)),
                CleanTab::Heavy => render_heavy_body(card, clean, a, list_height(s, 310.0)),
                CleanTab::Duplicates | CleanTab::DiskUsage => card,
            };
        }

        // Footer bar: clear visual hierarchy (ghost close, outlined rescan, danger stop, primary clean).
        let mut footer = row().w_full().center_y().gap(8.0);
        if clean.has_selection() {
            footer = footer.child(txt(
                t_args(
                    "clean.selected_summary",
                    &[
                        ("size", i18n::size(selected_bytes)),
                        ("count", i18n::plural("clean.items", selected_items)),
                    ],
                ),
                TYPE_SMALL_MEDIUM,
                p.text_secondary.ink(),
            ));
        } else if active_scanning && has_items {
            // Only show scanning hint in the footer when items are already visible above;
            // when the list is empty the body already displays the scanning state.
            let scan_text = match clean.tab {
                CleanTab::Caches => t("clean.scanning"),
                CleanTab::Heavy | CleanTab::Duplicates | CleanTab::DiskUsage => {
                    t("clean.heavy.scanning")
                }
            };
            footer = footer.child(txt(scan_text, TYPE_SMALL, p.text_muted.ink()));
        }
        footer = footer.child(el().grow(1.0));

        if cleaning && clean.active_op.is_some() {
            footer = footer.child(
                danger_button(t("common.cancel"), a, |s, _| cancel_clean(s)).key("clean/cancel-op"),
            );
        } else if active_scanning {
            footer = footer.child(
                danger_button(t("common.stop"), a, |s, _| cancel_active_scan(s))
                    .key("clean/cancel-scan"),
            );
        } else {
            footer = footer.child(
                outline_icon_button(t("clean.rescan"), &icons::RELOAD, a, |s, _| {
                    rescan_active(s);
                })
                .key("clean/rescan"),
            );
            if clean.has_selection() {
                footer = footer.child(
                    text_button(t("clean.clean_selected"), a, true, |s, _| request_clean(s))
                        .key("clean/clean-selected"),
                );
            }
        }
        footer = footer.child(
            ghost_button(t("common.close"), p.text_secondary, a, |s, _| close(s))
                .key("clean/close")
                .autofocus(),
        );
        card = card.child(hairline(p.border_subtle.ink())).child(footer);
    }

    el().key("overlay/clean")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG))
        .child(card)
}

/// Progress of the running cleanup.
fn running(clean: &CleanUi, a: theme::Appearance) -> El {
    let detail = clean
        .op_progress
        .as_ref()
        .map(|prog| {
            if let Some(total) = prog.files_total {
                t_args(
                    &i18n::plural_key("ops.progress.files", total),
                    &[
                        ("done", prog.files_done.to_string()),
                        ("total", total.to_string()),
                    ],
                )
            } else {
                t("clean.cleaning")
            }
        })
        .unwrap_or_else(|| t("clean.cleaning"));
    col()
        .key("clean/running")
        .w_full()
        .padding(16.0)
        .gap(8.0)
        .child(txt(
            detail,
            TYPE_BODY_MEDIUM,
            a.palette().text_primary.ink(),
        ))
}

fn tab_button(
    key: &'static str,
    label: String,
    active: bool,
    a: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = a.palette();
    let mut tab = row()
        .key(key)
        .h(26.0)
        .px(12.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("tab")
        .cursor(rune::Cursor::Pointer)
        .label(label.clone())
        .hover_fill(p.surface_hover.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(on_press)
        .child(txt(
            label,
            TYPE_SMALL_MEDIUM,
            if active {
                p.text_primary.ink()
            } else {
                p.text_muted.ink()
            },
        ));
    if active {
        tab = tab
            .fill(p.surface_overlay.ink())
            .border(1.0, p.border.ink());
    }
    tab
}

fn ghost_button(
    label: String,
    fg: theme::Color,
    a: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = a.palette();
    row()
        .h(28.0)
        .px(10.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .cursor(rune::Cursor::Pointer)
        .label(label.clone())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(on_press)
        .child(txt(label, TYPE_BODY_MEDIUM, fg.ink()))
}

fn outline_icon_button(
    label: String,
    icon_glyph: &'static rune::Icon,
    a: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = a.palette();
    row()
        .h(28.0)
        .px(10.0)
        .gap(6.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .cursor(rune::Cursor::Pointer)
        .label(label.clone())
        .border(1.0, p.border.ink())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(on_press)
        .child(glyph(icon_glyph, 13.0, p.text_secondary.ink()))
        .child(txt(label, TYPE_BODY_MEDIUM, p.text_primary.ink()))
}

fn danger_button(
    label: String,
    a: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = a.palette();
    row()
        .h(28.0)
        .px(12.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .cursor(rune::Cursor::Pointer)
        .label(label.clone())
        .fill(p.danger_muted.ink())
        .border(1.0, p.danger.ink())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(on_press)
        .child(txt(label, TYPE_BODY_MEDIUM, p.danger.ink()))
}

fn render_caches_body(card: El, clean: &CleanUi, a: theme::Appearance, height: f32) -> El {
    let p = a.palette();
    if clean.scanning && clean.items.is_empty() {
        let label = clean
            .progress
            .as_ref()
            .map(|prog| {
                t_args(
                    "clean.scanning_progress",
                    &[
                        ("done", (prog.scanned_targets + 1).to_string()),
                        ("total", prog.total_targets.to_string()),
                    ],
                )
            })
            .unwrap_or_else(|| t("clean.scanning"));
        card.child(
            col()
                .key("clean/scanning")
                .w_full()
                .padding(16.0)
                .gap(6.0)
                .child(txt(label, TYPE_BODY, p.text_muted.ink())),
        )
    } else if clean.items.is_empty() {
        card.child(col().key("clean/empty").w_full().padding(16.0).child(txt(
            t("clean.empty"),
            TYPE_BODY,
            p.text_muted.ink(),
        )))
    } else {
        let list = col()
            .key("clean/items")
            .w_full()
            .pr(14.0)
            .gap(8.0)
            .children(
                clean
                    .items
                    .iter()
                    .map(|item| item_row(item, clean.selected.contains(&item.id), clean.mode, a)),
            );
        card.child(
            col()
                .key("clean/viewport")
                .w_full()
                .h(height)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list)
                .scroll_bar_styled(p.scroll_bar_style()),
        )
    }
}

fn render_heavy_body(card: El, clean: &CleanUi, a: theme::Appearance, height: f32) -> El {
    let p = a.palette();
    if clean.heavy_scanning && clean.heavy_items.is_empty() {
        card.child(
            col()
                .key("clean/heavy-scanning")
                .w_full()
                .padding(16.0)
                .child(txt(
                    t("clean.heavy.scanning"),
                    TYPE_BODY,
                    p.text_muted.ink(),
                )),
        )
    } else if clean.heavy_items.is_empty() {
        card.child(
            col()
                .key("clean/heavy-empty")
                .w_full()
                .padding(16.0)
                .child(txt(t("clean.heavy.empty"), TYPE_BODY, p.text_muted.ink())),
        )
    } else {
        let list = col()
            .key("clean/heavy-items")
            .w_full()
            .pr(14.0)
            .gap(8.0)
            .children(clean.heavy_items.iter().map(|item| {
                heavy_item_row(item, clean.heavy_selected.contains(&item.id), clean.mode, a)
            }));
        card.child(
            col()
                .key("clean/heavy-viewport")
                .w_full()
                .h(height)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list)
                .scroll_bar_styled(p.scroll_bar_style()),
        )
    }
}

fn item_row(item: &CleanItem, selected: bool, mode: CleanMode, a: theme::Appearance) -> El {
    let p = a.palette();
    let id = item.id.clone();
    let policy_label = match item.policy {
        CleanPolicy::EmptyTrash => t("clean.policy.empty_trash"),
        CleanPolicy::PermanentDelete => t("clean.policy.permanent"),
        CleanPolicy::MoveToTrash => match mode {
            CleanMode::MoveToTrash => t("clean.policy.trash"),
            CleanMode::PermanentDelete => t("clean.policy.permanent"),
        },
    };
    let policy_color = if item.kind == CleanTargetKind::Trash
        || item.is_irreversible()
        || mode == CleanMode::PermanentDelete
    {
        p.warning
    } else {
        p.success
    };

    let path_str = item.path.display().to_string();
    let mut details = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(
                    txt(t(item.title_key()), TYPE_BODY_MEDIUM, p.text_primary.ink())
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    row()
                        .px(6.0)
                        .py(1.0)
                        .radius(theme::RADIUS_PILL)
                        .fill(p.surface_active.ink())
                        .child(txt(
                            t(item.category.label_key()),
                            TYPE_MICRO,
                            p.text_secondary.ink(),
                        )),
                )
                .child(mono(
                    i18n::size(item.bytes),
                    TYPE_MONO,
                    p.text_primary.ink(),
                )),
        )
        .child(
            txt(
                t(item.description_key()),
                TYPE_SMALL,
                p.text_secondary.ink(),
            )
            .w_full()
            .wrap(),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(10.0)
                .child(txt(
                    i18n::plural("clean.items", item.item_count),
                    TYPE_MICRO,
                    p.text_muted.ink(),
                ))
                .child(txt(policy_label, TYPE_MICRO, policy_color.ink()))
                .child(el().grow(1.0)),
        );

    if !path_str.is_empty() {
        details = details.child(
            mono(path_str.clone(), TYPE_MICRO, p.text_muted.ink())
                .truncate()
                .help(path_str),
        );
    }

    row()
        .key(format!("clean/item/{}", item.id))
        .w_full()
        .padding(10.0)
        .gap(10.0)
        .radius(theme::RADIUS_MD)
        .fill(if selected {
            p.selection.ink()
        } else {
            p.surface.ink()
        })
        .border(
            1.0,
            if selected {
                p.accent.ink()
            } else {
                p.border_subtle.ink()
            },
        )
        .focusable(true)
        .role("checkbox")
        .cursor(rune::Cursor::Pointer)
        .label(t(item.title_key()))
        .hover_fill(p.surface_hover.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(move |s: &mut AppState, _: &mut Tx| {
            toggle_item(s, &id);
        })
        .child(checkbox_mark(selected, a))
        .child(details)
}

fn heavy_item_row(item: &HeavyItem, selected: bool, mode: CleanMode, a: theme::Appearance) -> El {
    let p = a.palette();
    let id = item.id.clone();
    let reveal_path = item.path.clone();
    let path_str = item.path.display().to_string();
    let policy_label = match mode {
        CleanMode::MoveToTrash => t("clean.policy.trash"),
        CleanMode::PermanentDelete => t("clean.policy.permanent"),
    };
    let policy_color = match mode {
        CleanMode::MoveToTrash => p.success,
        CleanMode::PermanentDelete => p.warning,
    };

    let details = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(3.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(
                    txt(item.name.clone(), TYPE_BODY_MEDIUM, p.text_primary.ink())
                        .grow(1.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    row()
                        .px(6.0)
                        .py(1.0)
                        .radius(theme::RADIUS_PILL)
                        .fill(p.surface_active.ink())
                        .child(txt(
                            t(item.kind.badge_key()),
                            TYPE_MICRO,
                            p.text_secondary.ink(),
                        )),
                )
                .child(mono(
                    i18n::size(item.bytes),
                    TYPE_MONO,
                    p.text_primary.ink(),
                )),
        )
        .child(
            txt(
                t(item.kind.description_key()),
                TYPE_SMALL,
                p.text_secondary.ink(),
            )
            .w_full()
            .wrap(),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(10.0)
                .child(txt(
                    i18n::plural("clean.heavy.age_days", item.age_days),
                    TYPE_MICRO,
                    p.text_muted.ink(),
                ))
                .child(txt(policy_label, TYPE_MICRO, policy_color.ink()))
                .child(el().grow(1.0)),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .gap(8.0)
                .child(
                    mono(path_str.clone(), TYPE_MICRO, p.text_muted.ink())
                        .grow(1.0)
                        .shrink()
                        .truncate()
                        .help(path_str),
                )
                .child(
                    row()
                        .key(format!("clean/heavy/reveal/{}", item.id))
                        .h(22.0)
                        .px(6.0)
                        .gap(4.0)
                        .center_y()
                        .radius(theme::RADIUS_SM)
                        .focusable(true)
                        .role("button")
                        .cursor(rune::Cursor::Pointer)
                        .label(t("clean.heavy.reveal"))
                        .hover_fill(p.accent_muted.ink())
                        .press_fill(p.surface_active.ink())
                        .focus_ring(2.0, 1.0, p.focus_ring.ink())
                        .on_press(move |s: &mut AppState, _: &mut Tx| {
                            reveal_heavy_item(s, &reveal_path);
                        })
                        .child(glyph(&icons::FOLDER, 12.0, p.accent.ink()))
                        .child(txt(
                            t("clean.heavy.reveal"),
                            TYPE_SMALL_MEDIUM,
                            p.accent.ink(),
                        )),
                ),
        );

    row()
        .key(format!("clean/heavy/{}", item.id))
        .w_full()
        .padding(10.0)
        .gap(10.0)
        .radius(theme::RADIUS_MD)
        .fill(if selected {
            p.selection.ink()
        } else {
            p.surface.ink()
        })
        .border(
            1.0,
            if selected {
                p.accent.ink()
            } else {
                p.border_subtle.ink()
            },
        )
        .focusable(true)
        .role("checkbox")
        .cursor(rune::Cursor::Pointer)
        .label(item.name.clone())
        .hover_fill(p.surface_hover.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(move |s: &mut AppState, _: &mut Tx| {
            toggle_heavy_item(s, &id);
        })
        .child(checkbox_mark(selected, a))
        .child(details)
}

fn checkbox_mark(selected: bool, a: theme::Appearance) -> El {
    let p = a.palette();
    row()
        .size(16.0, 16.0)
        .center()
        .radius(theme::RADIUS_XS)
        .fill(if selected {
            p.accent.ink()
        } else {
            p.surface_inset.ink()
        })
        .border(
            1.0,
            if selected {
                p.accent.ink()
            } else {
                p.border_strong.ink()
            },
        )
        .child(txt(
            if selected { "✓" } else { "" },
            TYPE_MICRO,
            p.text_on_accent.ink(),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;
    use crate::views::shell::ShellView;
    use cajonera_core::clean::{CleanCategory, HeavyItemKind};
    use rune::{Env, Runtime};

    fn on_big_stack(f: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .name("rune-headless-clean".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(f)
            .expect("spawn test thread")
            .join()
            .expect("test thread panicked");
    }

    fn app_view(state: &AppState, _cx: &mut rune::Cx<AppState>) -> El {
        crate::views::shell::view(state, &state.shell)
    }

    fn sample_items() -> Vec<CleanItem> {
        vec![
            CleanItem {
                id: "cajonera-thumbnails".into(),
                category: CleanCategory::Thumbnails,
                kind: CleanTargetKind::CajoneraThumbnails,
                path: PathBuf::from("/tmp/cajonera/thumbnails"),
                bytes: 2 * 1024 * 1024,
                item_count: 14,
                policy: CleanPolicy::MoveToTrash,
                partial: false,
            },
            CleanItem {
                id: "trash".into(),
                category: CleanCategory::Trash,
                kind: CleanTargetKind::Trash,
                path: PathBuf::new(),
                bytes: 512 * 1024,
                item_count: 3,
                policy: CleanPolicy::EmptyTrash,
                partial: false,
            },
        ]
    }

    #[test]
    fn sidebar_shows_clean_entry_and_panel_renders_in_dark_and_light_themes() {
        on_big_stack(|| {
            let mut state = AppState {
                shell: ShellView::sample(),
                ..AppState::default()
            };
            state.clean.open = true;
            state.clean.items = sample_items();
            state.clean.selected.insert("cajonera-thumbnails".into());

            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            assert!(rt.find("sidebar/row/clean").is_some());
            assert!(rt.find("overlay/clean").is_some());
            assert!(rt.find("clean/tab/caches").is_some());
            assert!(rt.find("clean/tab/heavy").is_some());
            assert!(rt.find("clean/item/cajonera-thumbnails").is_some());
            assert!(rt.find("clean/item/trash").is_some());
            assert!(rt.find("clean/rescan").is_some());
            assert!(rt.find("clean/clean-selected").is_some());

            // Light theme renders the same controls cleanly.
            rt.state.theme_mode = ThemeMode::Light;
            let _ = rt.frame(0.0);
            assert!(rt.find("overlay/clean").is_some());
            assert!(rt.find("clean/clean-selected").is_some());
        });
    }

    #[test]
    fn irreversible_selection_requires_explicit_confirmation_dialog() {
        on_big_stack(|| {
            let mut state = AppState {
                shell: ShellView::sample(),
                ..AppState::default()
            };
            state.clean.open = true;
            state.clean.items = sample_items();
            state.clean.selected.insert("trash".into());

            assert!(state.clean.selection_needs_confirmation());
            request_clean(&mut state);
            assert!(
                state.clean.confirm_open,
                "irreversible Trash selection must open confirmation first"
            );

            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            assert!(rt.find("clean/confirm").is_some());
            assert!(rt.find("clean/confirm-cancel").is_some());
            assert!(rt.find("clean/confirm-accept").is_some());
        });
    }

    #[test]
    fn heavy_items_tab_never_preselects_and_renders_reveal_action() {
        on_big_stack(|| {
            let mut state = AppState {
                shell: ShellView::sample(),
                ..AppState::default()
            };
            state.clean.open = true;
            state.clean.tab = CleanTab::Heavy;
            state.clean.heavy_scanned = true;
            let scan_id = CleanScanId(1);
            let generation = Generation(1);
            state.clean.heavy_scan_id = Some(scan_id);
            state.clean.heavy_scan_generation = Some(generation);

            on_heavy_item(
                &mut state,
                scan_id,
                generation,
                HeavyItem {
                    id: "heavy:rust".into(),
                    kind: HeavyItemKind::RustTarget,
                    name: "old-app/target".into(),
                    path: PathBuf::from("/home/demo/Projects/old-app/target"),
                    bytes: 3 * 1024 * 1024 * 1024,
                    item_count: 4200,
                    age_days: 62,
                },
            );

            assert!(
                state.clean.heavy_selected.is_empty(),
                "heavy items must never be pre-selected"
            );

            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            let _ = rt.frame(0.0);
            assert!(rt.find("clean/heavy/heavy:rust").is_some());
            assert!(rt.find("clean/heavy/reveal/heavy:rust").is_some());
            assert!(
                rt.find("clean/clean-selected").is_none(),
                "Clean Selected stays hidden until user explicitly selects a heavy item"
            );
        });
    }
}
