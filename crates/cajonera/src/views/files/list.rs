//! List view: one virtualized column of icon + name + right-aligned size rows.

use std::borrow::Cow;
use std::path::PathBuf;

use cajonera_core::ViewMode;
use rune::{Align, El, GrowthSpec, Phase, ScrollSpec, Tx, col, el, row, text};
use rune_kit::ScrollBar as _;

use super::grid::{Marquee, row_marquee_hits};
use super::{
    FilesHost, empty, format_size, listing_icon, name_color, nav_key, page_rows, row_flags,
    style_list_row, symlink_badge, tr,
};
use crate::theme::{TYPE_BODY, TYPE_MONO};

/// State the list view keeps across frames.
#[derive(Clone, Debug, Default)]
pub struct ListState {
    /// Height of the scrolling viewport, for PageUp/PageDown.
    pub viewport_h: f32,
    /// Rubber-band multi-selection state.
    pub marquee: Marquee,
}

impl ListState {
    /// Width dead-band before a layout change counts, so fractional DPI jitter is ignored.
    pub const LAYOUT_EPSILON: f32 = 0.5;

    /// Fresh state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the viewport height, ignoring sub-pixel changes; returns whether it changed.
    pub fn update_viewport(&mut self, height: f32) -> bool {
        let height = if height.is_finite() {
            height.max(0.0)
        } else {
            0.0
        };
        if (height - self.viewport_h).abs() <= Self::LAYOUT_EPSILON {
            return false;
        }
        self.viewport_h = height;
        true
    }
}

/// Mono face with tabular digits for sizes.
fn mono_style() -> rune::tok::TextStyle {
    TYPE_MONO.rune().mono().features("'tnum' 1")
}

/// Renders the list view for one pane.
pub fn view<S: FilesHost>(s: &S) -> El {
    let p = s.palette();
    let row_h = s.files().density.list_row();
    let count = s.entries().len();

    let mut root = col()
        .key("files/list")
        .w_full()
        .h_full()
        .focusable(true)
        .role("listbox")
        .label(tr("view.mode.list", "List"))
        .multiselectable(true)
        .on_key(move |s: &mut S, ev, tx| {
            let page = {
                let files = s.files();
                page_rows(files.list.viewport_h, row_h)
            };
            nav_key(s, ev, page, "files/list", tx)
        });

    if let Some(cursor) = s.files().selection.cursor() {
        root = root.active_descendant(format!("list/{}", cursor.display()));
    }

    if let Some(notice) = empty::render(s) {
        if count == 0 {
            return root.child(notice);
        }
        root = root.child(notice);
    }
    if matches!(s.files().listing, super::ListingUi::Loading) && count > 0 {
        root = root.child(empty::loading_status());
    }

    let mut rows = col()
        .key("files/list/rows")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            row_h,
            move |s: &S, i| {
                s.entries()
                    .get(i)
                    .map(super::row_key_entry)
                    .unwrap_or(Cow::Borrowed(""))
            },
            move |s: &S, i| row_el::<S>(s, i, row_h),
        );
    if let Some(version) = s.files().rows_version {
        rows = rows
            .virtual_rows_version(version)
            .virtual_rows_append_only();
    }
    rows = rows
        .on_visible_rows(|s: &mut S, range| s.files_mut().set_visible(range) && s.track_sizes());

    let band_scroll = s.files().list.marquee.scroll();
    let mut content = col()
        .key("files/list/content")
        .w_full()
        .min_h(s.files().list.viewport_h.max(0.0))
        .frame_motion(rune::Anim::INSTANT)
        .on_drag(move |s: &mut S, d, _tx| match d.phase {
            Phase::Down => {
                let mods = d.press_mods();
                s.files_mut()
                    .list
                    .marquee
                    .begin(d.start_x, d.start_y, mods.ctrl || mods.cmd);
            }
            Phase::Move => {
                if s.files().list.marquee.is_active() {
                    s.files_mut().list.marquee.update(d.x, d.y);
                    if let Some(rect) = s.files().list.marquee.rect() {
                        let additive = s.files().list.marquee.is_additive();
                        let hits = row_marquee_hits(rect, row_h, s.entries().len());
                        let paths: Vec<PathBuf> = hits
                            .iter()
                            .filter_map(|&i| s.entries().get(i).map(|e| e.path()))
                            .collect();
                        s.files_mut().selection.set_paths(paths, additive);
                    }
                }
            }
            Phase::Up => {
                let additive = s.files().list.marquee.is_additive();
                if let Some(rect) = s.files_mut().list.marquee.finish() {
                    let hits = row_marquee_hits(rect, row_h, s.entries().len());
                    let paths: Vec<PathBuf> = hits
                        .iter()
                        .filter_map(|&i| s.entries().get(i).map(|e| e.path()))
                        .collect();
                    s.files_mut().selection.set_paths(paths, additive);
                }
            }
        })
        .chain_on_background_press(move |s: &mut S, tx: &mut Tx| {
            let pane = s.pane_id();
            s.background_press(pane, tx);
        })
        .child(rows);
    if let Some(rect) = s.files().list.marquee.rect() {
        content = content.child(
            el().key("files/list/marquee")
                .pin(Some(rect.x), Some(rect.y), None, None)
                .size(rect.w.max(1.0), rect.h.max(1.0))
                .radius(2.0)
                .fill(p.accent.to_rune().alpha(0.16))
                .border(1.0, p.accent.to_rune())
                .paint_order(10)
                .a11y_hidden(),
        );
    }

    root.child(
        col()
            .key("files/list/viewport")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_scroll_offset(move |at: rune::ScrollPos| band_scroll.set(at.offset[1]))
            .on_layout(|s: &mut S, r: [f32; 4]| {
                // In Columns this is one column; the whole row of them reports instead.
                if s.files().mode != ViewMode::Columns {
                    s.note_cascade_viewport(r);
                }
                let _ = s.files_mut().list.update_viewport(r[3]);
            })
            .child(content)
            .scroll_bar_styled(p.scroll_bar_style()),
    )
}

