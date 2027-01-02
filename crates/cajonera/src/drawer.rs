//! The drawer: files and folders gathered from any folder, tab or pane, to copy or
//! move together.
//!
//! It only remembers where the items are. Nothing here changes a file: Copy here,
//! Move here and a drop outside the drawer all become one ordinary [`FsOpRequest`]
//! through [`AppState::run_op`]. The items live in memory and are gone when the app
//! closes.
//!
//! The UI thread never touches the filesystem. A worker looks at the items before
//! every transfer, because the core refuses a whole request when one source is
//! missing, and again after every operation: that second look, not the request, is
//! what decides which items really moved.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use cajonera_core::ToastLevel;
use cajonera_core::{
    Command, Destination, EntryKind, FileEntry, FsOpRequest, Generation, MetaState, OpKind,
    OpOutcome, ThumbClass,
};
use rune::{LiveRegion, Pixels, Tx};

use crate::files_drag::{self, FileDrag};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::views::files;

/// Key of the viewport that scrolls the items.
pub(crate) const VIEWPORT: &str = "drawer/viewport";
/// Items that get a thumbnail, to bound the memory; the rest show their icon.
const MAX_THUMBS: usize = 200;

/// One remembered file or folder.
pub struct Item {
    /// Where it is, with what is needed to draw its name and icon.
    pub entry: FileEntry,
    /// The last look did not find it.
    pub missing: bool,
    thumb: Thumb,
}

/// The thumbnail of one item.
#[derive(Default)]
struct Thumb {
    /// Already asked for. One that cannot be decoded never answers.
    asked: bool,
    pixels: Option<Pixels>,
}

/// What a worker found at one path.
enum Found {
    Here(Box<FileEntry>),
    /// Nothing has that path any more.
    Gone,
    /// It may exist, but it cannot be read now (a permission, a disconnected drive).
    Unreachable,
}

/// Why the worker looks at the items.
#[derive(PartialEq)]
enum Task {
    /// Refresh which items are missing.
    Look,
    /// Send `sources` into `target` once it is known which of them exist.
    Transfer {
        sources: Vec<PathBuf>,
        target: PathBuf,
        kind: OpKind,
    },
    /// A move ended: the `sources` that are gone were moved and leave the drawer.
    Settle { sources: Vec<PathBuf> },
}

type Look = Vec<(PathBuf, Found)>;

/// The drawer's state. In memory only: the session never stores it.
#[derive(Default)]
pub struct Drawer {
    /// The remembered items, oldest first.
    pub items: Vec<Item>,
    /// A file drag is over the drawer.
    pub hovered: bool,
    /// Sources of the moves still running, by operation id.
    moves: HashMap<u64, Vec<PathBuf>>,
    queue: VecDeque<Task>,
    job: Option<(Task, rune::task::Reply<Look>)>,
    /// Thumbnails on their way, by request generation.
    thumbs: HashMap<Generation, PathBuf>,
}

impl Drawer {
    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Every remembered path, oldest first.
    pub fn paths(&self) -> Vec<PathBuf> {
        self.items.iter().map(|item| item.entry.path()).collect()
    }

