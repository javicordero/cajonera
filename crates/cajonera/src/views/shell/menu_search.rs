//! Search and pinned entries for the file context menu.
//!
//! [`MenuSearch`] is plain data next to the open [`MenuView`]: the query, the entry
//! Enter would run and the pinned ids. The same [`surface`] and [`MenuSearch::key`]
//! serve the menu drawn inside the window and the one in its own native popup.
//!
//! Which of the two gets the typed text depends on the platform. On Wayland and X11 a
//! popup that grabs the keyboard receives every key, dead keys already composed. On
//! Windows it only receives navigation keys, and letters stay with the parent window,
//! so while a native popup is open the window keeps the focus in [`catcher`], a real
//! text field nobody sees that shares the query. `floating_menu` keeps both in step.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rune::{Color, LiveRegion, Span};

use super::actions::submenu_path;
use super::keys::run_menu_cmd_on;
use super::overlays::{
    MENU_GAP, MENU_ITEM_PAD, MENU_ITEM_PAD_END, MENU_PAD, MENU_SEPARATOR_H, menu_row,
    menu_row_height, menu_size,
};
use super::*;
use rune_kit::ScrollBar as _;

/// The search field, whichever runtime draws it.
pub(super) const FIELD: &str = "menu/search";
/// The scrolling entries.
pub(super) const LIST: &str = "overlay/menu/items";
/// The search field row and the line under it.
const FIELD_H: f32 = 30.0;
const FIELD_RULE_H: f32 = 7.0;
/// The pin button at the end of a row.
const PIN_W: f32 = 20.0;
/// How much of the end padding it takes: the glyph has its own margin.
const PIN_TRIM: f32 = 3.0;
/// Room for "Open with › an application" in a menu of short labels.
const MIN_W: f32 = 296.0;
/// Entries Page Up and Page Down step over.
const PAGE: usize = 8;

/// One line of the menu as it is shown now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Row {
    Separator,
    Entry {
        /// Position for [`MenuSearch::item`].
        index: usize,
        /// Byte ranges of the shown label that match the query.
        matched: Vec<(usize, usize)>,
    },
}

/// What a key asks for; the runtime that heard it carries it out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Action {
    /// Not ours: text editing goes on.
    Ignored,
    Handled,
    /// Another entry is selected: bring it into view.
    Moved,
    Run(usize),
    Close,
    TogglePin(usize),
    MovePin {
        index: usize,
        down: bool,
    },
}

/// Applications of the "Open with" list, loaded once the user types.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Apps {
    #[default]
    NotAsked,
    Loading,
    Ready,
}

/// Search state of the open menu.
#[derive(Clone, Debug)]
pub struct MenuSearch {
    pub query: rune::TextEdit,
    /// Entry Enter runs, by [`MenuSearch::item`] position.
    selected: Option<usize>,
    /// Pinned ids in the user's order; None in a menu whose entries cannot be pinned.
    pins: Option<Vec<String>>,
    /// Entries of the "Copy Path As…" list, shown only while searching.
    formats: Vec<MenuItemView>,
    /// The same of the "Open with" list.
    apps: Vec<MenuItemView>,
    apps_state: Apps,
    /// Changes with the query, so the results start scrolled to the top.
    list: u64,
    /// Unique to each change: tells the popup and the window whether they agree.
    stamp: u64,
}

fn next_stamp() -> u64 {
    static STAMP: AtomicU64 = AtomicU64::new(1);
    STAMP.fetch_add(1, Ordering::Relaxed)
}

impl MenuSearch {
    /// `select` marks the first entry from the start, as a menu opened from the
    /// keyboard does; one opened with the pointer marks nothing until a key moves.
    pub(super) fn new(menu: &MenuView, pins: Option<Vec<String>>, select: bool) -> Self {
        let mut search = Self {
            query: rune::TextEdit::default(),
            selected: None,
            pins,
            formats: Vec::new(),
            apps: Vec::new(),
            apps_state: Apps::NotAsked,
            list: 0,
            stamp: next_stamp(),
        };
        search.selected = search.best(menu).filter(|_| select);
        search
    }

    /// The same, also finding the entries of the "Copy Path As…" list.
    pub(super) fn with_formats(mut self, formats: Vec<MenuItemView>) -> Self {
        self.formats = formats;
        self
    }

    pub(super) fn stamp(&self) -> u64 {
        self.stamp
    }

    /// Take `other`'s state, keeping which runtime's field has the focus.
    pub(super) fn adopt(&mut self, other: &Self) {
        let focused = self.query.focused;
        *self = other.clone();
        self.query.focused = focused;
    }

