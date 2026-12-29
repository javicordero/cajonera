//! The Duplicates tab of Free Up Space: files with identical content under one folder.
//!
//! State only; `view` draws it. The core searches, and reads the chosen copies again before
//! it hands over the Trash request, so nothing here touches the disk.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use cajonera_core::ToastLevel;
use cajonera_core::clean::{
    DuplicateCheck, DuplicateChoice, DuplicateOutcome, DuplicateProgress, DuplicateSet,
    DuplicateSummary, KeepRule, MAX_DUPLICATE_SETS,
};
use cajonera_core::{CleanScanId, Command, Generation, OpId, OpOutcome, OpStatus, ThumbClass};
use rune::task::Reply;
use rune::{FileDialogOptions, Pixels, Tx};

use super::{CleanTab, close};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::views::files::FilesHost;

mod view;

pub(super) use view::body;

/// Copies listed per set before "Show more", and how many more each press adds.
const COPIES_SHOWN: usize = 20;

/// A search or check in flight; answers with other tags are stale.
type Job = (CleanScanId, Generation);

#[derive(Default)]
pub struct DuplicatesUi {
    /// The folder to search, chosen by the user or the default.
    pub root: Option<PathBuf>,
    default_root: Option<Reply<Option<PathBuf>>>,
    scan: Option<Job>,
    check: Option<Job>,
    progress: Option<DuplicateProgress>,
    /// Totals of the last search of `root`, once it ended or was stopped.
    pub summary: Option<DuplicateSummary>,
    /// The last search ended early: its results are incomplete.
    stopped: bool,
    /// Sets that free the most space first.
    sets: Vec<DuplicateSet>,
    chosen: HashSet<PathBuf>,
    /// Copies listed for sets where the user asked for more.
    shown: HashMap<String, usize>,
    rows: Vec<Row>,
    /// Bumped with `rows`, so the list knows its keys changed.
    version: u64,
    /// Sources of the running Trash operation, in order.
    trashing: Vec<PathBuf>,
    notice: Option<String>,
    /// Image previews by set id, and the requests still pending.
    thumbs: HashMap<String, Pixels>,
    thumb_requests: HashMap<Generation, String>,
    thumbs_asked: HashSet<String>,
    /// Rows on screen.
    visible: Range<usize>,
}

/// One row of the virtual list, as indices into `sets`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Row {
    Set(usize),
    Copy(usize, usize),
    More(usize),
}

impl DuplicatesUi {
    pub fn is_scanning(&self) -> bool {
        self.scan.is_some()
    }

    pub fn is_checking(&self) -> bool {
        self.check.is_some()
    }

    pub fn has_selection(&self) -> bool {
        !self.chosen.is_empty()
    }

    pub fn reclaimable(&self) -> u64 {
        self.sets
            .iter()
            .fold(0, |sum, set| sum.saturating_add(set.reclaimable()))
    }

    /// Bytes the chosen copies free, and how many copies they are.
    pub fn selected_totals(&self) -> (u64, u64) {
        let mut totals = (0u64, 0);
        for set in &self.sets {
            for copy in &set.copies {
                if self.chosen.contains(&copy.path) {
                    totals.1 += 1;
                    if copy.other_names == 0 {
                        totals.0 = totals.0.saturating_add(set.size);
                    }
                }
            }
        }
        totals
    }

    /// While the chosen copies are checked or moved, the choice cannot change: what the
    /// user sees chosen is what goes to the Trash.
    fn is_locked(&self) -> bool {
        self.is_checking() || !self.trashing.is_empty()
    }

    /// Whether `path` is the only copy of its set that is not chosen.
    fn is_last_copy(&self, set: &DuplicateSet, path: &Path) -> bool {
        !self.chosen.contains(path)
            && set
                .copies
                .iter()
                .all(|copy| copy.path == path || self.chosen.contains(&copy.path))
    }

    fn clear_results(&mut self) {
        self.progress = None;
        self.summary = None;
        self.stopped = false;
        self.sets.clear();
        self.chosen.clear();
        self.shown.clear();
        self.notice = None;
        self.thumbs.clear();
        self.thumb_requests.clear();
        self.thumbs_asked.clear();
        self.rebuild_rows();
    }

    fn rebuild_rows(&mut self) {
        self.rows.clear();
        for (index, set) in self.sets.iter().enumerate() {
            let shown = self.shown.get(&set.id).copied().unwrap_or(COPIES_SHOWN);
            self.rows.push(Row::Set(index));
            self.rows
                .extend((0..set.copies.len().min(shown)).map(|copy| Row::Copy(index, copy)));
            if set.copies.len() > shown {
                self.rows.push(Row::More(index));
            }
        }
        self.version = self.version.wrapping_add(1);
    }

