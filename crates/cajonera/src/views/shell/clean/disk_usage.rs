//! The Disk Usage Map tab of Free Up Space: interactive Treemap and Sunburst
//! visualization with a sorted list of heaviest items.
//!
//! State and actions live here; [`view`] renders the Treemap, Sunburst, and list.
//! Scanning runs in `cajonera-core` off the UI thread with streaming progress, and
//! moving an item to Trash updates the in-memory tree in place without re-scanning.

use std::path::{Path, PathBuf};

use cajonera_core::ToastLevel;
use cajonera_core::clean::{
    DEFAULT_SMALL_THRESHOLD, DiskUsageNodeId, DiskUsageNodeKind, DiskUsageOutcome,
    DiskUsageProgress, DiskUsageTree, DisplayItem, SUNBURST_MAX_DEPTH, SunburstArc, SunburstHit,
    hit_test_sunburst, layout_sunburst,
};
use cajonera_core::{
    CleanScanId, Command, Destination, FsOpRequest, Generation, OpId, OpKind, OpOptions, OpOutcome,
    OpStatus,
};
use rune::task::Reply;
use rune::{FileDialogOptions, Key, KeyEvent, Mods, Tx};

use super::CleanTab;
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::views::shell::{ConfirmCmd, ConfirmDialog};

#[cfg(test)]
mod tests;
mod view;

pub(super) use view::{body, card_width};

/// Key of the element that holds the chart and the list, and owns the keyboard of the tab.
const BODY_KEY: &str = "du/body";

/// Give the keyboard to the chart and the list.
pub(crate) fn focus(tx: &mut Tx) {
    tx.focus(BODY_KEY, false);
}

type Job = (CleanScanId, Generation);

/// Active chart visualization in the Disk Usage Map tab.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DiskUsageChartMode {
    #[default]
    Treemap,
    Sunburst,
}

/// Item currently hovered in either the chart or the heaviest-items list.
#[derive(Clone, Debug, PartialEq)]
pub struct HoverInfo {
    pub node_id: Option<DiskUsageNodeId>,
    pub name: String,
    pub kind: DiskUsageNodeKind,
    pub bytes: u64,
    pub share: f64,
}

impl HoverInfo {
    pub fn from_item(item: &DisplayItem) -> Self {
        Self {
            node_id: item.node_id,
            name: item.name.clone(),
            kind: item.kind,
            bytes: item.bytes,
            share: item.share,
        }
    }
}

#[derive(Default)]
pub struct DiskUsageUi {
    /// Root folder or volume currently targeted.
    pub root: Option<PathBuf>,
    default_root: Option<Reply<Option<PathBuf>>>,
    scan: Option<Job>,
    pub progress: Option<DiskUsageProgress>,
    pub tree: Option<DiskUsageTree>,
    pub focus: Option<DiskUsageNodeId>,
    pub mode: DiskUsageChartMode,
    pub selected: Option<DiskUsageNodeId>,
    /// What the last press on the Sunburst hit, so a second one can open it.
    pressed: Option<DiskUsageNodeId>,
    pub hovered: Option<HoverInfo>,
    pub unreadable: bool,
    pub stopped: bool,
    /// Being moved to the Trash; `on_trashed` takes it out of the tree.
    trashing: Option<PathBuf>,
}

impl DiskUsageUi {
    pub fn is_scanning(&self) -> bool {
        self.scan.is_some()
    }

    pub fn focused_bytes(&self) -> u64 {
        let Some(tree) = &self.tree else {
            return 0;
        };
        let focus = self.focus.unwrap_or(tree.root);
        tree.node(focus).map_or(tree.total_bytes, |n| n.bytes)
    }

    pub fn has_selection(&self) -> bool {
        self.selected_path().is_some()
    }

    pub fn selected_path(&self) -> Option<PathBuf> {
        Some(self.tree.as_ref()?.path(self.selected?))
    }

    pub fn can_go_up(&self) -> bool {
        let Some(tree) = &self.tree else {
            return false;
        };
        let focus = self.focus.unwrap_or(tree.root);
        focus != tree.root && tree.node(focus).and_then(|n| n.parent).is_some()
    }

