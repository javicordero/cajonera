//! The command palette: a field that finds any action by name and runs it.
//!
//! Its entries are the action catalog (`actions.rs`) plus the custom actions that apply
//! to the selection. It never carries out anything itself: an entry holds the same
//! `MenuCmd` as its button or its menu row, so what asks before acting still asks.

use cajonera_core::PaneId;
use cajonera_core::config::{RecentActions, ShortcutAction, ShortcutGroup};
use cajonera_core::nav::Location;
use rune::Span;

use super::actions::{self, Context, Formats, PATH_SEPARATOR, Place};
use super::copy_as::{self, Offer};
use super::keys::{chord_from_event, file_view_key, run_menu_cmd_on};
use super::menu_search::{match_label, words};
use super::quick_open::{card_size, keycap, shortcut_hint};
use super::*;
use rune_kit::ScrollBar as _;

const FIELD: &str = "command-palette/input";
const LIST: &str = "command-palette/list";
const ROW_H: f32 = 34.0;
const HEADING_H: f32 = 28.0;
/// Entries Page Up and Page Down step over.
const PAGE: usize = 8;
/// Recent actions shown; more are remembered, for when some cannot run.
const RECENT_SHOWN: usize = 5;

/// State of the palette. Everything but the recent actions belongs to one opening.
#[derive(Clone, Debug, Default)]
pub struct Palette {
    pub open: bool,
    pub query: rune::TextEdit,
    pub recent: RecentActions,
    /// Id of the entry Enter runs.
    selected: Option<String>,
    origin: Origin,
    /// Custom actions for the selection. Finding them checks which programs are
    /// installed, so it happens once, not on every frame.
    custom: Vec<Entry>,
    /// Formats of "Copy Path As…" for the selection, found once for the same reason: it
    /// can be very large.
    copy_as: Vec<Offer>,
    /// Changes with the query, so the results start scrolled to the top.
    list: u64,
}

/// What the user was looking at when the palette opened. A listing or an operation that
/// ends meanwhile can select something else, and that is not what they chose to act on.
#[derive(Clone, Debug, Default)]
struct Origin {
    pane: Option<PaneId>,
    location: Option<Location>,
    selection: Vec<PathBuf>,
    cursor: Option<PathBuf>,
    trash: Option<std::ffi::OsString>,
}

impl Origin {
    fn of(s: &AppState) -> Self {
        let selection = s.files_pane().map(|files| &files.files().selection);
        let selected: Vec<PathBuf> = selection
            .map(|selection| selection.selected().map(Path::to_path_buf).collect())
            .unwrap_or_default();
        Self {
            pane: s.active_pane_id(),
            location: s
                .workspace
                .active_pane()
                .map(|pane| pane.nav.current.clone()),
            cursor: selection.and_then(|selection| selection.cursor().map(Path::to_path_buf)),
            selection: selected,
            trash: super::trash::selected_id(s),
        }
    }

    /// Bring back the pane and the selection, without what no longer exists. False when
    /// the pane is gone or shows another folder.
    fn restore(self, s: &mut AppState) -> bool {
        if let Some(pane) = self.pane.filter(|pane| s.pane(*pane).is_some()) {
            activate_pane(s, pane.0);
        }
        let now = Self::of(s);
        if (now.pane, &now.location) != (self.pane, &self.location) {
            return false;
        }
        if now.trash != self.trash {
            super::trash::select_id(s, self.trash.as_deref());
        }
        if (&now.selection, &now.cursor) != (&self.selection, &self.cursor)
            && let Some(files) = self.pane.and_then(|pane| s.files.get_mut(&pane))
        {
            let (state, entries) = files.split_mut();
            let listed: std::collections::HashSet<PathBuf> =
                entries.iter().map(cajonera_core::FileEntry::path).collect();
            let mut selection = self.selection;
            selection.retain(|path| listed.contains(path.as_path()));
            let cursor = self.cursor.filter(|cursor| selection.contains(cursor));
            selection.retain(|path| Some(path) != cursor.as_ref());
            state.selection.set_paths(selection, false);
            if let Some(cursor) = cursor {
                // Selects it and puts the cursor on it.
                state.selection.toggle(&cursor);
            }
        }
        true
    }
}