fn row_el<S: FilesHost>(s: &S, i: usize, row_h: f32) -> El {
    let Some(entry) = s.entries().get(i) else {
        return row().h(row_h);
    };
    let p = s.palette();
    let mut flags = row_flags(s.files(), entry, s.view_focused());
    flags.empty_ends = super::has_empty_row_ends(s.background_double_click(), s.files().mode);

    // The folder name carries the cascade anchor (see Details): natural
    // width, with a flexible spacer keeping the size cell at the row end.
    let mut label = text(entry.display_name())
        .opacity(1.0 - s.throw_fold(&entry.path()).unwrap_or_default())
        .font(TYPE_BODY.fit(row_h).rune())
        .color(name_color(&p, flags))
        .truncate();
    if let Some(editor) = s.rename_editor(&entry.path()) {
        label = editor.w(180.0).shrink();
    } else if entry.kind.is_dir() {
        let anchor_key = super::entry_anchor_key(ViewMode::List, &entry.path());
        let layout_key = anchor_key.clone();
        label = label
            .key(anchor_key)
            .on_layout(move |s: &mut S, r: [f32; 4]| {
                s.note_cascade_anchor(&layout_key, r);
            });
    }
    let mut r = row()
        .key(format!("list/{}", entry.path().display()))
        .role("option")
        .checked(flags.selected)
        .w_full()
        .h(row_h)
        .radius(crate::theme::RADIUS_MD)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .child(super::row_handle::<S>(
            &entry.path(),
            entry.kind.is_dir(),
            listing_icon(s, entry, row_h.min(20.)).a11y_hidden(),
            label,
        ))
        .child(el().grow(1.0));
    r = r.children(super::tag_marks(&s.entry_tags(&entry.path()), row_h, &p));
    if flags.symlink {
        r = r.child(symlink_badge(&p).a11y_hidden());
    }
    if s.files().mode != ViewMode::Columns {
        r = r.child(
            super::size_cell(s, entry, || text(format_size(entry.size)))
                .font(if row_h < 18. {
                    crate::theme::TYPE_MONO.fit(row_h).rune().mono()
                } else {
                    mono_style()
                })
                .color(p.text_muted.to_rune())
                .align(Align::End)
                .max_lines(1),
        );
    } else if entry.kind.is_dir() {
        r = r.child(super::columns::chevron(&p));
    }
    r = style_list_row(r, &p, flags);
    let press_path = entry.path();
    r = r.on_press(move |s: &mut S, tx: &mut Tx| super::press_row(s, &press_path, tx));
    let open_path = entry.path();
    let menu_path = entry.path();
    let is_dir = entry.kind.is_dir();
    if is_dir {
        let tab_path = entry.path();
        r = r.on_middle_press(move |s: &mut S, tx: &mut Tx| {
            s.open_folder_in_new_tab(&tab_path, tx);
        });
    }
    r = super::attach_row_drag::<S>(
        r,
        &entry.path(),
        flags.selected,
        (i, row_h),
        |files| &mut files.list.marquee,
        s.files().list.marquee.is_active(),
    );
    if is_dir {
        r = super::attach_folder_drop::<S>(
            r,
            &entry.path(),
            super::entry_anchor_key(ViewMode::List, &entry.path()),
            None,
        );
    }
    r.on_double_press(move |s: &mut S, tx: &mut Tx| super::open_row(s, &open_path, tx))
        .on_secondary_press(move |s: &mut S, press, tx| {
            let exists = {
                let (files, entries) = s.split_mut();
                let exists = entries.iter().any(|e| e.path() == menu_path);
                if exists && !files.selection.is_selected(&menu_path) {
                    files.selection.select_only(&menu_path);
                }
                exists
            };
            if exists {
                s.entry_context_menu(&menu_path, (press.x, press.y), tx);
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_state_starts_unmeasured() {
        let state = ListState::new();
        assert_eq!(state.viewport_h, 0.0);
    }

    #[test]
    fn viewport_updates_ignore_subpixel_noise() {
        let mut state = ListState::new();
        assert!(state.update_viewport(260.0), "first measure applies");
        assert!(!state.update_viewport(260.2));
        assert!(state.update_viewport(261.0));
        assert_eq!(state.viewport_h, 261.0);
        assert!(state.update_viewport(f32::NAN));
        assert_eq!(state.viewport_h, 0.0);
    }
}
