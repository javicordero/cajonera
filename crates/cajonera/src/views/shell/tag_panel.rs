//! The tag panel of the status bar: tag the selection without the sidebar or a drag.
//!
//! The button is always at the right end of the bar and opens a small panel above it: a
//! field that filters the tags, the tags, and an entry that creates the one typed with the
//! color chosen under it. A switch shows the names of the tags on the files. The panel works
//! on the items that were selected when it opened. Untagging one can hide it from a view
//! filtered by that tag, and a second press still has to put the tag back.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use cajonera_core::ToastLevel;
use cajonera_core::config::ShortcutAction;
use cajonera_core::tags::{ColorTag, TAG_COLOR_PRESETS, TagLibrary};
use rune::{El, Key, KeyEvent, ScrollSpec, Tx, col, el, row};
use rune_kit::ScrollBar as _;

use super::menu_search;
use super::tags::{create_tag_on_paths, toggle_tag_on_paths};
use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_BODY_MEDIUM};
use crate::views::files::FilesHost as _;
use crate::views::{Ink, glyph, icons, metrics, txt};

/// The button in the status bar, which the panel hangs from.
const BUTTON: &str = "status/tags";
const FIELD: &str = "tag-panel/field";
const LIST: &str = "tag-panel/list";
const CREATE: &str = "tag-panel/create";
const COLORS: &str = "tag-panel/colors";
const NAMES: &str = "tag-panel/names";

/// The names of [`TAG_COLOR_PRESETS`], in the same order.
const COLOR_NAMES: [&str; TAG_COLOR_PRESETS.len()] = [
    "sidebar.color.rose",
    "sidebar.color.orange",
    "sidebar.color.amber",
    "sidebar.color.lime",
    "sidebar.color.emerald",
    "sidebar.color.teal",
    "sidebar.color.cyan",
    "sidebar.color.blue",
    "sidebar.color.indigo",
    "sidebar.color.purple",
    "sidebar.color.pink",
    "sidebar.color.slate",
];

const WIDTH: f32 = 260.0;
/// Eight tags and a half, so a longer list shows that it scrolls.
const LIST_MAX_H: f32 = metrics::MENU_ROW * 8.5;

/// What the button of the status bar can do now.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum TagButton {
    /// This window chooses files for something else: no button.
    #[default]
    Hidden,
    /// The pane shows something that takes no tags.
    Unavailable,
    /// Nothing is selected.
    NoSelection,
    Ready,
    /// The panel is open.
    Open,
}

/// One line of the panel.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Line {
    Tag(String),
    /// Create the tag typed in the field.
    Create,
}

/// The state of the panel.
#[derive(Default)]
pub struct TagPanel {
    pub(super) open: bool,
    query: rune::TextEdit,
    /// The line that Enter runs.
    highlighted: Option<Line>,
    /// The color chosen for the tag to create. Without one it is the least used.
    color: Option<&'static str>,
    /// The items selected when it opened.
    targets: Rc<[PathBuf]>,
    /// How many targets have each tag.
    counts: BTreeMap<String, usize>,
}

impl TagPanel {
    /// Count again after the library changed.
    pub(super) fn refresh(&mut self, library: &TagLibrary) {
        if self.open {
            self.counts = library.counts_in(&self.targets);
        }
    }
}

/// The state of the button for the pane on screen.
pub(super) fn button_state(s: &AppState) -> TagButton {
    if s.is_picker() || s.windows.picker.is_some() {
        TagButton::Hidden
    } else if s.tags.panel.open {
        TagButton::Open
    } else if s.trash.open
        || s.bookmarks.active
        || s.tags.active_tag.is_some()
        || s.on_home()
        || s.active_archive().is_some()
        || s.active_secret().is_some()
    {
        TagButton::Unavailable
    } else if has_selection(s) {
        TagButton::Ready
    } else {
        TagButton::NoSelection
    }
}

/// Whether the panel can open now.
pub(super) fn ready(s: &AppState) -> bool {
    button_state(s) == TagButton::Ready
}

/// The highlighted result of a search in subfolders. Its results cover the listing, whose
/// selection is not on screen.
fn search_result(s: &AppState) -> Option<&Path> {
    let search = s.search.as_ref()?;
    search.cursor_row()?;
    search.cursor_path.as_deref()
}