    /// The entry at `index`: the menu's own first, then the formats and the applications,
    /// which arrive last.
    pub(super) fn item<'a>(&'a self, menu: &'a MenuView, index: usize) -> Option<&'a MenuItemView> {
        menu.items
            .iter()
            .chain(&self.formats)
            .chain(&self.apps)
            .nth(index)
    }

    /// The label as shown, and how many of its bytes are the submenu's name.
    fn label(&self, menu: &MenuView, index: usize) -> (String, usize) {
        let Some(item) = self.item(menu, index) else {
            return (String::new(), 0);
        };
        if index < menu.items.len() {
            return (item.label.clone(), 0);
        }
        let path = submenu_path(&t(if index < menu.items.len() + self.formats.len() {
            "ops.copy_path_as"
        } else {
            "ops.open_with"
        }));
        (format!("{path}{}", item.label), path.len())
    }

    fn can_pin(&self, menu: &MenuView, index: usize) -> bool {
        self.pins.is_some() && menu.items.get(index).is_some_and(selectable)
    }

    fn is_pinned(&self, menu: &MenuView, index: usize) -> bool {
        let (Some(pins), Some(item)) = (&self.pins, menu.items.get(index)) else {
            return false;
        };
        pins.contains(&item.key)
    }

    /// Pinned entries that apply now, in the user's order.
    fn pinned_rows(&self, menu: &MenuView) -> Vec<usize> {
        self.pins
            .iter()
            .flatten()
            .filter_map(|id| {
                menu.items
                    .iter()
                    .position(|item| item.key == *id && selectable(item))
            })
            .collect()
    }

    /// The lines to show: the whole menu with its pinned entries on top, or the
    /// matches from best to worst.
    pub(super) fn rows(&self, menu: &MenuView) -> Vec<Row> {
        let words = words(&self.query.text);
        if words.is_empty() {
            return self.browse(menu);
        }
        let count = menu.items.len() + self.formats.len() + self.apps.len();
        let mut found: Vec<_> = (0..count)
            .filter_map(|index| {
                let item = self.item(menu, index).filter(|item| !item.separator)?;
                let (label, path) = self.label(menu, index);
                let (rank, matched) = match_label(&label, path, &words)?;
                // Something destructive never comes before a safe match, however well
                // it matches; neither does something that cannot run.
                let order = (
                    item.danger,
                    !item.enabled,
                    rank,
                    !self.is_pinned(menu, index),
                    index,
                );
                Some((order, matched))
            })
            .collect();
        found.sort_by_key(|(order, _)| *order);
        found
            .into_iter()
            .map(|((.., index), matched)| Row::Entry { index, matched })
            .collect()
    }

    fn browse(&self, menu: &MenuView) -> Vec<Row> {
        let entry = |index| Row::Entry {
            index,
            matched: Vec::new(),
        };
        let pinned = self.pinned_rows(menu);
        let mut rows: Vec<Row> = pinned.iter().copied().map(entry).collect();
        let mut separate = !rows.is_empty();
        for (index, item) in menu.items.iter().enumerate() {
            if item.separator {
                // Only between two entries: a group may be empty once its entries are pinned.
                separate = !rows.is_empty();
            } else if !pinned.contains(&index) {
                if std::mem::take(&mut separate) {
                    rows.push(Row::Separator);
                }
                rows.push(entry(index));
            }
        }
        rows
    }

    /// Entries the arrows visit, in order.
    fn stops(&self, menu: &MenuView) -> Vec<usize> {
        self.rows(menu)
            .into_iter()
            .filter_map(|row| match row {
                Row::Entry { index, .. } if selectable(self.item(menu, index)?) => Some(index),
                _ => None,
            })
            .collect()
    }

    /// What Enter runs before the arrows are used: the first entry, but a destructive
    /// one only when nothing else is offered.
    fn best(&self, menu: &MenuView) -> Option<usize> {
        let stops = self.stops(menu);
        stops
            .iter()
            .copied()
            .find(|index| self.item(menu, *index).is_some_and(|item| !item.danger))
            .or_else(|| stops.first().copied())
    }

    pub(super) fn selected_key(&self, menu: &MenuView) -> Option<String> {
        let item = self.item(menu, self.selected?)?;
        Some(format!("menu/{}", item.key))
    }

    /// The query changed: start over from its best match.
    pub(super) fn query_changed(&mut self, menu: &MenuView) {
        self.selected = self.best(menu);
        self.stamp = next_stamp();
        self.list = self.stamp;
    }

