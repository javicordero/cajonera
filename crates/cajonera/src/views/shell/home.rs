//! The home page: what a new tab shows instead of a folder.
//!
//! It is a location of the pane ([`cajonera_core::nav::Location::Home`]), so one pane can
//! show it beside another one with a folder. Everything drawn here comes from memory: the
//! configuration, the lists loaded at startup and the sidebar. What needs the disk (is
//! that item still there, is it a folder, which folders start like this) runs on workers
//! and never on network or automounted paths unless the user typed them.

mod view;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

use cajonera_core::PaneId;
use cajonera_core::config::{HomeBlock, HomeConfig};
use cajonera_core::nav;
use cajonera_core::tags::{RecentFiles, RecentsStore, same_recent_path};
use rune::task::Reply;

use super::*;
use crate::views::sidebar::{RowIcon, SidebarGlyph};

pub(super) use view::view;

/// Folders and files shown in Recent, of the ones remembered.
const RECENT_SHOWN: usize = 6;
/// Bookmarks shown before the page would become a list of them.
const BOOKMARKS_SHOWN: usize = 8;
/// Known items offered while typing. The folders on disk come after them.
const MATCHES_SHOWN: usize = 6;

/// The home page's state: the search field of each pane and the work under way.
#[derive(Default)]
pub struct HomePage {
    /// Files opened from Cajonera. Local, bounded, and cleared by the user.
    recent_files: RecentFiles,
    boxes: HashMap<u32, SearchBox>,
    /// Panes opened as "Devices": their disks go first, even if the block is hidden.
    disks_first: HashSet<u32>,
    /// Width of each pane's content, from its last layout.
    widths: HashMap<u32, f32>,
    /// The last of them, for the first frame of a new page.
    last_width: Option<f32>,
    /// Items a look at the disk did not find.
    missing: HashSet<PathBuf>,
    look: Option<Reply<HashSet<PathBuf>>>,
    /// The page was opened again during a look.
    look_again: bool,
    completion: Option<Reply<Completion>>,
    completion_again: Option<u32>,
    check: Option<Reply<Checked>>,
    /// Dropped items whose kind nobody knew, with the place they go to.
    pinning: Vec<PinJob>,
    /// Where a drag would pin: the pane, and the place among the pins (last if `None`).
    drop: Option<(u32, Option<usize>)>,
}

/// The pane, the text it had, and the folders that continue it: name and path.
type Completion = (u32, String, Vec<(String, PathBuf)>);
/// The pane, the text it had, the path it names, and whether that is a folder (`None`
/// when there is nothing there).
type Checked = (u32, String, PathBuf, Option<bool>);

struct PinJob {
    at: Option<usize>,
    reply: Reply<Vec<(PathBuf, bool)>>,
}

/// What is typed in one pane's search field and what it offers.
#[derive(Default)]
struct SearchBox {
    text: rune::TextEdit,
    /// Folders on disk that continue the text, with their full paths.
    folders: Vec<(String, PathBuf)>,
    /// The highlighted result. Enter opens it.
    selected: usize,
    /// The path that Enter did not find.
    not_found: Option<String>,
}

/// A pin dragged to another place of the page.
#[derive(Clone, Debug)]
struct PinDrag(PathBuf);

/// What pressing an item does.
#[derive(Clone, Debug, PartialEq)]
enum Target {
    Folder(PathBuf),
    File(PathBuf),
    /// A row of the sidebar's devices or network, by its id.
    Device(String),
    Layout(usize),
    Tag(String),
    Bookmark(String),
    /// Typed text that reads like a path: whether it exists is known after asking.
    Typed(String),
    /// Search for the text under the personal folder.
    Search(String),
}

impl Target {
    fn path(&self) -> Option<&Path> {
        match self {
            Self::Folder(path) | Self::File(path) => Some(path),
            _ => None,
        }
    }
}

/// The mark in front of an item.
#[derive(Clone)]
enum Art {
    /// The icon of a file or folder.
    Path,
    Glyph(&'static rune::Icon),
    Image(RowIcon),
    Dot(theme::Color),
}

/// One item of the page or one search result.
#[derive(Clone)]
struct Item {
    key: String,
    label: String,
    detail: Option<String>,
    art: Art,
    target: Target,
    /// Used share of a disk.
    used: Option<f32>,
    /// Dimmed: not found on disk or not connected.
    missing: bool,
    /// Cannot be pressed (a network drive that is not connected).
    disabled: bool,
}

impl Item {
    fn new(key: String, label: String, art: Art, target: Target) -> Self {
        Self {
            key,
            label,
            detail: None,
            art,
            target,
            used: None,
            missing: false,
            disabled: false,
        }
    }

    fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into()).filter(|text: &String| !text.is_empty());
        self
    }
}

/// Items under one block, with a small title when the block has several kinds.
struct Group {
    title: Option<String>,
    items: Vec<Item>,
}

struct Block {
    kind: HomeBlock,
    groups: Vec<Group>,
}

/// The files opened in earlier sessions, loaded with the rest of the launch.
pub(crate) fn install(s: &mut AppState, files: RecentFiles) {
    s.home_page.recent_files = files;
}

/// `pane` was opened to see the devices: its page starts with the disks. The order the
/// user gave to the blocks does not change.
pub(crate) fn show_disks_first(s: &mut AppState, pane: PaneId) {
    s.home_page.disks_first.insert(pane.0);
}

/// Put `text` in a pane's search field, as typing it would, without asking the disk.
/// For the scenes.
pub(crate) fn type_text(s: &mut AppState, pane: PaneId, text: &str) {
    set_text(&mut s.home_page.boxes.entry(pane.0).or_default().text, text);
}

/// Focus key of a pane's search field.
pub(super) fn search_key(pane: u32) -> String {
    format!("home/{pane}/search")
}

