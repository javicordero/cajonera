//! Breadcrumb trail and the editable path field, including the invalid-path state.

pub(crate) mod completion;

use super::shell::{close_breadcrumb_overflow, focus_listing_after_click, open_in_new_tab};
use super::{Ink, icons, metrics, txt};
use crate::i18n::{self, t, t_args};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_BODY_MEDIUM};
use cajonera_core::nav::Location;
use rune::{El, Tx, col, row};
use rune_kit::ScrollBar as _;

/// One path segment in the trail.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Segment {
    /// Stable id (the path).
    pub id: String,
    /// Display label (the folder name, or ~ for home).
    pub label: String,
    /// Absolute path this segment navigates to.
    pub path: String,
    /// Optional explicit location (used for archive segments).
    pub location: Option<Location>,
    /// Whether this is the current directory.
    pub current: bool,
    /// Whether this is the home segment (draws the home icon).
    pub home: bool,
}

impl Segment {
    /// The place this segment stands for: a folder, or a folder inside an archive.
    fn place(&self) -> Location {
        self.location
            .clone()
            .unwrap_or_else(|| Location::from(self.path.as_str()))
    }
}

/// Payload for dragging a folder out of the path bar. It is not a file drag on purpose:
/// dropping it pins the folder, and no target can move or copy it.
#[derive(Clone, Debug)]
pub(crate) struct SegmentDrag(pub std::path::PathBuf);

/// Lets a segment be dragged to where folders are pinned. A place inside an archive has no
/// folder on disk to pin.
fn drag_source(el: El, segment: &Segment, p: theme::Palette) -> El {
    let place = segment.place();
    let Some(folder) = place.folder().map(std::path::Path::to_path_buf) else {
        return el;
    };
    // "~" says little away from the path bar.
    let label = folder.file_name().map_or_else(
        || segment.label.clone(),
        |name| name.to_string_lossy().into_owned(),
    );
    el.on_drag_payload(move |_: &AppState| {
        Some(rune::DragPayload::new(SegmentDrag(folder.clone())))
    })
    .drag_preview(move |s: &AppState| {
        let pill = col()
            .px(10.0)
            .py(6.0)
            .gap(2.0)
            .max_w(metrics::TAB_MAX)
            .radius(theme::RADIUS_MD)
            .fill(p.surface_overlay.ink())
            .border(1.0, p.accent.ink())
            .shadow(4.0, 14.0, p.shadow.ink().alpha(0.24))
            .child(
                row()
                    .gap(6.0)
                    .center_y()
                    .child(super::glyph(&icons::FOLDER_SOLID, 14.0, p.accent.ink()))
                    .child(
                        txt(label.clone(), TYPE_BODY_MEDIUM, p.text_primary.ink())
                            .min_w(0.0)
                            .truncate(),
                    ),
            );
        match super::shell::sidebar_sections::drop_section_title(s) {
            Some(name) => pill.child(
                txt(
                    t_args("sidebar.add_to_section", &[("name", name.to_owned())]),
                    theme::TYPE_CAPTION,
                    p.text_muted.ink(),
                )
                .min_w(0.0)
                .truncate(),
            ),
            None => pill,
        }
    })
    // The `…` menu is modal: open, it would keep the drag from the sidebar.
    .on_payload_drag_start(|s: &mut AppState, _, tx: &mut Tx| {
        close_breadcrumb_overflow(s);
        tx.animated();
    })
    .on_payload_drag_end(|s: &mut AppState, _, tx: &mut Tx| {
        crate::files_drag::end_drag(s);
        tx.animated();
    })
}

/// Why the path typed in the field cannot be opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PathError {
    /// The path is valid (or nothing was submitted yet).
    #[default]
    None,
    /// Nothing exists at the path.
    NotFound,
    /// The path exists but is not a directory.
    NotFolder,
}

