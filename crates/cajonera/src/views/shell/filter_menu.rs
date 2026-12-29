use super::{MenuCmd, MenuItemView, MenuView, keys};
use crate::views::files::{
    FileKind, FilesPane,
    filter::{Attribute, DateFilter, FilterAction, FilterSpec, SizeFilter},
};
use crate::{i18n::t, state::AppState, theme::Color};
use cajonera_core::tags::TagLibrary;
use rune::Tx;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterCommand {
    Folders,
    Executables,
    Kind(FileKind),
    Extension,
    Attribute(Attribute),
    Tag,
    Date(Option<DateFilter>),
    Size(Option<SizeFilter>),
    Clear,
    Dialog(&'static str),
}

impl FilterCommand {
    pub(super) fn run(self, s: &mut AppState, arg: Option<&str>, tx: &mut Tx) {
        let action = match self {
            Self::Executables => FilterAction::ToggleExecutables,
            Self::Folders => FilterAction::ToggleFolders,
            Self::Kind(k) => FilterAction::ToggleKind(k),
            Self::Extension => {
                // Use the clicked value even if another listing batch reordered the counts.
                let Some(ext) = arg else { return };
                FilterAction::ToggleExtension(ext.to_owned())
            }
            Self::Attribute(a) => FilterAction::ToggleAttribute(a),
            Self::Tag => {
                let Some(id) = arg else { return };
                FilterAction::ToggleTag(id.to_owned())
            }
            Self::Date(d) => FilterAction::SetDate(d),
            Self::Size(z) => FilterAction::SetSize(z),
            Self::Clear => FilterAction::Clear,
            Self::Dialog(mode) => return s.open_filter_dialog(mode, tx),
        };
        s.change_filter(action);
        // Still open after choosing one of several.
        if s.shell.overlays.menu.is_some()
            && let Some(menu) = current(s)
        {
            s.shell.overlays.refresh_menu(menu);
        }
    }
}

fn date_label(d: DateFilter) -> String {
    if let DateFilter::Custom { from, to } = d {
        let day = |v: Option<i64>| {
            v.and_then(|s| jiff::Timestamp::from_second(s).ok())
                .map(|t| {
                    t.to_zoned_datetime(jiff::tz::TimeZone::system())
                        .date()
                        .to_string()
                })
                .unwrap_or_default()
        };
        return format!("{} .. {}", day(from), day(to));
    }
    t(match d {
        DateFilter::Today => "view.date.today",
        DateFilter::Yesterday => "view.date.yesterday",
        DateFilter::Last7Days => "filter_menu.week",
        DateFilter::Last30Days => "filter_menu.month",
        DateFilter::ThisYear => "filter_menu.year",
        DateFilter::Custom { .. } => "filter_menu.date",
    })
}

fn size_label(z: SizeFilter) -> String {
    match z {
        SizeFilter::Empty => "0 B".into(),
        SizeFilter::Small => "1 B – < 1 MiB".into(),
        SizeFilter::Medium => "1 MiB – < 100 MiB".into(),
        SizeFilter::Large => "100 MiB – < 1 GiB".into(),
        SizeFilter::Huge => "≥ 1 GiB".into(),
        SizeFilter::Custom { min, max } => {
            let bytes = |v: Option<u64>| v.map(|n| format!("{n} B")).unwrap_or_default();
            format!("{} .. {}", bytes(min), bytes(max))
        }
    }
}

fn attribute_label(a: Attribute) -> String {
    t(match a {
        Attribute::Hidden => "sidebar.hidden_badge",
        Attribute::ReadOnly => "dialog.properties.readonly",
        Attribute::Symlink => "dialog.properties.link",
    })
}

/// One active criterion, with the action that removes it.
pub(super) struct Chip {
    pub(super) label: String,
    /// The color of a tag.
    pub(super) dot: Option<Color>,
    pub(super) remove: FilterAction,
}

pub(super) fn filter_chips(files: &FilesPane, library: &TagLibrary) -> Vec<Chip> {
    let f = files.filters();
    let mut chips = Vec::with_capacity(f.active_count());
    for tag in library.tags().iter().filter(|tag| f.tags.contains(&tag.id)) {
        chips.push(Chip {
            label: tag.name.clone(),
            dot: Color::parse_hex(&tag.color),
            remove: FilterAction::ToggleTag(tag.id.clone()),
        });
    }
    chips.extend(plain_chips(files).into_iter().map(|(label, remove)| Chip {
        label,
        dot: None,
        remove,
    }));
    chips
}

fn plain_chips(files: &FilesPane) -> Vec<(String, FilterAction)> {
    let f = files.filters();
    let mut chips = Vec::new();
    if f.folders {
        chips.push((t("view.section.folders"), FilterAction::ToggleFolders));
    }
    if f.executables {
        chips.push((
            t("filter_menu.executables"),
            FilterAction::ToggleExecutables,
        ));
    }
    for &k in &f.kinds {
        chips.push((k.label(), FilterAction::ToggleKind(k)));
    }
    for ext in &f.extensions {
        chips.push((
            format!(".{ext}"),
            FilterAction::ToggleExtension(ext.clone()),
        ));
    }
    if let Some(d) = f.date {
        chips.push((date_label(d), FilterAction::SetDate(None)));
    }
    if let Some(z) = f.size {
        chips.push((size_label(z), FilterAction::SetSize(None)));
    }
    for &a in &f.attributes {
        chips.push((attribute_label(a), FilterAction::ToggleAttribute(a)));
    }
    chips
}

/// The menu for the active pane.
fn current(s: &AppState) -> Option<MenuView> {
    Some(model(
        s.files_pane()?,
        s.filter_extension_counts(),
        &s.tags.library,
    ))
}

/// Open the menu with the submenu of `key`, for the headless scenes.
pub(crate) fn preview(s: &mut AppState, point: (f32, f32), key: &str) {
    let Some(menu) = current(s) else { return };
    let parent = menu.items.iter().position(|item| item.key == key);
    let overlays = &mut s.shell.overlays;
    overlays.open_menu(menu, Some(point), None);
    overlays.submenu.open = parent.map(|parent| super::submenu::Open {
        parent,
        keyboard: false,
    });
}

/// Whether the active pane shows a list these filters act on.
pub(super) fn available(s: &AppState) -> bool {
    !(s.bookmarks.active || s.trash.open || s.tags.active_tag.is_some() || s.on_home())
}

pub(super) fn open_at(s: &mut AppState, point: Option<(f32, f32)>, trigger: String, tx: &mut Tx) {
    if !available(s) {
        return;
    }
    let Some(menu) = current(s) else { return };
    keys::open_command_menu(s, menu, point, trigger, tx);
}

fn item(key: &str, label: String, checked: bool, command: FilterCommand) -> MenuItemView {
    let action = MenuCmd::Filter(command);
    keys::menu_entry(key, label, None, true, checked, false, action)
}

/// An entry of a group with several choices.
fn choice(key: &str, label: String, checked: bool, command: FilterCommand) -> MenuItemView {
    MenuItemView {
        keep_open: true,
        ..item(key, label, checked, command)
    }
}

/// The menu: a submenu for each group of criteria, with how many of them are active.
fn model(files: &FilesPane, extensions: Vec<(String, usize)>, library: &TagLibrary) -> MenuView {
    let f = files.filters();
    let group = |key: &str, count: usize, items| {
        let submenu = MenuView { title: None, items };
        let mut row = MenuItemView::new(key, t(key)).submenu(submenu);
        row.shortcut = (count > 0).then(|| count.to_string());
        row
    };
    let kinds = f.kinds.len() + usize::from(f.folders) + usize::from(f.executables);
    let mut clear = item(
        "filter-clear",
        t("filter_menu.clear"),
        false,
        FilterCommand::Clear,
    );
    clear.enabled = !f.is_empty();
    let saved = MenuItemView::new("filter-saved", t("filter_menu.saved")).submenu(MenuView {
        title: None,
        items: saved_items(f.is_empty()),
    });
    let items = vec![
        group("view.sort.type", kinds, kind_items(f)),
        group(
            "view.sort.modified",
            usize::from(f.date.is_some()),
            date_items(f),
        ),
        group(
            "view.sort.size",
            usize::from(f.size.is_some()),
            size_items(f),
        ),
        group(
            "dialog.properties.extension",
            f.extensions.len(),
            extension_items(f, extensions),
        ),
        group(
            "dialog.properties.attributes",
            f.attributes.len(),
            attribute_items(f),
        ),
        group("nav.sidebar.tags", f.tags.len(), tag_items(f, library)),
        MenuItemView::separator(),
        saved,
        clear,
    ];
    MenuView { title: None, items }
}

fn saved_items(nothing_active: bool) -> Vec<MenuItemView> {
    let dialog = |key: &str, label, mode| item(key, t(label), false, FilterCommand::Dialog(mode));
    let mut save = dialog("filter-save", "filter_menu.save", "save");
    save.enabled = !nothing_active;
    vec![save, dialog("filter-load", "filter_menu.load", "load")]
}

fn kind_items(f: &FilterSpec) -> Vec<MenuItemView> {
    let mut items = vec![
        choice(
            "folders",
            t("view.section.folders"),
            f.folders,
            FilterCommand::Folders,
        ),
        choice(
            "executables",
            t("filter_menu.executables"),
            f.executables,
            FilterCommand::Executables,
        ),
    ];
    items.extend(FileKind::ALL.map(|kind| {
        choice(
            kind.key(),
            kind.label(),
            f.kinds.contains(&kind),
            FilterCommand::Kind(kind),
        )
    }));
    items
}

fn date_items(f: &FilterSpec) -> Vec<MenuItemView> {
    let mut items: Vec<_> = [
        DateFilter::Today,
        DateFilter::Yesterday,
        DateFilter::Last7Days,
        DateFilter::Last30Days,
        DateFilter::ThisYear,
    ]
    .into_iter()
    .map(|date| {
        let checked = f.date == Some(date);
        item(
            &format!("date-{date:?}"),
            date_label(date),
            checked,
            FilterCommand::Date((!checked).then_some(date)),
        )
    })
    .collect();
    items.push(item(
        "filter-date",
        t("filter_menu.date"),
        matches!(f.date, Some(DateFilter::Custom { .. })),
        FilterCommand::Dialog("date"),
    ));
    items
}

fn size_items(f: &FilterSpec) -> Vec<MenuItemView> {
    let mut items: Vec<_> = [
        SizeFilter::Empty,
        SizeFilter::Small,
        SizeFilter::Medium,
        SizeFilter::Large,
        SizeFilter::Huge,
    ]
    .into_iter()
    .map(|size| {
        let checked = f.size == Some(size);
        item(
            &format!("size-{size:?}"),
            size_label(size),
            checked,
            FilterCommand::Size((!checked).then_some(size)),
        )
    })
    .collect();
    items.push(item(
        "filter-size",
        t("filter_menu.size"),
        matches!(f.size, Some(SizeFilter::Custom { .. })),
        FilterCommand::Dialog("size"),
    ));
    items
}

fn attribute_items(f: &FilterSpec) -> Vec<MenuItemView> {
    [Attribute::Hidden, Attribute::ReadOnly, Attribute::Symlink]
        .into_iter()
        .map(|attribute| {
            choice(
                &format!("attribute-{attribute:?}"),
                attribute_label(attribute),
                f.attributes.contains(&attribute),
                FilterCommand::Attribute(attribute),
            )
        })
        .collect()
}

fn extension_items(f: &FilterSpec, mut extensions: Vec<(String, usize)>) -> Vec<MenuItemView> {
    // A saved filter may refer to extensions absent from this folder.
    let mut missing = f.extensions.clone();
    for (ext, _) in &extensions {
        missing.remove(ext);
    }
    extensions.extend(missing.into_iter().map(|ext| (ext, 0)));
    if extensions.is_empty() {
        let mut empty = item(
            "ext-empty",
            t("filter_menu.no_ext"),
            false,
            FilterCommand::Clear,
        );
        empty.enabled = false;
        return vec![empty];
    }
    extensions
        .into_iter()
        .map(|(ext, count)| {
            let mut row = choice(
                &format!("ext-{ext}"),
                format!(".{ext}"),
                f.extensions.contains(&ext),
                FilterCommand::Extension,
            )
            .arg(ext);
            row.shortcut = Some(count.to_string());
            row
        })
        .collect()
}

fn tag_items(f: &FilterSpec, library: &TagLibrary) -> Vec<MenuItemView> {
    let mut items: Vec<_> = library
        .tags()
        .iter()
        .map(|tag| {
            choice(
                &format!("filter-tag-{}", tag.id),
                tag.name.clone(),
                f.tags.contains(&tag.id),
                FilterCommand::Tag,
            )
            .arg(tag.id.clone())
            .color_dot(tag.color.clone())
        })
        .collect();
    if !items.is_empty() {
        items.push(MenuItemView::separator());
    }
    items.push(MenuItemView::new("manage-tags", t("tags.manage")).action(MenuCmd::ManageTags));
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn submenu<'a>(menu: &'a MenuView, key: &str) -> &'a MenuView {
        let row = menu.items.iter().find(|item| item.key == key).unwrap();
        row.submenu.as_deref().unwrap()
    }

    #[test]
    fn selected_extensions_survive_listing_changes_and_chips_remove_each_filter() {
        let library = TagLibrary::with_defaults();
        let mut files = FilesPane::new(crate::theme::Appearance::Dark);
        let none = model(&files, Vec::new(), &library);
        assert_eq!(none.items.iter().filter(|i| i.enabled).count(), 7);
        for action in [
            FilterAction::ToggleExtension("png".into()),
            FilterAction::SetDate(Some(DateFilter::Yesterday)),
            FilterAction::SetSize(Some(SizeFilter::Empty)),
            FilterAction::ToggleAttribute(Attribute::Hidden),
            FilterAction::ToggleKind(FileKind::Images),
            FilterAction::ToggleFolders,
            FilterAction::ToggleTag("blue".into()),
        ] {
            files.change_filter(action, &library);
        }
        let menu = model(&files, vec![("jpg".into(), 4)], &library);
        let extensions = submenu(&menu, "dialog.properties.extension");
        let png = &extensions.items[1];
        assert_eq!((png.arg.as_deref(), png.checked), (Some("png"), true));
        assert_eq!(png.shortcut.as_deref(), Some("0"));
        assert_eq!(menu.items[0].shortcut.as_deref(), Some("2"));
        // The menu keeps its size while filters change.
        assert_eq!(menu.items.len(), none.items.len());
        assert!(menu.items.iter().all(|i| i.enabled || i.separator));
        let chips = filter_chips(&files, &library);
        assert_eq!(chips.len(), files.filters().active_count());
        assert_eq!(chips[0].label, "Blue");
        assert_eq!(chips.iter().filter(|chip| chip.dot.is_some()).count(), 1);
        for chip in chips {
            files.change_filter(chip.remove, &library);
        }
        assert!(files.filters().is_empty());
    }

    #[test]
    fn long_submenus_scroll_at_a_fixed_height() {
        let mut library = TagLibrary::with_defaults();
        let mut files = FilesPane::new(crate::theme::Appearance::Dark);
        files.change_filter(FilterAction::ToggleTag("red".into()), &library);
        for n in 0..14 {
            library.add_tag(&format!("Custom {n}"), "#123456").unwrap();
        }
        let extensions = (0..100).map(|n| (n.to_string(), 1)).collect();
        let menu = model(&files, extensions, &library);
        let tags = submenu(&menu, "nav.sidebar.tags");
        assert_eq!(tags.items.len(), library.tags().len() + 2);
        assert!(
            tags.items
                .iter()
                .any(|i| i.checked && i.color_dot.is_some())
        );
        assert_eq!(tags.items.last().unwrap().key, "manage-tags");
        let height = |key| super::super::submenu::size(submenu(&menu, key)).1;
        assert_eq!(
            height("nav.sidebar.tags"),
            height("dialog.properties.extension")
        );
        assert!(height("view.sort.type") < height("nav.sidebar.tags"));

        let none = model(&files, Vec::new(), &TagLibrary::default());
        assert_eq!(submenu(&none, "nav.sidebar.tags").items.len(), 1);
    }
}