/// Heading an entry is listed under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Recent,
    Group(ShortcutGroup),
    Custom,
}

impl Section {
    fn title(self) -> String {
        t(match self {
            Self::Recent => "command_palette.recent",
            Self::Group(group) => group.label_key(),
            Self::Custom => "command_palette.custom",
        })
    }
}

/// One action as the palette offers it now.
#[derive(Clone, Debug)]
struct Entry {
    id: String,
    section: Section,
    name: String,
    /// Bytes of `name` that belong to the menu the action comes from.
    path: usize,
    icon: Option<&'static rune::Icon>,
    shortcut: Option<String>,
    /// Example of what it does.
    preview: Option<String>,
    enabled: bool,
    checked: bool,
    danger: bool,
    /// Whether it acts on the folder or the files of the pane.
    needs_pane: bool,
    command: MenuCmd,
    arg: Option<String>,
}

/// One line of the list, with the entry's position and what matches the query.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    Heading(Section),
    Entry {
        index: usize,
        matched: Vec<(usize, usize)>,
    },
}

// ---- entries ------------------------------------------------------------------------

fn context(s: &AppState) -> Context {
    let mut context = match s.active_pane_id() {
        Some(pane) => Context::of_pane(s, pane.0),
        None => Context {
            place: Place::Home,
            ..Context::default()
        },
    };
    if s.tags.active_tag.is_some() {
        // The files of a tag cover the folder: nothing may act on what is behind.
        context.place = Place::Home;
    }
    context.copy_as = Formats::of(&s.palette.copy_as);
    context
}

fn entries(s: &AppState) -> Vec<Entry> {
    let context = context(s);
    let mut list: Vec<Entry> = Vec::new();
    for action in actions::all() {
        let action = action.in_place(context.place);
        if !action.listed(&context) || list.iter().any(|entry| entry.id == action.id) {
            continue;
        }
        let offer = match action.command {
            MenuCmd::CopyAs(format) => s.palette.copy_as.iter().find(|o| o.format == format),
            _ => None,
        };
        let (name, path) = match offer {
            Some(offer) => action.in_family(offer.name.clone()),
            None => action.full_name(&context),
        };
        let command = match action.binding() {
            // Opened from here, it goes where its shortcut opens it.
            Some(ShortcutAction::FilterMenu) => MenuCmd::Shortcut(ShortcutAction::FilterMenu),
            _ => action.command,
        };
        list.push(Entry {
            id: action.id.to_owned(),
            section: Section::Group(action.group()),
            name,
            path,
            icon: Some(action.icon),
            shortcut: action.chord(&s.keymap),
            preview: offer.map(|offer| offer.preview.clone()),
            enabled: action.enabled(&context),
            checked: action.checked(&context),
            danger: action.is_danger(),
            needs_pane: action.needs_pane(),
            command,
            arg: None,
        });
    }
    list.extend(s.palette.custom.iter().cloned());
    // The catalog follows its own order; the list goes group by group.
    list.sort_by_key(|entry| match entry.section {
        Section::Group(group) => ShortcutGroup::ALL.iter().position(|known| *known == group),
        Section::Recent | Section::Custom => Some(usize::MAX),
    });
    list
}

/// The custom actions that apply to the selection, out of their submenus.
fn custom_entries(s: &AppState) -> Vec<Entry> {
    let entry = |item: MenuItemView, group: Option<&str>| {
        let path = group.map_or_else(String::new, |group| format!("{group}{PATH_SEPARATOR}"));
        Entry {
            section: Section::Custom,
            path: path.len(),
            name: format!("{path}{}", item.label),
            icon: super::overlays::item_icon(&item),
            shortcut: None,
            preview: None,
            enabled: true,
            checked: false,
            danger: false,
            needs_pane: true,
            command: item.action,
            arg: item.arg,
            id: item.key,
        }
    };
    super::custom_actions::menu_entries(s)
        .into_iter()
        .flat_map(|item| match item.submenu {
            Some(menu) => menu
                .items
                .into_iter()
                .map(|inner| entry(inner, Some(&item.label)))
                .collect(),
            None => vec![entry(item, None)],
        })
        .collect()
}

