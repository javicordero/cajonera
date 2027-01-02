//! PC-wide global file & folder search overlay (`Ctrl+P`).
//!
//! A large, Spotlight-style modal palette backed by `cajonera-core`'s sharded
//! parallel `GlobalIndex`. Supports sub-millisecond multi-token and path
//! queries, category filter pills, match highlighting, keyboard-first
//! navigation (`↑/↓`, `PageUp/PageDown`, `Tab`, `Enter`, `Ctrl+Enter`,
//! `Shift+Enter`, `Ctrl+R`, `Esc`), and live progress while indexing.

use std::borrow::Cow;
use std::path::Path;

use cajonera_core::{
    Command, EntryKind, FileEntry, Generation, GlobalFilter, GlobalHit, GlobalIndexStatus,
    GlobalSearchQuery, GlobalSearchResult, MetaState, MimeInfo, MimeSource, config::ShortcutAction,
    search::DEFAULT_GLOBAL_LIMIT,
};
use rune::{El, Key, KeyEvent, ScrollSpec, Tx, col, el, row};
use rune_kit::ScrollBar as _;

use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::theme::{
    self, TYPE_BODY_MEDIUM, TYPE_HEADING, TYPE_MICRO, TYPE_SMALL, TYPE_SMALL_MEDIUM,
};
use crate::views::files::FilesHost;
use crate::views::{Ink, files, glyph, hairline, icons, mono, txt};

/// Fixed overlay chords, labelled with the platform's primary modifier.
const NEW_TAB_KEYS: &str = if cfg!(target_os = "macos") {
    "⌘+↵"
} else {
    "Ctrl+↵"
};
const REINDEX_KEYS: &str = if cfg!(target_os = "macos") {
    "⌘+R"
} else {
    "Ctrl+R"
};

/// How many of the most used files and folders are proposed before typing.
const PROPOSALS: usize = 12;

/// Fixed visual height of one result row in the virtualized list.
const RESULT_ROW_H: f32 = 52.0;

/// UI state of the `Ctrl+P` PC-wide search overlay.
#[derive(Clone, Debug, Default)]
pub struct QuickOpenState {
    pub open: bool,
    pub query: rune::TextEdit,
    pub filter: GlobalFilter,
    pub generation: Generation,
    pub hits: Vec<GlobalHit>,
    pub total_matches: u64,
    pub elapsed_us: u64,
    pub index_status: GlobalIndexStatus,
    pub selected: usize,
    pub results_version: u64,
    pub last_query_text: String,
}

impl QuickOpenState {
    pub fn reset_results(&mut self) {
        self.hits.clear();
        self.total_matches = 0;
        self.elapsed_us = 0;
        self.selected = 0;
        self.results_version = self.results_version.wrapping_add(1);
    }
}

/// Open (or toggle) the `Ctrl+P` global search overlay.
pub(crate) fn toggle(s: &mut AppState, tx: &mut Tx) {
    if s.quick_open.open {
        close(s, tx);
    } else {
        open(s, tx);
    }
}

/// Open the `Ctrl+P` global search overlay, focus its input, and warm the PC index.
pub(crate) fn open(s: &mut AppState, tx: &mut Tx) {
    s.shell.overlays.menu = None;
    s.shell.overlays.task_center = false;
    s.shell.overlays.layouts_open = false;
    super::tag_panel::close(s);
    s.quick_open.open = true;
    s.quick_open.query.anchor = 0;
    s.quick_open.query.focus = s.quick_open.query.text.len();
    s.send(Command::EnsureGlobalIndex {
        force_rebuild: false,
    });
    dispatch_query(s);
    tx.focus_when_shown("quick-open/input", true);
}

/// Close the `Ctrl+P` overlay and return focus to the active file view.
pub(crate) fn close(s: &mut AppState, tx: &mut Tx) {
    if !s.quick_open.open {
        return;
    }
    s.quick_open.open = false;
    s.quick_open.reset_results();
    s.quick_open.index_status = GlobalIndexStatus::default();
    s.send(Command::CloseGlobalSearch);
    super::keys::focus_file_view(s, tx);
}

/// Whether an empty field proposes what is opened most instead of only explaining itself.
fn proposes(s: &AppState) -> bool {
    crate::usage::enabled(s) && !s.usage.log.is_empty()
}

/// Trigger a fresh query whenever the input text or filter changes.
pub(crate) fn dispatch_query(s: &mut AppState) {
    let text = s.quick_open.query.text.clone();
    s.quick_open.last_query_text = text.clone();
    s.quick_open.selected = 0;

    let typed = !text.trim().is_empty();
    if !typed && !proposes(s) {
        s.quick_open.reset_results();
        s.send(Command::CancelGlobalSearch);
        return;
    }

    let generation = s.generations.next();
    s.quick_open.generation = generation;
    let query = GlobalSearchQuery {
        text,
        filter: s.quick_open.filter,
        active_dir: s.active_folder().map(Path::to_path_buf),
        show_hidden: s.show_hidden,
        smart_case: true,
        limit: if typed {
            DEFAULT_GLOBAL_LIMIT
        } else {
            PROPOSALS
        },
        usage: match crate::usage::enabled(s) {
            true => s.usage.log.clone(),
            false => Default::default(),
        },
    };
    s.send(Command::GlobalSearch { generation, query });
}