/// Whether the keyboard is on a home page: the active pane shows it and none of the
/// views that cover the panes is open.
pub(super) fn showing(s: &AppState) -> bool {
    if s.trash.open {
        return false;
    }
    s.on_home() && !s.bookmarks.active && s.tags.active_tag.is_none()
}

/// `pane` starts showing the page, or shows it again: the field is empty and the items
/// on it are looked up on disk, off this thread.
pub(crate) fn opened(s: &mut AppState, pane: PaneId) {
    s.home_page.boxes.remove(&pane.0);
    look_for_missing(s);
}

fn block_title(block: HomeBlock) -> String {
    t(match block {
        HomeBlock::Pinned => "home.block.pinned",
        HomeBlock::Favorites => "home.block.favorites",
        HomeBlock::Continue => "home.block.continue",
        HomeBlock::Recent => "home.block.recent",
        HomeBlock::Disks => "home.block.disks",
        HomeBlock::Tags => "home.block.tags",
    })
}

fn block_id(block: HomeBlock) -> &'static str {
    match block {
        HomeBlock::Pinned => "pinned",
        HomeBlock::Favorites => "favorites",
        HomeBlock::Continue => "continue",
        HomeBlock::Recent => "recent",
        HomeBlock::Disks => "disks",
        HomeBlock::Tags => "tags",
    }
}

fn block_of(id: &str) -> Option<HomeBlock> {
    HomeBlock::ALL
        .iter()
        .copied()
        .find(|block| block_id(*block) == id)
}

// ---- items ---------------------------------------------------------------------------

/// An item for a path: its name (or the name the user gave the folder) and where it is.
fn path_item(s: &AppState, key: String, path: &Path, folder: bool) -> Item {
    let label = if folder {
        s.folder_label(path)
    } else {
        folder_label(path)
    };
    let detail = path
        .parent()
        .map(|parent| {
            s.network_label_for(parent)
                .unwrap_or_else(|| nav::display_path(parent, s.home.as_deref()))
        })
        .unwrap_or_default();
    let target = if folder {
        Target::Folder(path.to_path_buf())
    } else {
        Target::File(path.to_path_buf())
    };
    let mut item = Item::new(key, label, Art::Path, target).detail(detail);
    item.missing = s.home_page.missing.contains(path);
    item
}

fn paths_as_items<'a>(
    s: &AppState,
    prefix: &str,
    paths: impl Iterator<Item = &'a PathBuf>,
    folder: bool,
) -> Vec<Item> {
    paths
        .map(|path| path_item(s, format!("{prefix}/{}", path.display()), path, folder))
        .collect()
}

fn pinned_items(s: &AppState, prefix: &str) -> Vec<Item> {
    s.home_config()
        .pins
        .iter()
        .map(|pin| {
            let key = format!("{prefix}/{}", pin.path.display());
            path_item(s, key, &pin.path, pin.folder)
        })
        .collect()
}

fn favorite_items(s: &AppState, prefix: &str) -> Vec<Item> {
    let raw = cajonera_core::config::sidebar::FAVORITES_SECTION_ID;
    let paths = super::sidebar_sections::section_paths(s, raw);
    paths_as_items(s, prefix, paths.iter(), true)
}

fn layout_items(s: &AppState, prefix: &str) -> Vec<Item> {
    s.saved_layouts()
        .iter()
        .enumerate()
        .map(|(index, layout)| {
            let panes = layout.root.pane_count() as u64;
            Item::new(
                format!("{prefix}/layout-{index}"),
                layout.name.clone(),
                Art::Glyph(match panes {
                    1 => &icons::LAYOUT_SINGLE,
                    2 => &icons::LAYOUT_DUAL_V,
                    3 => &icons::LAYOUT_THREE,
                    _ => &icons::LAYOUT_QUAD,
                }),
                Target::Layout(index),
            )
            .detail(i18n::plural("home.layout.panes", panes))
        })
        .collect()
}

/// Recent folders or files, without the ones known to be gone.
fn recent_items(s: &AppState, prefix: &str, folders: bool) -> Vec<Item> {
    let paths = if folders {
        s.tags.recents.paths()
    } else {
        s.home_page.recent_files.paths()
    };
    let there = paths
        .iter()
        .filter(|path| !s.home_page.missing.contains(*path));
    let kind = if folders { "folder" } else { "file" };
    paths_as_items(s, &format!("{prefix}/{kind}"), there, folders)
}

/// The rows the sidebar already has for `section` ("devices" or "network").
fn device_items(s: &AppState, prefix: &str, section: &str) -> Vec<Item> {
    let Some(section) = s
        .shell
        .sidebar
        .sections
        .iter()
        .find(|sec| sec.id == section)
    else {
        return Vec::new();
    };
    section
        .rows
        .iter()
        .map(|row| {
            let art = match &row.custom_icon {
                Some(icon) => Art::Image(icon.clone()),
                None => Art::Glyph(row.glyph.icon()),
            };
            let free = row.capacity_ratio.is_some() && row.glyph == SidebarGlyph::Drive;
            let detail = row.detail.clone().map(|detail| {
                if free {
                    t_args("home.disk.free", &[("size", detail)])
                } else {
                    detail
                }
            });
            let mut item = Item::new(
                format!("{prefix}/{}", row.id),
                row.label.clone(),
                art,
                Target::Device(row.id.clone()),
            )
            .detail(detail.unwrap_or_default());
            item.used = row.capacity_ratio;
            item.missing = row.disabled;
            item.disabled = row.disabled;
            item
        })
        .collect()
}