impl PathError {
    /// The translated inline message for this error, if any.
    pub fn message(self, path: &str) -> Option<String> {
        let path = path.to_owned();
        match self {
            Self::None => None,
            Self::NotFound => Some(i18n::t_args("nav.path.invalid", &[("path", path)])),
            Self::NotFolder => Some(i18n::t_args("nav.path.not_folder", &[("path", path)])),
        }
    }
}

/// The editable path field's state.
#[derive(Clone, Debug, Default)]
pub struct PathEdit {
    /// Current text, prefilled with the pane path.
    pub text: rune::TextEdit,
    /// Inline validation state; the text stays editable when it is set.
    pub error: PathError,
    pub(crate) suggestions: completion::Suggestions,
}

/// The path bar's state: breadcrumbs by default, a field while editing.
#[derive(Clone, Debug, Default)]
pub struct BreadcrumbsView {
    /// Segments from root to current.
    pub segments: Vec<Segment>,
    /// Maximum segments shown before the middle collapses into an overflow menu
    /// (0 means the default of 4: root, ellipsis, parent, current).
    pub max_visible: usize,
    /// Whether the ellipsis menu of hidden ancestors is open.
    pub overflow_open: bool,
    /// The editable field, when editing.
    pub editing: Option<PathEdit>,
    /// The pane shows the home page: it has no segments, only its name.
    pub home_page: bool,
    /// Active virtual category label when drilled into a kind in Icons view.
    pub virtual_kind: Option<String>,
    /// Whether this pane owns the keyboard.
    pub active_pane: bool,
}

impl BreadcrumbsView {
    fn limit(&self) -> usize {
        if self.max_visible == 0 {
            4
        } else {
            self.max_visible
        }
    }

    /// Split the trail into the root, the hidden middle and the tail that stays visible.
    /// `collapsed` keeps only the current folder.
    pub fn visible_parts(
        &self,
        collapsed: bool,
    ) -> (Option<&Segment>, Vec<&Segment>, Vec<&Segment>) {
        let n = self.segments.len();
        if collapsed && let Some((current, ancestors)) = self.segments.split_last() {
            return (None, ancestors.iter().collect(), vec![current]);
        }
        let limit = self.limit();
        if n <= limit {
            return (None, Vec::new(), self.segments.iter().collect());
        }
        let root = self.segments.first();
        let tail_len = 2.min(n.saturating_sub(1));
        let split = n - tail_len;
        (
            root,
            self.segments[1..split].iter().collect(),
            self.segments[split..].iter().collect(),
        )
    }

    /// A representative path bar for previews and headless tests.
    #[cfg(test)]
    pub fn sample() -> Self {
        let seg = |label: &str, path: &str, current: bool, home: bool| Segment {
            id: path.into(),
            label: label.into(),
            path: path.into(),
            location: None,
            current,
            home,
        };
        Self {
            segments: vec![
                seg("~", "/home/usuario", false, true),
                seg("Usuario", "/home/usuario", false, false),
                seg("Documents", "/home/usuario/Documents", false, false),
                seg("proyecto", "/home/usuario/Documents/proyecto", true, false),
            ],
            max_visible: 3,
            overflow_open: false,
            editing: None,
            home_page: false,
            virtual_kind: None,
            active_pane: true,
        }
    }

    /// The same trail with the field open on an invalid path.
    #[cfg(test)]
    pub fn sample_invalid() -> Self {
        let mut s = Self::sample();
        s.editing = Some(PathEdit {
            text: rune::TextEdit::new("/home/usuario/Documnts"),
            error: PathError::NotFound,
            ..Default::default()
        });
        s
    }
}