/// Apply an index progress update from core.
pub(crate) fn on_index_progress(s: &mut AppState, status: GlobalIndexStatus) {
    if s.quick_open.open {
        s.quick_open.index_status = status;
    }
}

/// Apply query results from core, dropping stale generations.
pub(crate) fn on_results(s: &mut AppState, generation: Generation, result: GlobalSearchResult) {
    if !s.quick_open.open || generation != s.quick_open.generation {
        return;
    }
    // The same query runs again when the index changes. A row the user moved to stays
    // selected, so Enter never opens another one that took its place.
    let selected = s.quick_open.hits.get(s.quick_open.selected);
    if let Some(path) = selected.map(|hit| hit.path.as_path())
        && s.quick_open.selected > 0
        && let Some(row) = result.hits.iter().position(|hit| hit.path == path)
    {
        s.quick_open.selected = row;
    }
    s.quick_open.hits = result.hits;
    s.quick_open.total_matches = result.total_matches;
    s.quick_open.elapsed_us = result.elapsed_us;
    s.quick_open.index_status.indexed_entries = result.indexed_entries;
    s.quick_open.index_status.indexing = result.indexing;
    if s.quick_open.hits.is_empty() {
        s.quick_open.selected = 0;
    } else if s.quick_open.selected >= s.quick_open.hits.len() {
        s.quick_open.selected = s.quick_open.hits.len() - 1;
    }
    s.quick_open.results_version = s.quick_open.results_version.wrapping_add(1);
}

fn set_filter(s: &mut AppState, filter: GlobalFilter, tx: &mut Tx) {
    if s.quick_open.filter != filter {
        s.quick_open.filter = filter;
        dispatch_query(s);
    }
    tx.focus("quick-open/input", false);
}

fn cycle_filter(s: &mut AppState, forward: bool, tx: &mut Tx) {
    let all = GlobalFilter::ALL;
    let cur = all
        .iter()
        .position(|&f| f == s.quick_open.filter)
        .unwrap_or(0);
    let next = if forward {
        (cur + 1) % all.len()
    } else if cur == 0 {
        all.len() - 1
    } else {
        cur - 1
    };
    set_filter(s, all[next], tx);
}

fn move_selection(s: &mut AppState, delta: isize, tx: &mut Tx) {
    let len = s.quick_open.hits.len();
    if len == 0 {
        s.quick_open.selected = 0;
        return;
    }
    let next = (s.quick_open.selected as isize + delta).clamp(0, len as isize - 1) as usize;
    s.quick_open.selected = next;
    tx.scroll_into_view_in("quick-open/scroll", format!("quick-open/hit/{next}"));
}

/// Open the hit at `index`: directories navigate in the active pane, files launch externally.
pub(crate) fn activate_hit(s: &mut AppState, index: usize, tx: &mut Tx) {
    let Some(hit) = s.quick_open.hits.get(index).cloned() else {
        return;
    };
    close(s, tx);
    if hit.kind == EntryKind::Dir {
        s.clear_search();
        if let Some(pane) = s.active_pane_id() {
            s.open_path(pane, hit.path, true);
            crate::usage::chosen(s, pane);
        }
    } else {
        s.clear_search();
        if let Some(pane) = s.active_pane_id() {
            s.open_item(pane, &hit.path, false);
        }
    }
}

/// Navigate to the hit's parent folder (or the folder itself) and select the file.
pub(crate) fn reveal_hit(s: &mut AppState, index: usize, tx: &mut Tx) {
    let Some(hit) = s.quick_open.hits.get(index).cloned() else {
        return;
    };
    close(s, tx);
    let target_dir = if hit.kind == EntryKind::Dir {
        hit.path.clone()
    } else {
        hit.path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| hit.path.clone())
    };
    s.clear_search();
    if let Some(pane) = s.active_pane_id() {
        s.open_path(pane, target_dir, true);
        if hit.kind != EntryKind::Dir
            && let Some(files) = s.files.get_mut(&pane)
        {
            files.files_mut().selection.select_only(&hit.path);
        }
    }
}

/// Open the hit's folder (or parent folder for files) in a new tab.
pub(crate) fn open_hit_new_tab(s: &mut AppState, index: usize, tx: &mut Tx) {
    let Some(hit) = s.quick_open.hits.get(index).cloned() else {
        return;
    };
    close(s, tx);
    let target_dir = if hit.kind == EntryKind::Dir {
        hit.path.clone()
    } else {
        hit.path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| hit.path.clone())
    };
    s.clear_search();
    let view = s.default_view();
    s.exit_virtual_views();
    s.workspace.open_tab(&target_dir, view);
    s.mark_session_dirty();
    s.activate_visible_panes();
    s.sync_shell();
    if hit.kind == EntryKind::Dir
        && let Some(pane) = s.active_pane_id()
    {
        crate::usage::chosen(s, pane);
    }
}