/// The lines to show: recent actions and then every group, or the matches from best to
/// worst.
fn rows(entries: &[Entry], query: &str, recent: &RecentActions) -> Vec<Row> {
    let words = words(query);
    let age = |entry: &Entry| recent.ids().iter().position(|id| *id == entry.id);
    if words.is_empty() {
        let mut shown: Vec<(usize, usize)> = entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.enabled)
            .filter_map(|(index, entry)| Some((age(entry)?, index)))
            .collect();
        shown.sort_unstable();
        shown.truncate(RECENT_SHOWN);
        let rest = (0..entries.len()).filter(|index| shown.iter().all(|(_, at)| at != index));
        let lines = shown
            .iter()
            .map(|(_, index)| (Section::Recent, *index))
            .chain(rest.map(|index| (entries[index].section, index)));
        let mut rows = Vec::new();
        let mut last = None;
        for (section, index) in lines {
            if last.replace(section) != Some(section) {
                rows.push(Row::Heading(section));
            }
            rows.push(Row::Entry {
                index,
                matched: Vec::new(),
            });
        }
        return rows;
    }
    let mut found: Vec<_> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let (rank, matched) = match_label(&entry.name, entry.path, &words)?;
            let age = age(entry).unwrap_or(usize::MAX);
            Some(((!entry.enabled, rank, entry.danger, age, index), matched))
        })
        .collect();
    found.sort_by_key(|(order, _)| *order);
    found
        .into_iter()
        .map(|((.., index), matched)| Row::Entry { index, matched })
        .collect()
}

/// Entries the arrows visit, in order.
fn stops(entries: &[Entry], rows: &[Row]) -> Vec<usize> {
    rows.iter()
        .filter_map(|row| match row {
            Row::Entry { index, .. } if entries[*index].enabled => Some(*index),
            _ => None,
        })
        .collect()
}

/// What Enter runs before the arrows are used: the first entry. With nothing typed it
/// is never a destructive one, however recent.
fn best(entries: &[Entry], rows: &[Row]) -> Option<usize> {
    let stops = stops(entries, rows);
    let browsing = matches!(rows.first(), Some(Row::Heading(_)));
    stops
        .iter()
        .copied()
        .find(|index| !browsing || !entries[*index].danger)
        .or_else(|| stops.first().copied())
}

/// Select the best entry for the query as it is now.
fn select_best(s: &mut AppState) {
    let entries = entries(s);
    let rows = rows(&entries, &s.palette.query.text, &s.palette.recent);
    s.palette.selected = best(&entries, &rows).map(|index| entries[index].id.clone());
    s.palette.list = s.palette.list.wrapping_add(1);
}

fn row_key(id: &str) -> String {
    format!("command-palette/entry/{id}")
}

fn heading_key(section: Section) -> String {
    match section {
        Section::Recent => "command-palette/heading/recent".to_owned(),
        Section::Group(group) => format!("command-palette/heading/{}", group.label_key()),
        Section::Custom => "command-palette/heading/custom".to_owned(),
    }
}

// ---- actions ------------------------------------------------------------------------

/// Open the palette with an empty field.
pub(crate) fn open(s: &mut AppState, tx: &mut Tx) {
    let overlays = &mut s.shell.overlays;
    overlays.menu = None;
    overlays.task_center = false;
    overlays.layouts_open = false;
    super::tag_panel::close(s);
    s.palette.origin = Origin::of(s);
    s.palette.custom = custom_entries(s);
    s.palette.copy_as = copy_as::offers(s);
    s.palette.query = rune::TextEdit::default();
    s.palette.open = true;
    select_best(s);
    tx.focus_when_shown(FIELD, true);
}