fn tag_items(s: &AppState, prefix: &str) -> Vec<Item> {
    s.tags
        .library
        .tags()
        .iter()
        .map(|tag| {
            let art = theme::Color::parse_hex(&tag.color).map_or(Art::Glyph(&icons::TAG), Art::Dot);
            Item::new(
                format!("{prefix}/tag-{}", tag.id),
                tag.name.clone(),
                art,
                Target::Tag(tag.id.clone()),
            )
        })
        .collect()
}

fn bookmark_items(s: &AppState, prefix: &str) -> Vec<Item> {
    s.bookmarks
        .library
        .filter(None, "")
        .into_iter()
        .map(|bookmark| {
            Item::new(
                format!("{prefix}/bookmark-{}", bookmark.id),
                bookmark.title.clone(),
                Art::Glyph(&icons::GLOBE),
                Target::Bookmark(bookmark.url.clone()),
            )
            .detail(bookmark.domain())
        })
        .collect()
}

/// The blocks to draw, in the user's order. Hidden and empty ones are left out.
fn blocks(s: &AppState, pane: u32) -> Vec<Block> {
    let home = s.home_config();
    let first = disks_first(s, pane).then_some(HomeBlock::Disks);
    let rest = home.blocks.iter().copied();
    let rest = rest.filter(|block| Some(*block) != first && !home.is_hidden(*block));
    first
        .into_iter()
        .chain(rest)
        .filter_map(|kind| {
            let prefix = format!("home/{pane}/{}", block_id(kind));
            let one = |items| vec![(None, items)];
            let groups = match kind {
                HomeBlock::Pinned => one(pinned_items(s, &prefix)),
                HomeBlock::Favorites => one(favorite_items(s, &prefix)),
                // Tabs closed a moment ago will be a second group, before the layouts.
                HomeBlock::Continue => one(layout_items(s, &prefix)),
                HomeBlock::Recent => {
                    let mut folders = recent_items(s, &prefix, true);
                    let mut files = recent_items(s, &prefix, false);
                    folders.truncate(RECENT_SHOWN);
                    files.truncate(RECENT_SHOWN);
                    vec![
                        (Some("home.recent.folders"), folders),
                        (Some("home.recent.files"), files),
                    ]
                }
                HomeBlock::Disks => vec![
                    (None, device_items(s, &prefix, "devices")),
                    (Some("nav.sidebar.cloud"), device_items(s, &prefix, "cloud")),
                    (
                        Some("nav.sidebar.network"),
                        device_items(s, &prefix, "network"),
                    ),
                ],
                HomeBlock::Tags => {
                    let mut bookmarks = bookmark_items(s, &prefix);
                    bookmarks.truncate(BOOKMARKS_SHOWN);
                    vec![
                        (None, tag_items(s, &prefix)),
                        (Some("nav.sidebar.bookmarks"), bookmarks),
                    ]
                }
            };
            let groups: Vec<Group> = groups
                .into_iter()
                .filter(|(_, items)| !items.is_empty())
                .map(|(title, items)| Group {
                    title: title.map(t),
                    items,
                })
                .collect();
            (!groups.is_empty()).then_some(Block { kind, groups })
        })
        .collect()
}

fn disks_first(s: &AppState, pane: u32) -> bool {
    s.home_page.disks_first.contains(&pane)
}

/// Nothing of the user's is here yet: the page explains itself.
fn first_time(s: &AppState) -> bool {
    s.home_config().pins.is_empty()
        && s.tags.recents.paths().is_empty()
        && s.home_page.recent_files.paths().is_empty()
}

// ---- search --------------------------------------------------------------------------