/// The path bar: breadcrumbs with an overflow menu, or the editable field. `collapsed`
/// moves every ancestor into the menu, which the shell draws with [`overflow_menu`].
pub fn breadcrumbs(
    m: &BreadcrumbsView,
    collapsed: bool,
    split_pane: Option<u32>,
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    if let Some(edit) = &m.editing {
        return path_field(edit, appearance);
    }

    let (root, hidden, tail) = m.visible_parts(collapsed);
    // One Tab stop for the whole trail: Left/Right rove the segments, so a deep path
    // never floods the window's tab order.
    let mut trail = row()
        .key("breadcrumbs")
        .h(metrics::BREADCRUMB)
        .gap(2.0)
        .center_y()
        .shrink()
        .focus_group()
        .role("navigation");

    if let Some(root) = root {
        trail = trail.child(segment(root, 0, m.active_pane, appearance));
    } else if m.home_page {
        trail = trail.child(home_page_segment(m.active_pane, appearance));
    } else if tail.is_empty() {
        trail = trail.child(txt("/", TYPE_BODY, p.text_muted.ink()));
    }

    let folded = !hidden.is_empty();
    if folded {
        if root.is_some() {
            trail = trail.child(chevron(p.text_muted.ink().alpha(0.65)));
        }
        trail = trail.child(overflow(split_pane, appearance));
    }

    for (i, s) in tail.iter().enumerate() {
        if i > 0 || folded || root.is_some() {
            trail = trail.child(chevron(p.text_muted.ink().alpha(0.65)));
        }
        trail = trail.child(segment(s, i + 1, m.active_pane, appearance));
    }

    if let Some(kind_label) = &m.virtual_kind {
        trail = trail
            .child(chevron(p.text_muted.ink().alpha(0.65)))
            .child(virtual_kind_segment(kind_label, m.active_pane, appearance));
    }

    // Sized by the trail: the row narrows only once the search field has.
    row()
        .key("breadcrumbs-row")
        .shrink()
        .min_w(72.0)
        .h(metrics::BREADCRUMB)
        .center_y()
        .child(trail)
}

/// The empty space after the trail: a press there edits the path.
pub fn edit_target() -> El {
    let help = format!("{} (Ctrl+L)", t("nav.path.edit"));
    row()
        .key("breadcrumbs/edit-target")
        .grow(1.0)
        .h_full()
        .min_w(12.0)
        .role("button")
        .cursor(rune::Cursor::Text)
        .label(help.clone())
        .help(help)
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.toggle_path_edit();
            tx.focus("path-field", true);
        })
}

fn chevron(color: rune::Color) -> El {
    super::glyph(&icons::CHEVRON_RIGHT, 10.0, color)
}

fn home_page_segment(active_pane: bool, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let mut seg = row()
        .key("crumb/home-page")
        .h(metrics::SEGMENT)
        .px(6.0)
        .gap(6.0)
        .center_y()
        .role("text")
        .label(t("home.title"))
        .child(super::glyph(&icons::HOME, 14.0, p.text_primary.ink()))
        .child(txt(t("home.title"), TYPE_BODY_MEDIUM, p.text_primary.ink()).truncate());
    if active_pane {
        seg = seg.border_sides([0.0, 0.0, 2.0, 0.0], p.accent.ink());
    }
    seg
}

fn virtual_kind_segment(label: &str, active_pane: bool, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let mut seg = row()
        .key("crumb/virtual-kind")
        .h(metrics::SEGMENT)
        .px(6.0)
        .gap(4.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .fill(p.accent_muted.ink())
        .role("text")
        .label(label.to_owned())
        .child(super::glyph(&icons::GROUP_BY_KIND, 12.0, p.accent.ink()))
        .child(txt(label.to_owned(), TYPE_BODY_MEDIUM, p.text_primary.ink()).truncate());
    if active_pane {
        seg = seg.border_sides([0.0, 0.0, 2.0, 0.0], p.accent.ink());
    }
    seg
}

/// A click on a segment: the active tab goes there.
fn open_here(segment: &Segment) -> impl Fn(&mut AppState, &mut Tx) + 'static {
    let path = segment.path.clone();
    let location = segment.location.clone();
    move |s, tx| {
        close_breadcrumb_overflow(s);
        match &location {
            Some(location) => s.open_active_location(location.clone()),
            None => s.navigate(path.clone()),
        }
        focus_listing_after_click(s, tx);
    }
}