    /// Keys the menu takes before its text field does.
    pub(super) fn key(&mut self, menu: &MenuView, ev: &KeyEvent) -> Action {
        // An input method owns Enter, Escape and the arrows while it composes.
        if self.query.preedit().is_some() {
            return Action::Ignored;
        }
        let mods = ev.mods;
        let plain = !mods.ctrl && !mods.cmd && !mods.alt && !mods.logo;
        let step = match &ev.key {
            Key::Escape if plain && self.query.text.is_empty() => return Action::Close,
            Key::Escape if plain => {
                self.query.clear();
                self.query_changed(menu);
                return Action::Handled;
            }
            Key::Enter if plain => {
                return match self.selected {
                    Some(index) => Action::Run(index),
                    None => Action::Handled,
                };
            }
            // A query never starts with a space.
            Key::Text(text) if self.query.text.is_empty() && text.trim().is_empty() => {
                return Action::Handled;
            }
            Key::Command('p') if mods.cmd && !mods.shift && !mods.alt => {
                return match self.selected {
                    Some(index) if self.can_pin(menu, index) => Action::TogglePin(index),
                    _ => Action::Handled,
                };
            }
            Key::Up | Key::Down if mods.alt && !mods.ctrl && !mods.logo => {
                return match self.selected {
                    Some(index)
                        if self.query.text.trim().is_empty() && self.is_pinned(menu, index) =>
                    {
                        Action::MovePin {
                            index,
                            down: ev.key == Key::Down,
                        }
                    }
                    _ => Action::Handled,
                };
            }
            Key::Tab if plain && mods.shift => Step::By(-1),
            Key::Tab if plain => Step::By(1),
            Key::Up if plain => Step::By(-1),
            Key::Down if plain => Step::By(1),
            // With Shift held they select text in the field.
            Key::Home if plain && !mods.shift => Step::First,
            Key::End if plain && !mods.shift => Step::Last,
            Key::PageUp if plain => Step::Page(false),
            Key::PageDown if plain => Step::Page(true),
            _ => return Action::Ignored,
        };
        let stops = self.stops(menu);
        let Some(last) = stops.len().checked_sub(1) else {
            return Action::Handled;
        };
        let at = self
            .selected
            .and_then(|index| stops.iter().position(|stop| *stop == index));
        let next = match (step, at) {
            (Step::First, _) | (Step::By(1) | Step::Page(true), None) => 0,
            (Step::Last, _) | (_, None) => last,
            (Step::By(1), Some(at)) => (at + 1) % (last + 1),
            (Step::By(_), Some(at)) => at.checked_sub(1).unwrap_or(last),
            (Step::Page(true), Some(at)) => (at + PAGE).min(last),
            (Step::Page(false), Some(at)) => at.saturating_sub(PAGE),
        };
        self.selected = Some(stops[next]);
        self.stamp = next_stamp();
        Action::Moved
    }

    /// Apply a key [`Self::key`] left alone, where no runtime edits the field for us.
    pub(super) fn edit(&mut self, menu: &MenuView, ev: &KeyEvent) {
        let before = self.query.text.clone();
        let _ = self.query.key(ev, None);
        if self.query.text == before {
            self.stamp = next_stamp();
        } else {
            self.query_changed(menu);
        }
    }

    fn set_pins(&mut self, pins: Vec<String>) {
        self.pins = Some(pins);
        self.stamp = next_stamp();
    }

    /// The "Open with" list arrived: its matches go in, the selection stays put.
    fn set_apps(&mut self, menu: &MenuView, apps: Vec<MenuItemView>) {
        self.apps = apps;
        self.apps_state = Apps::Ready;
        self.selected = self.selected.or_else(|| self.best(menu));
        self.stamp = next_stamp();
    }
}

#[derive(Clone, Copy)]
enum Step {
    By(i8),
    Page(bool),
    First,
    Last,
}

fn selectable(item: &MenuItemView) -> bool {
    item.enabled && !item.separator
}

// ---- matching ----------------------------------------------------------------

/// A comparable character and the bytes of the original text it stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Folded {
    ch: char,
    start: usize,
    end: usize,
}

/// `text` without case or accents, so "anadir" finds "Añadir".
fn fold(text: &str) -> Vec<Folded> {
    let mut out: Vec<Folded> = Vec::with_capacity(text.len());
    for (start, ch) in text.char_indices() {
        let end = start + ch.len_utf8();
        // A combining accent belongs to the letter before it.
        if ('\u{300}'..='\u{36f}').contains(&ch) {
            if let Some(last) = out.last_mut() {
                last.end = end;
            }
            continue;
        }
        for lower in ch.to_lowercase() {
            let (first, second) = base_letters(lower);
            out.push(Folded {
                ch: first,
                start,
                end,
            });
            out.extend(second.map(|ch| Folded { ch, start, end }));
        }
    }
    // Lowercasing can yield a combining mark of its own ("İ").
    out.retain(|c| !('\u{300}'..='\u{36f}').contains(&c.ch));
    out
}