    /// The remembered paths no running move already took.
    fn free_paths(&self) -> impl Iterator<Item = PathBuf> + '_ {
        let busy: HashSet<&PathBuf> = self.moves.values().flatten().collect();
        self.items
            .iter()
            .map(|item| item.entry.path())
            .filter(move |path| !busy.contains(path))
    }

    /// Whether Copy here and Move here have something to act on.
    pub fn can_transfer(&self) -> bool {
        self.free_paths().next().is_some()
    }

    /// Payload of a drag that takes everything out of the drawer.
    pub fn drag(&self) -> Option<FileDrag> {
        let sources: Vec<PathBuf> = self.free_paths().collect();
        let lead = sources.first()?.clone();
        Some(FileDrag {
            sources,
            lead,
            from_drawer: true,
        })
    }

    /// Adds the entries that are not there yet; returns how many went in.
    pub fn add(&mut self, entries: Vec<FileEntry>) -> usize {
        let mut known: HashSet<PathBuf> = self
            .items
            .iter()
            .map(|item| identity(&item.entry.path()))
            .collect();
        let before = self.items.len();
        for entry in entries {
            if known.insert(identity(&entry.path())) {
                self.items.push(Item {
                    entry,
                    missing: false,
                    thumb: Thumb::default(),
                });
            }
        }
        self.items.len() - before
    }

    /// Takes one item out of the drawer. The file stays where it is.
    pub fn remove(&mut self, path: &Path) {
        self.items.retain(|item| item.entry.path() != path);
    }

    /// Takes everything out of the drawer. The files stay where they are.
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// The decoded thumbnail of an item, if it has one.
    pub fn thumbnail(&self, path: &Path) -> Option<Pixels> {
        let mut items = self.items.iter().take(MAX_THUMBS);
        items
            .find(|item| item.entry.path() == path)
            .and_then(|item| item.thumb.pixels.clone())
    }

    /// Whether the drawer asked for the thumbnail of `generation`.
    pub fn expects_thumb(&self, generation: Generation) -> bool {
        self.thumbs.contains_key(&generation)
    }

    /// Keeps a decoded thumbnail; returns whether an item shows it.
    pub fn accept_thumb(
        &mut self,
        generation: Generation,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) -> bool {
        let Some(path) = self.thumbs.remove(&generation) else {
            return false;
        };
        let valid = width > 0 && height > 0 && rgba.len() == width as usize * height as usize * 4;
        match self.items.iter_mut().find(|item| item.entry.path() == path) {
            Some(item) if valid => {
                item.thumb.pixels = Some(Pixels::from_rgba(width, height, rgba));
                true
            }
            _ => false,
        }
    }

    /// Puts a picture on the item at `index`, for scenes without a core.
    pub(crate) fn set_thumb(&mut self, index: usize, pixels: Pixels) {
        self.items[index].thumb = Thumb {
            asked: true,
            pixels: Some(pixels),
        };
    }

    /// A pane cancelled every queued thumbnail, the drawer's too: ask again.
    pub fn thumbs_cancelled(&mut self) {
        let lost: HashSet<PathBuf> = self.thumbs.drain().map(|(_, path)| path).collect();
        for item in &mut self.items {
            if lost.contains(&item.entry.path()) {
                item.thumb.asked = false;
            }
        }
    }

    /// Applies one look: refreshes the entries and marks the missing ones. The
    /// sources of a move that ended leave the drawer when they are gone, with the
    /// items that were inside them.
    fn apply(&mut self, look: Look, settled: &[PathBuf]) {
        let busy: HashSet<PathBuf> = self.moves.values().flatten().cloned().collect();
        let mut found: HashMap<PathBuf, Found> = look.into_iter().collect();
        let moved: HashSet<&Path> = settled
            .iter()
            .filter(|path| matches!(found.get(*path), Some(Found::Gone)))
            .map(PathBuf::as_path)
            .collect();
        self.items
            .retain(|item| !item.entry.path().ancestors().any(|dir| moved.contains(dir)));
        for item in &mut self.items {
            match found.remove(&item.entry.path()) {
                Some(Found::Here(entry)) => {
                    // A changed file asks again and keeps the old picture meanwhile.
                    if entry.modified != item.entry.modified {
                        item.thumb.asked = false;
                    }
                    item.entry = *entry;
                    item.missing = false;
                }
                // Halfway through its own move an item is neither here nor missing.
                Some(_) if !busy.contains(&item.entry.path()) => item.missing = true,
                _ => {}
            }
        }
    }
}

/// The path as the platform compares names, so one file is never kept twice.
fn identity(path: &Path) -> PathBuf {
    if cfg!(windows) {
        let text = path.to_string_lossy().to_lowercase();
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
    } else {
        path.to_path_buf()
    }
}

/// Whether `path` is inside a trash folder. Those items are restored, not gathered.
pub fn is_trash_path(path: &Path) -> bool {
    let names: Vec<_> = path
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy()),
            _ => None,
        })
        .collect();
    names.iter().any(|name| {
        name.eq_ignore_ascii_case("$recycle.bin") || name == ".Trash" || name.starts_with(".Trash-")
    }) || names
        .windows(3)
        .any(|run| run[0] == ".local" && run[1] == "share" && run[2] == "Trash")
        || std::env::var_os("XDG_DATA_HOME")
            .filter(|dir| !dir.is_empty())
            .is_some_and(|dir| path.starts_with(PathBuf::from(dir).join("Trash")))
}