fn handle_key(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    // The chord that opens the overlay is configurable and also closes it.
    if super::keys::chord_from_event(ev)
        .is_some_and(|chord| chord == s.keymap.chord(ShortcutAction::QuickOpen))
    {
        close(s, tx);
        return true;
    }
    let mods = ev.mods;
    let primary = mods.cmd || mods.ctrl;
    match &ev.key {
        Key::Escape => {
            close(s, tx);
            true
        }
        Key::Command('r' | 'R') if primary && !mods.shift && !mods.alt => {
            s.send(Command::EnsureGlobalIndex {
                force_rebuild: true,
            });
            true
        }
        Key::Down => {
            move_selection(s, 1, tx);
            true
        }
        Key::Up => {
            move_selection(s, -1, tx);
            true
        }
        Key::PageDown => {
            move_selection(s, 8, tx);
            true
        }
        Key::PageUp => {
            move_selection(s, -8, tx);
            true
        }
        Key::Tab => {
            cycle_filter(s, !mods.shift, tx);
            true
        }
        Key::Enter => {
            let idx = s.quick_open.selected;
            if !s.quick_open.hits.is_empty() {
                if mods.ctrl || mods.cmd {
                    open_hit_new_tab(s, idx, tx);
                } else if mods.shift {
                    reveal_hit(s, idx, tx);
                } else {
                    activate_hit(s, idx, tx);
                }
            }
            true
        }
        _ => false,
    }
}

/// Width, height and distance from the top of the card, which the command palette shares.
pub(super) fn card_size(s: &AppState) -> (f32, f32, f32) {
    let (win_w, win_h) = s.window_size.get();
    let height = (win_h - 112.0).clamp(380.0, 580.0);
    (
        (win_w - 64.0).clamp(520.0, 760.0),
        height,
        ((win_h - height) * 0.28).clamp(36.0, 96.0),
    )
}

pub(super) fn scrim_alpha(appearance: theme::Appearance) -> f32 {
    if appearance.is_dark() {
        theme::SCRIM_STRONG
    } else {
        0.40
    }
}

/// Render the `Ctrl+P` PC-wide search modal overlay.
pub(super) fn view(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let (card_w, card_h, top_offset) = card_size(s);

    let card = col()
        .key("overlay/quick-open/card")
        .w(card_w)
        .h(card_h)
        .mt(top_offset)
        .radius(theme::RADIUS_XL)
        .clip_rounded(theme::RADIUS_XL)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border_strong.ink())
        .role("dialog")
        .label(t("quick_open.title"))
        .key_layer(handle_key)
        .child(search_header(s, appearance))
        .child(hairline(p.border_subtle.ink()))
        .child(filter_bar(s, appearance))
        .child(hairline(p.border_subtle.ink()))
        .child(results_area(s, appearance))
        .child(hairline(p.border_subtle.ink()))
        .child(footer_bar(appearance));

    el().key("overlay/quick-open")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(
            el().key("overlay/quick-open/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(scrim_alpha(appearance)))
                .on_press(|s: &mut AppState, tx: &mut Tx| close(s, tx)),
        )
        .child(row().w_full().h_full().justify_center().child(card))
}

fn search_header(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let has_query = !s.quick_open.query.text.is_empty();
    let indexing = s.quick_open.index_status.indexing;

    let input = rune::text_input(&s.quick_open.query, TYPE_HEADING.rune())
        .key("quick-open/input")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .h(30.0)
        .pt(3.0)
        .color(p.text_primary.ink())
        .placeholder(t("quick_open.placeholder"), p.text_muted.ink())
        .autofocus()
        .label(t("quick_open.placeholder"))
        .on_edit_opt(|s: &mut AppState| Some(&mut s.quick_open.query))
        .on_input_change(|s: &mut AppState, _| dispatch_query(s))
        .on_key_preview(handle_key)
        .on_submit(|s: &mut AppState, tx: &mut Tx| {
            if !s.quick_open.hits.is_empty() {
                activate_hit(s, s.quick_open.selected, tx);
            }
        });

    let mut header = row()
        .key("quick-open/header")
        .w_full()
        .h(56.0)
        .px(16.0)
        .gap(12.0)
        .center_y()
        .fill(p.surface_inset.ink())
        .child(
            glyph(
                &icons::SEARCH,
                20.0,
                if has_query || indexing {
                    p.accent.ink()
                } else {
                    p.text_muted.ink()
                },
            )
            .a11y_hidden(),
        )
        .child(input);

    if has_query {
        header = header.child(
            row()
                .key("quick-open/clear")
                .size(26.0, 26.0)
                .center()
                .radius(theme::RADIUS_SM)
                .focusable(true)
                .role("button")
                .label(t("common.close"))
                .help(t("quick_open.clear"))
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .cursor(rune::Cursor::Pointer)
                .on_press(|s: &mut AppState, tx: &mut Tx| {
                    s.quick_open.query.text.clear();
                    s.quick_open.query.anchor = 0;
                    s.quick_open.query.focus = 0;
                    dispatch_query(s);
                    tx.focus("quick-open/input", false);
                })
                .child(glyph(&icons::CLOSE, 13.0, p.text_muted.ink())),
        );
    }

    header = header
        .child(
            row()
                .key("quick-open/reindex")
                .size(28.0, 28.0)
                .center()
                .radius(theme::RADIUS_SM)
                .focusable(true)
                .role("button")
                .label(t("quick_open.reindex"))
                .help(t_args(
                    "quick_open.reindex_help",
                    &[("shortcut", REINDEX_KEYS.to_owned())],
                ))
                .hover_fill(p.surface_hover.ink())
                .press_fill(p.surface_active.ink())
                .cursor(rune::Cursor::Pointer)
                .on_press(|s: &mut AppState, tx: &mut Tx| {
                    s.send(Command::EnsureGlobalIndex {
                        force_rebuild: true,
                    });
                    tx.focus("quick-open/input", false);
                })
                .child(glyph(
                    &icons::RELOAD,
                    14.0,
                    if indexing {
                        p.accent.ink()
                    } else {
                        p.text_muted.ink()
                    },
                )),
        )
        .child(keycap("ESC", appearance));

    header
}