/// The words of a query, without case or accents.
pub(super) fn words(query: &str) -> Vec<Vec<char>> {
    fold(query)
        .split(|c| c.ch.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(|word| word.iter().map(|c| c.ch).collect())
        .collect()
}

/// The unaccented form of a lowercase Latin letter; two letters for a ligature.
pub(crate) fn base_letters(ch: char) -> (char, Option<char>) {
    let base = match ch {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ǎ' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' | 'đ' | 'ð' => 'd',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => 'g',
        'ĥ' | 'ħ' => 'h',
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' | 'ǐ' => 'i',
        'ĵ' => 'j',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' | 'ǒ' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => 's',
        'ţ' | 'ť' | 'ŧ' | 'ț' => 't',
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' | 'ǔ' => 'u',
        'ŵ' => 'w',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        'ß' => return ('s', Some('s')),
        'æ' => return ('a', Some('e')),
        'œ' => return ('o', Some('e')),
        other => other,
    };
    (base, None)
}

/// Worst rank of a label where every word starts one of its own.
pub(super) const WORD_START: u8 = 4;

/// How well `label` matches every word (lower is better) and which bytes to highlight.
/// The first `path` bytes are the submenu's name: matching only there counts least.
pub(super) fn match_label(
    label: &str,
    path: usize,
    words: &[Vec<char>],
) -> Option<(u8, Vec<(usize, usize)>)> {
    let folded = fold(label);
    let name = folded.partition_point(|c| c.start < path);
    let mut matched = Vec::with_capacity(words.len());
    let (mut at_start, mut in_name) = (true, false);
    for word in words {
        let starts_word = |at: usize| at == 0 || !folded[at - 1].ch.is_alphanumeric();
        let hits = || {
            (0..=folded.len().saturating_sub(word.len())).filter(|at| {
                folded.len() >= at + word.len()
                    && folded[*at..at + word.len()]
                        .iter()
                        .map(|c| c.ch)
                        .eq(word.iter().copied())
            })
        };
        // Prefer the entry's own name to its submenu's, and the start of a word to its middle.
        let at = hits().min_by_key(|at| (*at < name, !starts_word(*at), *at))?;
        at_start &= starts_word(at);
        in_name |= at >= name;
        matched.push((folded[at].start, folded[at + word.len() - 1].end));
    }
    matched.sort_unstable();
    matched.dedup_by(|next, last| {
        let joins = next.0 <= last.1;
        if joins {
            last.1 = last.1.max(next.1);
        }
        joins
    });
    let rank = if !in_name {
        4
    } else if matched[0].0 == path && matched[0].1 == label.len() {
        0
    } else if matched[0].0 == path {
        1
    } else if at_start {
        2
    } else {
        3
    };
    // A submenu's entry comes after the menu's own when both match alike.
    Some((rank * 2 + u8::from(path > 0), matched))
}

// ---- drawing -----------------------------------------------------------------

/// The room the menu keeps while it is open. The query changes how many entries
/// there are, never this, so the menu does not move or change width as one types.
pub(super) fn frame_size(menu: &MenuView, search: &MenuSearch) -> (f32, f32) {
    let (mut width, mut height) = menu_size(menu);
    height += FIELD_H + FIELD_RULE_H;
    if search.pins.is_some() {
        width += MENU_ITEM_PAD + PIN_W - PIN_TRIM;
        // The first pinned entry brings a separator with it.
        height += MENU_SEPARATOR_H + MENU_GAP;
    }
    (width.max(MIN_W), height)
}

/// The search field without its handlers: each runtime binds its own.
fn field(menu: &MenuView, search: &MenuSearch, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    rune::text_input(&search.query, TYPE_BODY.rune())
        .key(FIELD)
        .single_line()
        .placeholder(t("menu.search.placeholder"), p.text_muted.ink())
        .label(t("menu.search.placeholder"))
        .color(p.text_primary.ink())
        .controls(LIST)
        .active_descendant(search.selected_key(menu).unwrap_or_default())
}

/// The menu with its search field, filling the element it is put in from the top.
/// `field`, `row` and `pin` add the handlers of the runtime that draws it, and
/// `outside` those of the empty room a short list leaves under it.
pub(super) fn surface(
    menu: &MenuView,
    search: &MenuSearch,
    appearance: theme::Appearance,
    bind_field: impl Fn(El) -> El,
    bind_outside: impl Fn(El) -> El,
    bind_row: impl Fn(usize, El) -> El,
    bind_pin: impl Fn(usize, El) -> El,
) -> El {
    let p = appearance.palette();
    let rows = search.rows(menu);
    let total = rows
        .iter()
        .filter(|row| matches!(row, Row::Entry { .. }))
        .count();
    let mut position = 0;
    let mut list = col()
        .key(LIST)
        .w_full()
        .shrink()
        .min_h(0.0)
        .gap(MENU_GAP)
        .role("listbox")
        .label(menu.title.clone().unwrap_or_else(|| t("menu.actions")))
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    for (line, row) in rows.iter().enumerate() {
        let Row::Entry { index, matched } = row else {
            list = list.child(menu_row(
                &MenuItemView::separator(),
                appearance,
                line,
                false,
                None,
            ));
            continue;
        };
        let Some(item) = search.item(menu, *index) else {
            continue;
        };
        position += 1;
        let el = entry(menu, search, *index, item, matched, appearance, &bind_pin)
            .position_in_set(position, total);
        list = list.child(if item.enabled {
            bind_row(*index, el)
        } else {
            el
        });
    }
    if rows.is_empty() {
        let message = if search.apps_state == Apps::Loading {
            t("menu.search.loading_apps")
        } else {
            t("menu.search.empty")
        };
        list = list.child(
            row()
                .key("menu/empty")
                .h(menu_row_height())
                .px(MENU_ITEM_PAD)
                .center_y()
                .role("status")
                .label(message.clone())
                .live_region(LiveRegion::Polite)
                .child(txt(message, TYPE_BODY, p.text_secondary.ink()).truncate()),
        );
    }
    let card = col()
        .key("overlay/menu")
        .w_full()
        .shrink()
        .min_h(0.0)
        .padding(MENU_PAD)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .child(
            row()
                .h(FIELD_H)
                .pl(MENU_ITEM_PAD)
                .pr(MENU_ITEM_PAD_END)
                .gap(MENU_ITEM_PAD)
                .center_y()
                .child(super::glyph(&icons::SEARCH, 15.0, p.text_muted.ink()))
                .child(bind_field(
                    field(menu, search, appearance).grow(1.0).min_w(0.0),
                )),
        )
        .child(
            col()
                .h(FIELD_RULE_H)
                .center_y()
                .child(super::hairline(p.border.ink())),
        )
        // A new query gets a new viewport, which starts at the top.
        .child(
            col()
                .key(format!("menu/list-{}", search.list))
                .w_full()
                .shrink()
                .min_h(0.0)
                .child(list.scroll_bar_styled(p.scroll_bar_style())),
        );
    col()
        .key("overlay/menu/frame")
        .role("dialog")
        .label(menu.title.clone().unwrap_or_else(|| t("menu.actions")))
        // The field keeps the keyboard whatever is pressed in the menu.
        .preserve_focus_on_press(true)
        .child(card)
        .child(bind_outside(
            el().key("menu/outside")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .a11y_hidden(),
        ))
}

fn entry(
    menu: &MenuView,
    search: &MenuSearch,
    index: usize,
    item: &MenuItemView,
    matched: &[(usize, usize)],
    appearance: theme::Appearance,
    bind_pin: &impl Fn(usize, El) -> El,
) -> El {
    let p = appearance.palette();
    let selected = search.selected == Some(index);
    let (label, path) = search.label(menu, index);
    let mut spans: Vec<Span> = Vec::new();
    if path > 0 {
        spans.push(Span::new(0, path).color(p.text_secondary.ink()));
    }
    spans.extend(matched.iter().map(|(start, end)| {
        Span::new(*start, *end)
            .bg(p.accent.ink().alpha(0.28), 0.0)
            .underline(p.accent.ink())
    }));
    let fg = if !item.enabled {
        p.text_disabled
    } else if item.danger {
        p.danger
    } else {
        p.text_primary
    };
    let text = txt(label.clone(), TYPE_BODY, fg.ink()).spans(spans);
    let mut el = menu_row(item, appearance, 0, menu.has_leading_marks(), Some(text))
        // The field keeps the focus and names the selected entry instead.
        .focusable(false)
        .preserve_focus_on_press(true)
        .role("option")
        .label(label)
        .a11y_selected(selected)
        .hover_group();
    if item.checked {
        el = el.checked(true);
    }
    if selected {
        el = el
            .fill(p.selection.ink())
            .outline(1.5, -1.5, p.focus_ring.ink());
    }
    if search.pins.is_none() {
        return el;
    }
    // The slot is there for every entry, so shortcuts stay in one column.
    let slot = row().size(PIN_W, PIN_W).mr(-PIN_TRIM);
    if !search.can_pin(menu, index) {
        return el.child(slot);
    }
    let pinned = search.is_pinned(menu, index);
    let hint = t_args(
        if pinned { "menu.unpin" } else { "menu.pin" },
        &[("name", item.label.clone())],
    );
    let (icon, ink) = if pinned {
        (&icons::STAR_FILLED, p.accent)
    } else {
        (&icons::STAR, p.text_secondary)
    };
    let mut star = slot
        .key(format!("menu/{}/pin", item.key))
        .center()
        .radius(theme::RADIUS_SM)
        .role("button")
        .label(hint)
        .preserve_focus_on_press(true)
        .hover_fill(p.surface_active.ink())
        .press_fill(p.surface_active.ink())
        .child(super::glyph(icon, 13.0, ink.ink()));
    if !pinned && !selected {
        star = star.group_opacity(0.0, 1.0);
    }
    el.child(bind_pin(index, star))
}

/// The menu drawn inside the window.
pub(super) fn in_window(
    menu: &MenuView,
    search: &MenuSearch,
    window_height: f32,
    appearance: theme::Appearance,
) -> El {
    let (width, height) = frame_size(menu, search);
    // Rune keeps 8pt between an anchored menu and each edge.
    let height = if window_height > 0.0 {
        height.min((window_height - 16.0).max(120.0))
    } else {
        height
    };
    surface(
        menu,
        search,
        appearance,
        bind_window_field,
        |el| el.on_press(|s: &mut AppState, tx: &mut Tx| close(s, tx)),
        |index, el| el.on_press(move |s: &mut AppState, tx: &mut Tx| run(s, index, tx)),
        |index, el| el.on_press(move |s: &mut AppState, tx: &mut Tx| toggle_pin(s, index, tx)),
    )
    .size(width, height)
}

/// The field that hears the keyboard while a native popup shows the menu.
pub(super) fn catcher(
    menu: &MenuView,
    search: &MenuSearch,
    point: Option<(f32, f32)>,
    appearance: theme::Appearance,
) -> El {
    // Where the menu is, so an input method opens next to it.
    let (x, y) = point.unwrap_or_default();
    el().key("menu/catcher")
        .absolute(x, y)
        .size(1.0, 1.0)
        .clip_soft(0.0)
        // Not opacity 0: what is not shown never gets the focus.
        .child(bind_window_field(
            field(menu, search, appearance)
                .placeholder("", Color::TRANSPARENT)
                .color(Color::TRANSPARENT)
                .caret(Color::TRANSPARENT, Color::TRANSPARENT)
                .w(1.0),
        ))
}

fn bind_window_field(field: El) -> El {
    field
        .on_edit_opt(|s: &mut AppState| Some(&mut s.shell.overlays.menu_search.as_mut()?.query))
        .on_input_change(|s: &mut AppState, tx: &mut Tx| {
            let overlays = &mut s.shell.overlays;
            if let (Some(menu), Some(search)) = (&overlays.menu, &mut overlays.menu_search) {
                search.query_changed(menu);
            }
            changed(s, tx);
        })
        .on_key_preview(window_key)
}

// ---- acting on the open menu ---------------------------------------------------

/// Give the menu just opened a search field. `pins` is whether its entries can be
/// pinned: only the file menu's ids mean the same every time.
pub(super) fn attach(s: &mut AppState, pins: bool, tx: &mut Tx) {
    let pins = pins.then(|| pinned_ids(s));
    let formats = formats(s);
    let overlays = &mut s.shell.overlays;
    let Some(menu) = &overlays.menu else {
        return;
    };
    let search = MenuSearch::new(menu, pins, overlays.menu_point.is_none());
    overlays.menu_search = Some(search.with_formats(formats));
    tx.focus_when_shown(FIELD, true);
}

/// The entries of "Copy Path As…", when the open menu has it.
fn formats(s: &AppState) -> Vec<MenuItemView> {
    let menu = s.shell.overlays.menu.as_ref();
    menu.and_then(|menu| {
        menu.items
            .iter()
            .find(|item| item.action == MenuCmd::CopyPathMenu)
    })
    .map(|item| super::copy_as::menu(s, item.target.as_deref(), item.arg.as_deref()).items)
    .unwrap_or_default()
}

/// The context menu as it looks after typing `query`, for the headless scenes.
pub(crate) fn scene(s: &mut AppState, pins: &[&str], query: &str) {
    let menu = super::keys::context_menu_model(s);
    let overlays = &mut s.shell.overlays;
    overlays.open_menu(menu.clone(), Some((430.0, 150.0)), None);
    let formats = formats(s);
    let pins = pins.iter().map(|id| (*id).to_owned()).collect();
    let mut search = MenuSearch::new(&menu, Some(pins), false).with_formats(formats);
    if !query.is_empty() {
        search.query = rune::TextEdit::new(query);
        search.query_changed(&menu);
    }
    s.shell.overlays.menu_search = Some(search);
}

fn pinned_ids(s: &AppState) -> Vec<String> {
    s.config
        .as_ref()
        .map(|file| file.config().context_menu.pinned.clone())
        .unwrap_or_default()
}

/// Whether the open menu is in its own popup rather than in the window.
pub(super) fn is_native(s: &AppState) -> bool {
    !s.floating_menu
        .draws_in_window(s.shell.overlays.menu_serial)
}

/// A key heard by the window's field, visible or not.
fn window_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if is_native(s) {
        // Keys pressed before this one may be waiting in the popup.
        super::floating_menu::poll(s, tx);
    }
    let overlays = &mut s.shell.overlays;
    let (Some(menu), Some(search)) = (&overlays.menu, &mut overlays.menu_search) else {
        // One of those keys closed the menu: this one was still meant for it.
        return true;
    };
    match search.key(menu, ev) {
        Action::Ignored => return false,
        Action::Handled => changed(s, tx),
        Action::Moved => {
            reveal_selected(s, tx);
            changed(s, tx);
        }
        Action::Run(index) => run(s, index, tx),
        Action::Close => close(s, tx),
        Action::TogglePin(index) => toggle_pin(s, index, tx),
        Action::MovePin { index, down } => move_pin(s, index, down, tx),
    }
    true
}