/// Whether the drawer takes this payload: a drag from the file views with at least
/// one item outside the Trash.
pub fn accepts_payload(payload: &rune::DragPayload) -> bool {
    payload
        .downcast_ref::<FileDrag>()
        .is_some_and(|drag| !drag.from_drawer && drag.sources.iter().any(|p| !is_trash_path(p)))
}

/// Whether dropping the drawer's items into `target` is meaningful. Items already
/// there do not block the others, unlike a drag from one folder.
pub fn can_drop_into(target: &Path, sources: &[PathBuf]) -> bool {
    !inside_itself(target, sources) && sources.iter().any(|path| path.parent() != Some(target))
}

fn inside_itself(target: &Path, sources: &[PathBuf]) -> bool {
    sources.iter().any(|source| target.starts_with(source))
}

/// The drawer is on screen: it holds something, or a file drag could fill it.
pub fn visible(state: &AppState) -> bool {
    !state.drawer.is_empty() || !state.drag.dragging.is_empty()
}

/// The entry of a mounted listing, or a stand-in the first look completes.
fn entry_for(state: &AppState, path: &Path) -> FileEntry {
    state
        .files
        .values()
        .find_map(|files| {
            files
                .source_entries()
                .iter()
                .find(|entry| entry.path() == path)
        })
        .cloned()
        .unwrap_or_else(|| bare_entry(path, EntryKind::File))
}

/// An entry made of a path and nothing else, for drawing it without reading the disk.
pub(crate) fn bare_entry(path: &Path, kind: EntryKind) -> FileEntry {
    let name = path.file_name().unwrap_or(path.as_os_str()).to_os_string();
    FileEntry {
        readonly: false,
        id: 0,
        hidden: cajonera_core::fs::is_hidden_name(&name),
        parent: cajonera_core::FileEntry::split_path(std::path::Path::new(&(path.to_path_buf()))).0,
        name: cajonera_core::FileEntry::split_path(std::path::Path::new(&(path.to_path_buf()))).1,
        kind,
        size: None,
        modified: None,
        mime: None,
        icon: Default::default(),
        meta: MetaState::Pending,
        extra: None,
    }
}

/// Puts `paths` in the drawer and says so. Trash items and repeated ones stay out.
pub fn add(state: &mut AppState, paths: &[PathBuf], tx: &mut Tx) -> usize {
    let entries: Vec<FileEntry> = paths
        .iter()
        .filter(|path| !is_trash_path(path))
        .map(|path| entry_for(state, path))
        .collect();
    let refused = paths.len() - entries.len();
    let added = state.drawer.add(entries);
    if refused > 0 {
        state.push_toast(ToastLevel::Warning, t("drawer.no_trash"));
    } else if added == 0 && !paths.is_empty() {
        state.push_toast(ToastLevel::Info, t("drawer.already"));
    }
    if added > 0 {
        tx.animated();
        if state.drawer.len() > added {
            // The new ones are after the others, perhaps out of sight.
            tx.scroll_to_x(VIEWPORT, f32::MAX);
        }
        tx.announce(count_label(state.drawer.len()), LiveRegion::Polite);
        request(state, Task::Look);
    }
    added
}

/// Key of the button that takes `path` out.
pub(crate) fn remove_key(path: &Path) -> String {
    format!("drawer/remove/{}", path.display())
}

/// "3 items in the drawer".
pub fn count_label(count: usize) -> String {
    i18n::plural("drawer.count", count as u64)
}

/// The Add to drawer command: the search result under the cursor, or the active
/// pane's selection. With nothing to add it moves the keyboard to the drawer.
pub fn add_selection(state: &mut AppState, tx: &mut Tx) {
    if state.refuse_in_archive() || state.refuse_in_secret() {
        return;
    }
    let paths = match &state.search {
        Some(search) => search.cursor_path.clone().into_iter().collect(),
        None => state.selection_in_order(),
    };
    if !paths.is_empty() {
        add(state, &paths, tx);
    } else if state.drawer.is_empty() {
        state.push_toast(ToastLevel::Info, t("drawer.nothing_selected"));
    } else {
        tx.focus(remove_key(&state.drawer.items[0].entry.path()), true);
    }
}

/// Copies or moves the items into the active pane's folder.
pub fn bring_here(state: &mut AppState, kind: OpKind) {
    if state.refuse_in_archive() || state.refuse_in_secret() {
        return;
    }
    let Some(target) = state.active_folder().map(Path::to_path_buf) else {
        state.push_toast(ToastLevel::Info, t("home.needs_folder"));
        return;
    };
    transfer(state, &target, kind);
}

