//! The native trash is queried only while its view is open. Mutations consume
//! the displayed snapshot; they never empty a newer listing implicitly.

use super::{MenuCmd, MenuItemView, MenuView, *};
use crate::views::files::format_size;
use cajonera_core::fsops::bin::{self, Entry};
use rune::task::Reply;
use rune_kit::ScrollBar as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Confirm {
    Empty,
    Delete(usize),
}

pub struct Trash {
    pub open: bool,
    selected: Option<usize>,
    confirm: Option<Confirm>,
    sort_by: cajonera_core::SortBy,
    sort_reverse: bool,
    items: Vec<Entry>,
    job: Option<Reply<Result<Vec<Entry>, String>>>,
    error: Option<String>,
    permission_denied: bool,
    mutating: bool,
}

impl Default for Trash {
    fn default() -> Self {
        Self {
            open: false,
            selected: None,
            confirm: None,
            sort_by: cajonera_core::SortBy::Modified,
            sort_reverse: true,
            items: Vec::new(),
            job: None,
            error: None,
            permission_denied: false,
            mutating: false,
        }
    }
}

/// A Trash with something in it and its question open, for the headless scenes.
pub(crate) fn sample_confirm(s: &mut AppState) {
    s.trash.open = true;
    s.trash.confirm = Some(Confirm::Empty);
    s.shell.sidebar.active = Some("trash".into());
}

enum Action {
    List,
    Restore(usize),
    Delete(usize),
    Empty,
}

pub fn open(s: &mut AppState) {
    super::bookmarks::exit(s);
    super::tags::exit(s);
    s.trash.open = true;
    s.trash.selected = None;
    s.trash.confirm = None;
    s.shell.sidebar.active = Some("trash".into());
    start(s, Action::List);
}

pub fn exit(s: &mut AppState) {
    if !s.trash.open {
        return;
    }
    close(s);
    s.shell.sidebar.active = s.active_folder_row();
}

pub(super) fn dismiss(s: &mut AppState) -> bool {
    if !s.trash.open {
        return false;
    }
    if s.trash.confirm.take().is_some() {
        return true;
    }
    exit(s);
    true
}

pub(super) fn item_count(s: &AppState) -> usize {
    s.trash.items.len()
}

pub(super) fn is_loading(s: &AppState) -> bool {
    s.trash.job.is_some()
}

pub(super) fn selected_index(s: &AppState) -> Option<usize> {
    s.trash.selected.filter(|&i| i < s.trash.items.len())
}

/// Identity of the selected item, which outlives a reload; its position does not.
pub(super) fn selected_id(s: &AppState) -> Option<std::ffi::OsString> {
    selected_index(s).map(|index| s.trash.items[index].item.id.clone())
}

pub(super) fn select_id(s: &mut AppState, id: Option<&std::ffi::OsStr>) {
    s.trash.selected = s
        .trash
        .items
        .iter()
        .position(|entry| Some(entry.item.id.as_os_str()) == id);
}

pub(super) fn restore(s: &mut AppState, index: usize) {
    start(s, Action::Restore(index));
}