/// Close it without running anything. It is a modal: the focus goes back by itself to
/// where it was.
pub(crate) fn close(s: &mut AppState) {
    s.palette.open = false;
    s.palette.origin = Origin::default();
}

/// Run the entry `id` on the pane and the selection the palette was opened on.
fn run(s: &mut AppState, id: &str, tx: &mut Tx) {
    let runs = |entry: &Entry| entry.id == id && entry.enabled;
    if !entries(s).iter().any(runs) {
        return;
    }
    let origin = std::mem::take(&mut s.palette.origin);
    // Close first: the action may open a dialog or move the focus.
    close(s);
    let same_place = origin.restore(s);
    s.palette.custom = custom_entries(s);
    s.palette.copy_as = copy_as::offers(s);
    let entry = entries(s)
        .into_iter()
        .find(|entry| runs(entry) && (same_place || !entry.needs_pane));
    let Some(entry) = entry else {
        s.set_status(t("command_palette.unavailable"));
        return;
    };
    if s.palette.recent.record(&entry.id) {
        save_recent(s);
    }
    // Lists that some actions open next, such as the applications of Open With.
    let (width, _, top) = card_size(s);
    let overlays = &mut s.shell.overlays;
    overlays.menu_point = Some(((s.window_size.get().0 - width) / 2.0, top));
    s.shell.overlays.menu_trigger = Some(file_view_key(s));
    run_menu_cmd_on(s, entry.command, None, entry.arg.as_deref(), tx);
}

fn save_recent(s: &mut AppState) {
    s.windows.broadcast(&s.palette.recent, |other, recent| {
        other.palette.recent = recent;
    });
    if let Some(paths) = s.history_paths()
        && let Err(error) = s.palette.recent.save(&paths.recent_actions_file())
    {
        s.push_toast(ToastLevel::Error, error);
    }
}

#[derive(Clone, Copy)]
enum Step {
    By(i8),
    Page(bool),
    First,
    Last,
}

fn move_selection(s: &mut AppState, step: Step, tx: &mut Tx) {
    let entries = entries(s);
    let rows = rows(&entries, &s.palette.query.text, &s.palette.recent);
    let stops = stops(&entries, &rows);
    let Some(last) = stops.len().checked_sub(1) else {
        return;
    };
    let at = s
        .palette
        .selected
        .as_ref()
        .and_then(|id| stops.iter().position(|stop| entries[*stop].id == *id));
    let next = match (step, at) {
        (Step::First, _) | (Step::By(1) | Step::Page(true), None) => 0,
        (Step::Last, _) | (_, None) => last,
        (Step::By(1), Some(at)) => (at + 1) % (last + 1),
        (Step::By(_), Some(at)) => at.checked_sub(1).unwrap_or(last),
        (Step::Page(true), Some(at)) => (at + PAGE).min(last),
        (Step::Page(false), Some(at)) => at.saturating_sub(PAGE),
    };
    let id = &entries[stops[next]].id;
    match rows.first() {
        // The heading above the first entry comes back with it.
        Some(Row::Heading(section)) if next == 0 => {
            tx.scroll_into_view_in(LIST, heading_key(*section));
        }
        _ => tx.scroll_into_view_in(LIST, row_key(id)),
    }
    s.palette.selected = Some(id.clone());
}