fn has_selection(s: &AppState) -> bool {
    if s.search.is_some() {
        search_result(s).is_some()
    } else {
        s.files_pane()
            .is_some_and(|files| files.summary().count > 0)
    }
}

// ---- actions ------------------------------------------------------------------------

/// Open the panel on the selection. Does nothing where the button is disabled.
pub(crate) fn open(s: &mut AppState, tx: &mut Tx) {
    if !ready(s) {
        return;
    }
    let targets = if s.search.is_some() {
        search_result(s)
            .map(Path::to_path_buf)
            .into_iter()
            .collect()
    } else {
        s.selection_in_order()
    };
    s.shell.overlays.task_center = false;
    s.tags.panel = TagPanel {
        open: true,
        targets: targets.into(),
        ..TagPanel::default()
    };
    s.tags.panel.refresh(&s.tags.library);
    tx.focus_when_shown(FIELD, true);
}

/// What the shortcut does: without a pointer nobody sees the tooltip of a dimmed button.
pub(super) fn open_or_explain(s: &mut AppState, tx: &mut Tx) {
    match button_state(s) {
        TagButton::Unavailable => s.push_toast(ToastLevel::Info, t("tags.panel.unavailable")),
        TagButton::NoSelection => s.push_toast(ToastLevel::Info, t("tags.panel.no_selection")),
        TagButton::Hidden | TagButton::Ready | TagButton::Open => open(s, tx),
    }
}

/// Close it. It is a modal, so the focus goes back to the files by itself.
pub(super) fn close(s: &mut AppState) {
    s.tags.panel = TagPanel::default();
}

/// Close the panel when one of its items is no longer where it was.
pub(super) fn paths_moved(s: &mut AppState, moves: &[(PathBuf, PathBuf)]) {
    if !s.tags.panel.open {
        return;
    }
    let from: HashSet<&Path> = moves.iter().map(|(from, _)| from.as_path()).collect();
    let moved = |path: &PathBuf| path.ancestors().any(|part| from.contains(part));
    if s.tags.panel.targets.iter().any(moved) {
        close(s);
    }
}

/// Put the tag on every item, or take it off when they all have it. Or create it.
fn run(s: &mut AppState, line: Line, tx: &mut Tx) {
    let targets = Rc::clone(&s.tags.panel.targets);
    let id = match line {
        Line::Tag(id) => {
            toggle_tag_on_paths(s, &targets, &id);
            id
        }
        Line::Create => {
            let name = s.tags.panel.query.text.clone();
            let color = new_color(s);
            let Some(id) = create_tag_on_paths(s, &targets, &name, color) else {
                return;
            };
            s.tags.panel.query = rune::TextEdit::default();
            s.tags.panel.color = None;
            // The colors leave with the entry, and one of them may have the focus.
            tx.focus_when_shown(FIELD, false);
            id
        }
    };
    highlight(s, Some(Line::Tag(id)), tx);
}

/// The color of the tag to create.
fn new_color(s: &AppState) -> &'static str {
    let panel = &s.tags.panel;
    panel.color.unwrap_or_else(|| s.tags.library.next_color())
}

fn highlight(s: &mut AppState, line: Option<Line>, tx: &mut Tx) {
    if let Some(line) = &line {
        tx.scroll_into_view_in(LIST, line_key(line));
    }
    s.tags.panel.highlighted = line;
}

/// The tags that match the query, in their own order, and the entry that creates it when
/// no tag has that name.
fn lines(tags: &[ColorTag], query: &str) -> Vec<Line> {
    let words = menu_search::words(query);
    let mut lines: Vec<Line> = tags
        .iter()
        .filter(|tag| words.is_empty() || menu_search::match_label(&tag.name, 0, &words).is_some())
        .map(|tag| Line::Tag(tag.id.clone()))
        .collect();
    if !query.trim().is_empty() && !tags.iter().any(|tag| same_name(&tag.name, query)) {
        lines.push(Line::Create);
    }
    lines
}

/// Case does not make another tag. An accent does: "Año" and "Ano" are two words.
fn same_name(name: &str, query: &str) -> bool {
    name.trim().to_lowercase() == query.trim().to_lowercase()
}