pub(super) fn reveal(s: &mut AppState, index: usize) {
    #[cfg(target_os = "macos")]
    if let Some(entry) = s.trash.items.get(index) {
        s.send(cajonera_core::Command::Finder {
            reveal: Some(std::path::PathBuf::from(&entry.item.id)),
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (s, index);
}

pub(super) fn open_in_finder(s: &mut AppState) {
    #[cfg(target_os = "macos")]
    s.send(cajonera_core::Command::Finder { reveal: None });
    #[cfg(not(target_os = "macos"))]
    let _ = s;
}

fn open_full_disk_access_settings(s: &mut AppState) {
    #[cfg(target_os = "macos")]
    s.send(cajonera_core::Command::OpenFullDiskAccessSettings);
    #[cfg(not(target_os = "macos"))]
    let _ = s;
}

pub(super) fn request_delete(s: &mut AppState, index: usize) {
    if index < s.trash.items.len() && s.trash.job.is_none() {
        s.trash.selected = Some(index);
        s.trash.confirm = Some(Confirm::Delete(index));
    }
}

pub(super) fn request_empty(s: &mut AppState) {
    if !s.trash.items.is_empty() && s.trash.job.is_none() {
        s.trash.confirm = Some(Confirm::Empty);
    }
}

pub(super) fn reload(s: &mut AppState) {
    start(s, Action::List);
}

pub(super) fn set_sort_by(s: &mut AppState, by: cajonera_core::SortBy) {
    s.trash.sort_by = by;
    s.trash.selected = None;
    sort_items(&mut s.trash);
}

pub(super) fn set_sort_reverse(s: &mut AppState, reverse: bool) {
    s.trash.sort_reverse = reverse;
    s.trash.selected = None;
    sort_items(&mut s.trash);
}

fn sort_items(trash: &mut Trash) {
    let by = trash.sort_by;
    let reverse = trash.sort_reverse;
    let cmp_name = |a: &Entry, b: &Entry| {
        a.item
            .name
            .to_string_lossy()
            .to_lowercase()
            .cmp(&b.item.name.to_string_lossy().to_lowercase())
    };
    trash.items.sort_unstable_by(|a, b| {
        let ord = match by {
            cajonera_core::SortBy::Name => {
                let ord = cmp_name(a, b);
                if reverse { ord.reverse() } else { ord }
            }
            cajonera_core::SortBy::Size => {
                let ord = a.size_bytes.unwrap_or(0).cmp(&b.size_bytes.unwrap_or(0));
                if reverse { ord.reverse() } else { ord }
            }
            cajonera_core::SortBy::Modified => {
                let ord = a.item.time_deleted.cmp(&b.item.time_deleted);
                if reverse { ord.reverse() } else { ord }
            }
            cajonera_core::SortBy::Type => {
                let ord = entry_type_label(a).cmp(&entry_type_label(b));
                if reverse { ord.reverse() } else { ord }
            }
            cajonera_core::SortBy::Extension => {
                let ext = |name: &std::ffi::OsStr| {
                    std::path::Path::new(name)
                        .extension()
                        .map(|e| e.to_string_lossy().to_ascii_lowercase())
                };
                match (ext(&a.item.name), ext(&b.item.name)) {
                    (Some(a), Some(b)) => {
                        let ord = a.cmp(&b);
                        if reverse { ord.reverse() } else { ord }
                    }
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                }
            }
            cajonera_core::SortBy::Created
            | cajonera_core::SortBy::Accessed
            | cajonera_core::SortBy::Permissions
            | cajonera_core::SortBy::Owner
            | cajonera_core::SortBy::Group => {
                let ord = cmp_name(a, b);
                if reverse { ord.reverse() } else { ord }
            }
        };
        ord.then_with(|| cmp_name(a, b))
            .then_with(|| a.item.id.cmp(&b.item.id))
    });
}

fn close(s: &mut AppState) {
    if s.trash.mutating {
        s.trash.open = false;
    } else {
        s.trash = Trash::default();
    }
}

fn start(s: &mut AppState, action: Action) {
    let trash = &mut s.trash;
    if trash.job.is_some() {
        return;
    }
    if matches!(action, Action::Empty) && trash.confirm != Some(Confirm::Empty) {
        return;
    }
    if let Action::Delete(index) = action
        && trash.confirm != Some(Confirm::Delete(index))
    {
        return;
    }
    let snapshot = std::mem::take(&mut trash.items);
    trash.selected = None;
    trash.confirm = None;
    trash.error = None;
    trash.permission_denied = false;
    trash.mutating = !matches!(action, Action::List);
    match rune::task::spawn_reply("native-trash", s.wake.clone(), move || {
        match action {
            Action::List => {}
            Action::Restore(index) => {
                if let Some(entry) = snapshot.into_iter().nth(index) {
                    bin::restore(entry.item)?;
                }
            }
            Action::Delete(index) => {
                if let Some(entry) = snapshot.into_iter().nth(index) {
                    bin::purge_one(entry.item)?;
                }
            }
            Action::Empty => bin::empty(snapshot.into_iter().map(|e| e.item).collect())?,
        }
        bin::list_entries()
    }) {
        Ok(job) => trash.job = Some(job),
        Err(e) => {
            trash.error = Some(e.to_string());
            trash.mutating = false;
        }
    }
}

pub fn poll(s: &mut AppState) -> bool {
    let Some(reply) = s.trash.job.as_mut().and_then(Reply::take) else {
        return false;
    };
    s.trash.job = None;
    if std::mem::take(&mut s.trash.mutating) {
        s.dirty_panes.extend(s.visible_panes());
    }
    match reply.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(items) => {
            if s.trash.open {
                s.trash.items = items;
                sort_items(&mut s.trash);
            }
        }
        Err(error) => {
            let is_perm_denied = error == bin::PERMISSION_DENIED;
            let error = if error == bin::CHANGED {
                t("trash.changed")
            } else if is_perm_denied {
                if i18n::current() == i18n::Locale::Es {
                    "macOS impide leer ~/.Trash sin «Acceso total al disco». Concédelo en Ajustes del Sistema → Privacidad y seguridad → Acceso total al disco, o ábrela en Finder.".to_owned()
                } else {
                    "macOS blocks reading ~/.Trash without Full Disk Access. Grant it in System Settings → Privacy & Security → Full Disk Access, or open it in Finder.".to_owned()
                }
            } else {
                error
            };
            if s.trash.open {
                s.trash.permission_denied = is_perm_denied;
                s.trash.error = Some(error);
            } else {
                s.push_toast(ToastLevel::Error, error);
            }
        }
    }
    true
}

fn open_item_menu(s: &mut AppState, index: usize, point: (f32, f32), trigger: String) {
    let Some(entry) = s.trash.items.get(index) else {
        return;
    };
    let restorable = bin::can_restore(&entry.item);
    s.trash.selected = Some(index);
    let idx = index.to_string();
    let mut items = Vec::new();
    if restorable {
        items.push(
            MenuItemView::new("trash-restore", t("ops.restore"))
                .action(MenuCmd::TrashRestore)
                .arg(idx.clone()),
        );
    } else if cfg!(target_os = "macos") {
        let label = if i18n::current() == i18n::Locale::Es {
            "Mostrar en Finder"
        } else {
            "Reveal in Finder"
        };
        items.push(
            MenuItemView::new("trash-reveal", label)
                .action(MenuCmd::TrashReveal)
                .arg(idx.clone()),
        );
    }
    items.push(
        MenuItemView::new("trash-delete", t("ops.delete"))
            .action(MenuCmd::TrashDelete)
            .arg(idx),
    );
    items.push(MenuItemView::separator());
    items.push(MenuItemView::new("trash-empty", t("trash.empty")).action(MenuCmd::TrashEmpty));
    items.push(MenuItemView::new("trash-reload", t("nav.reload")).action(MenuCmd::TrashReload));
    if cfg!(target_os = "macos") {
        let label = if i18n::current() == i18n::Locale::Es {
            "Abrir en Finder"
        } else {
            "Open in Finder"
        };
        items.push(MenuItemView::new("trash-open-finder", label).action(MenuCmd::TrashOpenFinder));
    }
    s.shell
        .overlays
        .open_menu(MenuView { title: None, items }, Some(point), Some(trigger));
}

fn open_background_menu(s: &mut AppState, point: (f32, f32), trigger: String) {
    let empty = s.trash.items.is_empty();
    let mut empty_item =
        MenuItemView::new("trash-empty", t("trash.empty")).action(MenuCmd::TrashEmpty);
    empty_item.enabled = !empty;
    let mut items = vec![
        empty_item,
        MenuItemView::new("trash-reload", t("nav.reload")).action(MenuCmd::TrashReload),
    ];
    if cfg!(target_os = "macos") {
        let label = if i18n::current() == i18n::Locale::Es {
            "Abrir en Finder"
        } else {
            "Open in Finder"
        };
        items.push(MenuItemView::new("trash-open-finder", label).action(MenuCmd::TrashOpenFinder));
    }
    s.shell
        .overlays
        .open_menu(MenuView { title: None, items }, Some(point), Some(trigger));
}

fn format_deleted(secs: i64) -> String {
    match jiff::Timestamp::from_second(secs) {
        Ok(ts) => ts
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .strftime(i18n::current().date_time_format())
            .to_string(),
        Err(_) => "–".to_owned(),
    }
}

fn entry_type_label(entry: &Entry) -> String {
    if entry.is_dir {
        return t("trash.type.folder");
    }
    let name = entry.item.name.to_string_lossy();
    let ext = std::path::Path::new(name.as_ref())
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_uppercase());
    match ext {
        Some(ext) if !ext.is_empty() => t_args("trash.type.file_ext", &[("ext", ext)]),
        _ => t("trash.type.file"),
    }
}

fn entry_icon(entry: &Entry, p: &theme::Palette) -> El {
    if entry.is_dir {
        return glyph(&icons::FOLDER_SOLID, 16.0, p.accent.ink());
    }
    let name = entry.item.name.to_string_lossy();
    let ext = std::path::Path::new(name.as_ref())
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let icon = match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "avif" => &icons::PHOTO,
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" => &icons::ARCHIVE,
        _ => &icons::DOCUMENT,
    };
    glyph(icon, 16.0, p.text_secondary.ink())
}