    pub fn focused_items(&self) -> Vec<DisplayItem> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        let focus = self.focus.unwrap_or(tree.root);
        tree.compact_children(focus, DEFAULT_SMALL_THRESHOLD)
    }

    pub fn sunburst_arcs(&self) -> Vec<SunburstArc> {
        let Some(tree) = &self.tree else {
            return Vec::new();
        };
        let focus = self.focus.unwrap_or(tree.root);
        layout_sunburst(tree, focus, SUNBURST_MAX_DEPTH, DEFAULT_SMALL_THRESHOLD)
    }

    fn clear_results(&mut self) {
        self.progress = None;
        self.tree = None;
        self.focus = None;
        self.selected = None;
        self.hovered = None;
        self.unreadable = false;
        self.stopped = false;
        self.pressed = None;
    }
}

/// The files and folders of the focused folder that the list shows, largest first.
fn listed_ids(ui: &DiskUsageUi) -> Vec<DiskUsageNodeId> {
    ui.focused_items()
        .into_iter()
        .filter_map(|item| item.node_id)
        .collect()
}

fn next_job(s: &mut AppState) -> Job {
    s.clean.next_scan = s.clean.next_scan.saturating_add(1);
    (CleanScanId(s.clean.next_scan), s.generations.next())
}

/// Prepare a default folder when the user switches to the Disk Usage tab directly.
pub(super) fn prepare(s: &mut AppState) {
    if s.clean.disk_usage.root.is_none() {
        if let Some(current) = s.active_folder().map(Path::to_path_buf) {
            s.clean.disk_usage.root = Some(current);
            start(s);
            return;
        }
        if s.clean.disk_usage.default_root.is_none() {
            s.clean.disk_usage.default_root =
                rune::task::spawn_reply("disk-usage-default", s.wake.clone(), || {
                    cajonera_core::platform::UserDirs::discover().home
                })
                .ok();
        }
    } else if s.clean.disk_usage.tree.is_none() && !s.clean.disk_usage.is_scanning() {
        start(s);
    }
}

pub(super) fn poll(s: &mut AppState) -> bool {
    let Some(answer) = s
        .clean
        .disk_usage
        .default_root
        .as_mut()
        .and_then(Reply::take)
    else {
        return false;
    };
    s.clean.disk_usage.default_root = None;
    if s.clean.disk_usage.root.is_none()
        && let Ok(Some(folder)) = answer
    {
        s.clean.disk_usage.root = Some(folder);
        if s.clean.open && s.clean.tab == CleanTab::DiskUsage {
            start(s);
        }
    }
    true
}

/// Open Free Up Space directly on the Disk Usage Map tab scanning `folder`.
pub(crate) fn open_in(s: &mut AppState, folder: PathBuf) {
    if s.clean.is_cleaning() {
        s.push_toast(ToastLevel::Info, t("clean.disk_usage.busy"));
        return;
    }
    s.clean.open = true;
    s.clean.confirm_open = false;
    s.clean.error = None;
    s.clean.tab = CleanTab::DiskUsage;
    scan_folder(s, folder);
}

/// Open Free Up Space on the Disk Usage Map tab for the active pane's folder (or Home).
pub(crate) fn open_for_active(s: &mut AppState) {
    if let Some(folder) = s.active_folder().map(Path::to_path_buf) {
        open_in(s, folder);
    } else if let Some(home) = s.home.clone() {
        open_in(s, home);
    } else {
        s.clean.open = true;
        s.clean.confirm_open = false;
        s.clean.error = None;
        s.clean.tab = CleanTab::DiskUsage;
        prepare(s);
    }
}

pub(super) fn scan_folder(s: &mut AppState, folder: PathBuf) {
    s.clean.disk_usage.root = Some(folder);
    start(s);
}

