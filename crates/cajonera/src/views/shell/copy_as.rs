//! "Copy Path As…": the selection, or the open folder when nothing is selected, written the
//! way another program expects it. Each format shows what it copies.
//!
//! The formats are entries of the action catalog and the text comes from
//! [`cajonera_core::path_format`]. Nothing here reads a disk or asks a server: the network
//! share of a drive is the one the volume monitor already found.

use std::path::{Path, PathBuf};

use cajonera_core::path_format::{PathFormat, Source, Surroundings};
use cajonera_core::session::tab_title_for_path;

use super::actions::{self, Context, Formats};
use super::{MenuCmd, MenuItemView, MenuView};
use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::views::files::FilesHost as _;

/// Longest example shown, in characters.
const PREVIEW: usize = 40;
/// `arg` of an entry whose target is a folder.
const FOLDER: &str = "folder";

/// A format that can be used now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub(super) format: PathFormat,
    pub(super) name: String,
    /// What it copies, on one line and short enough for a menu.
    pub(super) preview: String,
}

/// The entry that opens the list, for the selection or the open folder.
pub(super) fn entry() -> MenuItemView {
    MenuItemView::new("copy-path-as", t("ops.copy_path_as")).action(MenuCmd::CopyPathMenu)
}

/// The same for `path`, wherever it is shown.
pub(crate) fn entry_for(path: &Path, folder: bool) -> MenuItemView {
    let entry = entry().target(path.to_path_buf());
    if folder { entry.arg(FOLDER) } else { entry }
}

/// The formats of the selection or the open folder.
pub(super) fn offers(s: &AppState) -> Vec<Offer> {
    offers_for(s, &sources(s, None, None))
}

fn offers_for(s: &AppState, sources: &[Source]) -> Vec<Offer> {
    let around = surroundings(s, sources);
    let virtual_items = sources.iter().any(|source| in_archive(s, &source.path));
    around
        .available(sources)
        .into_iter()
        // Other programs cannot reach what is inside an archive.
        .filter(|(format, _)| {
            !virtual_items || matches!(format, PathFormat::Name | PathFormat::Stem)
        })
        .map(|(format, example)| Offer {
            format,
            name: name(format, around.base.as_deref()),
            preview: preview(&example, sources.len() - 1),
        })
        .collect()
}

/// The list of formats. `target` and `arg` are those of the entry that opens it.
pub(super) fn menu(s: &AppState, target: Option<&Path>, arg: Option<&str>) -> MenuView {
    let offers = offers_for(s, &sources(s, target, arg));
    let context = Context {
        copy_as: Formats::of(&offers),
        ..Context::default()
    };
    let items = offers
        .into_iter()
        .filter_map(|offer| {
            let command = MenuCmd::CopyAs(offer.format);
            let action = actions::all().find(|action| action.command == command)?;
            Some(MenuItemView {
                label: offer.name,
                preview: Some(offer.preview),
                target: target.map(Path::to_path_buf),
                arg: arg.map(str::to_owned),
                ..action.menu_item(&context)
            })
        })
        .collect();
    MenuView { title: None, items }
}

/// What `format` copies.
pub(super) fn text(
    s: &AppState,
    format: PathFormat,
    target: Option<&Path>,
    arg: Option<&str>,
) -> Option<String> {
    let sources = sources(s, target, arg);
    surroundings(s, &sources).write_all(format, &sources)
}

/// The paths as they are, for "Copy Path".
pub(super) fn plain(s: &AppState) -> Option<String> {
    let paths: Vec<String> = sources(s, None, None)
        .iter()
        .map(|source| source.path.to_string_lossy().into_owned())
        .collect();
    (!paths.is_empty()).then(|| paths.join("\n"))
}