/// Keys the palette takes before its text field does.
fn handle_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // An input method owns Enter, Escape and the arrows while it composes.
    if s.palette.query.preedit().is_some() {
        return false;
    }
    // The chord that opens the palette is configurable and also closes it.
    if chord_from_event(ev)
        .is_some_and(|chord| chord == s.keymap.chord(ShortcutAction::CommandPalette))
    {
        close(s);
        return true;
    }
    let mods = ev.mods;
    if mods.ctrl || mods.cmd || mods.alt || mods.logo {
        return false;
    }
    let step = match &ev.key {
        Key::Escape => {
            close(s);
            return true;
        }
        Key::Enter => {
            if let Some(id) = s.palette.selected.clone() {
                run(s, &id, tx);
            }
            return true;
        }
        Key::Tab if mods.shift => Step::By(-1),
        Key::Tab | Key::Down => Step::By(1),
        Key::Up => Step::By(-1),
        Key::PageUp => Step::Page(false),
        Key::PageDown => Step::Page(true),
        // With Shift held they select text in the field.
        Key::Home if !mods.shift => Step::First,
        Key::End if !mods.shift => Step::Last,
        _ => return false,
    };
    move_selection(s, step, tx);
    true
}

// ---- drawing ------------------------------------------------------------------------

pub(super) fn view(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let (width, height, top) = card_size(s);
    let entries = entries(s);
    let rows = rows(&entries, &s.palette.query.text, &s.palette.recent);
    let card = col()
        .key("overlay/command-palette/card")
        .w(width)
        .h(height)
        .mt(top)
        .radius(theme::RADIUS_XL)
        .clip_rounded(theme::RADIUS_XL)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border_strong.ink())
        .role("dialog")
        .label(t("command_palette.title"))
        .modal(true, close)
        .key_layer(handle_key)
        // The field keeps the keyboard whatever is pressed.
        .preserve_focus_on_press(true)
        .child(header(s, appearance))
        .child(hairline(p.border_subtle.ink()))
        .child(list(s, &entries, &rows, appearance))
        .child(hairline(p.border_subtle.ink()))
        .child(footer(appearance));
    row()
        .key("overlay/command-palette")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .justify_center()
        .fill(
            p.scrim
                .ink()
                .alpha(super::quick_open::scrim_alpha(appearance)),
        )
        .child(card)
}

fn header(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let palette = &s.palette;
    let ink = if palette.query.text.is_empty() {
        p.text_muted
    } else {
        p.accent
    };
    row()
        .key("command-palette/header")
        .w_full()
        .h(56.0)
        .px(16.0)
        .gap(12.0)
        .center_y()
        .fill(p.surface_inset.ink())
        .child(glyph(&icons::SEARCH, 20.0, ink.ink()).a11y_hidden())
        .child(
            rune::text_input(&palette.query, TYPE_HEADING.rune())
                .key(FIELD)
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .h(30.0)
                .pt(3.0)
                .color(p.text_primary.ink())
                .placeholder(t("menu.search.placeholder"), p.text_muted.ink())
                .label(t("menu.search.placeholder"))
                .autofocus()
                .controls(LIST)
                .active_descendant(palette.selected.as_deref().map(row_key).unwrap_or_default())
                .on_edit_opt(|s: &mut AppState| Some(&mut s.palette.query))
                .on_input_change(|s: &mut AppState, _: &mut Tx| select_best(s))
                .on_key_preview(handle_key),
        )
        .child(keycap("ESC", appearance))
}

fn list(s: &AppState, entries: &[Entry], rows: &[Row], appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let total = rows
        .iter()
        .filter(|row| matches!(row, Row::Entry { .. }))
        .count();
    let mut position = 0;
    let mut lines = col()
        .key(LIST)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(8.0)
        .py(6.0)
        .role("listbox")
        .label(t("command_palette.title"))
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for line in rows {
        lines = lines.child(match line {
            Row::Heading(section) => row()
                .key(heading_key(*section))
                .w_full()
                .h(HEADING_H)
                .px(10.0)
                .center_y()
                .child(txt(
                    section.title(),
                    TYPE_SMALL_MEDIUM,
                    p.text_secondary.ink(),
                )),
            Row::Entry { index, matched } => {
                position += 1;
                let entry = &entries[*index];
                let selected = s.palette.selected.as_ref() == Some(&entry.id);
                entry_row(entry, matched, selected, appearance).position_in_set(position, total)
            }
        });
    }
    if rows.is_empty() {
        let message = t("menu.search.empty");
        lines = lines.child(
            row()
                .key("command-palette/empty")
                .w_full()
                .h(ROW_H * 3.0)
                .center()
                .role("status")
                .label(message.clone())
                .live_region(rune::LiveRegion::Polite)
                .child(txt(message, TYPE_BODY, p.text_secondary.ink())),
        );
    }
    // A new query gets a new viewport, which starts at the top.
    col()
        .key(format!("command-palette/results-{}", s.palette.list))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(p.bg.ink())
        .child(lines.scroll_bar_styled(p.scroll_bar_style()))
}