fn format_entry_size(entry: &Entry) -> String {
    if let Some(bytes) = entry.size_bytes {
        format_size(Some(bytes))
    } else if let Some(count) = entry.entry_count {
        i18n::plural("trash.items", count as u64)
    } else {
        "–".to_owned()
    }
}

pub(super) fn view(s: &AppState, a: theme::Appearance) -> El {
    let p = a.palette();
    let look = settings_look(a);
    let trash = &s.trash;
    let count = trash.items.len();

    let mut root = col()
        .key("trash")
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .fill(p.bg.ink())
        .role("region")
        .label(t("trash.title"));

    if let Some(confirm) = trash.confirm {
        let (title, message, confirm_label) = match confirm {
            Confirm::Empty => (
                t("trash.empty_confirm"),
                i18n::plural("trash.empty_message", count as u64),
                t("trash.empty"),
            ),
            Confirm::Delete(index) => {
                let name = trash
                    .items
                    .get(index)
                    .map(|e| e.item.name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                (
                    t_args("trash.delete_title", &[("name", name)]),
                    t("trash.delete_message"),
                    t("ops.delete"),
                )
            }
        };
        root = root.child(
            row()
                .key("trash/confirm-bar")
                .w_full()
                .px(20.0)
                .py(12.0)
                .gap(12.0)
                .center_y()
                .fill(p.danger.ink().alpha(0.08))
                .border_sides([0.0, 0.0, 1.0, 0.0], p.danger.ink().alpha(0.25))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(txt(title, TYPE_BODY_MEDIUM, p.text_primary.ink()).truncate())
                        .child(txt(message, TYPE_SMALL, p.danger.ink())),
                )
                .child(
                    look.button(&t("common.cancel"), false)
                        .on_press(|s: &mut AppState| s.trash.confirm = None)
                        .key("trash/cancel")
                        .autofocus()
                        .default_button(),
                )
                .child(
                    look.toned_icon(&confirm_label, &icons::TRASH, rune_settings::Tone::Destroy)
                        .on_press(move |s: &mut AppState| match confirm {
                            Confirm::Empty => start(s, Action::Empty),
                            Confirm::Delete(index) => start(s, Action::Delete(index)),
                        })
                        .key("trash/confirm"),
                ),
        );
    }

    if trash.job.is_some() {
        return root.child(
            col()
                .key("trash/loading")
                .w_full()
                .grow(1.0)
                .center()
                .gap(8.0)
                .child(txt(t("common.loading"), TYPE_BODY, p.text_muted.ink())),
        );
    }

    if let Some(error) = &trash.error {
        let mut actions = row().gap(8.0).center_y();
        if cfg!(target_os = "macos") && trash.permission_denied {
            let label = if i18n::current() == i18n::Locale::Es {
                "Abrir ajustes de privacidad"
            } else {
                "Open Privacy Settings"
            };
            actions = actions.child(
                look.button(label, true)
                    .on_press(|s: &mut AppState| open_full_disk_access_settings(s))
                    .key("trash/open-privacy-settings"),
            );
        }
        actions = actions.child(
            look.button(&t("common.retry"), false)
                .on_press(|s: &mut AppState| start(s, Action::List))
                .key("trash/retry"),
        );
        if cfg!(target_os = "macos") {
            let label = if i18n::current() == i18n::Locale::Es {
                "Abrir en Finder"
            } else {
                "Open in Finder"
            };
            actions = actions.child(
                look.button(label, false)
                    .on_press(|s: &mut AppState| open_in_finder(s))
                    .key("trash/open-finder"),
            );
        }
        return root.child(
            col()
                .key("trash/error")
                .w_full()
                .grow(1.0)
                .center()
                .gap(12.0)
                .px(32.0)
                .child(txt(error.clone(), TYPE_BODY, p.danger.ink()).wrap())
                .child(actions),
        );
    }

    if count == 0 {
        return root.child(
            crate::views::files::empty::empty_pane(&p, &icons::TRASH, t("trash.empty_state"), None)
                .key("trash/empty-state")
                .on_secondary_press(|s: &mut AppState, press, _| {
                    open_background_menu(s, (press.x, press.y), "trash/empty-state".into());
                }),
        );
    }

    let type_header = t("trash.column.type");
    let columns = row()
        .key("trash/columns")
        .w_full()
        .h(34.0)
        .px(20.0)
        .gap(12.0)
        .center_y()
        .fill(p.surface.ink())
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .child(el().w(20.0).shrink())
        .child(
            txt(
                t("trash.column.name"),
                TYPE_SMALL_MEDIUM,
                p.text_muted.ink(),
            )
            .grow(1.6)
            .min_w(0.0)
            .truncate(),
        )
        .child(
            txt(
                t("trash.column.origin"),
                TYPE_SMALL_MEDIUM,
                p.text_muted.ink(),
            )
            .grow(2.2)
            .min_w(0.0)
            .truncate(),
        )
        .child(
            txt(
                t("trash.column.deleted"),
                TYPE_SMALL_MEDIUM,
                p.text_muted.ink(),
            )
            .w(132.0)
            .shrink()
            .truncate(),
        )
        .child(
            txt(
                t("trash.column.size"),
                TYPE_SMALL_MEDIUM,
                p.text_muted.ink(),
            )
            .w(88.0)
            .shrink()
            .truncate(),
        )
        .child(
            txt(type_header, TYPE_SMALL_MEDIUM, p.text_muted.ink())
                .w(128.0)
                .shrink()
                .truncate(),
        );

    let row_h = 34.0;
    let rows = col()
        .key("trash/items")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(
            count,
            row_h,
            |s: &AppState, i| {
                s.trash
                    .items
                    .get(i)
                    .map(|entry| entry.item.id.to_string_lossy())
                    .unwrap_or_default()
            },
            move |s: &AppState, i| {
                let Some(entry) = s.trash.items.get(i) else {
                    return row().h(row_h);
                };
                let is_selected = s.trash.selected == Some(i);
                let origin = if entry.item.original_parent.as_os_str().is_empty() {
                    "–".to_owned()
                } else {
                    entry.item.original_parent.display().to_string()
                };
                let deleted = format_deleted(entry.item.time_deleted);
                let size = format_entry_size(entry);
                let kind = entry_type_label(entry);
                let mut item_row = row()
                    .w_full()
                    .h(row_h)
                    .px(20.0)
                    .gap(12.0)
                    .center_y()
                    .hover_fill(p.surface_hover.ink())
                    .cursor(rune::Cursor::Default)
                    .on_press(move |s: &mut AppState, _: &mut Tx| {
                        s.trash.selected = Some(i);
                    })
                    .on_secondary_press(move |s: &mut AppState, press, _| {
                        open_item_menu(s, i, (press.x, press.y), format!("trash/row/{i}"));
                    })
                    .child(row().w(20.0).shrink().center().child(entry_icon(entry, &p)))
                    .child(
                        txt(
                            entry.item.name.to_string_lossy(),
                            TYPE_BODY,
                            p.text_primary.ink(),
                        )
                        .grow(1.6)
                        .min_w(0.0)
                        .truncate(),
                    )
                    .child(
                        txt(origin.clone(), TYPE_SMALL, p.text_muted.ink())
                            .grow(2.2)
                            .min_w(0.0)
                            .truncate()
                            .help(origin),
                    )
                    .child(
                        txt(deleted, TYPE_SMALL, p.text_muted.ink())
                            .w(132.0)
                            .shrink()
                            .truncate(),
                    )
                    .child(
                        txt(size, TYPE_SMALL, p.text_muted.ink())
                            .w(88.0)
                            .shrink()
                            .truncate(),
                    )
                    .child(
                        txt(kind, TYPE_SMALL, p.text_muted.ink())
                            .w(128.0)
                            .shrink()
                            .truncate(),
                    );
                if is_selected {
                    item_row = item_row.fill(p.selection.ink());
                }
                item_row
            },
        );

    root.child(columns).child(
        col()
            .key("trash/viewport")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .on_press(|s: &mut AppState, _: &mut Tx| {
                s.trash.selected = None;
            })
            .on_secondary_press(|s: &mut AppState, press, _| {
                open_background_menu(s, (press.x, press.y), "trash/viewport".into());
            })
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(rows)
            .scroll_bar_styled(p.scroll_bar_style()),
    )
}