fn filter_bar(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let active_filter = s.quick_open.filter;

    let mut pills = row().gap(4.0).center_y().grow(1.0).shrink();
    for filter in GlobalFilter::ALL {
        let selected = filter == active_filter;
        let label = t(filter_label_key(filter));
        let mut pill = row()
            .key(format!("quick-open/filter/{}", filter_id(filter)))
            .h(24.0)
            .px(8.0)
            .center_y()
            .radius(theme::RADIUS_SM)
            .role("tab")
            .a11y_selected(selected)
            .label(label.clone())
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut AppState, tx: &mut Tx| set_filter(s, filter, tx))
            .child(txt(
                label,
                if selected {
                    TYPE_SMALL_MEDIUM
                } else {
                    TYPE_SMALL
                },
                if selected {
                    p.accent.ink()
                } else {
                    p.text_secondary.ink()
                },
            ));
        if selected {
            pill = pill
                .fill(p.accent_muted.ink())
                .border(1.0, p.accent.ink().alpha(0.45));
        } else {
            pill = pill.hover_fill(p.surface_hover.ink());
        }
        pills = pills.child(pill);
    }

    let stats_el = status_pill(s, appearance);

    row()
        .key("quick-open/filters")
        .w_full()
        .h(38.0)
        .px(14.0)
        .gap(8.0)
        .center_y()
        .fill(p.surface.ink())
        .child(pills)
        .child(stats_el)
}

fn status_pill(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let qo = &s.quick_open;
    let has_query = !qo.query.text.trim().is_empty();

    let mut strip = row().key("quick-open/stats").gap(6.0).center_y();
    if qo.index_status.indexing {
        strip = strip.child(el().size(6.0, 6.0).radius(3.0).fill(p.accent.ink()));
    }

    let text_str = if has_query && !qo.hits.is_empty() {
        let elapsed = format_elapsed(qo.elapsed_us);
        let indexed = format_count(qo.index_status.indexed_entries);
        let matches = format_count(qo.total_matches);
        if qo.index_status.indexing {
            format!("{matches} · {elapsed} · {indexed}…")
        } else {
            format!("{matches} · {elapsed} · {indexed}")
        }
    } else if qo.index_status.indexing {
        t_args(
            "quick_open.indexing",
            &[("count", format_count(qo.index_status.indexed_entries))],
        )
    } else if qo.index_status.indexed_entries > 0 {
        t_args(
            "quick_open.indexed_ready",
            &[("count", format_count(qo.index_status.indexed_entries))],
        )
    } else {
        t("quick_open.preparing")
    };

    strip.child(mono(text_str, TYPE_MICRO, p.text_muted.ink()))
}

