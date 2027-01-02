//! Columns view: the folders above the current one, the current folder, and the contents or
//! details of what is selected in it, side by side.
//!
//! The current folder is the pane's own listing drawn by [`super::list`], so selection, keyboard,
//! drag and menus are the ones of the List view. The columns around it are read-only listings
//! filled off the UI thread by [`crate::columns`]; pressing one of their entries makes its folder
//! the current one.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use cajonera_core::{FileEntry, ViewMode};
use rune::{
    El, GrowthSpec, Key, KeyEvent, PointerEvent, ScrollSpec, SurfaceFit, Tx, col, el, row, text,
};
use rune_kit::ScrollBar as _;

use super::{
    FilesHost, FilesState, RowFlags, Thumbnail, entry_icon, name_color, row_key, style_list_row, tr,
};
use crate::theme::{Palette, TYPE_BODY, TYPE_BODY_MEDIUM, TYPE_MONO, TYPE_SMALL};

/// Width of every column but the last, which takes the rest of the pane.
pub const COLUMN_W: f32 = 232.0;
/// Height of the picture or icon over a file's details.
const ART_H: f32 = 180.0;
/// Icon drawn there for a file without a picture.
const ART_ICON: f32 = 72.0;
/// A second press this soon, and this close, is a double click even if the columns moved.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
const DOUBLE_CLICK_SLOP: f32 = 4.0;

/// What a side column shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SideListing {
    /// Not read yet. `true` once that has taken long enough to say so.
    Loading(bool),
    Ready,
    Failed(String),
}

/// One folder listed beside the current one.
pub struct SideColumn {
    pub dir: PathBuf,
    pub entries: Rc<Vec<FileEntry>>,
    pub listing: SideListing,
    /// Bumped with every new listing, for the virtual rows.
    pub version: u64,
    /// The entry leading to the current folder still has to be scrolled into view.
    pub reveal: bool,
    pub load: crate::columns::Load,
}

impl SideColumn {
    pub fn new(dir: PathBuf, due: Instant) -> Self {
        Self {
            dir,
            entries: Rc::default(),
            listing: SideListing::Loading(false),
            version: 0,
            reveal: true,
            load: crate::columns::Load::new(due),
        }
    }

    pub fn set_entries(&mut self, entries: Vec<FileEntry>) {
        self.reveal |= self.listing != SideListing::Ready;
        self.entries = Rc::new(entries);
        self.listing = SideListing::Ready;
        self.version += 1;
    }
}

/// An entry that was just selected from another column, while its folder is being listed.
pub struct Follow {
    pub path: PathBuf,
    pub is_dir: bool,
    /// Where to open the context menu once the entry is listed.
    pub menu: Option<(f32, f32)>,
    /// Row version last scrolled to: the listing is sorted after it completes.
    pub shown: Option<Option<u64>>,
    /// Set when the listing completes; later changes no longer move the view.
    pub until: Option<Instant>,
}

struct SidePress {
    path: PathBuf,
    is_dir: bool,
    at: Instant,
    point: (f32, f32),
}

/// State of the Columns view of one pane.
#[derive(Default)]
pub struct ColumnsState {
    location: Option<PathBuf>,
    width: f32,
    /// Index of the first folder shown among the ones above, and the slots it was chosen for.
    /// It stays put while the columns fit, so they don't slide under the pointer.
    first: Option<(usize, usize)>,
    pub side: Vec<SideColumn>,
    pub follow: Option<Follow>,
    press: Option<SidePress>,
}

impl ColumnsState {
    /// The pane moved to `to`. `listing` is what it showed, kept for the column it becomes.
    pub fn navigate(&mut self, to: &Path, listing: Option<Vec<FileEntry>>) {
        self.follow = None;
        for column in &mut self.side {
            column.reveal = true;
        }
        let from = self.location.replace(to.to_path_buf());
        let Some(from) = from.filter(|from| to.starts_with(from) || from.starts_with(to)) else {
            self.first = None;
            return;
        };
        if from != to
            && let Some(entries) = listing.filter(|entries| !entries.is_empty())
        {
            self.side.retain(|column| column.dir != from);
            let mut column = SideColumn::new(from, Instant::now());
            column.set_entries(entries);
            self.side.push(column);
        }
    }

    /// Forgets every listing: the pane is hidden or shows another view.
    pub fn clear(&mut self) {
        self.side.clear();
        self.follow = None;
        self.press = None;
        self.first = None;
    }