/// A middle click on a segment: its folder opens in a new tab of the same panel, and the tab
/// the click came from stays where it is. The press has already activated that panel.
fn open_beside(segment: &Segment) -> impl Fn(&mut AppState, &mut Tx) + 'static {
    let place = segment.place();
    move |s, tx| {
        close_breadcrumb_overflow(s);
        s.exit_virtual_views();
        open_in_new_tab(s, place.clone());
        focus_listing_after_click(s, tx);
    }
}

fn segment(s: &Segment, index: usize, active_pane: bool, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let color = if s.current {
        p.text_primary
    } else {
        p.text_secondary
    };
    let mut seg = row()
        .key(format!("crumb/{index}/{}", s.id))
        .h(metrics::SEGMENT)
        // Ancestors give way first: the current folder is the last to be cut.
        .shrink_by(if s.current { 1.0 } else { 100.0 })
        .px(6.0)
        .gap(4.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .label(s.label.clone())
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .on_press(open_here(s))
        .on_middle_press(open_beside(s))
        .on_secondary_press({
            let path = std::path::PathBuf::from(&s.path);
            let trigger = format!("crumb/{}/{}", index, s.id);
            move |st: &mut AppState, press, tx| {
                use crate::views::shell::{MenuCmd, MenuItemView, MenuView, copy_as};
                let menu = MenuView {
                    title: None,
                    items: vec![
                        MenuItemView::new("copy-path", t("dialog.properties.copy_path"))
                            .action(MenuCmd::CopyTargetPath)
                            .target(path.clone()),
                        copy_as::entry_for(&path, true),
                        MenuItemView::new("open-new-tab", t("ops.open_new_tab"))
                            .action(MenuCmd::OpenTargetInNewTab)
                            .target(path.clone()),
                    ],
                };
                tx.focus_when_shown("menu/copy-path", true);
                st.shell
                    .overlays
                    .open_menu(menu, Some((press.x, press.y)), Some(trigger.clone()));
            }
        });
    if s.home {
        seg = seg.child(super::glyph(&icons::HOME, 14.0, color.ink()));
    }
    seg = seg.child(
        txt(
            s.label.clone(),
            if s.current {
                TYPE_BODY_MEDIUM
            } else {
                TYPE_BODY
            },
            color.ink(),
        )
        .shrink()
        .truncate(),
    );
    // The drawer cue: 2px accent under the current segment of the active pane.
    // TODO(design): move the underline to the toolbar's bottom edge when the
    // toolbar has a dedicated active-pane indicator.
    if s.current && active_pane {
        seg = seg.border_sides([0.0, 0.0, 2.0, 0.0], p.accent.ink());
    }
    drag_source(seg, s, p)
}

/// The key of the `…` button. Split panels each have their own.
fn overflow_key(split_pane: Option<u32>) -> String {
    match split_pane {
        None => "crumb/overflow".to_owned(),
        Some(pane) => format!("pane/{pane}/crumb/overflow"),
    }
}

fn overflow(split_pane: Option<u32>, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    row()
        .key(overflow_key(split_pane))
        .h(metrics::SEGMENT)
        .px(6.0)
        .center()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .role("button")
        .label(t("nav.path.hidden"))
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .help(t("nav.path.hidden"))
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            s.toggle_breadcrumb_overflow();
            if s.shell
                .active_toolbar()
                .is_some_and(|toolbar| toolbar.path.overflow_open)
            {
                tx.focus_when_shown("crumb/overflow/0", true);
            }
        })
        .child(txt("...", TYPE_BODY, p.text_muted.ink()))
}

