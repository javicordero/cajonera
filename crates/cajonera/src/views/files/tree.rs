//! Folders opened in place in the Details view: their contents follow them as indented rows.
//!
//! The pane's own listing never holds these rows. They only join the visible ones, so sorting,
//! streaming and refreshing the folder work as if the tree did not exist.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use cajonera_core::FileEntry;
use rune::{El, Key, KeyEvent, Mods, Tx, row};

use super::{FilesHost, FilesState, row_key};
use crate::theme::Palette;
use crate::views::{Ink, glyph, icons};

/// Width of the slot of the arrow, and what each level moves to the right.
pub(crate) const ARROW: f32 = 16.0;
/// Ids of the pane's listing are dense from 0. Nested rows count from here.
const NESTED_IDS: u32 = 1 << 31;

/// A folder open in place.
#[derive(Default)]
pub(crate) struct OpenFolder {
    /// Sorted contents, empty until they are read.
    pub entries: Vec<FileEntry>,
    pub load: crate::tree::Load,
}

/// The open folders of one pane.
#[derive(Default)]
pub(super) struct Tree {
    pub open: HashMap<PathBuf, OpenFolder>,
    /// The visible rows come from [`Self::rows`] and not from the listing alone.
    pub shown: bool,
    /// Every row, kept apart only while a drag or a throw hides some of them.
    pub full: Vec<FileEntry>,
}

impl Tree {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Forgets the rows but not which folders are open.
    pub fn suspend(&mut self) {
        self.shown = false;
        self.full = Vec::new();
        for folder in self.open.values_mut() {
            *folder = OpenFolder::default();
        }
    }

    /// Closes `dir` and everything below it.
    pub fn close(&mut self, dir: &Path) {
        self.open.retain(|path, _| !path.starts_with(dir));
    }

    /// The listing with the contents of each open folder below it.
    pub fn rows(&self, listing: &[FileEntry]) -> Vec<FileEntry> {
        let nested: usize = self.open.values().map(|folder| folder.entries.len()).sum();
        let mut rows = Vec::with_capacity(listing.len() + nested);
        let mut next = NESTED_IDS;
        for entry in listing {
            rows.push(entry.clone());
            self.push_contents(entry, &mut rows, &mut next);
        }
        rows
    }

    fn push_contents(&self, parent: &FileEntry, rows: &mut Vec<FileEntry>, next: &mut u32) {
        if !parent.kind.is_dir() {
            return;
        }
        let Some(folder) = self.open.get(&parent.path()) else {
            return;
        };
        for entry in &folder.entries {
            let mut entry = entry.clone();
            entry.id = *next;
            *next = next.wrapping_add(1).max(NESTED_IDS);
            rows.push(entry);
            let entry = rows.last().expect("just pushed").clone();
            self.push_contents(&entry, rows, next);
        }
    }
}

/// `rows` without the `hidden` entries nor what is inside them.
pub(super) fn without(rows: &[FileEntry], hidden: &HashSet<PathBuf>) -> Vec<FileEntry> {
    let mut inside: Option<PathBuf> = None;
    rows.iter()
        .filter(|entry| {
            let path = entry.path();
            if inside.as_ref().is_some_and(|dir| path.starts_with(dir)) {
                return false;
            }
            let hide = hidden.contains(&path);
            inside = (hide && entry.kind.is_dir()).then_some(path);
            !hide
        })
        .cloned()
        .collect()
}

/// How many open folders `path` is inside of, in a pane that shows `root`.
pub(super) fn level(root: Option<&Path>, path: &Path) -> usize {
    root.and_then(|root| path.strip_prefix(root).ok())
        .map_or(0, |inner| inner.components().count().saturating_sub(1))
}

/// The arrow of a folder, pointing down while it is open. `None` leaves its place empty.
pub(crate) fn arrow<S: 'static>(
    path: &Path,
    open: Option<bool>,
    key: String,
    p: &Palette,
    toggle: impl Fn(&mut S, &Path, &mut Tx) + 'static,
) -> El {
    let slot = row().w(ARROW).h_full().center();
    let Some(open) = open else {
        return slot;
    };
    let (icon, label) = if open {
        (&icons::CHEVRON_DOWN, "view.folder.collapse")
    } else {
        (&icons::CHEVRON_RIGHT, "view.folder.expand")
    };
    let path = path.to_path_buf();
    slot.key(key)
        .radius(crate::theme::RADIUS_SM)
        .role("button")
        .label(crate::i18n::t(label))
        .hover_fill(p.surface_active.ink())
        .on_press(move |s: &mut S, tx: &mut Tx| toggle(s, &path, tx))
        // Two quick clicks open and close the folder. They must not enter it, as on the row.
        .on_double_press(|_: &mut S, _: &mut Tx| {})
        .child(glyph(icon, 10.0, p.text_muted.ink()))
}

/// Right opens the folder under the cursor, then goes in. Left closes it, or goes to the
/// folder that holds the entry.
pub(super) fn arrow_key<S: FilesHost>(s: &mut S, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods != Mods::NONE || !matches!(ev.key, Key::Left | Key::Right) || !s.can_open_in_place()
    {
        return false;
    }
    let (files, entries) = s.split_mut();
    let Some(index) = files.selection.cursor_index(entries) else {
        return false;
    };
    let (path, is_dir) = (entries[index].path(), entries[index].kind.is_dir());
    let open = is_dir && s.is_open_in_place(&path);
    let target = match ev.key {
        Key::Right if open => s
            .entries()
            .get(index + 1)
            .map(FileEntry::path)
            .filter(|next| next.parent() == Some(path.as_path())),
        Key::Left if !open => path
            .parent()
            .filter(|_| s.open_in_place_level(&path) > 0)
            .map(Path::to_path_buf),
        _ if is_dir => {
            s.toggle_in_place(&path, tx);
            return true;
        }
        _ => None,
    };
    let Some(target) = target else {
        return open;
    };
    select(s.files_mut(), &target, tx);
    true
}

fn select(files: &mut FilesState, path: &Path, tx: &mut Tx) {
    files.selection.select_only(path);
    tx.scroll_into_view_in("files/details", row_key(path));
}