fn results_area(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let qo = &s.quick_open;
    let trimmed = qo.query.text.trim();

    if trimmed.is_empty() && qo.hits.is_empty() {
        let opening = qo.index_status.indexed_entries == 0 && !qo.index_status.indexing;
        if opening && proposes(s) {
            // The proposals are about to arrive: do not flash the explanation.
            return el().w_full().grow(1.0).fill(p.bg.ink());
        }
        return empty_prompt(s, appearance);
    }

    if qo.hits.is_empty() {
        return no_matches_state(s, trimmed, appearance);
    }

    let count = qo.hits.len();
    let version = qo.results_version;
    let selected_idx = qo.selected;
    let query_tokens: Vec<String> = trimmed
        .replace('\\', "/")
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let home = s.home.clone();

    let rows = col()
        .key("quick-open/list")
        .w_full()
        .px(8.0)
        .py(6.0)
        .role("listbox")
        .label(t("quick_open.title"))
        .virtual_rows(
            count,
            RESULT_ROW_H,
            |_s: &AppState, index: usize| Cow::Owned(format!("quick-open/row/{index}")),
            move |s: &AppState, index: usize| match s.quick_open.hits.get(index) {
                Some(hit) => result_row(
                    s,
                    index,
                    hit,
                    index == selected_idx,
                    &query_tokens,
                    home.as_deref(),
                    appearance,
                ),
                None => row().h(RESULT_ROW_H),
            },
        )
        .virtual_rows_version(version);

    let list = col()
        .key("quick-open/scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(p.bg.ink())
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(rows)
        .scroll_bar_styled(p.scroll_bar_style());
    if !trimmed.is_empty() {
        return list;
    }
    let title = txt(
        t("quick_open.most_used"),
        TYPE_SMALL_MEDIUM,
        p.text_muted.ink(),
    );
    col()
        .key("quick-open/most-used")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(p.bg.ink())
        .child(row().px(18.0).pt(10.0).child(title))
        .child(list)
}

fn empty_prompt(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let indexed = s.quick_open.index_status.indexed_entries;
    let indexing = s.quick_open.index_status.indexing;

    let mut content = col()
        .key("quick-open/empty")
        .w_full()
        .grow(1.0)
        .center()
        .px(32.0)
        .gap(12.0)
        .fill(p.bg.ink())
        .child(
            row()
                .size(48.0, 48.0)
                .center()
                .radius(theme::RADIUS_XL)
                .fill(p.accent_muted.ink())
                .child(glyph(&icons::SEARCH, 22.0, p.accent.ink())),
        )
        .child(txt(
            t("quick_open.empty_title"),
            TYPE_HEADING,
            p.text_primary.ink(),
        ))
        .child(
            txt(
                t("quick_open.empty_hint"),
                TYPE_SMALL,
                p.text_secondary.ink(),
            )
            .wrap(),
        );

    let tips = row()
        .gap(8.0)
        .center_y()
        .mt(4.0)
        .child(example_chip("budget 2026", appearance))
        .child(example_chip("src/main.rs", appearance))
        .child(example_chip(".pdf", appearance));

    content = content.child(tips);

    if indexed > 0 || indexing {
        let status_label = if indexing {
            t_args("quick_open.indexing", &[("count", format_count(indexed))])
        } else {
            t_args(
                "quick_open.indexed_ready",
                &[("count", format_count(indexed))],
            )
        };
        content = content.child(
            row()
                .mt(6.0)
                .px(10.0)
                .py(4.0)
                .gap(6.0)
                .center_y()
                .radius(theme::RADIUS_MD)
                .fill(p.surface.ink())
                .border(1.0, p.border_subtle.ink())
                .child(el().size(6.0, 6.0).radius(3.0).fill(if indexing {
                    p.accent.ink()
                } else {
                    p.success.ink()
                }))
                .child(mono(status_label, TYPE_MICRO, p.text_muted.ink())),
        );
    }

    content
}

fn example_chip(sample: &str, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let sample_owned = sample.to_owned();
    row()
        .px(8.0)
        .py(4.0)
        .radius(theme::RADIUS_SM)
        .fill(p.surface.ink())
        .border(1.0, p.border_subtle.ink())
        .hover_fill(p.surface_hover.ink())
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            s.quick_open.query.text = sample_owned.clone();
            let end = s.quick_open.query.text.len();
            s.quick_open.query.anchor = end;
            s.quick_open.query.focus = end;
            dispatch_query(s);
            tx.focus("quick-open/input", false);
        })
        .child(mono(sample.to_owned(), TYPE_MICRO, p.text_secondary.ink()))
}

fn no_matches_state(s: &AppState, query: &str, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let indexing = s.quick_open.index_status.indexing;
    let subtitle = if indexing {
        t("quick_open.no_matches_indexing")
    } else if s.quick_open.filter != GlobalFilter::All {
        t("quick_open.no_matches_filter")
    } else {
        t("quick_open.no_matches_hint")
    };

    col()
        .key("quick-open/no-matches")
        .w_full()
        .grow(1.0)
        .center()
        .px(32.0)
        .gap(8.0)
        .fill(p.bg.ink())
        .child(txt(
            t_args("quick_open.no_matches", &[("query", query.to_owned())]),
            TYPE_BODY_MEDIUM,
            p.text_primary.ink(),
        ))
        .child(txt(subtitle, TYPE_SMALL, p.text_muted.ink()))
}

