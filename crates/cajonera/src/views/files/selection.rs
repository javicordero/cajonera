//! Path-keyed selection shared by the details, list and icon views.
//!
//! Selection is a set of paths, never indices, so a watcher refresh that reorders or
//! replaces entries keeps it: [`SelectionModel::retain_entries`] drops only paths that
//! disappeared. The keyboard cursor is separate from the selection (focus may sit on an
//! unselected row), and the anchor is the last item focused without Shift, which is what
//! Shift+click and Shift+arrows extend from.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cajonera_core::FileEntry;
use rune::{Key, KeyEvent, Mods};

use crate::views::shell::base_letters;

/// What the shared keyboard handler did with one key event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NavOutcome {
    /// The key is not a file-view navigation key.
    Ignored,
    /// The cursor or selection changed (the view should reveal the cursor).
    Handled,
    /// Enter: open the entry at this index.
    Open(usize),
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Summary {
    pub count: u64,
    /// Selected folders (and folder links) among `count`.
    pub dirs: u64,
    pub size: u64,
    pub single: Option<usize>,
}

/// Multi-selection plus keyboard focus for one pane.
#[derive(Clone, Debug, Default)]
pub struct SelectionModel {
    summary: std::cell::Cell<Option<Summary>>,
    selected: BTreeSet<PathBuf>,
    cut: BTreeSet<PathBuf>,
    anchor: Option<PathBuf>,
    cursor: Option<PathBuf>,
    /// Last known row of the cursor, to find it again without a full scan.
    cursor_hint: usize,
    type_ahead: Option<(Instant, String)>,
}

impl SelectionModel {
    pub fn invalidate(&self) {
        self.summary.set(None);
    }

    pub fn summary(&self, entries: &[FileEntry]) -> Summary {
        if let Some(summary) = self.summary.get() {
            return summary;
        }
        let mut summary = Summary::default();
        if !self.selected.is_empty() {
            for (i, e) in entries.iter().enumerate() {
                if self.is_selected(&e.path()) {
                    summary.count += 1;
                    if e.kind.is_dir() {
                        summary.dirs += 1;
                    } else {
                        summary.size = summary.size.saturating_add(e.size.unwrap_or_default());
                    }
                    summary.single = (summary.count == 1).then_some(i);
                    if summary.count as usize == self.selected.len() {
                        break;
                    }
                }
            }
        }
        self.summary.set(Some(summary));
        summary
    }

    /// An empty selection.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether `path` is selected.
    pub fn is_selected(&self, path: &Path) -> bool {
        self.selected.contains(path)
    }

    /// Whether `path` is the only selected entry.
    pub fn is_sole_selection(&self, path: &Path) -> bool {
        self.selected.len() == 1 && self.selected.contains(path)
    }

    /// Whether `path` is marked as cut (rows render at 55% opacity).
    pub fn is_cut(&self, path: &Path) -> bool {
        self.cut.contains(path)
    }

    /// Number of selected paths.
    #[cfg(test)]
    pub fn selected_len(&self) -> usize {
        self.selected.len()
    }

    /// The selected paths, in path order.
    pub fn selected(&self) -> impl Iterator<Item = &Path> {
        self.selected.iter().map(PathBuf::as_path)
    }

    /// The selected paths in listing order (for operations and the status bar).
    ///
    /// With a folder open in place, it and its contents can be selected together. The folder
    /// already takes them along: an operation that got both would act on them twice.
    pub fn selected_in_order(&self, entries: &[FileEntry]) -> Vec<PathBuf> {
        let nested = self.nested();
        entries
            .iter()
            .filter_map(|e| {
                let p = e.path();
                (self.selected.contains(&p) && !nested.contains(p.as_path())).then_some(p)
            })
            .collect()
    }

    /// Selected paths inside another selected one. Paths sort by component, so they come
    /// right after it.
    fn nested(&self) -> BTreeSet<&Path> {
        let mut outer: Option<&Path> = None;
        let mut nested = BTreeSet::new();
        for path in self.selected() {
            if outer.is_some_and(|outer| path.starts_with(outer)) {
                nested.insert(path);
            } else {
                outer = Some(path);
            }
        }
        nested
    }