pub(super) fn pick_folder(
    s: &AppState,
    tx: &mut Tx,
    then: impl FnOnce(&mut AppState, PathBuf) + 'static,
) {
    let options = FileDialogOptions {
        title: t("clean.disk_usage.folder.choose"),
        directory: s.clean.disk_usage.root.clone(),
        ..Default::default()
    };
    tx.open_folder(options, move |s: &mut AppState, answer, _| match answer {
        Ok(Some(folder)) => then(s, folder),
        Ok(None) => {}
        Err(error) => s.push_toast(ToastLevel::Error, error.to_string()),
    });
}

pub(super) fn start(s: &mut AppState) {
    let Some(root) = s.clean.disk_usage.root.clone() else {
        return;
    };
    if s.clean.is_cleaning() {
        return;
    }
    cancel(s);
    let job = next_job(s);
    let ui = &mut s.clean.disk_usage;
    ui.clear_results();
    ui.scan = Some(job);
    s.send(Command::StartDiskUsageScan {
        id: job.0,
        generation: job.1,
        root,
    });
}

pub(super) fn cancel(s: &mut AppState) {
    if let Some((id, _)) = s.clean.disk_usage.scan.take() {
        s.send(Command::CancelDiskUsageScan { id });
        s.clean.disk_usage.stopped = true;
    }
}

pub fn on_progress(
    s: &mut AppState,
    id: CleanScanId,
    generation: Generation,
    progress: DiskUsageProgress,
) -> bool {
    if s.clean.disk_usage.scan != Some((id, generation)) {
        return false;
    }
    s.clean.disk_usage.progress = Some(progress);
    true
}

pub fn on_done(
    s: &mut AppState,
    id: CleanScanId,
    generation: Generation,
    outcome: DiskUsageOutcome,
) -> bool {
    if s.clean.disk_usage.scan != Some((id, generation)) {
        return false;
    }
    s.clean.disk_usage.scan = None;
    s.clean.disk_usage.progress = None;
    match outcome {
        DiskUsageOutcome::Completed(tree) => {
            let root = tree.root;
            s.clean.disk_usage.tree = Some(tree);
            s.clean.disk_usage.focus = Some(root);
            s.clean.disk_usage.selected = None;
            s.clean.disk_usage.hovered = None;
            s.clean.disk_usage.unreadable = false;
            s.clean.disk_usage.stopped = false;
        }
        DiskUsageOutcome::Cancelled => {
            s.clean.disk_usage.stopped = true;
        }
        DiskUsageOutcome::Unreadable => {
            s.clean.disk_usage.unreadable = true;
        }
    }
    true
}

/// A press on the Sunburst: the centre goes up, a part is selected, and pressing the same
/// folder twice opens it.
fn press_sunburst(s: &mut AppState, x: f32, y: f32, size: f32, clicks: u32) {
    let arcs = s.clean.disk_usage.sunburst_arcs();
    let hit = match hit_test_sunburst(&arcs, x, y, size) {
        SunburstHit::Center => {
            navigate_up(s);
            s.clean.disk_usage.pressed = None;
            return;
        }
        SunburstHit::Arc(index) => arcs[index].item.node_id,
        SunburstHit::None => None,
    };
    select(s, hit);
    let before = std::mem::replace(&mut s.clean.disk_usage.pressed, hit);
    if let Some(id) = hit.filter(|_| clicks == 2 && before == hit) {
        drill_into(s, id);
    }
}

pub(super) fn select(s: &mut AppState, node_id: Option<DiskUsageNodeId>) {
    s.clean.disk_usage.selected = node_id;
}

pub(super) fn drill_into(s: &mut AppState, node_id: DiskUsageNodeId) {
    let is_dir = s
        .clean
        .disk_usage
        .tree
        .as_ref()
        .and_then(|t| t.node(node_id))
        .is_some_and(|n| n.kind == DiskUsageNodeKind::Directory);
    if !is_dir {
        return;
    }
    s.clean.disk_usage.focus = Some(node_id);
    s.clean.disk_usage.selected = None;
    s.clean.disk_usage.hovered = None;
}

pub(super) fn navigate_up(s: &mut AppState) {
    let Some(tree) = &s.clean.disk_usage.tree else {
        return;
    };
    let current = s.clean.disk_usage.focus.unwrap_or(tree.root);
    let Some(parent) = tree.node(current).and_then(|n| n.parent) else {
        return;
    };
    s.clean.disk_usage.focus = Some(parent);
    s.clean.disk_usage.selected = Some(current);
    s.clean.disk_usage.hovered = None;
}