/// What Enter runs before the arrows are used: the tag with that name, or the first one
/// with a word that starts like it. Otherwise it creates the tag: "work" is not "Homework".
fn best(tags: &[ColorTag], query: &str) -> Option<Line> {
    let words = menu_search::words(query);
    if words.is_empty() {
        return lines(tags, query)
            .into_iter()
            .find(|line| *line == Line::Create);
    }
    tags.iter()
        .filter_map(|tag| {
            let (rank, _) = menu_search::match_label(&tag.name, 0, &words)?;
            (rank <= menu_search::WORD_START)
                .then_some(((!same_name(&tag.name, query), rank), &tag.id))
        })
        .min_by_key(|(rank, _)| *rank)
        .map_or(Some(Line::Create), |(_, id)| Some(Line::Tag(id.clone())))
}

fn query_changed(s: &mut AppState, tx: &mut Tx) {
    let line = best(s.tags.library.tags(), &s.tags.panel.query.text);
    highlight(s, line, tx);
}

/// The shortcut that opened the panel closes it, wherever the focus is inside.
fn handle_shortcut(s: &mut AppState, ev: &KeyEvent, _: &mut Tx) -> bool {
    let chord = super::keys::chord_from_event(ev);
    let toggles = chord.and_then(|chord| s.keymap.resolve(chord)) == Some(ShortcutAction::TagPanel);
    if toggles {
        close(s);
    }
    toggles
}

/// Keys of the row of colors, which is one stop of the keyboard.
fn handle_color_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods != rune::Mods::NONE {
        return false;
    }
    let last = TAG_COLOR_PRESETS.len() - 1;
    let color = new_color(s);
    let at = TAG_COLOR_PRESETS.iter().position(|preset| *preset == color);
    let at = at.unwrap_or_default();
    let next = match ev.key {
        Key::Right | Key::Down => (at + 1) % (last + 1),
        Key::Left | Key::Up => at.checked_sub(1).unwrap_or(last),
        Key::Home => 0,
        Key::End => last,
        Key::Enter => {
            if !tx.key_repeat() {
                run(s, Line::Create, tx);
            }
            return true;
        }
        _ => return false,
    };
    s.tags.panel.color = Some(TAG_COLOR_PRESETS[next]);
    true
}

/// Keys the panel takes before its text field does.
fn handle_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let panel = &s.tags.panel;
    // An input method owns Enter, Escape and the arrows while it composes.
    if panel.query.preedit().is_some() {
        return false;
    }
    let mods = ev.mods;
    if mods.ctrl || mods.cmd || mods.alt || mods.shift || mods.logo {
        return false;
    }
    match &ev.key {
        Key::Escape => close(s),
        Key::Enter => {
            // Held down it would put the tag and take it off again and again.
            if !tx.key_repeat()
                && let Some(line) = panel.highlighted.clone()
            {
                run(s, line, tx);
                // The next name replaces this one.
                let query = &mut s.tags.panel.query;
                query.anchor = 0;
                query.focus = query.text.len();
            }
        }
        Key::Down | Key::Up => {
            let lines = lines(s.tags.library.tags(), &panel.query.text);
            let at = lines
                .iter()
                .position(|line| Some(line) == panel.highlighted.as_ref());
            let next = match (&ev.key, at) {
                (Key::Down, Some(at)) => (at + 1) % lines.len(),
                (Key::Down, None) => 0,
                (_, Some(at)) if at > 0 => at - 1,
                _ => lines.len().saturating_sub(1),
            };
            if let Some(line) = lines.into_iter().nth(next) {
                highlight(s, Some(line), tx);
            }
        }
        _ => return false,
    }
    true
}

// ---- drawing ------------------------------------------------------------------------

fn color_key(color: &str) -> String {
    format!("tag-panel/color/{}", color.trim_start_matches('#'))
}

fn line_key(line: &Line) -> String {
    match line {
        Line::Tag(id) => format!("tag-panel/tag/{id}"),
        Line::Create => CREATE.to_owned(),
    }
}