fn result_row(
    s: &AppState,
    index: usize,
    hit: &GlobalHit,
    selected: bool,
    query_tokens: &[String],
    home: Option<&Path>,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let name = hit.name.to_string_lossy().into_owned();
    let parent_display = format_parent_path(&hit.path, home);
    let kind_badge = kind_badge_label(hit);

    let entry = global_hit_entry(hit);
    let icon_box = row()
        .size(32.0, 32.0)
        .center()
        .radius(theme::RADIUS_MD)
        .fill(if selected {
            p.accent_muted.ink()
        } else {
            p.surface.ink()
        })
        .child(
            files::entry_icon(s, &entry, 20.0)
                .a11y_hidden()
                .key(format!("quick-open/hit/{index}/icon")),
        );

    let name_line = highlighted_name(&name, query_tokens, appearance);
    let texts = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(2.0)
        .child(name_line)
        .child(
            txt(parent_display, TYPE_MICRO, p.text_muted.ink())
                .shrink()
                .truncate(),
        );

    let mut trailing = row().gap(6.0).center_y();
    if let Some(badge_text) = kind_badge {
        trailing = trailing.child(
            row()
                .px(6.0)
                .py(2.0)
                .radius(theme::RADIUS_SM)
                .fill(if selected {
                    p.surface_active.ink()
                } else {
                    p.surface.ink()
                })
                .child(mono(badge_text, TYPE_MICRO, p.text_secondary.ink())),
        );
    }
    if selected {
        trailing = trailing.child(keycap("↵", appearance));
    }

    let mut inner = row()
        .key(format!("quick-open/hit/{index}"))
        .w_full()
        .h(RESULT_ROW_H - 4.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(theme::RADIUS_MD)
        .role("option")
        .a11y_selected(selected)
        .label(name)
        .help(hit.path.display().to_string())
        .cursor(rune::Cursor::Pointer)
        .on_press(move |s: &mut AppState, tx: &mut Tx| {
            s.quick_open.selected = index;
            let mods = tx.mods();
            if mods.ctrl || mods.cmd {
                open_hit_new_tab(s, index, tx);
            } else if mods.shift {
                reveal_hit(s, index, tx);
            } else {
                activate_hit(s, index, tx);
            }
        });

    if selected {
        inner = inner
            .fill(p.selection.ink())
            .border_sides([0.0, 0.0, 0.0, 2.0], p.accent.ink());
    } else {
        inner = inner
            .hover_fill(p.surface_hover.ink())
            .press_fill(p.surface_active.ink());
    }

    inner = inner.child(icon_box).child(texts).child(trailing);

    row().w_full().h(RESULT_ROW_H).py(2.0).child(inner)
}

/// Build a horizontal row of text runs highlighting matched token substrings.
fn highlighted_name(name: &str, tokens: &[String], appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    if tokens.is_empty() || !name.is_ascii() {
        return txt(name.to_owned(), TYPE_BODY_MEDIUM, p.text_primary.ink())
            .shrink()
            .truncate();
    }
    let lower = name.to_ascii_lowercase();
    let mut marks = vec![false; name.len()];
    let mut any = false;
    for tok in tokens {
        if tok.is_empty() || tok.contains('/') {
            continue;
        }
        if let Some(pos) = lower.find(tok.as_str()) {
            let end = (pos + tok.len()).min(name.len());
            for m in &mut marks[pos..end] {
                *m = true;
            }
            any = true;
        }
    }
    if !any {
        return txt(name.to_owned(), TYPE_BODY_MEDIUM, p.text_primary.ink())
            .shrink()
            .truncate();
    }

    let mut line = row().shrink().center_y();
    let mut i = 0;
    while i < name.len() {
        let matched = marks[i];
        let mut j = i + 1;
        while j < name.len() && marks[j] == matched {
            j += 1;
        }
        let seg = &name[i..j];
        if matched {
            line = line.child(
                row()
                    .px(1.5)
                    .radius(2.0)
                    .fill(p.accent_muted.ink())
                    .child(txt(seg.to_owned(), TYPE_BODY_MEDIUM, p.accent.ink())),
            );
        } else {
            line = line.child(txt(seg.to_owned(), TYPE_BODY_MEDIUM, p.text_primary.ink()));
        }
        i = j;
    }
    line
}

fn footer_bar(appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    row()
        .key("quick-open/footer")
        .w_full()
        .h(34.0)
        .px(14.0)
        .gap(14.0)
        .center_y()
        .fill(p.surface.ink())
        .child(shortcut_hint(
            "↑↓",
            t("quick_open.hint_navigate"),
            appearance,
        ))
        .child(shortcut_hint("↵", t("quick_open.hint_open"), appearance))
        .child(shortcut_hint(
            NEW_TAB_KEYS,
            t("quick_open.hint_new_tab"),
            appearance,
        ))
        .child(shortcut_hint(
            "Shift+↵",
            t("quick_open.hint_reveal"),
            appearance,
        ))
        .child(shortcut_hint(
            "Tab",
            t("quick_open.hint_filter"),
            appearance,
        ))
        .child(el().grow(1.0))
        .child(shortcut_hint(
            REINDEX_KEYS,
            t("quick_open.hint_reindex"),
            appearance,
        ))
}

pub(super) fn shortcut_hint(keys: &str, label: String, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    row()
        .gap(5.0)
        .center_y()
        .child(keycap(keys, appearance))
        .child(txt(label, TYPE_MICRO, p.text_muted.ink()))
}

pub(super) fn keycap(label: &str, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    row()
        .px(5.0)
        .py(1.5)
        .radius(theme::RADIUS_SM)
        .fill(p.surface_active.ink())
        .border(1.0, p.border.ink())
        .child(mono(label.to_owned(), TYPE_MICRO, p.text_secondary.ink()))
}

fn global_hit_entry(hit: &GlobalHit) -> FileEntry {
    let mime_text = match hit.kind {
        EntryKind::Dir => Some("inode/directory".to_owned()),
        EntryKind::Symlink => Some("inode/symlink".to_owned()),
        EntryKind::File => mime_guess::from_path(&hit.path)
            .first()
            .map(|found| found.essence_str().to_owned()),
        EntryKind::Other => None,
    };
    FileEntry {
        id: 0,
        parent: cajonera_core::FileEntry::split_path(std::path::Path::new(&(hit.path.clone()))).0,
        name: cajonera_core::FileEntry::split_path(std::path::Path::new(&(hit.path.clone()))).1,
        kind: hit.kind,
        hidden: hit.name.to_string_lossy().starts_with('.'),
        readonly: false,
        size: None,
        modified: None,
        mime: mime_text.map(|text| MimeInfo {
            mime: text.into(),
            source: MimeSource::Extension,
        }),
        icon: Default::default(),
        meta: MetaState::Ready,
        extra: None,
    }
}

fn kind_badge_label(hit: &GlobalHit) -> Option<String> {
    if hit.kind == EntryKind::Dir {
        return Some(t("quick_open.badge_folder"));
    }
    hit.path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.len() <= 6)
        .map(|e| e.to_ascii_uppercase())
}