    /// Sum of the sizes of the selected regular files (folders contribute zero).
    #[cfg(test)]
    pub fn selected_size(&self, entries: &[FileEntry]) -> u64 {
        entries
            .iter()
            .filter(|e| self.selected.contains(&e.path()))
            .filter_map(|e| (!e.kind.is_dir()).then_some(e.size).flatten())
            .sum()
    }

    /// The anchor, if any.
    #[cfg(test)]
    pub fn anchor(&self) -> Option<&Path> {
        self.anchor.as_deref()
    }

    /// The keyboard cursor, if any.
    pub fn cursor(&self) -> Option<&Path> {
        self.cursor.as_deref()
    }

    /// Row index of the cursor in `entries`.
    pub fn cursor_index(&mut self, entries: &[FileEntry]) -> Option<usize> {
        let path = self.cursor.clone()?;
        let index = Self::find(&path, entries, self.cursor_hint)?;
        self.cursor_hint = index;
        Some(index)
    }

    fn find(path: &Path, entries: &[FileEntry], hint: usize) -> Option<usize> {
        if entries.get(hint).is_some_and(|e| e.path() == path) {
            return Some(hint);
        }
        entries.iter().position(|e| e.path() == path)
    }

    /// Row a shift range extends from: the anchor, else the cursor, else the first row.
    ///
    /// The fallbacks keep Shift+click meaningful after a filter hid the anchor or after a
    /// fresh listing where nothing was focused yet.
    fn range_origin(&self, entries: &[FileEntry]) -> usize {
        self.anchor
            .as_deref()
            .or(self.cursor.as_deref())
            .and_then(|path| entries.iter().position(|e| e.path() == path))
            .unwrap_or(0)
    }

    /// Selects `path` alone and puts the cursor and anchor on it.
    pub fn select_only(&mut self, path: &Path) {
        self.invalidate();
        self.selected.clear();
        self.selected.insert(path.to_path_buf());
        self.cursor = Some(path.to_path_buf());
        self.anchor = Some(path.to_path_buf());
    }

    /// Adds or removes `path`, and focuses it.
    pub fn toggle(&mut self, path: &Path) {
        self.invalidate();
        if !self.selected.remove(path) {
            self.selected.insert(path.to_path_buf());
        }
        self.cursor = Some(path.to_path_buf());
        self.anchor = Some(path.to_path_buf());
    }

    /// Replaces (or adds to) the selection with `paths`, keeping the cursor.
    pub fn set_paths(&mut self, paths: impl IntoIterator<Item = PathBuf>, additive: bool) {
        self.invalidate();
        if !additive {
            self.selected.clear();
        }
        for path in paths {
            self.selected.insert(path);
        }
    }

    /// A pointer click on `path` with the given modifiers (design §7.1).
    pub fn click(&mut self, path: &Path, mods: Mods, entries: &[FileEntry]) {
        self.type_ahead = None;
        self.invalidate();
        let primary = mods.cmd || mods.ctrl;
        if mods.shift {
            let anchor = self.range_origin(entries);
            let Some(target) = entries.iter().position(|e| e.path() == path) else {
                return;
            };
            let (first, last) = (anchor.min(target), anchor.max(target));
            if !primary {
                self.selected.clear();
            }
            for entry in &entries[first..=last] {
                self.selected.insert(entry.path());
            }
            self.cursor = Some(path.to_path_buf());
            self.cursor_hint = target;
        } else if primary {
            self.toggle(path);
        } else {
            self.select_only(path);
        }
        if let Some(index) = entries.iter().position(|e| e.path() == path) {
            self.cursor_hint = index;
        }
    }

    /// Selects every entry.
    pub fn select_all(&mut self, entries: &[FileEntry]) {
        self.invalidate();
        for entry in entries {
            self.selected.insert(entry.path());
        }
        if self.cursor.is_none() {
            self.cursor = entries.first().map(|e| e.path());
            self.anchor = self.cursor.clone();
        }
    }

    /// Clears the selection but keeps the keyboard cursor.
    pub fn none(&mut self) {
        self.invalidate();
        self.selected.clear();
    }