/// Copies or moves everything in the drawer into `target` as one operation.
pub fn transfer(state: &mut AppState, target: &Path, kind: OpKind) {
    let mut sources: Vec<PathBuf> = state.drawer.free_paths().collect();
    if sources.is_empty() {
        return;
    }
    if inside_itself(target, &sources) {
        state.push_toast(ToastLevel::Warning, t("ops.error.inside_itself"));
        return;
    }
    sources.retain(|source| source.parent() != Some(target));
    if sources.is_empty() {
        state.push_toast(ToastLevel::Info, t("ops.already_here"));
        return;
    }
    if kind == OpKind::Move {
        // A folder takes its content along: moving both would lose sight of the
        // inner item halfway through.
        let all: HashSet<PathBuf> = sources.iter().cloned().collect();
        sources.retain(|source| !source.ancestors().skip(1).any(|dir| all.contains(dir)));
    }
    let task = Task::Transfer {
        sources,
        target: target.to_path_buf(),
        kind,
    };
    // A second press before the first look ends asks for the same thing.
    let drawer = &state.drawer;
    let looking = drawer.job.as_ref().map(|(task, _)| task);
    if !looking.into_iter().chain(&drawer.queue).any(|t| *t == task) {
        request(state, task);
    }
}

/// Looks again at which items still exist.
pub fn refresh(state: &mut AppState) {
    if !state.drawer.is_empty() {
        request(state, Task::Look);
    }
}

/// An operation ended. Its report counts files, not sources, so the disk decides:
/// a source without an error that is gone was moved.
pub fn on_op_finished(state: &mut AppState, outcome: &OpOutcome) {
    let Some(mut sources) = state.drawer.moves.remove(&outcome.id.0) else {
        refresh(state);
        return;
    };
    let failed: HashSet<&PathBuf> = outcome.errors.iter().map(|error| &error.path).collect();
    sources.retain(|source| !failed.contains(source));
    request(state, Task::Settle { sources });
}

/// A drag to another application ended. Only a move can take the files away.
pub fn taken_out(state: &mut AppState, moved: bool) {
    if moved {
        let sources = state.drawer.paths();
        request(state, Task::Settle { sources });
    } else {
        refresh(state);
    }
}

/// Drops a file drag on the drawer: the files stay, the drawer remembers them.
pub fn drop_here(state: &mut AppState, drag: &FileDrag, tx: &mut Tx) {
    state.drawer.hovered = false;
    files_drag::end_drag(state);
    add(state, &drag.sources, tx);
}

/// A file drag entered or left the drawer. Entering closes the spring-loaded panels,
/// like any other target outside them.
pub fn hover(state: &mut AppState, over: bool) {
    state.drawer.hovered = over;
    if over {
        files_drag::leave_folders(state);
    }
}

/// The drawer's items entered or left the background of the active pane. Unlike
/// [`files_drag::hover`] this keeps the open panels: the pointer crosses the
/// background on its way from a folder to its panel.
pub fn hover_pane(state: &mut AppState, dir: &Path, over: bool) {
    let here = state.drag.target.as_deref() == Some(dir);
    if over == here {
        return;
    }
    state.drag.target = over.then(|| dir.to_path_buf());
    if over {
        state.drag.pending = None;
    }
    files_drag::sync_hover(state);
}

fn request(state: &mut AppState, task: Task) {
    let queue = &mut state.drawer.queue;
    // One look covers every item: a second one waiting would find the same.
    if !(matches!(task, Task::Look) && queue.iter().any(|task| matches!(task, Task::Look))) {
        queue.push_back(task);
    }
    start_next(state);
}

fn start_next(state: &mut AppState) {
    if state.drawer.job.is_some() {
        return;
    }
    let Some(task) = state.drawer.queue.pop_front() else {
        return;
    };
    let mut paths = state.drawer.paths();
    if let Task::Transfer { sources, .. } | Task::Settle { sources } = &task {
        // The user may have taken an item out while its task waited.
        let known: HashSet<PathBuf> = paths.iter().cloned().collect();
        paths.extend(
            sources
                .iter()
                .filter(|path| !known.contains(*path))
                .cloned(),
        );
    }
    match rune::task::spawn_reply("drawer", state.wake.clone(), move || look(paths)) {
        Ok(reply) => state.drawer.job = Some((task, reply)),
        Err(error) => state.push_toast(ToastLevel::Error, error.to_string()),
    }
}