/// The button at the right end of the status bar.
pub(in crate::views) fn button(
    state: TagButton,
    shortcut: &str,
    appearance: theme::Appearance,
) -> Option<El> {
    let p = appearance.palette();
    let button = row()
        .key(BUTTON)
        .size(24.0, 20.0)
        .center()
        .radius(theme::RADIUS_SM)
        .role("button")
        .label(t("tags.menu"));
    let help = match state {
        TagButton::Hidden => return None,
        TagButton::Unavailable => t("tags.panel.unavailable"),
        TagButton::NoSelection => t("tags.panel.no_selection"),
        TagButton::Ready | TagButton::Open => {
            let open = state == TagButton::Open;
            let ink = if open { p.accent } else { p.text_secondary };
            let mut button = button
                .focusable(true)
                .expanded(open)
                .help(format!("{}  ·  {shortcut}", t("tags.menu")))
                .cursor(rune::Cursor::Pointer)
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .focus_ring(2.0, 1.0, p.focus_ring.ink())
                // While the panel is open a press here only dismisses it: it is a modal.
                .on_press(self::open)
                .child(glyph(&icons::TAG, 14.0, ink.ink()));
            if open {
                button = button.fill(p.surface_active.ink());
            }
            return Some(button);
        }
    };
    Some(
        button
            .disabled(true)
            .help(help)
            .child(glyph(&icons::TAG, 14.0, p.text_disabled.ink())),
    )
}