    /// Clears the selection, cut marks, anchor and cursor.
    ///
    /// Call it when the pane navigates to another directory: paths from the old listing
    /// must never leak into the new one.
    pub fn clear(&mut self) {
        self.invalidate();
        self.selected.clear();
        self.cut.clear();
        self.anchor = None;
        self.cursor = None;
        self.cursor_hint = 0;
        self.type_ahead = None;
    }

    /// Toggles the cursor's row.
    pub fn toggle_cursor(&mut self, entries: &[FileEntry]) {
        if let Some(path) = self.cursor.clone() {
            self.toggle(&path);
        } else if let Some(first) = entries.first() {
            self.toggle(&first.path());
        }
    }

    /// Marks `paths` as cut (replacing any previous cut set).
    pub fn mark_cut(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.cut.clear();
        self.cut.extend(paths);
    }

    /// Clears the cut marks after a paste or a cancelled cut.
    pub fn clear_cut(&mut self) {
        self.cut.clear();
    }

    /// Drops selected, cut, cursor and anchor paths that no longer exist.
    ///
    /// When the cursor disappears it moves to the nearest surviving row (the old row
    /// index clamped into the new listing), as features.md §3 requires.
    pub fn retain_entries(&mut self, entries: &[FileEntry]) {
        self.invalidate();
        if self.selected.is_empty()
            && self.cut.is_empty()
            && self.cursor.is_none()
            && self.anchor.is_none()
        {
            return;
        }
        let alive: std::collections::HashSet<PathBuf> =
            entries.iter().map(FileEntry::path).collect();
        self.selected.retain(|p| alive.contains(p.as_path()));
        self.cut.retain(|p| alive.contains(p.as_path()));
        if let Some(cursor) = &self.cursor
            && !alive.contains(cursor.as_path())
        {
            let nearest = entries
                .get(self.cursor_hint.min(entries.len().saturating_sub(1)))
                .map(|e| e.path());
            self.cursor = nearest.clone();
            self.anchor = nearest;
        }
        if let Some(anchor) = &self.anchor
            && !alive.contains(anchor.as_path())
        {
            self.anchor = self.cursor.clone();
        }
    }

    /// Keeps selected and cut paths, but moves the cursor and anchor onto visible rows.
    ///
    /// Unlike [`Self::retain_entries`], paths hidden by a filter stay selected: clearing
    /// the filter restores the selection. The cursor never stays on a row the view cannot
    /// show, so the focus ring and keyboard navigation keep working while filtering.
    pub fn retain_visible(&mut self, entries: &[FileEntry]) {
        self.invalidate();
        if entries.is_empty() {
            self.cursor = None;
            self.anchor = None;
            return;
        }
        let visible = |path: &Path| entries.iter().any(|e| e.path() == path);
        if let Some(cursor) = &self.cursor
            && !visible(cursor)
        {
            let nearest = self.cursor_hint.min(entries.len() - 1);
            self.cursor = Some(entries[nearest].path());
            self.cursor_hint = nearest;
        }
        if let Some(anchor) = &self.anchor
            && !visible(anchor)
        {
            self.anchor = self.cursor.clone();
        }
    }

    fn select_prefix(&mut self, entries: &[FileEntry], text: &str, now: Instant) -> NavOutcome {
        // Expire lazily so idle panes need no timers or redraws.
        let mut prefix = self
            .type_ahead
            .take()
            .filter(|(last, _)| now.duration_since(*last) < Duration::from_secs(1))
            .map(|(_, prefix)| prefix)
            .unwrap_or_default();
        let fresh = prefix.is_empty();
        prefix.extend(text.chars().flat_map(char::to_lowercase));
        let at = self.cursor_index(entries);
        let find = |prefix: &str, from: usize| {
            (from..entries.len())
                .chain(0..from)
                .find(|&i| starts_with_typed(&entries[i].display_name(), prefix))
        };
        // A new prefix leaves the selected entry; more letters may keep it.
        let leave = fresh && at.is_some_and(|i| self.is_selected(&entries[i].path()));
        let found = find(&prefix, at.map_or(0, |i| i + usize::from(leave))).or_else(|| {
            // The same letter again goes through its matches, unless a name repeats it too.
            let letter = prefix.chars().next()?;
            if fresh || prefix.chars().any(|c| c != letter) {
                return None;
            }
            find(letter.encode_utf8(&mut [0; 4]), at.map_or(0, |i| i + 1))
        });
        if let Some(index) = found {
            self.move_to(index, entries, false, false);
        }
        self.type_ahead = Some((now, prefix));
        if found.is_some() {
            NavOutcome::Handled
        } else {
            NavOutcome::Ignored
        }
    }