    fn insert(&mut self, set: DuplicateSet) {
        let bytes = set.reclaimable();
        let at = self.sets.partition_point(|s| s.reclaimable() >= bytes);
        self.sets.insert(at, set);
        if self.sets.len() > MAX_DUPLICATE_SETS
            && let Some(dropped) = self.sets.pop()
        {
            for copy in &dropped.copies {
                self.chosen.remove(&copy.path);
            }
        }
        self.rebuild_rows();
    }

    fn forget(&mut self, gone: &HashSet<PathBuf>) {
        self.chosen.retain(|path| !gone.contains(path));
        for set in &mut self.sets {
            set.copies.retain(|copy| !gone.contains(&copy.path));
        }
        self.sets.retain(|set| set.reclaimable() > 0);
        self.sets
            .sort_by_key(|set| std::cmp::Reverse(set.reclaimable()));
        self.rebuild_rows();
    }

    /// Finished results for the headless scenes and tests.
    pub(crate) fn install(
        &mut self,
        root: PathBuf,
        sets: Vec<DuplicateSet>,
        summary: DuplicateSummary,
    ) {
        self.root = Some(root);
        self.clear_results();
        for set in sets {
            self.insert(set);
        }
        self.summary = Some(summary);
    }

    /// A pane cancelled every queued thumbnail, these too: ask again.
    pub(crate) fn thumbs_cancelled(&mut self) {
        for (_, set) in self.thumb_requests.drain() {
            self.thumbs_asked.remove(&set);
        }
    }

    pub(crate) fn install_choice(&mut self, chosen: Vec<PathBuf>) {
        self.chosen.extend(chosen);
    }

    pub(crate) fn install_thumb(&mut self, set: &str, pixels: Pixels) {
        self.thumbs.insert(set.to_owned(), pixels);
    }
}

fn next_job(s: &mut AppState) -> Job {
    s.clean.next_scan = s.clean.next_scan.saturating_add(1);
    (CleanScanId(s.clean.next_scan), s.generations.next())
}

/// Find out the default folder (Downloads, else home) off the UI thread. It is only
/// proposed: the search starts when the user asks.
pub(super) fn prepare(s: &mut AppState) {
    let ui = &mut s.clean.duplicates;
    if ui.root.is_some() || ui.default_root.is_some() {
        return;
    }
    ui.default_root = rune::task::spawn_reply("duplicates-default", s.wake.clone(), || {
        let dirs = cajonera_core::platform::UserDirs::discover();
        dirs.downloads.filter(|path| path.is_dir()).or(dirs.home)
    })
    .ok();
}

pub(super) fn poll(s: &mut AppState) -> bool {
    if s.clean.open && s.clean.tab == CleanTab::Duplicates {
        request_thumbs(s);
    }
    let ui = &mut s.clean.duplicates;
    let Some(answer) = ui.default_root.as_mut().and_then(Reply::take) else {
        return false;
    };
    ui.default_root = None;
    if ui.root.is_none() {
        ui.root = answer.ok().flatten();
    }
    true
}

/// Free Up Space on this tab, already searching `folder`: the context-menu entry.
pub(crate) fn open_in(s: &mut AppState, folder: PathBuf) {
    if s.clean.is_cleaning() {
        s.push_toast(ToastLevel::Info, t("clean.duplicates.busy"));
        return;
    }
    s.clean.open = true;
    s.clean.confirm_open = false;
    s.clean.error = None;
    s.clean.tab = CleanTab::Duplicates;
    set_folder(s, folder);
    start(s);
}

/// Change what will be searched, dropping results of another folder.
pub(super) fn set_folder(s: &mut AppState, folder: PathBuf) {
    if s.clean.duplicates.root.as_ref() == Some(&folder) {
        return;
    }
    cancel(s);
    s.clean.duplicates.root = Some(folder);
    s.clean.duplicates.clear_results();
}

fn pick_folder(
    s: &AppState,
    tx: &mut Tx,
    title: &str,
    then: impl FnOnce(&mut AppState, PathBuf) + 'static,
) {
    let options = FileDialogOptions {
        title: t(title),
        directory: s.clean.duplicates.root.clone(),
        ..Default::default()
    };
    tx.open_folder(options, move |s: &mut AppState, answer, _| match answer {
        Ok(Some(folder)) => then(s, folder),
        Ok(None) => {}
        Err(error) => s.push_toast(ToastLevel::Error, error.to_string()),
    });
}