fn reveal_selected(s: &AppState, tx: &mut Tx) {
    let overlays = &s.shell.overlays;
    if let (Some(menu), Some(search)) = (&overlays.menu, &overlays.menu_search)
        && let Some(key) = search.selected_key(menu)
    {
        tx.scroll_into_view_in(LIST, key);
    }
}

/// The query or the selection changed: load what the search needs, and say what is
/// selected when the menu is in a popup, which assistive technology cannot read.
pub(super) fn changed(s: &mut AppState, tx: &mut Tx) {
    request_apps(s);
    if !is_native(s) || !tx.assistive_technology() {
        return;
    }
    let overlays = &s.shell.overlays;
    let (Some(menu), Some(search)) = (&overlays.menu, &overlays.menu_search) else {
        return;
    };
    tx.announce(search.spoken(menu), LiveRegion::Assertive);
}

impl MenuSearch {
    /// "Copy, 2 of 5", or that nothing matches.
    fn spoken(&self, menu: &MenuView) -> String {
        let stops = self.stops(menu);
        let at = self
            .selected
            .and_then(|index| stops.iter().position(|stop| *stop == index));
        match (self.selected, at) {
            (Some(index), Some(at)) => t_args(
                "menu.search.selected",
                &[
                    ("name", self.label(menu, index).0),
                    ("position", (at + 1).to_string()),
                    ("total", stops.len().to_string()),
                ],
            ),
            _ if self.apps_state == Apps::Loading => t("menu.search.loading_apps"),
            _ => t("menu.search.empty"),
        }
    }
}