pub(super) fn view(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let panel = &s.tags.panel;
    let field = row()
        .key("tag-panel/box")
        .w_full()
        .h(30.0)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .radius(theme::RADIUS_MD)
        .fill(p.surface_inset.ink())
        .border(1.0, p.border.ink())
        .child(glyph(&icons::SEARCH, 13.0, p.text_muted.ink()).a11y_hidden())
        .child(
            rune::text_input(&panel.query, TYPE_BODY.rune())
                .key(FIELD)
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .color(p.text_primary.ink())
                .placeholder(t("tags.panel.placeholder"), p.text_muted.ink())
                .label(t("tags.panel.placeholder"))
                .autofocus()
                .controls(LIST)
                .active_descendant(panel.highlighted.as_ref().map(line_key).unwrap_or_default())
                .on_edit_opt(|s: &mut AppState| Some(&mut s.tags.panel.query))
                .on_input_change(query_changed)
                .on_key_preview(handle_key),
        );
    let mut list = col()
        .key(LIST)
        .w_full()
        .max_h(LIST_MAX_H)
        .shrink()
        .min_h(0.0)
        .role("group")
        .label(t("nav.sidebar.tags"))
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    let lines = lines(s.tags.library.tags(), &panel.query.text);
    let creates = lines.last() == Some(&Line::Create);
    for line in lines {
        list = list.child(line_view(s, line, appearance));
    }
    col()
        .key("tag-panel")
        .w(WIDTH)
        .padding(6.0)
        .gap(4.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .shadow(5.0, 18.0, p.shadow.ink().alpha(0.14))
        .role("dialog")
        .label(t("nav.sidebar.tags"))
        .modal(true, close)
        .focus_return(super::keys::file_view_key(s))
        // The field keeps the keyboard whatever is pressed.
        .preserve_focus_on_press(true)
        .anchored_fit(BUTTON, rune::Side::Top, rune::Align::End, 6.0)
        .on_key_preview(handle_shortcut)
        .child(field)
        .child(list.scroll_bar_styled(p.scroll_bar_style()))
        .children(creates.then(|| colors_view(s, &p)))
        .child(crate::views::hairline(p.border_subtle.ink()))
        .child(names_view(s, appearance))
}

/// The colors for the tag to create.
fn colors_view(s: &AppState, p: &theme::Palette) -> El {
    let chosen = new_color(s);
    let swatches = TAG_COLOR_PRESETS
        .iter()
        .zip(COLOR_NAMES)
        .map(|(&color, name)| {
            let on = color == chosen;
            let tint = theme::Color::parse_hex(color).unwrap_or(p.accent);
            let ring = if on {
                p.text_primary.ink()
            } else {
                rune::Color::TRANSPARENT
            };
            row()
                .key(color_key(color))
                .size(18.0, 18.0)
                .center()
                .radius(9.0)
                .border(1.5, ring)
                .role("radio")
                .checked(on)
                .label(t(name))
                .help(t(name))
                .focusable(false)
                .preserve_focus_on_press(true)
                .cursor(rune::Cursor::Pointer)
                .hover_fill(p.surface_active.ink())
                .on_press(move |s: &mut AppState| s.tags.panel.color = Some(color))
                .child(el().size(12.0, 12.0).radius(6.0).fill(tint.ink()))
        });
    row()
        .key(COLORS)
        .w_full()
        .h(24.0)
        .px(6.0)
        .center_y()
        .justify_between()
        .radius(theme::RADIUS_SM)
        .role("radiogroup")
        .label(t("sidebar.color"))
        .focusable(true)
        .focus_ring(1.5, -1.0, p.focus_ring.ink())
        .active_descendant(color_key(chosen))
        .on_key(handle_color_key)
        .children(swatches)
}

/// The switch that shows the names of the tags on the files.
fn names_view(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let label = t("tags.show_names");
    let on = s.tag_names();
    row()
        .w_full()
        .h(metrics::MENU_ROW)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .child(
            txt(label.clone(), TYPE_BODY, p.text_secondary.ink())
                .a11y_hidden()
                .grow(1.0)
                .shrink()
                .truncate(),
        )
        .child(
            rune_settings::toggle(&label, on, super::tags::settings_look(appearance))
                .key(NAMES)
                .preserve_focus_on_press(true)
                .on_press(super::preferences::toggle_tag_names),
        )
}

fn line_view(s: &AppState, line: Line, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let panel = &s.tags.panel;
    let mut item = row()
        .key(line_key(&line))
        .w_full()
        .h(metrics::MENU_ROW)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        // The field keeps the focus and names the highlighted line instead.
        .focusable(false)
        .preserve_focus_on_press(true)
        .cursor(rune::Cursor::Pointer);
    let (color, name) = match &line {
        Line::Tag(id) => {
            let tag = s.tags.library.tag(id);
            (
                tag.map(|tag| tag.color.as_str()).unwrap_or_default(),
                tag.map(|tag| tag.name.clone()).unwrap_or_default(),
            )
        }
        Line::Create => (
            new_color(s),
            t_args(
                "tags.panel.create",
                &[("name", panel.query.text.trim().to_owned())],
            ),
        ),
    };
    let tint = theme::Color::parse_hex(color).unwrap_or(p.accent);
    item = item
        .label(name.clone())
        .child(glyph(&icons::TAG, 16.0, tint.ink()).a11y_hidden())
        .child(
            txt(name, TYPE_BODY, p.text_primary.ink())
                .grow(1.0)
                .shrink()
                .truncate(),
        );
    item = match &line {
        Line::Create => item
            .role("button")
            .child(glyph(&icons::PLUS, 12.0, p.text_muted.ink()).a11y_hidden()),
        Line::Tag(id) => {
            let total = panel.targets.len();
            let count = panel.counts.get(id).copied().unwrap_or_default();
            let mark = |mark: &'static str| {
                el().w(14.0).center().a11y_hidden().child(txt(
                    mark,
                    TYPE_BODY_MEDIUM,
                    p.accent.ink(),
                ))
            };
            let item = item.role("checkbox");
            if count == 0 {
                item.checked(false)
            } else if count < total {
                item.checked_mixed()
                    .help(t_args(
                        "tags.panel.partial",
                        &[("count", count.to_string()), ("total", total.to_string())],
                    ))
                    .child(mark("–"))
            } else {
                item.checked(true).child(mark("✓"))
            }
        }
    };
    if panel.highlighted.as_ref() == Some(&line) {
        item = item
            .fill(p.selection.ink())
            .outline(1.5, -1.5, p.focus_ring.ink());
    } else {
        item = item
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink());
    }
    item.on_press(move |s: &mut AppState, tx: &mut Tx| run(s, line.clone(), tx))
}

/// The panel open on `selected` with `query` typed, for a headless scene.
pub(crate) fn scene(s: &mut AppState, selected: Vec<PathBuf>, query: &str) {
    s.files_pane_mut()
        .files_mut()
        .selection
        .set_paths(selected.iter().cloned(), false);
    s.tags.panel = TagPanel {
        open: true,
        query: rune::TextEdit::new(query),
        highlighted: best(s.tags.library.tags(), query),
        targets: selected.into(),
        ..TagPanel::default()
    };
    s.tags.panel.refresh(&s.tags.library);
}

#[cfg(test)]
#[path = "tag_panel_tests.rs"]
mod tests;