pub(super) fn set_mode(s: &mut AppState, mode: DiskUsageChartMode) {
    s.clean.disk_usage.mode = mode;
    s.clean.disk_usage.hovered = None;
}

/// Move the selected item to the Trash, asking first when `operations.confirm_trash` is on.
pub(super) fn request_trash(s: &mut AppState) {
    if s.clean.is_cleaning() || s.clean.disk_usage.is_scanning() {
        return;
    }
    let Some(path) = s.clean.disk_usage.selected_path() else {
        return;
    };
    if !s.confirm_trash() {
        trash(s, path);
        return;
    }
    s.shell.overlays.confirm = Some(ConfirmDialog {
        title: t("trash.confirm_title"),
        message: i18n::plural("trash.confirm_message", 1),
        confirm: t("ops.trash"),
        action: ConfirmCmd::TrashDiskUsage,
        targets: vec![path],
        arg: None,
        admin_request: None,
    });
}

pub(crate) fn trash(s: &mut AppState, path: PathBuf) {
    if s.clean.is_cleaning() {
        return;
    }
    let id = OpId(s.allocate_operation());
    s.track_operation(id.0, OpKind::Trash);
    s.clean.active_op = Some(id);
    s.clean.op_progress = None;
    s.clean.disk_usage.trashing = Some(path.clone());
    s.send(Command::FsOp {
        id,
        request: FsOpRequest {
            sources: vec![path],
            destination: Destination::IntoDir(PathBuf::new()),
            kind: OpKind::Trash,
            options: OpOptions {
                follow_symlinks: false,
                ..OpOptions::default()
            },
        },
    });
}

/// Take the trashed item out of the tree, without a new scan. Returns false when the finished
/// operation was not started here.
pub(super) fn on_trashed(s: &mut AppState, outcome: &OpOutcome) -> bool {
    let ui = &mut s.clean.disk_usage;
    let Some(path) = ui.trashing.take() else {
        return false;
    };
    if outcome.status == OpStatus::Completed
        && outcome.errors.is_empty()
        && let Some(tree) = &mut ui.tree
    {
        tree.remove_path(&path);
        ui.selected = ui.selected.filter(|id| tree.is_attached(*id));
        ui.focus = ui.focus.filter(|id| tree.is_attached(*id));
        ui.hovered = None;
    }
    true
}

/// Close Free Up Space and show the selected item in its folder.
pub(super) fn reveal_selected(s: &mut AppState) {
    if let Some(path) = s.clean.disk_usage.selected_path() {
        super::duplicates::reveal(s, &path);
    }
}

/// Open Properties over Free Up Space, so closing it returns to the map.
pub(super) fn properties_selected(s: &mut AppState) {
    if let Some(path) = s.clean.disk_usage.selected_path() {
        super::super::properties::open_properties(s, vec![path]);
    }
}

/// Keys of the chart and the list. They are consumed even when there is nothing to do, so
/// none of them reaches the panes behind the dialog.
fn handle_key(s: &mut AppState, event: &KeyEvent, tx: &mut Tx) -> bool {
    if event.mods != Mods::default() {
        return false;
    }
    let ui = &s.clean.disk_usage;
    match event.key {
        Key::Enter => {
            if let Some(id) = ui.selected {
                drill_into(s, id);
            }
        }
        Key::Backspace => navigate_up(s),
        Key::Delete => request_trash(s),
        Key::Up | Key::Down => {
            let ids = listed_ids(ui);
            let current = ids.iter().position(|id| Some(*id) == ui.selected);
            let next = match (current, &event.key) {
                (Some(index), Key::Down) => (index + 1).min(ids.len() - 1),
                (Some(index), _) => index.saturating_sub(1),
                (None, _) => 0,
            };
            if let Some(id) = ids.get(next) {
                select(s, Some(*id));
                tx.scroll_into_view(format!("du/list/{next}"));
            }
        }
        _ => return false,
    }
    true
}