/// Close the menu and give the focus back to what opened it.
pub(super) fn close(s: &mut AppState, tx: &mut Tx) {
    let native = is_native(s);
    let overlays = &mut s.shell.overlays;
    if overlays.menu.take().is_none() {
        return;
    }
    // Inside the window the menu is a modal, which does this by itself. A press that
    // closed the popup may have moved the focus already.
    if overlays.menu_search.take().is_some()
        && native
        && tx.focus_within(FIELD)
        && let Some(trigger) = overlays.menu_trigger.clone()
    {
        tx.return_focus(trigger, true);
    }
}

/// Run the entry at `index`.
pub(super) fn run(s: &mut AppState, index: usize, tx: &mut Tx) {
    let overlays = &s.shell.overlays;
    let item = match (&overlays.menu, &overlays.menu_search) {
        (Some(menu), Some(search)) => search.item(menu, index),
        (Some(menu), None) => menu.items.get(index),
        (None, _) => None,
    }
    .cloned();
    if item.as_ref().is_some_and(|item| item.submenu.is_some()) {
        super::submenu::open(s, index, false, tx);
        return;
    }
    // Close first: the action may open a dialog or another menu.
    close(s, tx);
    if let Some(item) = item.filter(selectable) {
        run_menu_cmd_on(
            s,
            item.action,
            item.target.as_deref(),
            item.arg.as_deref(),
            tx,
        );
    }
}

