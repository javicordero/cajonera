//! Choosing a folder or a file in an explorer window of our own instead of the system
//! dialog.
//!
//! The window is a normal one (tabs, sidebar, search) with a bar at the bottom that gives
//! what was chosen back to the window that asked. It is never part of the saved session.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use cajonera_core::EntryKind;
use rune::{El, Tx, WindowHandle, row};

use super::keys::open_name_dialog;
use super::layout::text_button;
use super::{Ink, NameKind, glyph, icons, txt};
use crate::i18n::t;
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_BODY_MEDIUM};
use crate::views::files::filter::has_extension;

/// What a window of this kind chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wanted {
    Folder,
    /// A file with one of these lowercase extensions.
    File(&'static [&'static str]),
}

impl Wanted {
    /// The images that can be decoded.
    pub const IMAGE: Self =
        Self::File(&["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff"]);
    /// The same, and drawings, for an icon.
    pub const ICON: Self = Self::File(&[
        "png", "jpg", "jpeg", "svg", "webp", "gif", "bmp", "ico", "tif", "tiff",
    ]);
}

/// What a window opened to choose is for.
pub struct FolderPicker {
    /// Window that gets what was chosen.
    pub owner: u64,
    /// The Settings window of the owner, when it was asked for there.
    pub settings: Option<WindowHandle>,
    pub wanted: Wanted,
    /// What it is for.
    pub title: String,
    /// Text of the button that chooses.
    pub button: String,
    /// Runs in the owner. `None` once something was chosen.
    pub accept: Option<Accept>,
}

pub type Accept = Box<dyn FnOnce(&mut AppState, PathBuf, &mut Tx) + Send>;

impl FolderPicker {
    /// The window this one stays above: Settings if it asked and is still open, or the owner.
    pub fn above<'a>(
        &'a self,
        windows: &'a BTreeMap<u64, WindowHandle>,
    ) -> Option<&'a WindowHandle> {
        self.settings
            .as_ref()
            .filter(|window| !window.is_closed())
            .or_else(|| windows.get(&self.owner))
    }
}

/// What would be chosen now: the only folder selected or the one on screen, or the only file
/// selected when a file is wanted.
pub fn chosen(s: &AppState) -> Option<PathBuf> {
    if s.trash.open
        || s.clean.open
        || s.undo.open
        || s.bookmarks.active
        || s.tags.active_tag.is_some()
        || s.active_archive().is_some()
        || s.active_secret().is_some()
    {
        return None;
    }
    let selection = s.selection_in_order();
    if let Some(extensions) = s.windows.offered() {
        return match selection.as_slice() {
            [only]
                if s.entry_kind(only).is_some_and(|kind| !kind.is_dir())
                    && has_extension(only, extensions) =>
            {
                Some(only.clone())
            }
            _ => None,
        };
    }
    if let [only] = selection.as_slice()
        && s.entry_kind(only) == Some(EntryKind::Dir)
    {
        return Some(only.clone());
    }
    s.active_folder().map(Path::to_path_buf)
}

fn accept(s: &mut AppState, _: &mut Tx) {
    if let Some(chosen) = chosen(s) {
        crate::windows::finish_picker(s, Some(chosen));
    }
}

/// Close the window without choosing.
pub fn cancel(s: &mut AppState, _: &mut Tx) {
    crate::windows::finish_picker(s, None);
}

/// The bar under the files: what would be chosen, and the buttons.
pub fn bar(s: &AppState, picker: &FolderPicker, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let chosen = chosen(s);
    let folders = picker.wanted == Wanted::Folder;
    let can_create = s.active_folder().is_some() && chosen.is_some();
    let (text, ink) = match &chosen {
        Some(chosen) => (chosen.display().to_string(), p.text_secondary),
        None if folders => (t("picker.none"), p.text_muted),
        None => (t("picker.none_image"), p.text_muted),
    };
    let icon = if folders {
        &icons::FOLDER_SOLID
    } else {
        &rune_kit::glyphs::FILE_IMAGE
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
        .child(glyph(icon, 16.0, p.accent.ink()))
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
        .children(folders.then(|| {
            button("new-folder", t("ops.new_folder"), false, |s, tx| {
                open_name_dialog(s, NameKind::NewFolder, tx);
            })
            .opacity(if can_create { 1.0 } else { 0.5 })
            .disabled(!can_create)
        }))
        .child(
            super::layout::quiet_button(t("common.cancel"), appearance, cancel)
                .key("picker/cancel"),
        )
        .child(
            button("accept", picker.button.clone(), true, accept)
                .opacity(if chosen.is_some() { 1.0 } else { 0.5 })
                .disabled(chosen.is_none()),
        )
}

#[cfg(test)]
#[path = "folder_picker_tests.rs"]
mod tests;