/// Lower case without accents, to find "Música" by typing "musica".
fn fold(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// The text names a place instead of describing one.
fn reads_like_a_path(text: &str) -> bool {
    text.starts_with('~')
        || text.contains(std::path::is_separator)
        || (cfg!(windows) && text.as_bytes().get(1) == Some(&b':'))
}

/// The path that typed text means. A relative one hangs from the personal folder.
fn typed_path(text: &str, home: Option<&Path>) -> PathBuf {
    let path = PathBuf::from(text);
    let Some(home) = home else {
        return nav::normalize_path(&path);
    };
    nav::normalize_path(&home.join(nav::expand_home(&path, home)))
}

/// What the field offers for its text. The first one is what Enter opens.
fn results(s: &AppState, pane: u32) -> Vec<Item> {
    let Some(search) = s.home_page.boxes.get(&pane) else {
        return Vec::new();
    };
    let text = search.text.text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let prefix = format!("home/{pane}/result");
    let mut found: Vec<Item> = Vec::new();
    if reads_like_a_path(text) {
        found.push(Item::new(
            format!("{prefix}/typed"),
            t_args("home.search.open_path", &[("path", text.to_owned())]),
            Art::Glyph(&icons::ARROW_RIGHT),
            Target::Typed(text.to_owned()),
        ));
    } else {
        let needle = fold(text);
        let known = [
            pinned_items(s, &prefix),
            favorite_items(s, &prefix),
            recent_items(s, &prefix, true),
            device_items(s, &prefix, "devices"),
            device_items(s, &prefix, "network"),
            recent_items(s, &prefix, false),
            layout_items(s, &prefix),
            tag_items(s, &prefix),
            bookmark_items(s, &prefix),
        ];
        let mut matches: Vec<Item> = Vec::new();
        for item in known.into_iter().flatten() {
            if item.disabled || !fold(&item.label).contains(&needle) {
                continue;
            }
            let repeated = matches.iter().any(|other| same_target(other, &item));
            if !repeated {
                matches.push(item);
            }
        }
        // A name that starts like the text goes before one that only contains it.
        matches.sort_by_key(|item| !fold(&item.label).starts_with(&needle));
        matches.truncate(MATCHES_SHOWN);
        found.extend(matches);
    }
    for (_, path) in &search.folders {
        let item = path_item(s, format!("{prefix}/disk/{}", path.display()), path, true);
        if !found.iter().any(|other| same_target(other, &item)) {
            found.push(item);
        }
    }
    if s.home.is_some() && !reads_like_a_path(text) {
        found.push(Item::new(
            format!("{prefix}/search"),
            t_args("home.search.in_home", &[("query", text.to_owned())]),
            Art::Glyph(&icons::SEARCH),
            Target::Search(text.to_owned()),
        ));
    }
    found
}

fn same_target(a: &Item, b: &Item) -> bool {
    match (a.target.path(), b.target.path()) {
        (Some(a), Some(b)) => same_recent_path(a, b),
        _ => a.target == b.target,
    }
}

/// Replace the text in place: a new `TextEdit` would drop the keyboard focus.
fn set_text(edit: &mut rune::TextEdit, text: &str) {
    edit.anchor = 0;
    edit.focus = edit.text.len();
    edit.insert(text);
}

/// The text of `pane`'s field changed.
fn typed(s: &mut AppState, pane: u32) {
    if let Some(search) = s.home_page.boxes.get_mut(&pane) {
        search.selected = 0;
        search.not_found = None;
        search.folders.clear();
    }
    s.home_page.check = None;
    complete(s, pane);
}

/// Ask a worker for the folders that continue the text. One at a time: a slow drive
/// holds back its own answer and nothing else.
fn complete(s: &mut AppState, pane: u32) {
    if s.home_page.completion.is_some() {
        s.home_page.completion_again = Some(pane);
        return;
    }
    let Some(home) = s.home.clone() else { return };
    let text = match s.home_page.boxes.get(&pane) {
        Some(search) if !search.text.text.trim().is_empty() => search.text.text.trim().to_owned(),
        _ => return,
    };
    s.home_page.completion =
        rune::task::spawn_reply("home-completion", s.wake.clone(), move || {
            let folders = breadcrumbs::completion::folders(&home, &text)
                .into_iter()
                .map(|(name, value)| (name, typed_path(&value, Some(&home))))
                .collect();
            (pane, text, folders)
        })
        .ok();
}

/// Keys of the search field that act on its results.
fn search_keys(s: &mut AppState, pane: u32, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let mods = ev.mods;
    if mods.ctrl || mods.cmd || mods.alt || mods.shift {
        return false;
    }
    let found = results(s, pane);
    if found.is_empty() {
        // Down leaves the empty field for the first item of the page.
        if ev.key == Key::Down
            && let Some(first) = first_item(s, pane)
        {
            tx.focus(first, true);
            return true;
        }
        return false;
    }
    let Some(search) = s.home_page.boxes.get_mut(&pane) else {
        return false;
    };
    let count = found.len();
    let selected = search.selected.min(count - 1);
    match ev.key {
        Key::Down => search.selected = (selected + 1) % count,
        Key::Up => search.selected = (selected + count - 1) % count,
        Key::Escape => {
            set_text(&mut search.text, "");
            typed(s, pane);
        }
        // At the end of the text, continue into the highlighted folder.
        Key::Right
            if search.text.anchor == search.text.focus
                && search.text.focus == search.text.text.len() =>
        {
            let Target::Folder(path) = &found[selected].target else {
                return false;
            };
            let mut text = nav::display_path(path, s.home.as_deref());
            if !text.ends_with(std::path::is_separator) {
                text.push(std::path::MAIN_SEPARATOR);
            }
            set_text(&mut search.text, &text);
            typed(s, pane);
        }
        _ => return false,
    }
    true
}

fn submit(s: &mut AppState, pane: u32, tx: &mut Tx) {
    let mut found = results(s, pane);
    if found.is_empty() {
        return;
    }
    let selected = s
        .home_page
        .boxes
        .get(&pane)
        .map_or(0, |search| search.selected.min(found.len() - 1));
    let target = found.swap_remove(selected).target;
    activate(s, pane, &target, false, tx);
}

fn first_item(s: &AppState, pane: u32) -> Option<String> {
    blocks(s, pane)
        .iter()
        .flat_map(|block| &block.groups)
        .flat_map(|group| &group.items)
        .find(|item| !item.disabled)
        .map(|item| item.key.clone())
}

// ---- actions -------------------------------------------------------------------------

/// Open an item from `pane`; `new_tab` keeps the page where it is.
fn activate(s: &mut AppState, pane: u32, target: &Target, new_tab: bool, tx: &mut Tx) {
    activate_pane(s, pane);
    match target {
        Target::Folder(path) if new_tab => {
            super::keys::open_in_new_tab(s, path.clone());
            super::keys::focus_new_tab(s, tx);
        }
        Target::Folder(path) => {
            s.navigate_to(path.clone());
            focus_file_view(s, tx);
        }
        Target::File(path) => {
            if s.open_item(PaneId(pane), path, false) {
                focus_file_view(s, tx);
            }
        }
        Target::Device(id) => {
            if let Some(device) = id.strip_prefix(super::kdeconnect::ROW_KDECONNECT_PREFIX) {
                super::kdeconnect::activate_sidebar_row(s, device);
            } else {
                activate(s, pane, &Target::Folder(PathBuf::from(id)), new_tab, tx);
            }
        }
        Target::Layout(index) => {
            s.apply_saved_layout(*index, new_tab);
            super::keys::focus_new_tab(s, tx);
        }
        Target::Tag(id) => {
            super::tags::activate_tag_row(s, &format!("{}{id}", super::tags::ROW_TAG_PREFIX));
        }
        Target::Bookmark(url) => super::bookmarks::open_bookmark_url(s, url.clone()),
        Target::Typed(text) => check_typed(s, pane, text),
        Target::Search(query) => search_personal_folder(s, pane, query, tx),
    }
}

fn search_personal_folder(s: &mut AppState, pane: u32, query: &str, tx: &mut Tx) {
    let Some(home) = s.home.clone() else { return };
    s.open_path(PaneId(pane), home, true);
    if let Some(bar) = s.shell.active_toolbar_mut() {
        bar.search.query = rune::TextEdit::new(query);
    }
    s.start_search(query.to_owned());
    tx.focus_when_shown("toolbar/search", true);
}

/// Look at a typed path on a worker; [`poll`] opens it or says it is not there.
fn check_typed(s: &mut AppState, pane: u32, text: &str) {
    let path = typed_path(text, s.home.as_deref());
    let text = text.to_owned();
    s.home_page.check = rune::task::spawn_reply("home-path", s.wake.clone(), move || {
        let folder = path.metadata().ok().map(|meta| meta.is_dir());
        (pane, text, path, folder)
    })
    .ok();
}

/// Look, off this thread, for the items the page shows. Paths on the network or behind
/// an automount are not touched, and only the entry itself is asked for, so nothing kept
/// in the cloud is downloaded.
fn look_for_missing(s: &mut AppState) {
    if s.home_page.look.is_some() {
        s.home_page.look_again = true;
        return;
    }
    let home = s.home_config();
    let raw = cajonera_core::config::sidebar::FAVORITES_SECTION_ID;
    let mut paths: Vec<PathBuf> = home.pins.iter().map(|pin| pin.path.clone()).collect();
    paths.extend(super::sidebar_sections::section_paths(s, raw));
    paths.extend(s.tags.recents.paths().iter().cloned());
    paths.extend(s.home_page.recent_files.paths().iter().cloned());
    if paths.is_empty() {
        return;
    }
    s.home_page.look = rune::task::spawn_reply("home-look", s.wake.clone(), move || {
        paths
            .into_iter()
            .filter(|path| !cajonera_core::mounts::is_network_or_automount(path))
            .filter(|path| {
                path.symlink_metadata()
                    .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
            })
            .collect()
    })
    .ok();
}

/// Take the answers of the page's workers.
pub(crate) fn poll(s: &mut AppState, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(reply) = s.home_page.look.as_mut().and_then(Reply::take) {
        s.home_page.look = None;
        if let Ok(missing) = reply
            && missing != s.home_page.missing
        {
            s.home_page.missing = missing;
            changed = true;
        }
        if std::mem::take(&mut s.home_page.look_again) {
            look_for_missing(s);
        }
    }
    if let Some(reply) = s.home_page.completion.as_mut().and_then(Reply::take) {
        s.home_page.completion = None;
        if let Ok((pane, text, folders)) = reply
            && let Some(search) = s.home_page.boxes.get_mut(&pane)
            && search.text.text.trim() == text
        {
            search.folders = folders;
            changed = true;
        }
        if let Some(pane) = s.home_page.completion_again.take() {
            complete(s, pane);
        }
    }
    if let Some(reply) = s.home_page.check.as_mut().and_then(Reply::take) {
        s.home_page.check = None;
        if let Ok((pane, text, path, folder)) = reply
            && s.is_home_pane(PaneId(pane))
        {
            changed = true;
            match folder {
                Some(true) => activate(s, pane, &Target::Folder(path), false, tx),
                Some(false) => activate(s, pane, &Target::File(path), false, tx),
                None => {
                    if let Some(search) = s.home_page.boxes.get_mut(&pane) {
                        search.not_found = Some(text);
                    }
                }
            }
        }
    }
    let mut index = 0;
    while index < s.home_page.pinning.len() {
        let Some(reply) = s.home_page.pinning[index].reply.take() else {
            index += 1;
            continue;
        };
        let job = s.home_page.pinning.remove(index);
        if let Ok(items) = reply {
            pin_known(s, items, job.at);
        }
        changed = true;
    }
    changed
}

// ---- recent files --------------------------------------------------------------------

/// Remember a file that was opened. With the Recent block hidden nothing is kept.
pub(crate) fn record_file(s: &mut AppState, path: &Path) {
    crate::usage::opened(s, path);
    if s.home_config().is_hidden(HomeBlock::Recent)
        || path.to_str().is_none()
        || crate::drawer::is_trash_path(path)
    {
        return;
    }
    if s.home_page.recent_files.record(path) {
        s.home_page.missing.remove(path);
        save_recent_files(s);
    }
}

fn save_recent_files(s: &mut AppState) {
    s.windows.broadcast(&s.home_page.recent_files, install);
    let Some(paths) = s.history_paths() else {
        return;
    };
    let store = RecentsStore::new(paths.recent_files_file());
    if let Err(error) = store.save(&s.home_page.recent_files) {
        s.push_toast(ToastLevel::Error, error);
    }
}

/// The block an item is in, from its key (`home/<pane>/<block>/…`).
fn block_in_key(key: &str) -> Option<HomeBlock> {
    block_of(key.split('/').nth(2)?)
}

/// Whether there are recent files to clear.
pub(super) fn has_recent_files(s: &AppState) -> bool {
    !s.home_page.recent_files.paths().is_empty()
}

/// The search across the PC forgets them too: cleared means cleared.
pub(crate) fn clear_recent_files(s: &mut AppState) {
    crate::usage::forget_all(s, false);
    if s.home_page.recent_files.clear() {
        save_recent_files(s);
    }
}

// ---- pins and blocks -----------------------------------------------------------------

/// Change `[home]` and write it. A failed write puts back what was there.
fn change_home(s: &mut AppState, change: impl FnOnce(&mut HomeConfig) -> bool) -> bool {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return false;
    };
    let previous = file.config().home.clone();
    if !change(&mut file.config_mut().home) {
        return false;
    }
    if let Err(error) = file.save() {
        file.config_mut().home = previous;
        let message = error.to_string();
        s.push_toast(ToastLevel::Error, message);
        return false;
    }
    true
}