/// Pin the entry at `index`, or unpin it.
pub(super) fn toggle_pin(s: &mut AppState, index: usize, tx: &mut Tx) {
    let Some(item) = pinnable(s, index) else {
        return;
    };
    let mut pinned = false;
    if save_pins(s, tx, |menu| {
        pinned = menu.toggle(&item.key);
        true
    }) {
        let key = if pinned {
            "menu.pinned"
        } else {
            "menu.unpinned"
        };
        tx.announce(t_args(key, &[("name", item.label)]), LiveRegion::Polite);
    }
}

/// Move a pinned entry one place among the ones on screen.
pub(super) fn move_pin(s: &mut AppState, index: usize, down: bool, tx: &mut Tx) {
    let Some(item) = pinnable(s, index) else {
        return;
    };
    let overlays = &s.shell.overlays;
    let (Some(menu), Some(search)) = (&overlays.menu, &overlays.menu_search) else {
        return;
    };
    let visible: Vec<String> = search
        .pinned_rows(menu)
        .into_iter()
        .map(|index| menu.items[index].key.clone())
        .collect();
    let visible: Vec<&str> = visible.iter().map(String::as_str).collect();
    let mut place = 0;
    if save_pins(s, tx, |menu| {
        let moved = menu.move_among(&item.key, down, &visible);
        let shown = menu
            .pinned
            .iter()
            .filter(|id| visible.contains(&id.as_str()));
        place = shown
            .take_while(|id| **id != item.key)
            .count()
            .saturating_add(1);
        moved
    }) {
        tx.announce(
            t_args(
                "menu.search.selected",
                &[
                    ("name", item.label),
                    ("position", place.to_string()),
                    ("total", visible.len().to_string()),
                ],
            ),
            LiveRegion::Polite,
        );
    }
}

