//! Choosing a folder in an explorer window of our own instead of the system dialog.
//!
//! The window is a normal one (tabs, sidebar, search) with a bar at the bottom that gives
//! the folder back to the window that asked. It is never part of the saved session.

use std::path::{Path, PathBuf};

use cajonera_core::EntryKind;
use rune::{El, Tx, row};

use super::keys::open_name_dialog;
use super::layout::text_button;
use super::{Ink, NameKind, glyph, icons, txt};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_BODY_MEDIUM};

/// What a window opened to choose a folder is for.
pub struct FolderPicker {
    /// Window that gets the folder.
    pub owner: u64,
    /// What the folder is for.
    pub title: String,
    /// Text of the button that chooses.
    pub button: String,
    /// Runs in the owner. `None` once a folder was chosen.
    pub accept: Option<Accept>,
}

pub type Accept = Box<dyn FnOnce(&mut AppState, PathBuf, &mut Tx) + Send>;

/// The folder that would be chosen now: the only one selected, or the one on screen.
pub fn chosen(s: &AppState) -> Option<PathBuf> {
    if s.trash.open
        || s.clean.open
        || s.undo.open
        || s.bookmarks.active
        || s.tags.active_tag.is_some()
        || s.active_archive().is_some()
    {
        return None;
    }
    if let [only] = s.selection_in_order().as_slice()
        && s.entry_kind(only) == Some(EntryKind::Dir)
    {
        return Some(only.clone());
    }
    s.active_folder().map(Path::to_path_buf)
}

fn accept(s: &mut AppState, tx: &mut Tx) {
    if let Some(folder) = chosen(s) {
        crate::windows::finish_picker(s, Some(folder), tx);
    }
}

/// Close the window without choosing.
pub fn cancel(s: &mut AppState, tx: &mut Tx) {
    crate::windows::finish_picker(s, None, tx);
}

/// The bar under the files: the folder that would be chosen, and the buttons.
pub fn bar(s: &AppState, picker: &FolderPicker, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let folder = chosen(s);
    let can_create = s.active_folder().is_some() && folder.is_some();
    let (text, ink) = match &folder {
        Some(folder) => (folder.display().to_string(), p.text_secondary),
        None => (t("picker.none"), p.text_muted),
    };
    let button = |id: &str, label: String, accent, press: fn(&mut AppState, &mut Tx)| {
        text_button(label, appearance, accent, press).key(format!("picker/{id}"))
    };
    row()
        .key("picker")
        .w_full()
        .h(48.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .role("group")
        .label(picker.title.clone())
        .fill(p.surface.ink())
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border_subtle.ink())
        .child(glyph(&icons::FOLDER_SOLID, 16.0, p.accent.ink()))
        .child(txt(
            picker.title.clone(),
            TYPE_BODY_MEDIUM,
            p.text_primary.ink(),
        ))
        .child(
            txt(text.clone(), TYPE_BODY, ink.ink())
                .key("picker/folder")
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .help(text),
        )
        .child(
            button("new-folder", t("ops.new_folder"), false, |s, tx| {
                open_name_dialog(s, NameKind::NewFolder, tx);
            })
            .opacity(if can_create { 1.0 } else { 0.5 })
            .disabled(!can_create),
        )
        .child(button("cancel", t("common.cancel"), false, cancel))
        .child(
            button("accept", picker.button.clone(), true, accept)
                .opacity(if folder.is_some() { 1.0 } else { 0.5 })
                .disabled(folder.is_none()),
        )
}

#[cfg(test)]
#[path = "folder_picker_tests.rs"]
mod tests;