/// Pin `paths` at `at`, or last. The ones whose kind no listing knows are looked up on a
/// worker first.
fn pin(s: &mut AppState, paths: &[PathBuf], at: Option<usize>) {
    let paths: Vec<PathBuf> = paths
        .iter()
        .filter(|path| !crate::drawer::is_trash_path(path))
        .cloned()
        .collect();
    if paths.is_empty() {
        return;
    }
    let kinds: Option<Vec<(PathBuf, bool)>> = paths
        .iter()
        .map(|path| match s.entry_kind(path)? {
            cajonera_core::EntryKind::Dir => Some((path.clone(), true)),
            cajonera_core::EntryKind::File => Some((path.clone(), false)),
            _ => None,
        })
        .collect();
    if let Some(items) = kinds {
        pin_known(s, items, at);
        return;
    }
    if let Ok(reply) = rune::task::spawn_reply("home-pin", s.wake.clone(), move || {
        paths
            .into_iter()
            .map(|path| {
                let folder = path.is_dir();
                (path, folder)
            })
            .collect()
    }) {
        s.home_page.pinning.push(PinJob { at, reply });
    }
}

fn pin_known(s: &mut AppState, items: Vec<(PathBuf, bool)>, at: Option<usize>) {
    let home = s.home_config();
    if items.iter().all(|(path, _)| home.is_pinned(path)) {
        s.push_toast(ToastLevel::Info, t("home.already_pinned"));
        return;
    }
    let pinned = change_home(s, |home| {
        let before = home.pins.len();
        let at = at.unwrap_or(before);
        for (path, folder) in items {
            home.pin(&path, folder, Some(at + home.pins.len() - before));
        }
        home.pins.len() != before
    });
    if pinned && !s.on_home() {
        s.push_toast(ToastLevel::Success, t("home.pinned"));
    }
}