fn pinnable(s: &AppState, index: usize) -> Option<MenuItemView> {
    let overlays = &s.shell.overlays;
    let (menu, search) = (overlays.menu.as_ref()?, overlays.menu_search.as_ref()?);
    search
        .can_pin(menu, index)
        .then(|| menu.items[index].clone())
}

/// Change the pinned entries in `config.toml` and in the open menu; on a failed write
/// both keep what they had. `change` tells whether it changed anything.
fn save_pins(
    s: &mut AppState,
    tx: &mut Tx,
    change: impl FnOnce(&mut cajonera_core::config::ContextMenu) -> bool,
) -> bool {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return false;
    };
    let previous = file.config().context_menu.clone();
    if !change(&mut file.config_mut().context_menu) {
        return false;
    }
    if let Err(error) = file.save() {
        file.config_mut().context_menu = previous;
        let message = error.to_string();
        s.push_toast(ToastLevel::Error, message);
        return false;
    }
    let pins = pinned_ids(s);
    if let Some(search) = &mut s.shell.overlays.menu_search {
        search.set_pins(pins);
    }
    reveal_selected(s, tx);
    true
}

// ---- applications of "Open with" -------------------------------------------------

/// Worker loading the applications for the menu with this serial and this file.
pub type AppsJob = (u64, PathBuf, super::keys::AppList);

/// Start loading the "Open with" list the first time something is typed, so opening
/// the menu costs nothing more. Windows shows its own dialog instead of a list.
fn request_apps(s: &mut AppState) {
    let overlays = &mut s.shell.overlays;
    let (Some(menu), Some(search)) = (&overlays.menu, &mut overlays.menu_search) else {
        return;
    };
    if search.apps_state != Apps::NotAsked
        || search.query.text.trim().is_empty()
        || !menu
            .items
            .iter()
            .any(|item| item.action == MenuCmd::OpenWith && item.enabled)
    {
        return;
    }
    let serial = overlays.menu_serial;
    if let Some((path, task)) = super::keys::load_open_with(s) {
        s.menu_apps_job = Some((serial, path, task));
        if let Some(search) = &mut s.shell.overlays.menu_search {
            search.apps_state = Apps::Loading;
            search.stamp = next_stamp();
        }
    }
}

/// Put a finished "Open with" list into the menu that asked for it.
pub(crate) fn poll_apps(s: &mut AppState) -> bool {
    let Some((serial, path, mut task)) = s.menu_apps_job.take() else {
        return false;
    };
    if serial != s.shell.overlays.menu_serial {
        return false;
    }
    let Some(result) = task.take() else {
        s.menu_apps_job = Some((serial, path, task));
        return false;
    };
    show_apps(s, &path, &result.unwrap_or_default());
    true
}

fn show_apps(s: &mut AppState, path: &Path, apps: &[(String, String)]) {
    let overlays = &mut s.shell.overlays;
    if let (Some(menu), Some(search)) = (&overlays.menu, &mut overlays.menu_search) {
        let items = apps
            .iter()
            .map(|(id, name)| super::devices::open_with_entry(id, name, path, MenuCmd::OpenWithApp))
            .collect();
        search.set_apps(menu, items);
    }
}

#[cfg(test)]
#[path = "menu_search_tests.rs"]
mod tests;