pub(super) fn start(s: &mut AppState) {
    let Some(root) = s.clean.duplicates.root.clone() else {
        return;
    };
    if s.clean.is_cleaning() {
        return;
    }
    cancel(s);
    let job = next_job(s);
    let ui = &mut s.clean.duplicates;
    ui.clear_results();
    ui.scan = Some(job);
    s.send(Command::StartDuplicateScan {
        id: job.0,
        generation: job.1,
        root,
    });
}

/// Stop the search, keeping what it found, or the check, sending nothing to the Trash.
pub(super) fn cancel(s: &mut AppState) {
    let ui = &mut s.clean.duplicates;
    if let Some((id, _)) = ui.scan.take() {
        ui.stopped = true;
        ui.progress = None;
        s.send(Command::CancelDuplicates { id });
    }
    let ui = &mut s.clean.duplicates;
    if let Some((id, _)) = ui.check.take() {
        ui.progress = None;
        s.send(Command::CancelDuplicates { id });
    }
}

/// Choose or release one copy. The last copy of a set cannot be chosen.
fn toggle(s: &mut AppState, set: &str, path: &Path) {
    let ui = &mut s.clean.duplicates;
    if ui.is_locked() || ui.chosen.remove(path) {
        return;
    }
    if let Some(set) = ui.sets.iter().find(|candidate| candidate.id == set)
        && set.copies.iter().any(|copy| copy.path == path)
        && !ui.is_last_copy(set, path)
    {
        ui.chosen.insert(path.to_path_buf());
    }
}

/// Apply `rule` to one set, or to all of them, replacing what was chosen there.
fn keep(s: &mut AppState, only: Option<&str>, rule: &KeepRule) {
    let ui = &mut s.clean.duplicates;
    if ui.is_locked() {
        return;
    }
    ui.notice = None;
    let mut chosen_any = false;
    for set in &ui.sets {
        if only.is_some_and(|id| id != set.id) {
            continue;
        }
        for copy in &set.copies {
            ui.chosen.remove(&copy.path);
        }
        let chosen = set.choose(rule);
        chosen_any |= !chosen.is_empty();
        ui.chosen.extend(chosen);
    }
    if !chosen_any && matches!(rule, KeepRule::InFolder(_)) {
        ui.notice = Some(t("clean.duplicates.keep.none_in_folder"));
    }
}

fn show_more(s: &mut AppState, set: &str) {
    let ui = &mut s.clean.duplicates;
    *ui.shown.entry(set.to_owned()).or_insert(COPIES_SHOWN) += COPIES_SHOWN;
    ui.rebuild_rows();
}

/// Open the copy's folder with the copy selected. The results stay for the way back.
pub(super) fn reveal(s: &mut AppState, path: &Path) {
    let Some(folder) = path.parent().map(Path::to_path_buf) else {
        return;
    };
    close(s);
    if let Some(pane) = s.active_pane_id() {
        s.open_path(pane, folder, true);
        if let Some(files) = s.files.get_mut(&pane) {
            files.files_mut().selection.select_only(path);
        }
    }
}

/// Ask the core to read the chosen copies again; its answer starts the Trash operation.
fn request_trash(s: &mut AppState) {
    let ui = &s.clean.duplicates;
    if ui.is_scanning() || ui.is_checking() || ui.chosen.is_empty() || s.clean.is_cleaning() {
        return;
    }
    // Operations run one after another: behind a long copy, the check would grow old.
    if !s.ops.is_empty() {
        s.clean.duplicates.notice = Some(t("clean.duplicates.busy"));
        return;
    }
    let choices = ui
        .sets
        .iter()
        .filter_map(|set| {
            let chosen: HashSet<PathBuf> = set
                .copies
                .iter()
                .filter(|copy| ui.chosen.contains(&copy.path))
                .map(|copy| copy.path.clone())
                .collect();
            (!chosen.is_empty()).then(|| DuplicateChoice {
                set: set.clone(),
                chosen,
            })
        })
        .collect();
    let job = next_job(s);
    let ui = &mut s.clean.duplicates;
    ui.check = Some(job);
    ui.notice = None;
    s.send(Command::CheckDuplicates {
        id: job.0,
        generation: job.1,
        choices,
    });
}

pub(crate) fn on_progress(
    s: &mut AppState,
    id: CleanScanId,
    generation: Generation,
    progress: DuplicateProgress,
) -> bool {
    let ui = &mut s.clean.duplicates;
    if ui.scan.or(ui.check) != Some((id, generation)) {
        return false;
    }
    ui.progress = Some(progress);
    true
}