fn entry_row(
    entry: &Entry,
    matched: &[(usize, usize)],
    selected: bool,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let (ink, icon_ink) = if !entry.enabled {
        (p.text_disabled, p.text_disabled)
    } else if entry.danger {
        (p.danger, p.danger)
    } else {
        (p.text_primary, p.text_secondary)
    };
    let mut spans: Vec<Span> = Vec::new();
    if entry.path > 0 && entry.enabled {
        spans.push(Span::new(0, entry.path).color(p.text_secondary.ink()));
    }
    spans.extend(matched.iter().map(|(start, end)| {
        Span::new(*start, *end)
            .bg(p.accent.ink().alpha(0.28), 0.0)
            .underline(p.accent.ink())
    }));
    let slot = el().size(18.0, 18.0).center().a11y_hidden();
    let mut line = row()
        .key(row_key(&entry.id))
        .w_full()
        .h(ROW_H)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(theme::RADIUS_MD)
        // The field keeps the focus and names the selected entry instead.
        .focusable(false)
        .preserve_focus_on_press(true)
        .role("option")
        .label(entry.name.clone())
        .a11y_selected(selected)
        .child(match entry.icon {
            Some(icon) => slot.child(glyph(icon, 16.0, icon_ink.ink())),
            None => slot,
        })
        .child(
            txt(entry.name.clone(), TYPE_BODY, ink.ink())
                .spans(spans)
                .grow(1.0)
                .shrink()
                .truncate(),
        );
    if entry.checked {
        line = line
            .checked(true)
            .child(txt("✓", TYPE_BODY_MEDIUM, p.accent.ink()).a11y_hidden());
    }
    if let Some(shortcut) = &entry.shortcut {
        let ink = if entry.enabled {
            p.text_muted
        } else {
            p.text_disabled
        };
        line = line.child(mono(shortcut.clone(), TYPE_SMALL, ink.ink()));
    }
    if let Some(preview) = &entry.preview {
        line = line.child(
            mono(preview.clone(), TYPE_SMALL, p.text_muted.ink())
                .shrink()
                .min_w(0.0)
                .truncate(),
        );
    }
    if !entry.enabled {
        return line.disabled(true).help(t("command_palette.unavailable"));
    }
    if selected {
        line = line
            .fill(p.selection.ink())
            .outline(1.5, -1.5, p.focus_ring.ink());
    } else {
        line = line
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink());
    }
    let id = entry.id.clone();
    line.cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut AppState, tx: &mut Tx| run(s, &id, tx))
}

fn footer(appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let hint = |keys, label: &str| shortcut_hint(keys, t(label), appearance);
    row()
        .key("command-palette/footer")
        .w_full()
        .h(34.0)
        .px(14.0)
        .gap(14.0)
        .center_y()
        .fill(p.surface.ink())
        .child(hint("↑↓", "quick_open.hint_navigate"))
        .child(hint("↵", "command_palette.run"))
        .child(hint("Esc", "common.close"))
}

/// The palette after typing `query`, for the headless scenes.
pub(crate) fn scene(s: &mut AppState, recent: &[&str], query: &str) {
    for id in recent.iter().rev() {
        s.palette.recent.record(id);
    }
    s.palette.copy_as = copy_as::offers(s);
    s.palette.query = rune::TextEdit::new(query);
    s.palette.open = true;
    select_best(s);
}

#[cfg(test)]
#[path = "command_palette_tests.rs"]
mod tests;