    fn set_width(&mut self, width: f32) {
        self.width = if width.is_finite() {
            width.max(0.0)
        } else {
            0.0
        };
    }

    /// Columns that fit, the last one included.
    fn slots(&self) -> usize {
        if self.width <= 0.0 {
            return 3;
        }
        ((self.width / COLUMN_W).floor() as usize).max(1)
    }

    /// Folders above the current one, outermost first.
    fn trail(&self) -> Vec<&Path> {
        let mut trail: Vec<&Path> = self
            .location
            .iter()
            .flat_map(|path| path.ancestors().skip(1))
            .filter(|path| !path.as_os_str().is_empty())
            .collect();
        trail.reverse();
        trail
    }

    fn start(&self, depth: usize) -> usize {
        let slots = self.slots();
        // The current folder and the preview take two; whatever is left goes to the
        // folders above, and the parent never leaves while there is room for one.
        let room = slots.saturating_sub(2);
        let low = depth.saturating_sub(room);
        let high = if room > 0 {
            depth.saturating_sub(1)
        } else {
            depth
        };
        match self.first {
            Some((first, at)) if at == slots => first.clamp(low, high),
            _ => low,
        }
    }

    /// Fixes the first column for the folder and width now shown.
    pub fn settle(&mut self) {
        self.first = Some((self.start(self.trail().len()), self.slots()));
    }

    /// The folders above that are shown, each with the entry that leads to the current one.
    pub fn shown(&self) -> Vec<(PathBuf, PathBuf)> {
        let trail = self.trail();
        let start = self.start(trail.len());
        let next = trail
            .iter()
            .copied()
            .skip(1)
            .chain(self.location.as_deref());
        trail
            .iter()
            .zip(next)
            .skip(start)
            .map(|(dir, next)| (dir.to_path_buf(), next.to_path_buf()))
            .collect()
    }

    pub fn has_preview(&self) -> bool {
        self.slots() > 1
    }

    /// Width left for the last column, or `None` when there is no room for it.
    pub fn preview_width(&self) -> Option<f32> {
        let fixed = (self.shown().len() + 1) as f32 * COLUMN_W;
        self.has_preview().then(|| (self.width - fixed).max(0.0))
    }

    pub fn column(&self, dir: &Path) -> Option<&SideColumn> {
        self.side.iter().find(|column| column.dir == dir)
    }

    pub fn note_press(&mut self, path: &Path, is_dir: bool, point: Option<PointerEvent>) {
        self.press = point.map(|point| SidePress {
            path: path.to_path_buf(),
            is_dir,
            at: Instant::now(),
            point: (point.window_x, point.window_y),
        });
    }

    /// Counts the last press from now, so a test that waits for a listing between two
    /// clicks does not depend on how busy the machine is.
    #[cfg(test)]
    pub fn renew_press(&mut self) {
        self.press.as_mut().expect("a side entry was pressed").at = Instant::now();
    }

    /// The entry of a side column this press double-clicks. The first press may have moved
    /// the columns, so whatever is under the pointer now is not what was clicked.
    pub fn second_press(&mut self, point: Option<PointerEvent>) -> Option<(PathBuf, bool)> {
        let press = self.press.take()?;
        let point = point?;
        let near = (point.window_x - press.point.0).abs() <= DOUBLE_CLICK_SLOP
            && (point.window_y - press.point.1).abs() <= DOUBLE_CLICK_SLOP;
        (near && press.at.elapsed() <= DOUBLE_CLICK).then_some((press.path, press.is_dir))
    }
}

/// The folder whose contents go in the last column: the only thing selected.
pub fn selected_dir(files: &FilesState, entries: &[FileEntry]) -> Option<PathBuf> {
    match single(files, entries) {
        Some(entry) => entry.kind.is_dir().then(|| entry.path()),
        // Its folder is still being listed.
        None => files
            .columns
            .follow
            .as_ref()
            .filter(|follow| follow.is_dir && files.selection.is_selected(&follow.path))
            .map(|follow| follow.path.clone()),
    }
}

fn single<'a>(files: &FilesState, entries: &'a [FileEntry]) -> Option<&'a FileEntry> {
    entries.get(files.selection.summary(entries).single?)
}

/// Key of the column listing `dir`, which is the scope its rows are scrolled in.
pub fn column_key(pane: u32, dir: &Path) -> String {
    format!("columns/{pane}/{}", row_key(dir))
}

/// Whether two entries of one folder are the same: a typed path may differ in case on Windows.
pub fn same_entry(a: &Path, b: &Path) -> bool {
    a == b
        || (cfg!(windows)
            && a.file_name()
                .zip(b.file_name())
                .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b)))
}