    /// Applies one key event to the selection. `page` is the number of rows in a viewport.
    pub fn handle_key(&mut self, entries: &[FileEntry], ev: &KeyEvent, page: usize) -> NavOutcome {
        if entries.is_empty() {
            return NavOutcome::Ignored;
        }
        if let Key::Text(text) = &ev.key
            && !ev.mods.cmd
            && !ev.mods.ctrl
            && !ev.mods.alt
            && !text.trim().is_empty()
            && !text.chars().any(char::is_control)
        {
            return self.select_prefix(entries, text, Instant::now());
        }
        self.type_ahead = None;
        let len = entries.len();
        let ctrl = ev.mods.cmd || ev.mods.ctrl;
        let shift = ev.mods.shift;
        let at = self.cursor_index(entries);
        let step: isize = match &ev.key {
            Key::Up => -1,
            Key::Down => 1,
            Key::PageUp => -((page.max(1)) as isize),
            Key::PageDown => page.max(1) as isize,
            Key::Home => {
                self.move_to(0, entries, shift, ctrl);
                return NavOutcome::Handled;
            }
            Key::End => {
                self.move_to(len - 1, entries, shift, ctrl);
                return NavOutcome::Handled;
            }
            // Alt+Enter belongs to the shell (Properties).
            Key::Enter if !ev.mods.alt => return NavOutcome::Open(at.unwrap_or(0)),
            Key::Text(t) if t == " " => {
                self.toggle_cursor(entries);
                return NavOutcome::Handled;
            }
            Key::Command(c) if *c == ' ' => {
                self.toggle_cursor(entries);
                return NavOutcome::Handled;
            }
            Key::Command(c) if *c == 'a' && !shift => {
                self.select_all(entries);
                return NavOutcome::Handled;
            }
            Key::Command(c) if *c == 'a' && shift => {
                self.none();
                return NavOutcome::Handled;
            }
            _ => return NavOutcome::Ignored,
        };
        if shift && self.anchor.is_none() {
            self.anchor = at.map(|i| entries[i].path());
        }
        let target = match at {
            Some(at) => (at as isize + step).clamp(0, len as isize - 1) as usize,
            // With no cursor yet, Down/PageDown land on the first row and Up on the last.
            None if step < 0 => len - 1,
            None => 0,
        };
        self.move_to(target, entries, shift, ctrl);
        NavOutcome::Handled
    }

    /// Moves the cursor to row `target`.
    ///
    /// - Shift extends the selection from the anchor (replacing it, as a file manager does).
    /// - Ctrl (without Shift) moves focus without changing the selection.
    /// - Otherwise the row is selected alone.
    pub(super) fn move_to(
        &mut self,
        target: usize,
        entries: &[FileEntry],
        extend: bool,
        keep_selection: bool,
    ) {
        self.invalidate();
        self.type_ahead = None;
        let Some(entry) = entries.get(target) else {
            return;
        };
        let path = entry.path();
        if extend {
            let anchor = self.range_origin(entries);
            let (first, last) = (anchor.min(target), anchor.max(target));
            self.selected.clear();
            for e in &entries[first..=last] {
                self.selected.insert(e.path());
            }
        } else if !keep_selection {
            self.selected.clear();
            self.selected.insert(path.clone());
            self.anchor = Some(path.clone());
        } else {
            self.anchor = Some(path.clone());
        }
        self.cursor = Some(path);
        self.cursor_hint = target;
    }
}