/// Looks at every path without following links. Runs off the UI thread.
fn look(paths: Vec<PathBuf>) -> Look {
    paths
        .into_iter()
        .map(|path| {
            let found = match std::fs::symlink_metadata(&path) {
                Ok(meta) => {
                    let mut entry = bare_entry(&path, cajonera_core::fs::kind_of(meta.file_type()));
                    let update = cajonera_core::fs::fill_entry(&entry);
                    entry.size = update.size;
                    entry.modified = update.modified;
                    entry.mime = update.mime;
                    entry.icon = update.icon.unwrap_or_default();
                    entry.meta = update.meta;
                    entry.extra = update.extra;
                    Found::Here(Box::new(entry))
                }
                Err(error)
                    if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
                {
                    Found::Gone
                }
                Err(_) => Found::Unreachable,
            };
            (path, found)
        })
        .collect()
}

/// Asks for the thumbnails the first items lack.
fn request_thumbs(state: &mut AppState) {
    let mut wanted = Vec::new();
    for item in state.drawer.items.iter_mut().take(MAX_THUMBS) {
        if !item.thumb.asked
            && !item.missing
            && !item.entry.kind.is_dir()
            && files::has_thumbnail(&item.entry)
        {
            item.thumb.asked = true;
            wanted.push(item.entry.path());
        }
    }
    for source in wanted {
        let generation = state.generations.next();
        state.drawer.thumbs.insert(generation, source.clone());
        state.send(Command::ThumbPath {
            source,
            class: ThumbClass::Px128,
            generation,
        });
    }
}

/// Applies the worker's reply, starts what was waiting for it and asks for thumbnails.
pub fn poll(state: &mut AppState, tx: &mut Tx) -> bool {
    let changed = poll_job(state, tx);
    request_thumbs(state);
    changed
}

fn poll_job(state: &mut AppState, tx: &mut Tx) -> bool {
    let Some(reply) = state
        .drawer
        .job
        .as_mut()
        .and_then(|(_, reply)| reply.take())
    else {
        return false;
    };
    let Some((task, _)) = state.drawer.job.take() else {
        return false;
    };
    let before = state.drawer.len();
    match reply {
        Err(error) => state.push_toast(ToastLevel::Error, error.to_string()),
        Ok(look) => match task {
            Task::Look => state.drawer.apply(look, &[]),
            Task::Settle { sources } => state.drawer.apply(look, &sources),
            Task::Transfer {
                mut sources,
                target,
                kind,
            } => {
                // A move that started while this one waited owns its items.
                let busy: HashSet<&PathBuf> = state.drawer.moves.values().flatten().collect();
                sources.retain(|source| !busy.contains(source));
                let here: HashSet<&PathBuf> = look
                    .iter()
                    .filter(|(_, found)| matches!(found, Found::Here(_)))
                    .map(|(path, _)| path)
                    .collect();
                let asked = sources.len();
                sources.retain(|source| here.contains(source));
                let skipped = asked - sources.len();
                state.drawer.apply(look, &[]);
                if skipped > 0 {
                    state.push_toast(
                        ToastLevel::Warning,
                        i18n::plural("drawer.skipped", skipped as u64),
                    );
                }
                if !sources.is_empty() {
                    start_op(state, sources, target, kind);
                }
            }
        },
    }
    start_next(state);
    // The drawer shrinks or closes here without an input event. An animated commit
    // during a drag would disturb the drop, so that one lands at once.
    if state.drawer.len() != before && tx.active_app_drag().is_none() {
        tx.animated();
    }
    true
}

fn start_op(state: &mut AppState, sources: Vec<PathBuf>, target: PathBuf, kind: OpKind) {
    let id = state.run_op(FsOpRequest {
        sources: sources.clone(),
        destination: Destination::IntoDir(target),
        kind,
        options: Default::default(),
    });
    if let Some(id) = id
        && kind == OpKind::Move
    {
        state.drawer.moves.insert(id, sources);
    }
}

#[cfg(test)]
#[path = "drawer_tests.rs"]
mod tests;