/// Whether every one of `paths` is on the page.
pub(super) fn all_pinned(s: &AppState, paths: &[PathBuf]) -> bool {
    let home = s.home_config();
    !paths.is_empty() && paths.iter().all(|path| home.is_pinned(path))
}

/// Pin `paths`, or take them off the page when they are all there.
pub(super) fn toggle_pins(s: &mut AppState, paths: &[PathBuf]) {
    if all_pinned(s, paths) {
        change_home(s, |home| {
            paths.iter().fold(false, |any, path| home.unpin(path) | any)
        });
    } else {
        pin(s, paths, None);
    }
}

/// Move a pin one place earlier or later.
pub(super) fn step_pin(s: &mut AppState, path: &Path, later: bool) {
    change_home(s, |home| {
        let Some(from) = home
            .pins
            .iter()
            .position(|pin| same_recent_path(&pin.path, path))
        else {
            return false;
        };
        let to = if later {
            from + 1
        } else {
            from.saturating_sub(1)
        };
        home.move_pin(path, to)
    });
}

/// Drop a pin in the gap `slot`, counted with the pin still in its old place.
fn drop_pin(s: &mut AppState, path: &Path, slot: Option<usize>) {
    change_home(s, |home| {
        let from = home
            .pins
            .iter()
            .position(|pin| same_recent_path(&pin.path, path));
        let slot = slot.unwrap_or(home.pins.len());
        let to = slot - usize::from(from.is_some_and(|from| from < slot));
        home.move_pin(path, to)
    });
}

/// Keys of a pin: Delete takes it off the page, Ctrl with an arrow moves it.
fn pin_keys(s: &mut AppState, pane: u32, path: &Path, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let mods = ev.mods;
    match ev.key {
        Key::Delete if !(mods.shift || mods.ctrl || mods.cmd || mods.alt) => {
            let at = s
                .home_config()
                .pins
                .iter()
                .position(|pin| same_recent_path(&pin.path, path));
            toggle_pins(s, &[path.to_path_buf()]);
            // Keep the keyboard beside the pin that left.
            let prefix = format!("home/{pane}/{}", block_id(HomeBlock::Pinned));
            let left = pinned_items(s, &prefix);
            let next = at.and_then(|at| left.get(at).or(left.last()));
            tx.focus(
                next.map_or_else(|| search_key(pane), |item| item.key.clone()),
                true,
            );
            true
        }
        Key::Left | Key::Right if (mods.ctrl || mods.cmd) && !mods.alt && !mods.shift => {
            step_pin(s, path, ev.key == Key::Right);
            tx.animated();
            true
        }
        _ => false,
    }
}

// ---- drags ---------------------------------------------------------------------------

/// The paths a drag would pin.
fn dragged_paths(payload: &rune::DragPayload) -> Option<Vec<PathBuf>> {
    if let Some(drag) = payload.downcast_ref::<crate::files_drag::FileDrag>() {
        return Some(drag.sources.clone());
    }
    if let Some(drag) = payload.downcast_ref::<breadcrumbs::SegmentDrag>() {
        return Some(vec![drag.0.clone()]);
    }
    payload
        .downcast_ref::<super::sidebar_sections::SectionFolderDrag>()
        .map(|drag| vec![drag.path.clone()])
}

fn accepts(payload: &rune::DragPayload) -> bool {
    payload.downcast_ref::<PinDrag>().is_some()
        || dragged_paths(payload)
            .is_some_and(|paths| paths.iter().any(|path| !crate::drawer::is_trash_path(path)))
}

/// A drag is over the page at `at`, or left it.
fn hover(s: &mut AppState, pane: u32, at: Option<usize>, over: bool) {
    let here = Some((pane, at));
    if over {
        if s.home_page.drop != here {
            crate::files_drag::leave_folders(s);
            s.home_page.drop = here;
        }
    } else if s.home_page.drop == here {
        s.home_page.drop = None;
    }
}