pub(crate) fn on_set(
    s: &mut AppState,
    id: CleanScanId,
    generation: Generation,
    set: DuplicateSet,
) -> bool {
    if s.clean.duplicates.scan != Some((id, generation)) {
        return false;
    }
    s.clean.duplicates.insert(set);
    true
}

pub(crate) fn on_done(
    s: &mut AppState,
    id: CleanScanId,
    generation: Generation,
    summary: DuplicateSummary,
) -> bool {
    let ui = &mut s.clean.duplicates;
    if ui.scan != Some((id, generation)) {
        return false;
    }
    ui.scan = None;
    ui.progress = None;
    ui.stopped = summary.outcome == DuplicateOutcome::Cancelled;
    ui.summary = Some(summary);
    true
}

pub(crate) fn on_checked(
    s: &mut AppState,
    id: CleanScanId,
    generation: Generation,
    check: DuplicateCheck,
) -> bool {
    let ui = &mut s.clean.duplicates;
    if ui.check != Some((id, generation)) {
        return false;
    }
    ui.check = None;
    ui.progress = None;
    if check.cancelled {
        return true;
    }
    if !check.refused.is_empty() {
        for set in &ui.sets {
            if check.refused.iter().any(|(id, _)| *id == set.id) {
                for copy in &set.copies {
                    ui.chosen.remove(&copy.path);
                }
            }
        }
        ui.notice = Some(i18n::plural(
            "clean.duplicates.refused",
            check.refused.len() as u64,
        ));
    }
    let Some(request) = check.trash_request() else {
        return true;
    };
    if !s.ops.is_empty() {
        s.clean.duplicates.notice = Some(t("clean.duplicates.busy"));
        return true;
    }
    let sources = request.sources.clone();
    if let Some(op) = s.run_op(request) {
        s.clean.active_op = Some(OpId(op));
        s.clean.op_progress = None;
        s.clean.duplicates.trashing = sources;
    }
    true
}

/// Drop the copies that reached the Trash. Returns false when the finished operation was
/// not started here.
pub(super) fn on_trashed(s: &mut AppState, outcome: &OpOutcome) -> bool {
    let ui = &mut s.clean.duplicates;
    if ui.trashing.is_empty() {
        return false;
    }
    let sources = std::mem::take(&mut ui.trashing);
    let failed: HashSet<&Path> = outcome.errors.iter().map(|e| e.path.as_path()).collect();
    // Sources are taken in order, so a stopped operation moved the first `files_done` that
    // did not fail.
    let moved = if outcome.status == OpStatus::Completed {
        usize::MAX
    } else {
        outcome.files_done as usize
    };
    let gone = sources
        .into_iter()
        .filter(|path| !failed.contains(path.as_path()))
        .take(moved)
        .collect();
    ui.forget(&gone);
    true
}

/// Ask for previews of the image sets on screen, once each.
fn request_thumbs(s: &mut AppState) {
    let ui = &s.clean.duplicates;
    let wanted: Vec<(String, PathBuf)> = ui
        .rows
        .iter()
        .skip(ui.visible.start)
        .take(ui.visible.len())
        .filter_map(|row| match row {
            Row::Set(set) => ui.sets.get(*set),
            _ => None,
        })
        .filter(|set| !ui.thumbs_asked.contains(&set.id))
        .filter_map(|set| Some((set.id.clone(), set.copies.first()?.path.clone())))
        .filter(|(_, path)| crate::folder_highlights::is_supported_image_ext(path))
        .collect();
    for (set, source) in wanted {
        let generation = s.generations.next();
        let ui = &mut s.clean.duplicates;
        ui.thumbs_asked.insert(set.clone());
        ui.thumb_requests.insert(generation, set);
        s.send(Command::ThumbPath {
            source,
            class: ThumbClass::Px128,
            generation,
        });
    }
}

/// Whether a ready thumbnail was asked for by this list.
pub(crate) fn wants_thumb(s: &AppState, generation: Generation) -> bool {
    s.clean.duplicates.thumb_requests.contains_key(&generation)
}

pub(crate) fn accept_thumb(
    s: &mut AppState,
    generation: Generation,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
) -> bool {
    let ui = &mut s.clean.duplicates;
    let Some(set) = ui.thumb_requests.remove(&generation) else {
        return false;
    };
    if rgba.len() != width as usize * height as usize * 4 {
        return false;
    }
    ui.thumbs
        .insert(set, Pixels::from_rgba(width, height, rgba));
    true
}

#[cfg(test)]
mod tests;