fn name(format: PathFormat, base: Option<&Path>) -> String {
    match (format, base) {
        (PathFormat::Relative, Some(base)) => t_args(
            "ops.copy_as.relative",
            &[("folder", tab_title_for_path(base))],
        ),
        _ => actions::all()
            .find(|action| action.command == MenuCmd::CopyAs(format))
            .map(|action| action.title())
            .unwrap_or_default(),
    }
}

/// `target`, or the selection in the order it is shown, or the open folder.
fn sources(s: &AppState, target: Option<&Path>, arg: Option<&str>) -> Vec<Source> {
    let source = |path: &Path, is_dir| Source {
        path: path.to_path_buf(),
        is_dir,
    };
    if let Some(target) = target {
        return vec![source(target, arg == Some(FOLDER))];
    }
    if s.trash.open || s.bookmarks.active || s.tags.active_tag.is_some() {
        // They cover the folder: nothing may act on what is behind.
        return Vec::new();
    }
    let selected: Vec<Source> = s
        .files_pane()
        .map(|files| {
            let selection = &files.files().selection;
            files
                .entries()
                .iter()
                .map(|entry| source(&entry.path(), entry.kind.is_dir()))
                .filter(|source| selection.is_selected(&source.path))
                .collect()
        })
        .unwrap_or_default();
    if selected.is_empty() {
        return s
            .active_folder()
            .map(|folder| source(folder, true))
            .into_iter()
            .collect();
    }
    selected
}

/// This computer, and the folder a relative path of `sources` starts from: the one in
/// another pane, or else the home folder for what is somewhere inside it. A folder that
/// holds the item directly is skipped, as it would only repeat the name.
fn surroundings(s: &AppState, sources: &[Source]) -> Surroundings {
    let mut around = Surroundings::new(&s.volumes);
    let Some(first) = sources.first() else {
        return around;
    };
    let holds = |base: &Path| first.path.parent() == Some(base);
    for folder in other_folders(s) {
        around.base = (!holds(&folder)).then_some(folder);
        if around.write(PathFormat::Relative, first).is_some() {
            return around;
        }
    }
    around.base = cajonera_core::platform::home_dir().filter(|home| !holds(home));
    if !around.is_inside_base(&first.path) {
        around.base = None;
    }
    around
}

/// The folders of the other panes on screen, from the one after the active pane.
fn other_folders(s: &AppState) -> Vec<PathBuf> {
    let panes = s.visible_panes();
    let active = s.active_pane_id();
    let at = panes
        .iter()
        .position(|pane| Some(*pane) == active)
        .map_or(0, |at| at + 1);
    let (before, after) = panes.split_at(at);
    after
        .iter()
        .chain(before)
        .filter(|pane| Some(**pane) != active)
        .filter_map(|pane| s.pane(*pane)?.nav.current.folder())
        .map(Path::to_path_buf)
        .collect()
}

fn in_archive(s: &AppState, path: &Path) -> bool {
    s.visible_panes().into_iter().any(|pane| {
        s.pane(pane)
            .and_then(|pane| pane.nav.current.archive())
            .is_some_and(|(archive, _)| path != archive && path.starts_with(archive))
    })
}

/// `text` on one line and cut in the middle, with how many `more` items follow it.
fn preview(text: &str, more: usize) -> String {
    let chars: Vec<char> = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut short: String = if chars.len() > PREVIEW {
        // The end says more than the start: it has the name.
        let head = PREVIEW / 3;
        let tail = chars.len() - (PREVIEW - head - 1);
        chars[..head]
            .iter()
            .chain(&['…'])
            .chain(&chars[tail..])
            .collect()
    } else {
        chars.into_iter().collect()
    };
    if more > 0 {
        short.push_str(&format!("  +{more}"));
    }
    short
}

/// The open list, for the headless scenes.
pub(crate) fn scene(s: &mut AppState) {
    let menu = menu(s, None, None);
    s.shell.overlays.open_menu(menu, Some((250.0, 190.0)), None);
}

#[cfg(test)]
#[path = "copy_as_tests.rs"]
mod tests;