/// A drop on the page pins. It never moves or copies a file.
fn dropped(s: &mut AppState, pane: u32, payload: &rune::DragPayload, at: Option<usize>) {
    s.home_page.drop = None;
    crate::files_drag::end_drag(s);
    activate_pane(s, pane);
    if let Some(PinDrag(path)) = payload.downcast_ref::<PinDrag>() {
        drop_pin(s, path, at);
    } else if let Some(paths) = dragged_paths(payload) {
        pin(s, &paths, at);
    }
}

// ---- menus and keys ------------------------------------------------------------------

fn open_menu(
    s: &mut AppState,
    menu: MenuView,
    point: Option<(f32, f32)>,
    trigger: String,
    tx: &mut Tx,
) {
    if let Some(first) = menu
        .items
        .iter()
        .find(|item| item.enabled && !item.separator)
    {
        tx.focus_when_shown(format!("menu/{}", first.key), true);
    }
    s.shell.overlays.open_menu(menu, point, Some(trigger));
}

/// The menu of the empty page: which blocks it shows.
fn page_menu(s: &AppState) -> MenuView {
    let home = s.home_config();
    let items = home
        .blocks
        .iter()
        .map(|&block| MenuItemView {
            checked: !home.is_hidden(block),
            ..MenuItemView::new(&format!("home-{}", block_id(block)), block_title(block))
                .action(MenuCmd::HomeToggleBlock)
                .arg(block_id(block))
        })
        .collect();
    MenuView {
        title: Some(t("home.customize")),
        items,
    }
}

fn block_menu(s: &AppState, block: HomeBlock) -> MenuView {
    let home = s.home_config();
    let can_move = |down| home.clone().into_owned().move_block(block, down);
    let entry = |key: &str, label: &str, enabled, action| {
        super::keys::menu_entry(key, t(label), None, enabled, false, false, action)
            .arg(block_id(block))
    };
    let mut items = Vec::new();
    if block == HomeBlock::Recent {
        items.extend([
            entry(
                "home-clear-folders",
                "home.clear_folders",
                !s.tags.recents.paths().is_empty(),
                MenuCmd::ClearRecentFolders,
            ),
            entry(
                "home-clear-files",
                "home.clear_files",
                has_recent_files(s),
                MenuCmd::ClearRecentFiles,
            ),
            MenuItemView::separator(),
        ]);
    }
    items.extend([
        entry(
            "home-up",
            "home.move_up",
            can_move(false),
            MenuCmd::HomeBlockUp,
        ),
        entry(
            "home-down",
            "home.move_down",
            can_move(true),
            MenuCmd::HomeBlockDown,
        ),
        entry("home-hide", "home.hide", true, MenuCmd::HomeToggleBlock),
    ]);
    MenuView {
        title: Some(block_title(block)),
        items,
    }
}

/// The menu of one item, `None` for the ones that only open.
fn item_menu(s: &AppState, item: &Item) -> Option<MenuView> {
    let mut items = Vec::new();
    match &item.target {
        Target::Layout(index) => {
            for (key, label, action) in [
                ("open", "ops.open", MenuCmd::OpenLayout),
                (
                    "open-tab",
                    "layouts.open_new_tab",
                    MenuCmd::OpenLayoutInNewTab,
                ),
            ] {
                let entry = MenuItemView::new(key, t(label));
                items.push(entry.action(action).arg(index.to_string()));
            }
        }
        Target::Folder(path) | Target::File(path) => {
            path_menu(
                s,
                &mut items,
                item,
                path,
                matches!(item.target, Target::Folder(_)),
            );
        }
        Target::Device(id) if !id.starts_with(super::kdeconnect::ROW_KDECONNECT_PREFIX) => {
            path_menu(s, &mut items, item, Path::new(id), true);
        }
        _ => return None,
    }
    Some(MenuView { title: None, items })
}

fn path_menu(s: &AppState, items: &mut Vec<MenuItemView>, item: &Item, path: &Path, folder: bool) {
    let entry = |key: &str, label: &str, action| {
        MenuItemView::new(key, t(label))
            .action(action)
            .target(path.to_path_buf())
    };
    if folder {
        items.push(entry("open", "ops.open", MenuCmd::OpenTarget));
        items.push(entry(
            "open-tab",
            "ops.open_new_tab",
            MenuCmd::OpenTargetInNewTab,
        ));
    } else {
        items.push(entry("open", "ops.open", MenuCmd::OpenTargetFile));
        items.push(entry("open-with", "ops.open_with", MenuCmd::OpenWith));
        if let Some(parent) = path.parent() {
            items.push(
                MenuItemView::new("home-show-folder", t("home.show_in_folder"))
                    .action(MenuCmd::OpenTarget)
                    .target(parent.to_path_buf()),
            );
        }
    }
    items.push(MenuItemView::separator());
    let home = s.home_config();
    let place = home
        .pins
        .iter()
        .position(|pin| same_recent_path(&pin.path, path));
    items.push(pin_entry(place.is_some()).target(path.to_path_buf()));
    if let Some(place) = place
        && block_in_key(&item.key) == Some(HomeBlock::Pinned)
    {
        for (key, label, shortcut, enabled, action) in [
            (
                "home-pin-earlier",
                "home.pin_earlier",
                if cfg!(target_os = "macos") {
                    "⌘+←"
                } else {
                    "Ctrl+←"
                },
                place > 0,
                MenuCmd::PinEarlier,
            ),
            (
                "home-pin-later",
                "home.pin_later",
                if cfg!(target_os = "macos") {
                    "⌘+→"
                } else {
                    "Ctrl+→"
                },
                place + 1 < home.pins.len(),
                MenuCmd::PinLater,
            ),
        ] {
            items.push(
                super::keys::menu_entry(
                    key,
                    t(label),
                    Some(shortcut),
                    enabled,
                    false,
                    false,
                    action,
                )
                .target(path.to_path_buf()),
            );
        }
    }
    if block_in_key(&item.key) == Some(HomeBlock::Recent) {
        let remove = if folder {
            MenuCmd::RemoveRecent
        } else {
            MenuCmd::RemoveRecentFile
        };
        items.push(entry("remove-recent", "recents.remove", remove));
    }
    items.push(MenuItemView::separator());
    items.push(entry("copy-path", "ops.copy_path", MenuCmd::CopyTargetPath));
    items.push(super::copy_as::entry_for(path, folder));
    if folder && super::icon_overrides::favorite_icon_key(path).is_some() {
        items.push(entry(
            "customize-folder",
            "ops.customize_folder",
            MenuCmd::CustomizeFolder,
        ));
    }
    items.push(entry("properties", "ops.properties", MenuCmd::Properties));
}