/// The open menu of hidden ancestors, over everything below the path bar: the shell adds it
/// to its overlays, because inside the toolbar the file list would cover it.
pub(crate) fn overflow_menu(
    m: &BreadcrumbsView,
    collapsed: bool,
    split_pane: Option<u32>,
    appearance: theme::Appearance,
) -> Option<El> {
    let (_, hidden, _) = m.visible_parts(collapsed);
    if !m.overflow_open || m.editing.is_some() || hidden.is_empty() {
        return None;
    }
    let p = appearance.palette();
    let button = overflow_key(split_pane);
    let rows = col()
        .key("crumb/overflow-items")
        .w_full()
        .gap(1.0)
        .shrink()
        .min_h(0.0)
        .children(
            hidden
                .into_iter()
                .enumerate()
                .map(|(i, s)| hidden_row(i, s, &p)),
        )
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .scroll_bar_styled(p.scroll_bar_style());
    let menu = col()
        .key("crumb/overflow-menu")
        .w(240.0)
        .padding(4.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("menu")
        .label(t("nav.path.hidden"))
        .focus_return(button.clone())
        .modal(true, |s: &mut AppState| close_breadcrumb_overflow(s))
        .anchored_fit(button, rune::Side::Bottom, rune::Align::Start, 4.0)
        .child(rows);
    Some(menu)
}

fn hidden_row(i: usize, s: &Segment, p: &theme::Palette) -> El {
    let item = row()
        .key(format!("crumb/overflow/{i}"))
        .h(metrics::MENU_ROW)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .focusable(true)
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .role("menuitem")
        .label(s.label.clone())
        .on_press(open_here(s))
        .on_middle_press(open_beside(s))
        .child(super::glyph(&icons::FOLDER, 14.0, p.text_muted.ink()))
        .child(
            txt(s.label.clone(), TYPE_BODY, p.text_primary.ink())
                .shrink()
                .truncate(),
        );
    drag_source(item, s, *p)
}

fn path_field(edit: &PathEdit, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let invalid = !matches!(edit.error, PathError::None);
    let border = if invalid { p.danger } else { p.accent };
    let message = edit.error.message(&edit.text.text);

    let mut field = row()
        .key("path-field/container")
        .on_focus_within_change(|s: &mut AppState, inside, _| {
            if !inside {
                s.cancel_path_edit();
            }
        })
        .h(metrics::BREADCRUMB)
        .grow(1.0)
        .min_w(0.0)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .radius(theme::RADIUS_XL)
        .fill(p.surface.ink())
        .border(1.0, border.ink())
        .child(
            rune::text_input(&edit.text, TYPE_BODY.rune())
                .key("path-field")
                .grow(1.0)
                .min_w(0.0)
                .h(24.0)
                .pt(4.0)
                .single_line()
                .select_all_on_focus(true)
                .color(p.text_primary.ink())
                .label(t("nav.path.edit"))
                .focus_ring(0.0, 0.0, p.accent.ink())
                .on_edit_opt(|s: &mut AppState| {
                    Some(&mut s.shell.active_toolbar_mut()?.path.editing.as_mut()?.text)
                })
                .on_input_change(|s: &mut AppState, _| {
                    s.path_check = None;
                    if let Some(edit) = s
                        .shell
                        .active_toolbar_mut()
                        .and_then(|b| b.path.editing.as_mut())
                    {
                        edit.error = PathError::None;
                    }
                    completion::request(s);
                })
                .on_key_preview(|s: &mut AppState, ev: &rune::KeyEvent, tx: &mut Tx| {
                    if !matches!(ev.key, rune::Key::Escape) {
                        return completion::key(s, ev);
                    }
                    s.cancel_path_edit();
                    tx.focus("breadcrumbs", true);
                    true
                })
                .on_submit(|s: &mut AppState, _| s.submit_path()),
        );
    if invalid {
        field = field.child(super::glyph(&icons::WARNING, 12.0, p.danger.ink()));
    }
    if let Some(message) = message {
        field = field.help(message);
    }

    field.child(
        row()
            .key("path-field/cancel")
            .cursor(rune::Cursor::Pointer)
            .size(22.0, 22.0)
            .center()
            .radius(theme::RADIUS_XS)
            .focusable(true)
            .role("button")
            .label(t("common.cancel"))
            .hover_fill(p.surface_active.ink())
            .press_fill(p.surface_hover.ink())
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .on_press(|s: &mut AppState, tx: &mut Tx| {
                s.cancel_path_edit();
                tx.focus("breadcrumbs", true);
            })
            .child(super::glyph(&icons::CLOSE, 13.0, p.text_muted.ink())),
    )
}