fn format_parent_path(path: &Path, home: Option<&Path>) -> String {
    let Some(parent) = path.parent() else {
        return String::new();
    };
    if let Some(home) = home
        && let Ok(rel) = parent.strip_prefix(home)
    {
        if rel.as_os_str().is_empty() {
            return "~".to_owned();
        }
        return format!("~{}{}", std::path::MAIN_SEPARATOR, rel.display());
    }
    parent.display().to_string()
}

fn format_elapsed(us: u64) -> String {
    if us < 100 {
        "< 0.1 ms".to_owned()
    } else if us < 10_000 {
        format!("{:.1} ms", us as f64 / 1000.0)
    } else {
        format!("{} ms", us / 1000)
    }
}

fn format_count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().enumerate() {
        let remaining = s.len() - idx;
        if idx > 0 && remaining.is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

const fn filter_label_key(filter: GlobalFilter) -> &'static str {
    match filter {
        GlobalFilter::All => "quick_open.filter.all",
        GlobalFilter::Folders => "quick_open.filter.folders",
        GlobalFilter::Files => "quick_open.filter.files",
        GlobalFilter::Images => "quick_open.filter.images",
        GlobalFilter::Documents => "quick_open.filter.documents",
        GlobalFilter::Videos => "quick_open.filter.videos",
        GlobalFilter::Audio => "quick_open.filter.audio",
        GlobalFilter::Archives => "quick_open.filter.archives",
    }
}

const fn filter_id(filter: GlobalFilter) -> &'static str {
    match filter {
        GlobalFilter::All => "all",
        GlobalFilter::Folders => "folders",
        GlobalFilter::Files => "files",
        GlobalFilter::Images => "images",
        GlobalFilter::Documents => "documents",
        GlobalFilter::Videos => "videos",
        GlobalFilter::Audio => "audio",
        GlobalFilter::Archives => "archives",
    }
}

