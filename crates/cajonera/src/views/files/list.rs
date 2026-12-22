//! List view: one virtualized column of icon + name + right-aligned size rows.

use std::borrow::Cow;

use rune::{Align, El, GrowthSpec, ScrollSpec, Tx, col, el, row, text};
use rune_kit::ScrollBar as _;

use super::{
    FilesHost, empty, format_size, listing_icon, name_color, nav_key, page_rows, row_flags,
    style_row, symlink_badge, tr,
};
use crate::theme::{TYPE_BODY, TYPE_MONO};

/// State the list view keeps across frames.
#[derive(Clone, Debug, Default)]
pub struct ListState {
    /// Height of the scrolling viewport, for PageUp/PageDown.
    pub viewport_h: f32,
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
            nav_key(s, ev, page, "files/list/rows", tx)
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
        root = root.child(empty::loading_line(p));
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
                    .map(|e| e.path.to_string_lossy())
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

    root.child(
        col()
            .key("files/list/viewport")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .on_layout(|s: &mut S, r: [f32; 4]| {
                s.note_cascade_viewport(r);
                let _ = s.files_mut().list.update_viewport(r[3]);
            })
            .child(rows)
            .scroll_bar_styled(p.scroll_bar_style()),
    )
}

fn row_el<S: FilesHost>(s: &S, i: usize, row_h: f32) -> El {
    let Some(entry) = s.entries().get(i) else {
        return row().h(row_h);
    };
    let p = s.palette();
    let flags = row_flags(s.files(), entry, s.view_focused());

    // The folder name carries the cascade anchor (see Details): the panel
    // opens to the right of the name and flips left near the window edge.
    // A flexible spacer after the label keeps the size cell at the row end.
    let mut label = text(entry.display_name())
        .opacity(1.0 - s.throw_fold(&entry.path).unwrap_or_default())
        .font(TYPE_BODY.rune())
        .color(name_color(p, flags))
        .max_lines(1)
        .shrink();
    if entry.kind.is_dir() {
        let anchor_key = super::entry_anchor_key(cajonera_core::ViewMode::List, &entry.path);
        let layout_key = anchor_key.clone();
        label = label
            .key(anchor_key)
            .on_layout(move |s: &mut S, r: [f32; 4]| {
                s.note_cascade_anchor(&layout_key, r);
            });
    }
    let mut r = row()
        .key(format!("list/{}", entry.path.display()))
        .role("option")
        .checked(flags.selected)
        .w_full()
        .h(row_h)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .child(listing_icon(s, entry, 20.0).a11y_hidden())
        .child(label)
        .child(el().grow(1.0));
    if flags.symlink {
        r = r.child(symlink_badge(p).a11y_hidden());
    }
    r = r.child(
        super::size_cell(s, entry, || text(format_size(entry.size)))
            .font(mono_style())
            .color(p.text_muted.to_rune())
            .align(Align::End)
            .max_lines(1),
    );
    r = style_row(r, p, flags);
    if !flags.selected && !flags.drag_over {
        r = r.press_fill(p.surface_active.to_rune());
    }
    let press_path = entry.path.clone();
    r = r.on_press(move |s: &mut S, tx: &mut Tx| {
        let mods = tx.mods();
        let (files, entries) = s.split_mut();
        if entries.iter().any(|e| e.path == press_path) {
            files.selection.click(&press_path, mods, entries);
        }
    });
    let open_path = entry.path.clone();
    let menu_path = entry.path.clone();
    let row_path = entry.path.clone();
    let is_dir = entry.kind.is_dir();
    r = super::attach_drag_source::<S>(r, &row_path);
    if is_dir {
        r = super::attach_folder_drop::<S>(
            r,
            &entry.path,
            super::entry_anchor_key(cajonera_core::ViewMode::List, &entry.path),
            None,
        );
    }
    r.on_double_press(move |s: &mut S, tx: &mut Tx| s.open_path(&open_path, tx))
        .on_secondary_press(move |s: &mut S, press, tx| {
            let exists = {
                let (files, entries) = s.split_mut();
                let exists = entries.iter().any(|e| e.path == menu_path);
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