/// Renders the Columns view of the host's active pane.
pub fn view<S: FilesHost>(s: &S) -> El {
    render(s, s.files(), s.entries(), s.pane_id(), super::list::view(s)).on_key(
        |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            let mods = ev.mods;
            if mods.shift || mods.ctrl || mods.cmd || mods.alt {
                return false;
            }
            match ev.key {
                Key::Left => s.leave_folder(tx),
                Key::Right => s.enter_selected(tx),
                _ => return false,
            }
            true
        },
    )
}

/// The columns of `pane` around `current`, the listing of its folder.
pub(crate) fn render<S: FilesHost>(
    s: &S,
    files: &FilesState,
    entries: &[FileEntry],
    pane: u32,
    current: El,
) -> El {
    let p = s.palette();
    let state = &files.columns;
    let mut root = row()
        .key(format!("files/columns/{pane}"))
        .w_full()
        .h_full()
        .min_h(0.0)
        .on_layout_tx(move |s: &mut S, rect: [f32; 4], tx: &mut Tx| {
            if s.pane_id() == pane {
                s.note_cascade_viewport(rect);
            }
            if let Some(files) = s.pane_files_mut(pane) {
                files.columns.set_width(rect[2]);
            }
            tx.request_poll();
        });
    for (dir, next) in state.shown() {
        root = root.child(side_column(s, files, pane, &dir, Some(&next)).w(COLUMN_W));
    }
    let mut middle = col()
        .key(format!("files/columns/{pane}/current"))
        .h_full()
        .min_h(0.0)
        .child(current);
    if !state.has_preview() {
        return root.child(middle.grow(1.0).min_w(0.0));
    }
    middle = middle
        .w(COLUMN_W)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border_subtle.to_rune());
    root = root.child(middle);
    let last = match selected_dir(files, entries) {
        Some(dir) => side_column(s, files, pane, &dir, None),
        None => details(s, files, entries, pane),
    };
    root.child(last.grow(1.0).min_w(0.0))
}