/// Only opening Quick Open or running a search should start the PC index.
pub(crate) fn poll(s: &mut AppState) {
    if s.quick_open.open && s.quick_open.query.text != s.quick_open.last_query_text {
        dispatch_query(s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn poll_only_dispatches_changed_queries_while_open() {
        let mut s = AppState::default();
        s.quick_open.query.text = "report".into();
        poll(&mut s);
        assert!(s.quick_open.last_query_text.is_empty());

        s.quick_open.open = true;
        poll(&mut s);
        assert_eq!(s.quick_open.last_query_text, "report");
        let generation = s.quick_open.generation;
        poll(&mut s);
        assert_eq!(s.quick_open.generation, generation);
    }

    #[test]
    fn an_empty_field_asks_for_the_most_used_only_when_there_are_some() {
        let mut s = AppState::default();
        let mut tx = Tx::default();
        let hits = |s: &mut AppState, tx: &mut Tx| {
            s.quick_open.query.text.clear();
            let before = s.quick_open.generation;
            open(s, tx);
            before != s.quick_open.generation
        };
        assert!(!hits(&mut s, &mut tx), "nothing to propose");
        crate::usage::opened(&mut s, &std::env::temp_dir().join("plan.md"));
        assert!(hits(&mut s, &mut tx));
        // Clearing the text asks again, and so does another category.
        s.quick_open.query.text = "plan".into();
        dispatch_query(&mut s);
        let typed = s.quick_open.generation;
        s.quick_open.query.text.clear();
        dispatch_query(&mut s);
        let cleared = s.quick_open.generation;
        assert_ne!(cleared, typed);
        cycle_filter(&mut s, true, &mut tx);
        assert_ne!(s.quick_open.generation, cleared);
    }

    #[test]
    fn format_elapsed_and_count_are_readable() {
        assert_eq!(format_elapsed(42), "< 0.1 ms");
        assert_eq!(format_elapsed(640), "0.6 ms");
        assert_eq!(format_elapsed(14_500), "14 ms");
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(999), "999");
        assert_eq!(format_count(412_840), "412,840");
        assert_eq!(format_count(3_855_473), "3,855,473");
    }

    #[test]
    fn ctrl_p_opens_cycles_filters_navigates_and_closes_on_escape() {
        let mut s = AppState::default();
        let mut tx = Tx::default();

        toggle(&mut s, &mut tx);
        assert!(s.quick_open.open);
        assert_eq!(s.quick_open.filter, GlobalFilter::All);

        // Populate hits and verify navigation clamps cleanly.
        s.quick_open.hits = vec![
            GlobalHit {
                path: PathBuf::from("/tmp/a.txt"),
                name: "a.txt".into(),
                kind: EntryKind::File,
                score: 100,
            },
            GlobalHit {
                path: PathBuf::from("/tmp/b.txt"),
                name: "b.txt".into(),
                kind: EntryKind::File,
                score: 90,
            },
        ];
        move_selection(&mut s, 1, &mut tx);
        assert_eq!(s.quick_open.selected, 1);
        move_selection(&mut s, 10, &mut tx);
        assert_eq!(s.quick_open.selected, 1);
        move_selection(&mut s, -10, &mut tx);
        assert_eq!(s.quick_open.selected, 0);

        // An update of the same query keeps the chosen row, wherever it is now.
        move_selection(&mut s, 1, &mut tx);
        let mut hits = s.quick_open.hits.clone();
        let newer = GlobalHit {
            path: PathBuf::from("/tmp/newer.txt"),
            ..hits[0].clone()
        };
        hits.insert(0, newer);
        let result = |hits| GlobalSearchResult {
            hits,
            ..Default::default()
        };
        let generation = s.quick_open.generation;
        on_results(&mut s, generation, result(hits.clone()));
        assert_eq!(s.quick_open.selected, 2);
        // Gone: the closest row. The first row is the default, not a choice.
        on_results(&mut s, generation, result(hits[..2].to_vec()));
        assert_eq!(s.quick_open.selected, 1);
        s.quick_open.selected = 0;
        on_results(&mut s, generation, result(hits[1..].to_vec()));
        assert_eq!(s.quick_open.selected, 0);

        // Tab cycles filters forward and backward.
        cycle_filter(&mut s, true, &mut tx);
        assert_eq!(s.quick_open.filter, GlobalFilter::Folders);
        cycle_filter(&mut s, false, &mut tx);
        assert_eq!(s.quick_open.filter, GlobalFilter::All);

        // The configured chord closes the overlay, and only that one.
        let ctrl = |c| KeyEvent {
            key: Key::Command(c),
            mods: rune::Mods {
                ctrl: true,
                ..rune::Mods::NONE
            },
        };
        assert!(handle_key(&mut s, &ctrl('p'), &mut tx));
        assert!(!s.quick_open.open);
        assert!(s.quick_open.hits.is_empty());
        let generation = s.quick_open.generation;
        on_results(
            &mut s,
            generation,
            GlobalSearchResult {
                total_matches: 42,
                ..Default::default()
            },
        );
        assert_eq!(s.quick_open.total_matches, 0);
        s.keymap = cajonera_core::config::ResolvedKeymap::from_overrides(
            &[("quick_open.title".to_owned(), "ctrl+k".to_owned())].into(),
        );
        toggle(&mut s, &mut tx);
        assert!(!handle_key(&mut s, &ctrl('p'), &mut tx));
        assert!(s.quick_open.open);
        assert!(handle_key(&mut s, &ctrl('k'), &mut tx));
        assert!(!s.quick_open.open);
        toggle(&mut s, &mut tx);

        // Escape closes.
        let esc = KeyEvent {
            key: Key::Escape,
            mods: rune::Mods::NONE,
        };
        assert!(handle_key(&mut s, &esc, &mut tx));
        assert!(!s.quick_open.open);
    }

    #[test]
    fn headless_text_input_routes_arrows_tab_and_escape_via_key_preview() {
        use rune::{Env, Runtime};

        fn app_view(state: &AppState, _cx: &mut rune::Cx<AppState>) -> El {
            crate::views::shell::view(state, &state.shell)
        }

        std::thread::Builder::new()
            .name("quick-open-headless".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(|| {
                let mut state = AppState::default();
                state.quick_open.open = true;
                state.quick_open.query.text = "budget".into();
                state.quick_open.last_query_text = "budget".into();
                state.quick_open.hits = vec![
                    GlobalHit {
                        path: PathBuf::from("/tmp/a.pdf"),
                        name: "a.pdf".into(),
                        kind: EntryKind::File,
                        score: 100,
                    },
                    GlobalHit {
                        path: PathBuf::from("/tmp/b.pdf"),
                        name: "b.pdf".into(),
                        kind: EntryKind::File,
                        score: 90,
                    },
                ];
                let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
                let _ = rt.frame(0.0);
                rt.update(|_, tx| tx.focus("quick-open/input", true));
                let _ = rt.frame(0.0);
                assert_eq!(rt.presented_focus_key(), Some("quick-open/input"));

                // Down arrow moves selection while input stays focused!
                rt.key(KeyEvent {
                    key: Key::Down,
                    mods: rune::Mods::NONE,
                });
                let _ = rt.frame(0.0);
                assert_eq!(rt.state.quick_open.selected, 1);
                assert_eq!(rt.presented_focus_key(), Some("quick-open/input"));

                // Up arrow moves back to 0.
                rt.key(KeyEvent {
                    key: Key::Up,
                    mods: rune::Mods::NONE,
                });
                let _ = rt.frame(0.0);
                assert_eq!(rt.state.quick_open.selected, 0);

                // Tab cycles filter pill without losing focus.
                rt.key(KeyEvent {
                    key: Key::Tab,
                    mods: rune::Mods::NONE,
                });
                let _ = rt.frame(0.0);
                assert_eq!(rt.state.quick_open.filter, GlobalFilter::Folders);

                // Escape closes the overlay.
                rt.key(KeyEvent {
                    key: Key::Escape,
                    mods: rune::Mods::NONE,
                });
                let _ = rt.frame(0.0);
                assert!(!rt.state.quick_open.open);
            })
            .expect("spawn headless thread")
            .join()
            .expect("headless quick-open test passed");
    }
}