/// "Pin to Home" or "Unpin from Home". Without a target it acts on the selection.
pub(super) fn pin_entry(pinned: bool) -> MenuItemView {
    let label = if pinned { "home.unpin" } else { "home.pin" };
    MenuItemView::new("home-pin", t(label)).action(MenuCmd::TogglePin)
}

/// The menu key, or a right click on the empty page: the menu of the focused item, or
/// the page's own.
pub(super) fn context_menu(s: &mut AppState, point: Option<(f32, f32)>, tx: &mut Tx) {
    let Some(pane) = s.active_pane_id() else {
        return;
    };
    let focused = tx.focused().map(str::to_owned);
    let item = focused.filter(|_| point.is_none()).and_then(|key| {
        blocks(s, pane.0)
            .into_iter()
            .flat_map(|block| block.groups)
            .flat_map(|group| group.items)
            .find(|item| item.key == key)
    });
    match item {
        Some(item) => {
            if item_menu(s, &item).is_some() {
                open_under(item.key.clone(), tx, move |s| item_menu(s, &item));
            }
        }
        None => {
            let menu = page_menu(s);
            open_menu(s, menu, point, search_key(pane.0), tx);
        }
    }
}

/// Open a menu under the element `key`, which gets the focus back.
fn open_under(
    key: String,
    tx: &mut Tx,
    menu: impl FnOnce(&AppState) -> Option<MenuView> + 'static,
) {
    let trigger = key.clone();
    tx.read_layout(key, move |s: &mut AppState, rect, tx| {
        if let Some(menu) = menu(s) {
            let point = rect.map(|r| (r[0], r[1] + r[3] + 2.0));
            open_menu(s, menu, point, trigger, tx);
        }
    });
}

/// A menu command of the page.
pub(super) fn run_menu_cmd(
    s: &mut AppState,
    action: MenuCmd,
    target: Option<&Path>,
    arg: Option<&str>,
    tx: &mut Tx,
) {
    let block = arg.and_then(block_of);
    match action {
        MenuCmd::TogglePin => {
            let paths = target.map_or_else(|| s.selection_in_order(), |path| vec![path.into()]);
            toggle_pins(s, &paths);
        }
        MenuCmd::PinEarlier | MenuCmd::PinLater => {
            if let Some(path) = target {
                step_pin(s, path, action == MenuCmd::PinLater);
            }
        }
        MenuCmd::HomeBlockUp | MenuCmd::HomeBlockDown => {
            if let Some(block) = block {
                change_home(s, |home| {
                    home.move_block(block, action == MenuCmd::HomeBlockDown)
                });
            }
        }
        MenuCmd::HomeToggleBlock => {
            if let Some(block) = block {
                change_home(s, |home| {
                    home.set_hidden(block, !home.is_hidden(block));
                    true
                });
            }
        }
        MenuCmd::ClearRecentFolders => super::tags::clear_recents(s),
        MenuCmd::ClearRecentFiles => clear_recent_files(s),
        MenuCmd::RemoveRecentFile => {
            if let Some(path) = target
                && s.home_page.recent_files.remove(path)
            {
                save_recent_files(s);
                crate::usage::forget(s, path);
            }
        }
        MenuCmd::OpenTargetFile => {
            if let (Some(path), Some(pane)) = (target, s.active_pane_id())
                && s.open_item(pane, path, false)
            {
                focus_file_view(s, tx);
            }
        }
        MenuCmd::OpenLayout | MenuCmd::OpenLayoutInNewTab => {
            if let Some(index) = arg.and_then(|arg| arg.parse().ok()) {
                s.apply_saved_layout(index, action == MenuCmd::OpenLayoutInNewTab);
                super::keys::focus_new_tab(s, tx);
            }
        }
        _ => {}
    }
}

/// Window shortcuts that mean something else on the page, or nothing: the ones that need
/// a folder say so instead of acting on the last one shown.
pub(super) fn shortcut(s: &mut AppState, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !showing(s) {
        return false;
    }
    let mods = ev.mods;
    match &ev.key {
        Key::Command('f') if mods.cmd => {
            focus_file_view(s, tx);
            true
        }
        Key::Command('v') if mods.cmd && !mods.shift && !mods.alt => {
            let typing = tx.focus_within("path-field")
                || s.active_pane_id()
                    .is_some_and(|pane| tx.focus_within(&search_key(pane.0)));
            if typing {
                return false;
            }
            s.push_toast(ToastLevel::Info, t("home.needs_folder"));
            true
        }
        Key::Command('n') if mods.cmd && (mods.shift || mods.alt) => {
            s.push_toast(ToastLevel::Info, t("home.needs_folder"));
            true
        }
        Key::Function(4) if !mods.alt => {
            s.push_toast(ToastLevel::Info, t("home.needs_folder"));
            true
        }
        // The page has no view modes.
        Key::Command('1'..='5') if mods.cmd && mods.shift => true,
        _ => false,
    }
}