fn side_column<S: FilesHost>(
    s: &S,
    files: &FilesState,
    pane: u32,
    dir: &Path,
    next: Option<&Path>,
) -> El {
    let p = s.palette();
    let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy();
    let key = column_key(pane, dir);
    let mut root = col()
        .key(key.clone())
        .h_full()
        .min_h(0.0)
        .role("list")
        .label(name.into_owned())
        .on_background_press(move |s: &mut S, tx: &mut Tx| press_empty(s, pane, tx));
    if next.is_some() {
        root = root.border_sides([0.0, 1.0, 0.0, 0.0], p.border_subtle.to_rune());
    }
    if files.drag.hovered.as_deref() == Some(dir) {
        root = root.fill(p.accent_muted.to_rune());
    }
    // Anywhere outside a folder row drops into the folder this column lists.
    root = super::attach_dir_drop::<S>(root, dir, key.clone(), None, false);

    let Some(column) = files.columns.column(dir) else {
        return root;
    };
    match &column.listing {
        SideListing::Loading(false) => return root.busy(true),
        SideListing::Loading(true) => {
            return root.child(note(tr("common.loading", "Loading."), &p));
        }
        SideListing::Failed(reason) => return root.child(note(reason.clone(), &p)),
        SideListing::Ready if column.entries.is_empty() => {
            return root.child(note(tr("view.empty", "This folder is empty"), &p));
        }
        SideListing::Ready => {}
    }

    let row_h = files.density.list_row();
    let next = next.map(Path::to_path_buf);
    let keys = Rc::clone(&column.entries);
    let rows = Rc::clone(&column.entries);
    root.child(
        col()
            .key(format!("{key}/viewport"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(
                col()
                    .key(format!("{key}/rows"))
                    .w_full()
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        column.entries.len(),
                        row_h,
                        move |_: &S, i| {
                            keys.get(i)
                                .map(|entry| super::row_key_entry(entry).into_owned())
                                .unwrap_or_default()
                                .into()
                        },
                        move |s: &S, i| match rows.get(i) {
                            Some(entry) => {
                                let open = next
                                    .as_deref()
                                    .is_some_and(|next| same_entry(next, &entry.path()));
                                side_row(s, pane, entry, open, row_h)
                            }
                            None => row().h(row_h),
                        },
                    )
                    .virtual_rows_version(column.version),
            )
            .scroll_bar_styled(p.scroll_bar_style()),
    )
}

fn side_row<S: FilesHost>(s: &S, pane: u32, entry: &FileEntry, open: bool, row_h: f32) -> El {
    let p = s.palette();
    let is_dir = entry.kind.is_dir();
    let flags = RowFlags {
        selected: open,
        drag_over: s.files().drag.hovered.as_deref() == Some(entry.path().as_path()),
        symlink: entry.kind == cajonera_core::EntryKind::Symlink,
        hidden: entry.hidden,
        ..RowFlags::default()
    };
    let press_path = entry.path();
    let menu_path = entry.path();
    let mut line = row()
        .key(format!("columns/{pane}/row/{}", entry.path().display()))
        .role("listitem")
        .label(entry.display_name().into_owned())
        .a11y_selected(open)
        .w_full()
        .h(row_h)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .child(entry_icon(s, entry, super::ROW_ICON).a11y_hidden())
        .child(
            text(entry.display_name())
                .font(TYPE_BODY.rune())
                .color(name_color(&p, flags))
                .grow(1.0)
                .shrink()
                .truncate(),
        );
    if flags.symlink {
        line = line.child(super::symlink_badge(&p).a11y_hidden());
    }
    if is_dir {
        line = line.child(chevron(&p));
    }
    line = style_list_row(line, &p, flags)
        .on_press(move |s: &mut S, tx: &mut Tx| {
            if !press_twice(s, pane, tx) {
                s.reveal_entry(pane, &press_path, is_dir, None, tx);
            }
        })
        .on_secondary_press(move |s: &mut S, press: rune::PointerPress, tx: &mut Tx| {
            s.reveal_entry(pane, &menu_path, is_dir, Some((press.x, press.y)), tx);
        });
    line = super::attach_entry_drag::<S>(line, &entry.path());
    if is_dir {
        let tab_path = entry.path();
        line = line.on_middle_press(move |s: &mut S, tx: &mut Tx| {
            s.open_folder_in_new_tab(&tab_path, tx);
        });
        line = super::attach_folder_drop::<S>(
            line,
            &entry.path(),
            super::entry_anchor_key(ViewMode::Columns, &entry.path()),
            None,
        );
    }
    line
}

/// Opens the side entry this press double-clicks, if it does.
pub(super) fn press_twice<S: FilesHost>(s: &mut S, pane: u32, tx: &mut Tx) -> bool {
    if s.single_click() {
        return false;
    }
    let point = tx.press_point();
    let Some((path, is_dir)) = s
        .pane_files_mut(pane)
        .and_then(|files| files.columns.second_press(point))
    else {
        return false;
    };
    s.open_entry(&path, is_dir, tx);
    true
}

/// A press outside any entry takes the keyboard, or ends a double click whose entry has moved.
fn press_empty<S: FilesHost>(s: &mut S, pane: u32, tx: &mut Tx) {
    if !press_twice(s, pane, tx) {
        s.focus_pane(pane, tx);
        s.background_press(pane, tx);
    }
}

/// Mark of a folder row: its contents open in the next column.
pub(crate) fn chevron(p: &Palette) -> El {
    crate::views::glyph(
        &crate::views::icons::CHEVRON_RIGHT,
        10.0,
        p.text_muted.to_rune(),
    )
    .a11y_hidden()
}

fn note(message: String, p: &Palette) -> El {
    text(message)
        .font(TYPE_SMALL.rune())
        .color(p.text_muted.to_rune())
        .padding(12.0)
        .role("status")
}

/// Details of the selected file: its picture, name, type, size, date and first lines of text.
fn details<S: FilesHost>(s: &S, files: &FilesState, entries: &[FileEntry], pane: u32) -> El {
    let p = s.palette();
    let panel = col()
        .key(format!("files/columns/{pane}/details"))
        .h_full()
        .min_h(0.0)
        .padding(16.0)
        .gap(12.0)
        .role("group")
        .label(tr("preview.title", "Preview"))
        .on_background_press(move |s: &mut S, tx: &mut Tx| press_empty(s, pane, tx));
    let Some(entry) = single(files, entries) else {
        let label = match files.selection.summary(entries).count {
            0 => return panel,
            n => crate::i18n::plural("preview.multiple", n),
        };
        return panel.child(
            text(label)
                .font(TYPE_BODY.rune())
                .color(p.text_muted.to_rune()),
        );
    };
    let art = match files.thumbnail(entry) {
        Some(Thumbnail(pixels)) => el().w_full().h_full().pixels_fit(&pixels, SurfaceFit::Fit),
        None => entry_icon(s, entry, ART_ICON),
    };
    let mut panel = panel
        .child(
            col()
                .key(format!("files/columns/{pane}/art"))
                .w_full()
                .h(ART_H)
                .center()
                .a11y_hidden()
                .child(art),
        )
        .child(
            text(entry.display_name())
                .font(TYPE_BODY_MEDIUM.rune())
                .color(p.text_primary.to_rune())
                .max_lines(3),
        );
    let rows = [
        ("dialog.properties.type", "Type", super::type_label(entry)),
        (
            "dialog.properties.size",
            "Size",
            super::format_size(entry.size),
        ),
        (
            "dialog.properties.modified",
            "Modified",
            super::format_modified(entry.modified),
        ),
    ];
    for (key, fallback, value) in rows {
        panel = panel.child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(tr(key, fallback))
                        .font(TYPE_SMALL.rune())
                        .color(p.text_muted.to_rune())
                        .w(84.0),
                )
                .child(
                    text(value)
                        .font(TYPE_SMALL.rune())
                        .color(p.text_primary.to_rune())
                        .shrink()
                        .truncate(),
                ),
        );
    }
    if let Some(content) = s.preview_text(entry) {
        panel = panel.child(
            text(content)
                .key(format!("files/columns/{pane}/text"))
                .font(TYPE_MONO.rune().mono())
                .color(p.text_secondary.to_rune())
                .wrap()
                .w_full()
                .min_h(0.0)
                .grow(1.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .scroll_bar_styled(p.scroll_bar_style()),
        );
    }
    panel
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(parts: &[&str]) -> PathBuf {
        let root = if cfg!(windows) { "C:\\" } else { "/" };
        let mut path = PathBuf::from(root);
        path.extend(parts);
        path
    }

    fn dirs(state: &ColumnsState) -> Vec<PathBuf> {
        state.shown().into_iter().map(|(dir, _)| dir).collect()
    }

    fn state(slots: usize, location: PathBuf) -> ColumnsState {
        let mut state = ColumnsState::default();
        state.set_width(slots as f32 * COLUMN_W + 10.0);
        state.navigate(&location, None);
        state.settle();
        state
    }

    #[test]
    fn the_folders_above_fill_the_room_left_by_the_current_one_and_the_preview() {
        let location = at(&["a", "b", "c"]);
        assert_eq!(
            dirs(&state(4, location.clone())),
            [at(&["a"]), at(&["a", "b"])]
        );
        assert_eq!(
            state(3, location.clone()).shown(),
            [(at(&["a", "b"]), location.clone())]
        );
        assert!(dirs(&state(2, location.clone())).is_empty());
        let one = state(1, location);
        assert!(dirs(&one).is_empty());
        assert_eq!(one.preview_width(), None);
        assert!(dirs(&state(5, at(&[]))).is_empty(), "nothing above a root");
    }

    #[test]
    fn columns_stay_put_while_they_fit() {
        let mut columns = state(5, at(&["a", "b", "c", "d"]));
        let first = at(&["a"]);
        assert_eq!(dirs(&columns)[0], first);
        for up in [at(&["a", "b", "c"]), at(&["a", "b"])] {
            columns.navigate(&up, None);
            columns.settle();
            assert_eq!(dirs(&columns)[0], first, "going up only drops columns");
        }
        // The parent stays visible, so the next step up has to move them.
        columns.navigate(&first, None);
        columns.settle();
        assert_eq!(dirs(&columns), [at(&[])]);
        // An unrelated folder starts over.
        columns.navigate(&at(&["x", "y", "z", "w", "v"]), None);
        columns.settle();
        assert_eq!(dirs(&columns).len(), 3);
    }

    #[test]
    fn the_listing_left_behind_becomes_a_column() {
        let entry = FileEntry {
            id: 0,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(&(at(&["a", "b"]))))
                .0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(&(at(&["a", "b"])))).1,
            kind: cajonera_core::EntryKind::Dir,
            hidden: false,
            readonly: false,
            size: None,
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: cajonera_core::MetaState::Ready,
            extra: None,
        };
        let mut columns = state(3, at(&["a"]));
        columns.navigate(&at(&["a", "b"]), Some(vec![entry.clone()]));
        assert_eq!(columns.column(&at(&["a"])).unwrap().entries.len(), 1);
        columns.navigate(&at(&["x"]), Some(vec![entry]));
        assert!(
            columns.column(&at(&["a", "b"])).is_none(),
            "unrelated folder"
        );
    }
}