/// Whether `name` starts with `typed`, which is already in lower case.
///
/// A plain letter also finds its accented forms, but an accented one only finds itself:
/// "a" finds "Álbum" and "ñ" does not find "Nota".
fn starts_with_typed(name: &str, typed: &str) -> bool {
    let is_mark = |c: &char| ('\u{300}'..='\u{36f}').contains(c);
    let mut name = name.chars().flat_map(char::to_lowercase).peekable();
    let mut typed = typed.chars().peekable();
    while let Some(want) = typed.next() {
        // macOS may store the accent apart, after its letter.
        if !is_mark(&want) {
            while name.next_if(is_mark).is_some() {}
        }
        let Some(ch) = name.next() else {
            return false;
        };
        if ch == want {
            continue;
        }
        let (first, second) = base_letters(ch);
        if first == want {
            // "ß" and "œ" stand for two letters; the second may not be typed yet.
            if let Some(second) = second
                && typed.next_if_eq(&second).is_none()
                && typed.peek().is_some()
            {
                return false;
            }
            continue;
        }
        if base_letters(want) != (ch, None) || name.next_if(is_mark).is_none() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use cajonera_core::{EntryKind, MetaState};
    use rune::KeyEvent;

    fn entry(i: u32) -> FileEntry {
        FileEntry {
            id: i,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/f{i}"))),
            ))
            .0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/f{i}"))),
            ))
            .1,
            kind: if i.is_multiple_of(2) {
                EntryKind::Dir
            } else {
                EntryKind::File
            },
            hidden: false,
            readonly: false,
            size: Some(u64::from(i) * 10),
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: MetaState::Ready,
            extra: None,
        }
    }

    fn entries(n: u32) -> Vec<FileEntry> {
        (0..n).map(entry).collect()
    }

    fn key(k: Key, mods: Mods) -> KeyEvent {
        KeyEvent { key: k, mods }
    }

    #[test]
    fn type_ahead_refines_in_display_order_and_expires_after_the_last_key() {
        let mut es = entries(3);
        es[0].name = std::ffi::OsStr::new("Árbol").into();
        es[1].name = std::ffi::OsStr::new("Álbum").into();
        es[2].name = std::ffi::OsStr::new("Libro").into();
        let mut sel = SelectionModel::new();
        let start = Instant::now();
        sel.select_prefix(&es, "á", start);
        assert_eq!(sel.cursor_index(&es), Some(0));
        sel.select_prefix(&es, "L", start + Duration::from_millis(900));
        assert_eq!(sel.cursor_index(&es), Some(1));
        sel.select_prefix(&es, "b", start + Duration::from_millis(1700));
        assert_eq!(sel.cursor_index(&es), Some(1));
        assert_eq!(sel.type_ahead.as_ref().unwrap().1, "álb");
        sel.select_prefix(&es, "li", start + Duration::from_millis(2700));
        assert_eq!(sel.cursor_index(&es), Some(2));
        assert_eq!(sel.selected_len(), 1);
        assert_eq!(sel.anchor(), sel.cursor());
    }

    fn named(names: &[&str]) -> Vec<FileEntry> {
        let mut es = entries(names.len() as u32);
        for (e, name) in es.iter_mut().zip(names) {
            e.name = std::ffi::OsStr::new(name).into();
        }
        es
    }

    #[test]
    fn type_ahead_cycles_when_the_same_letter_repeats() {
        let es = named(&["Libro", "Agua", "Boca", "Álbum", "arte"]);
        let mut sel = SelectionModel::new();
        let start = Instant::now();
        // Fast or slow, each press moves on and the last match wraps to the first.
        for gap in [200, 1500] {
            sel.clear();
            for (i, row) in [1, 3, 4, 1].into_iter().enumerate() {
                let now = start + Duration::from_millis(gap * i as u64);
                sel.select_prefix(&es, "a", now);
                assert_eq!(sel.cursor_index(&es), Some(row), "{gap} ms, press {i}");
                assert_eq!(sel.selected_len(), 1);
            }
        }
        // A single match stays selected.
        sel.clear();
        for i in 0..3 {
            sel.select_prefix(&es, "b", start + Duration::from_millis(200 * i));
            assert_eq!(sel.cursor_index(&es), Some(2));
        }
    }

    #[test]
    fn type_ahead_prefers_a_name_that_repeats_the_letter() {
        let es = named(&["10.txt", "11.txt", "12.txt"]);
        let mut sel = SelectionModel::new();
        let start = Instant::now();
        sel.select_prefix(&es, "1", start);
        sel.select_prefix(&es, "1", start + Duration::from_millis(100));
        assert_eq!(sel.cursor_index(&es), Some(1));
        sel.select_prefix(&es, ".", start + Duration::from_millis(200));
        assert_eq!(
            sel.cursor_index(&es),
            Some(1),
            "more letters keep the match"
        );
    }

    #[test]
    fn type_ahead_selects_the_focused_entry_before_leaving_it() {
        let es = named(&["alfa", "arte"]);
        let mut sel = SelectionModel::new();
        sel.move_to(0, &es, false, true);
        assert_eq!(sel.selected_len(), 0);
        sel.select_prefix(&es, "a", Instant::now());
        assert_eq!(sel.cursor_index(&es), Some(0));
        assert_eq!(sel.selected_len(), 1);
    }

    #[test]
    fn typed_letters_find_accented_names() {
        for (name, typed) in [
            ("Álbum", "al"),
            ("Álbum", "ál"),
            ("A\u{301}lbum", "al"),
            ("A\u{301}lbum", "ál"),
            ("A\u{301}lbum", "a\u{301}l"),
            ("Ñandú", "nandu"),
            ("Œuvre", "o"),
            ("Œuvre", "oeu"),
            ("İstanbul", "is"),
        ] {
            assert!(starts_with_typed(name, typed), "{typed} finds {name}");
        }
        for (name, typed) in [
            ("Nota", "ñ"),
            ("Album", "á"),
            ("Œuvre", "ou"),
            ("a", "ab"),
            ("Libro", "a"),
        ] {
            assert!(!starts_with_typed(name, typed), "{typed} skips {name}");
        }
    }

    #[test]
    fn type_ahead_respects_modifiers_and_directory_changes() {
        let es = entries(3);
        let mut sel = SelectionModel::new();
        let typed = |text: &str, mods| key(Key::Text(text.into()), mods);
        for mods in [Mods::CTRL, Mods::CMD, Mods::ALT] {
            assert_eq!(
                sel.handle_key(&es, &typed("f", mods), 2),
                NavOutcome::Ignored
            );
        }
        assert_eq!(sel.cursor(), None);
        sel.handle_key(&es, &typed("F", Mods::SHIFT), 2);
        sel.handle_key(&es, &typed("1", Mods::NONE), 2);
        assert_eq!(sel.cursor_index(&es), Some(1));
        sel.clear();
        sel.handle_key(&es, &typed("f2", Mods::NONE), 2);
        assert_eq!(sel.cursor_index(&es), Some(2));
    }

    #[test]
    fn ctrl_click_toggles_without_clearing() {
        let es = entries(5);
        let mut sel = SelectionModel::new();
        sel.click(&es[0].path(), Mods::NONE, &es);
        sel.click(&es[2].path(), Mods::CTRL, &es);
        assert!(sel.is_selected(&es[0].path()));
        assert!(sel.is_selected(&es[2].path()));
        assert_eq!(sel.selected_len(), 2);
        sel.click(&es[2].path(), Mods::CTRL, &es);
        assert!(!sel.is_selected(&es[2].path()));
        assert_eq!(sel.selected_len(), 1);
        assert_eq!(
            sel.cursor(),
            Some(es[2].path().as_path()),
            "focus stays on the toggled row"
        );
    }

    #[test]
    fn shift_click_ranges_from_the_anchor() {
        let es = entries(6);
        let mut sel = SelectionModel::new();
        sel.click(&es[1].path(), Mods::NONE, &es);
        sel.click(&es[4].path(), Mods::SHIFT, &es);
        let got: Vec<_> = sel.selected().collect();
        assert_eq!(
            got,
            vec![
                es[1].path().as_path(),
                es[2].path().as_path(),
                es[3].path().as_path(),
                es[4].path().as_path()
            ]
        );
        assert_eq!(sel.anchor(), Some(es[1].path().as_path()));
    }

    #[test]
    fn shift_click_without_anchor_starts_at_the_first_row() {
        let es = entries(4);
        let mut sel = SelectionModel::new();
        sel.click(&es[2].path(), Mods::SHIFT, &es);
        assert_eq!(sel.selected_len(), 3);
    }

    #[test]
    fn ctrl_shift_click_adds_a_range() {
        let es = entries(6);
        let mut sel = SelectionModel::new();
        sel.click(&es[0].path(), Mods::NONE, &es);
        sel.click(&es[4].path(), Mods::CTRL, &es);
        assert_eq!(sel.anchor(), Some(es[4].path().as_path()));
        sel.click(&es[1].path(), Mods::CTRL.union(Mods::SHIFT), &es);
        assert_eq!(sel.selected_len(), 5, "kept 0 and 4, added the 1..=4 range");
    }

    #[test]
    fn arrows_select_shift_extends_ctrl_moves_focus_only() {
        let es = entries(5);
        let mut sel = SelectionModel::new();
        sel.click(&es[0].path(), Mods::NONE, &es);

        assert_eq!(
            sel.handle_key(&es, &key(Key::Down, Mods::NONE), 3),
            NavOutcome::Handled
        );
        assert_eq!(sel.cursor(), Some(es[1].path().as_path()));
        assert_eq!(sel.selected_len(), 1);

        assert_eq!(
            sel.handle_key(&es, &key(Key::Down, Mods::SHIFT), 3),
            NavOutcome::Handled
        );
        assert_eq!(sel.selected_len(), 2, "shift extends from the anchor");

        assert_eq!(
            sel.handle_key(&es, &key(Key::Down, Mods::CTRL), 3),
            NavOutcome::Handled
        );
        assert_eq!(sel.cursor(), Some(es[3].path().as_path()));
        assert_eq!(
            sel.selected_len(),
            2,
            "ctrl moves focus without changing selection"
        );
    }

    #[test]
    fn page_home_end_and_wrapping_bounds() {
        let es = entries(20);
        let mut sel = SelectionModel::new();
        sel.click(&es[0].path(), Mods::NONE, &es);
        sel.handle_key(&es, &key(Key::PageDown, Mods::NONE), 5);
        assert_eq!(sel.cursor_index(&es.clone()), Some(5));
        sel.handle_key(&es, &key(Key::End, Mods::NONE), 5);
        assert_eq!(sel.cursor_index(&es.clone()), Some(19));
        sel.handle_key(&es, &key(Key::PageDown, Mods::NONE), 5);
        assert_eq!(
            sel.cursor_index(&es.clone()),
            Some(19),
            "clamped at the end"
        );
        sel.handle_key(&es, &key(Key::Home, Mods::NONE), 5);
        assert_eq!(sel.cursor_index(&es.clone()), Some(0));
        sel.handle_key(&es, &key(Key::Up, Mods::NONE), 5);
        assert_eq!(
            sel.cursor_index(&es.clone()),
            Some(0),
            "clamped at the start"
        );
    }

    #[test]
    fn space_toggles_and_ctrl_a_selects_all_then_none() {
        let es = entries(4);
        let mut sel = SelectionModel::new();
        sel.click(&es[1].path(), Mods::NONE, &es);
        sel.handle_key(&es, &key(Key::Text(" ".into()), Mods::NONE), 2);
        assert!(!sel.is_selected(&es[1].path()));
        sel.handle_key(&es, &key(Key::Command('a'), Mods::CTRL), 2);
        assert_eq!(sel.selected_len(), 4);
        sel.handle_key(
            &es,
            &key(Key::Command('a'), Mods::CTRL.union(Mods::SHIFT)),
            2,
        );
        assert_eq!(sel.selected_len(), 0);
    }

    #[test]
    fn enter_opens_the_cursor_row() {
        let es = entries(3);
        let mut sel = SelectionModel::new();
        sel.click(&es[2].path(), Mods::NONE, &es);
        assert_eq!(
            sel.handle_key(&es, &key(Key::Enter, Mods::NONE), 2),
            NavOutcome::Open(2)
        );
    }

    #[test]
    fn refresh_drops_vanished_paths_and_moves_the_cursor() {
        let es = entries(5);
        let mut sel = SelectionModel::new();
        sel.click(&es[0].path(), Mods::NONE, &es);
        sel.click(&es[2].path(), Mods::CTRL, &es);
        sel.click(&es[4].path(), Mods::CTRL, &es);
        // f2 and f4 disappear; f3 shifts into index 2.
        let after = vec![entry(0), entry(1), entry(3)];
        sel.retain_entries(&after);
        assert_eq!(sel.selected_len(), 1);
        assert!(sel.is_selected(&after[0].path()));
        assert_eq!(
            sel.cursor(),
            Some(after[2].path().as_path()),
            "nearest surviving row"
        );
    }

    #[test]
    fn cut_marks_survive_until_cleared() {
        let es = entries(2);
        let mut sel = SelectionModel::new();
        sel.mark_cut(vec![es[0].path()]);
        assert!(sel.is_cut(&es[0].path()));
        assert!(!sel.is_cut(&es[1].path()));
        sel.clear_cut();
        assert!(!sel.is_cut(&es[0].path()));
    }

    #[test]
    fn selected_size_ignores_folders() {
        let es = entries(4); // even ids are dirs
        let mut sel = SelectionModel::new();
        sel.select_all(&es);
        assert_eq!(sel.selected_size(&es), 10 + 30);
    }

    #[test]
    fn arrow_from_no_cursor_lands_on_the_first_row() {
        let es = entries(4);
        let mut sel = SelectionModel::new();
        sel.handle_key(&es, &key(Key::Down, Mods::NONE), 2);
        assert_eq!(sel.cursor(), Some(es[0].path().as_path()));
        let mut sel = SelectionModel::new();
        sel.handle_key(&es, &key(Key::Up, Mods::NONE), 2);
        assert_eq!(sel.cursor(), Some(es[3].path().as_path()));
    }

    #[test]
    fn reorder_keeps_selection_cursor_and_anchor_by_path() {
        let es = entries(5);
        let mut sel = SelectionModel::new();
        sel.click(&es[1].path(), Mods::NONE, &es);
        let after = vec![es[3].clone(), es[1].clone(), es[4].clone()];
        sel.retain_entries(&after);
        assert_eq!(sel.selected_len(), 1);
        assert!(sel.is_selected(&es[1].path()));
        assert_eq!(sel.cursor(), Some(es[1].path().as_path()));
        assert_eq!(sel.anchor(), Some(es[1].path().as_path()));
        assert_eq!(sel.cursor_index(&after), Some(1));
    }

    #[test]
    fn filter_keeps_hidden_selection_and_clamps_the_cursor() {
        let es = entries(5);
        let mut sel = SelectionModel::new();
        sel.click(&es[0].path(), Mods::NONE, &es);
        sel.click(&es[4].path(), Mods::CTRL, &es);
        let visible = vec![es[0].clone(), es[2].clone()];
        sel.retain_visible(&visible);
        assert_eq!(
            sel.selected_len(),
            2,
            "filtering must not drop selected paths"
        );
        assert_eq!(
            sel.cursor(),
            Some(visible[1].path().as_path()),
            "the cursor clamps to the nearest visible row"
        );
        sel.retain_visible(&es);
        assert_eq!(
            sel.selected_len(),
            2,
            "clearing the filter restores the rows"
        );
        assert!(sel.is_selected(&es[4].path()));
    }

    #[test]
    fn clear_drops_everything_for_a_directory_change() {
        let es = entries(3);
        let mut sel = SelectionModel::new();
        sel.click(&es[0].path(), Mods::NONE, &es);
        sel.mark_cut(vec![es[1].path()]);
        sel.clear();
        assert_eq!(sel.selected_len(), 0);
        assert_eq!(sel.cursor(), None);
        assert_eq!(sel.anchor(), None);
        assert!(!sel.is_cut(&es[1].path()));
    }

    #[test]
    fn shift_ranges_are_deduplicated_and_follow_the_new_order() {
        let es = entries(5);
        let mut sel = SelectionModel::new();
        sel.click(&es[1].path(), Mods::NONE, &es);
        sel.click(&es[3].path(), Mods::SHIFT, &es);
        sel.click(&es[2].path(), Mods::SHIFT, &es);
        assert_eq!(sel.selected_len(), 2, "no duplicates from repeated shifts");

        let after = vec![es[3].clone(), es[0].clone(), es[1].clone()];
        sel.retain_entries(&after);
        sel.click(&after[0].path(), Mods::SHIFT, &after);
        let got: Vec<_> = sel.selected().collect();
        assert_eq!(
            got,
            vec![
                after[1].path().as_path(),
                after[2].path().as_path(),
                after[0].path().as_path()
            ],
            "the range walks the current display order (selected() is path order)"
        );
    }
}
