//! Cajonera's views: the window shell and the regions that compose it.
//!
//! Every region is a pure renderer over a small view-model struct: shell::ShellView
//! and the models in sidebar, toolbar, breadcrumbs, tabs and status. The models are
//! local on purpose. AppState (owned by W1) does not carry UI-only state yet, so the
//! views keep it in plain structs that shell::ShellView::from_state fills from
//! AppState and that can move into it later without touching the drawing code.
//!
//! Sizes and spacing are the design.md §3 values. theme.rs (W9) exposes colours,
//! type, spacing, radii and motion; the layout metrics below are local until it grows
//! a metrics module.

pub mod breadcrumbs;
pub mod files;
pub mod shell;
pub mod sidebar;
pub mod status;
pub mod tabs;
pub mod toolbar;

use crate::state::AppState;
use crate::theme;
use rune::{El, Tx, icon, text};

/// Layout metrics from design §3 (logical px at 96 dpi, scale 1x).
// TODO(theme): move these into theme once W9 adds a metrics module.
pub mod metrics {
    /// Sidebar width (design §3.1).
    pub const SIDEBAR_WIDTH: f32 = 232.0;
    /// Sidebar minimum while resizing.
    pub const SIDEBAR_MIN: f32 = 176.0;
    /// Sidebar maximum while resizing.
    pub const SIDEBAR_MAX: f32 = 360.0;
    /// Width of the sidebar while it peeks over the content.
    pub const SIDEBAR_PEEK: f32 = 280.0;
    /// Sidebar inner padding.
    pub const SIDEBAR_PADDING: f32 = 8.0;
    /// Sidebar row height (default density).
    pub const SIDEBAR_ROW: f32 = 28.0;
    /// Sidebar row height (compact density).
    pub const SIDEBAR_ROW_COMPACT: f32 = 22.0;
    /// Sidebar section header height.
    pub const SECTION_HEADER: f32 = 26.0;
    /// Sidebar section header height (compact density).
    pub const SECTION_HEADER_COMPACT: f32 = 22.0;
    /// Sidebar width in icons-only rail mode.
    pub const SIDEBAR_ICON_RAIL: f32 = 52.0;
    /// Tab strip height.
    pub const TAB_STRIP: f32 = 42.0;
    /// Tab height.
    pub const TAB_HEIGHT: f32 = 36.0;
    /// Tab minimum width.
    pub const TAB_MIN: f32 = 180.0;
    /// Tab maximum width.
    pub const TAB_MAX: f32 = 260.0;
    /// Toolbar height, per pane.
    pub const TOOLBAR: f32 = 52.0;
    /// Command bar height, per pane (under the toolbar).
    pub const COMMAND_BAR: f32 = 48.0;
    /// Toolbar icon button.
    pub const TOOLBAR_BUTTON: f32 = 34.0;
    /// Breadcrumb row height.
    pub const BREADCRUMB: f32 = 34.0;
    /// Breadcrumb segment height.
    pub const SEGMENT: f32 = 30.0;
    /// Status bar height.
    pub const STATUS: f32 = 26.0;
    /// Preview / inspector width.
    pub const INSPECTOR: f32 = 320.0;
    /// Inspector minimum width.
    pub const INSPECTOR_MIN: f32 = 240.0;
    /// Inspector maximum width.
    pub const INSPECTOR_MAX: f32 = 520.0;
    /// Divider hit area (1px visible line inside).
    pub const DIVIDER_HIT: f32 = 8.0;
    /// Gap between icon buttons in a toolbar cluster.
    pub const TOOLBAR_GAP: f32 = 4.0;
    /// Gap between toolbar clusters.
    pub const CLUSTER_GAP: f32 = 8.0;
    /// Minimum width and height of a split pane.
    pub const PANE_MIN: f32 = 240.0;
}

/// Converts a design-token colour into the colour type Rune paints with.
pub(crate) trait Ink {
    /// The Rune colour for this token.
    fn ink(self) -> rune::Color;
}

impl Ink for theme::Color {
    fn ink(self) -> rune::Color {
        self.to_rune()
    }
}

/// A single-line text run in one of the design's type tokens.
pub(crate) fn txt(value: impl Into<String>, style: theme::TypeToken, color: rune::Color) -> El {
    text(value.into()).font(style.rune()).color(color)
}

/// A monospace text run (paths, sizes, counts with units).
pub(crate) fn mono(value: impl Into<String>, style: theme::TypeToken, color: rune::Color) -> El {
    text(value.into()).font(style.rune().mono()).color(color)
}

/// A themed static icon.
pub(crate) fn glyph(g: &'static rune::Icon, size: f32, color: rune::Color) -> El {
    icon(g, size).color(color)
}

/// A 28x28 toolbar icon button with hover, press, focus, toggle and disabled states.
pub(crate) fn icon_button(
    appearance: theme::Appearance,
    g: &'static rune::Icon,
    help: Option<String>,
    enabled: bool,
    toggled: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let p = appearance.palette();
    let fg = if !enabled {
        p.text_disabled
    } else if toggled {
        p.accent
    } else {
        p.text_secondary
    };
    let mut button = rune::row()
        .size(metrics::TOOLBAR_BUTTON, metrics::TOOLBAR_BUTTON)
        .center()
        .radius(theme::RADIUS_SM)
        .focusable(enabled)
        .role("button")
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .child(glyph(g, 17.0, fg.ink()));
    if enabled {
        button = button.cursor(rune::Cursor::Pointer);
    }
    if toggled {
        button = button.fill(p.selection.ink());
    }
    if !enabled {
        button = button.disabled(true);
    }
    if let Some(help) = help {
        button = button.label(help.clone()).help(help);
    }
    button.on_press(on_press)
}

/// A 1px separator that stretches across its parent.
pub(crate) fn hairline(color: rune::Color) -> El {
    rune::el().w_full().h(1.0).fill(color)
}

/// A small rounded count badge.
pub(crate) fn badge(appearance: theme::Appearance, n: u32, accent: bool) -> El {
    let p = appearance.palette();
    let (bg, fg) = if accent {
        (p.accent, p.text_on_accent)
    } else {
        (p.surface_active, p.text_secondary)
    };
    rune::row()
        .min_w(16.0)
        .h(16.0)
        .px(4.0)
        .center()
        .radius(theme::RADIUS_PILL)
        .fill(bg.ink())
        .child(txt(n.to_string(), theme::TYPE_MICRO, fg.ink()))
}

/// The icon set used by the shell views.
///
/// Icons are inline SVGs tinted with currentColor, the same mechanism Rune's own
/// components use, so no external icon theme or asset is needed at this stage.
pub mod icons {
    use rune::Icon;

    macro_rules! icon {
        ($name:ident, $id:literal, $body:literal) => {
            #[doc = concat!("The ", $id, " icon.")]
            pub(crate) static $name: Icon = Icon {
                name: $id,
                view: 16.0,
                body: $body,
            };
        };
    }

    icon!(
        HOME,
        "home",
        r#"<path d="M2.5 7.2L8 2.5l5.5 4.7V13a.5.5 0 0 1-.5.5H9.8V9.8H6.2v3.7H3a.5.5 0 0 1-.5-.5V7.2Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        FOLDER,
        "folder",
        r#"<path d="M1.5 4q0-1.5 1.5-1.5h2.5q.6 0 1 .4L8 4.4h5q1.5 0 1.5 1.5V12q0 1.5-1.5 1.5H3q-1.5 0-1.5-1.5ZM1.5 6.6h5.7l1.2-1.2h5.9" stroke="currentColor" stroke-width="1.1" fill="none"/>"#
    );
    icon!(
        DOCUMENT,
        "cajonera-document",
        r#"<path d="M3 2h6l4 4v8H3ZM9 2v4h4M5.5 9h5m-5 2.5H9" fill="none" stroke="currentColor" stroke-width="1.1" stroke-linejoin="round" stroke-linecap="round"/>"#
    );
    icon!(
        PHOTO,
        "cajonera-photo",
        r#"<rect x="1.5" y="2.5" width="13" height="11" rx="2" fill="none" stroke="currentColor" stroke-width="1.1"/><circle cx="5" cy="6" r="1.35" fill="currentColor"/><path d="M2 12l4-3 2 1.5 3-4 3 4" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        ARCHIVE,
        "cajonera-archive",
        r#"<path d="M2 2.5h12v3H2zM3 5.5v8h10v-8M6.5 8h3" stroke="currentColor" stroke-width="1.1" stroke-linecap="round" fill="none" stroke-linejoin="round"/>"#
    );
    // Keep the tab and paper distinct even at 16 px. The front follows the
    // current accent; the translucent highlight also works on light surfaces.
    icon!(
        FOLDER_SOLID,
        "cajonera-folder",
        r##"<defs>
          <linearGradient id="face" x2="0" y2="1">
            <stop stop-color="#fff" stop-opacity=".24"/>
            <stop offset="1" stop-color="#fff" stop-opacity="0"/>
          </linearGradient>
        </defs>
        <path fill="#7964D4" d="M.8 3.6Q.8 2 2.4 2h3q.7 0 1.2.5l.8.8q.4.4 1 .4h4.4q1.6 0 1.6 1.6v6.8H.8Z"/>
        <rect x="2" y="4.65" width="11.4" height="6" rx=".7" fill="#F0F1FB"/>
        <g fill="currentColor"><path id="front" d="M.65 7.6q0-1.3 1.3-1.3h5.3q.6 0 1-.4l.5-.5q.4-.4 1-.4h4.3q1.3 0 1.3 1.3v6q0 1.7-1.7 1.7H2.35q-1.7 0-1.7-1.7Z"/></g>
        <use xlink:href="#front" fill="url(#face)"/>
        <rect x="6" y="8.1" width="4" height=".85" rx=".425" fill="#211740" fill-opacity=".52"/>"##
    );
    // Back plate + tab layer for the interactive open-flap folder icon in Icons view.
    icon!(
        FOLDER_BACK,
        "cajonera-folder-back",
        r#"<path fill="currentColor" d="M.8 3.6Q.8 2 2.4 2h3q.7 0 1.2.5l.8.8q.4.4 1 .4h4.4q1.6 0 1.6 1.6v8q0 1.7-1.7 1.7H2.5q-1.7 0-1.7-1.7Z"/>"#
    );
    // Front flap + handle layer for the interactive open-flap folder icon in Icons view.
    icon!(
        FOLDER_FRONT,
        "cajonera-folder-front",
        r##"<defs>
          <linearGradient id="face" x2="0" y2="1">
            <stop stop-color="#fff" stop-opacity=".24"/>
            <stop offset="1" stop-color="#fff" stop-opacity="0"/>
          </linearGradient>
        </defs>
        <g fill="currentColor"><path id="front" d="M.65 7.6q0-1.3 1.3-1.3h5.3q.6 0 1-.4l.5-.5q.4-.4 1-.4h4.3q1.3 0 1.3 1.3v6q0 1.7-1.7 1.7H2.35q-1.7 0-1.7-1.7Z"/></g>
        <use xlink:href="#front" fill="url(#face)"/>
        <rect x="6" y="8.1" width="4" height=".85" rx=".425" fill="#211740" fill-opacity=".52"/>"##
    );
    icon!(
        DRIVE,
        "drive",
        r#"<rect x="2" y="3.5" width="12" height="9" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M2 9.5h12" stroke="currentColor" stroke-width="1.1"/><circle cx="11.5" cy="11" r=".8" fill="currentColor"/>"#
    );
    icon!(
        TRASH,
        "trash",
        r#"<path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.2 4.5l.6 8.3c0 .4.4.7.8.7h4.8c.4 0 .8-.3.8-.7l.6-8.3M6.5 7v4M9.5 7v4" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linecap="round"/>"#
    );
    icon!(
        CLEAN,
        "clean",
        r#"<path d="M13 2.5L8.5 7M6.8 5.8l3.4 3.4M6.8 5.8L2.6 10.5l2.9 2.9 4.7-4.2M4.3 12.1l2-2" stroke="currentColor" stroke-width="1.15" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        CHEVRON_RIGHT,
        "chevron-right",
        r#"<path d="M6 3.5L10.5 8L6 12.5" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        CHEVRON_DOWN,
        "chevron-down",
        r#"<path d="M3.5 6L8 10.5L12.5 6" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        CHEVRON_UP,
        "chevron-up",
        r#"<path d="M3.5 10L8 5.5L12.5 10" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        EYE,
        "eye",
        r#"<path d="M1.8 8s2.4-4 6.2-4 6.2 4 6.2 4-2.4 4-6.2 4-6.2-4-6.2-4Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/><circle cx="8" cy="8" r="1.8" stroke="currentColor" stroke-width="1.1" fill="none"/>"#
    );
    icon!(
        EYE_OFF,
        "eye-off",
        r#"<path d="M2.2 2.2l11.6 11.6M6.7 6.7a1.8 1.8 0 0 0 2.6 2.6M4.4 4.8C2.8 5.9 1.8 8 1.8 8s2.4 4 6.2 4c1.3 0 2.5-.4 3.5-1M6.4 4.2A7 7 0 0 1 8 4c3.8 0 6.2 4 6.2 4a11 11 0 0 1-1.5 1.9" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        ARROW_LEFT,
        "arrow-left",
        r#"<path d="M13 8H3M7 4L3 8l4 4" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        ARROW_RIGHT,
        "arrow-right",
        r#"<path d="M3 8h10M9 4l4 4-4 4" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        ARROW_UP,
        "arrow-up",
        r#"<path d="M8 13V3M4 7l4-4 4 4" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        SORT,
        "sort",
        r#"<path d="M5.2 12.5V3.5M2.6 6.1L5.2 3.5l2.6 2.6M10.8 3.5v9M8.2 9.9l2.6 2.6 2.6-2.6" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        RELOAD,
        "reload",
        r#"<path d="M13 8a5 5 0 1 1-1.5-3.6M13 2.5V6h-3.4" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        SEARCH,
        "search",
        r#"<circle cx="7" cy="7" r="4" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M10 10l3.5 3.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#
    );
    icon!(
        DETAILS,
        "view-details",
        r#"<path d="M5 3.5h9M5 8h9M5 12.5h9" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/><circle cx="2.5" cy="3.5" r=".8" fill="currentColor"/><circle cx="2.5" cy="8" r=".8" fill="currentColor"/><circle cx="2.5" cy="12.5" r=".8" fill="currentColor"/>"#
    );
    icon!(
        LIST,
        "view-list",
        r#"<path d="M5.5 3.5h8M5.5 8h8M5.5 12.5h8" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/><circle cx="3" cy="3.5" r=".9" fill="currentColor"/><circle cx="3" cy="8" r=".9" fill="currentColor"/><circle cx="3" cy="12.5" r=".9" fill="currentColor"/>"#
    );
    icon!(
        GRID,
        "view-grid",
        r#"<rect x="2.5" y="2.5" width="4.5" height="4.5" rx="1" stroke="currentColor" stroke-width="1.1" fill="none"/><rect x="9" y="2.5" width="4.5" height="4.5" rx="1" stroke="currentColor" stroke-width="1.1" fill="none"/><rect x="2.5" y="9" width="4.5" height="4.5" rx="1" stroke="currentColor" stroke-width="1.1" fill="none"/><rect x="9" y="9" width="4.5" height="4.5" rx="1" stroke="currentColor" stroke-width="1.1" fill="none"/>"#
    );
    icon!(
        PHOTOS,
        "view-photos",
        r#"<rect x="2" y="3" width="12" height="10" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><circle cx="5.7" cy="6.4" r="1.1" fill="currentColor"/><path d="M2.8 11.4l3.1-3.1 2.2 2.2 1.8-1.8 3.3 2.7" stroke="currentColor" stroke-width="1.1" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
    );
    icon!(
        COLUMNS,
        "view-columns",
        r#"<rect x="2" y="3" width="12" height="10" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M6 3v10M10 3v10" stroke="currentColor" stroke-width="1.1"/>"#
    );
    icon!(
        GROUP_BY_KIND,
        "group-by-kind",
        r#"<path d="M2 4.2c0-.7.6-1.2 1.2-1.2h2.6l1.1 1.2h5.9c.7 0 1.2.5 1.2 1.2v6.4c0 .7-.5 1.2-1.2 1.2H3.2c-.6 0-1.2-.5-1.2-1.2Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/><circle cx="5.5" cy="8.5" r="1" fill="currentColor"/><circle cx="8" cy="8.5" r="1" fill="currentColor"/><circle cx="10.5" cy="8.5" r="1" fill="currentColor"/>"#
    );
    icon!(
        MORE,
        "more",
        r#"<circle cx="3.5" cy="8" r="1.1" fill="currentColor"/><circle cx="8" cy="8" r="1.1" fill="currentColor"/><circle cx="12.5" cy="8" r="1.1" fill="currentColor"/>"#
    );
    icon!(
        TASK,
        "task",
        r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M5.5 8l1.8 1.8L10.8 6" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        CLIPBOARD,
        "clipboard",
        r#"<rect x="3.5" y="3" width="9" height="11" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M6 3V2h4v1" stroke="currentColor" stroke-width="1.1"/><path d="M6 7h4M6 10h4" stroke="currentColor" stroke-width="1" stroke-linecap="round"/>"#
    );
    icon!(
        PLUS_CIRCLE,
        "plus-circle",
        r#"<circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M8 5.3v5.4M5.3 8h5.4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#
    );
    icon!(
        CUT,
        "cut",
        r#"<circle cx="4.6" cy="11.6" r="1.9" stroke="currentColor" stroke-width="1.1" fill="none"/><circle cx="11.4" cy="11.6" r="1.9" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M5.9 10.2L11.6 2.5M10.1 10.2L4.4 2.5" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linecap="round"/>"#
    );
    icon!(
        COPY,
        "copy",
        r#"<rect x="5.5" y="5.5" width="8" height="8" rx="1.6" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M10.5 5.5V4a1.5 1.5 0 0 0-1.5-1.5H4A1.5 1.5 0 0 0 2.5 4v5A1.5 1.5 0 0 0 4 10.5h1.5" stroke="currentColor" stroke-width="1.1" fill="none"/>"#
    );
    icon!(
        PASTE,
        "paste",
        r#"<path d="M5.5 3H4.5a1 1 0 0 0-1 1v9a1 1 0 0 0 1 1h2.5M10.5 3h1a1 1 0 0 1 1 1v2.5" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linecap="round"/><rect x="5.5" y="1.8" width="5" height="2.4" rx=".6" stroke="currentColor" stroke-width="1.1" fill="none"/><rect x="8.5" y="8" width="5.5" height="6" rx="1" stroke="currentColor" stroke-width="1.1" fill="none"/>"#
    );
    icon!(
        RENAME,
        "rename",
        r#"<path d="M7 4.5H3A1.5 1.5 0 0 0 1.5 6v4A1.5 1.5 0 0 0 3 11.5h4M11 4.5h2A1.5 1.5 0 0 1 14.5 6v4a1.5 1.5 0 0 1-1.5 1.5h-2M9 2.5v11M7.6 2.5h2.8M7.6 13.5h2.8" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linecap="round"/>"#
    );
    icon!(
        SHARE,
        "share",
        r#"<circle cx="11.8" cy="3.9" r="1.8" stroke="currentColor" stroke-width="1.1" fill="none"/><circle cx="4.2" cy="8" r="1.8" stroke="currentColor" stroke-width="1.1" fill="none"/><circle cx="11.8" cy="12.1" r="1.8" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M5.8 7.1l4.4-2.3M5.8 8.9l4.4 2.3" stroke="currentColor" stroke-width="1.1"/>"#
    );
    // An open drawer seen from the front: the cabinet edge and the tray below it.
    icon!(
        DRAWER,
        "drawer",
        r#"<path d="M3.5 7V3.5q0-1 1-1h7q1 0 1 1V7M1.8 7h12.4v5q0 1.5-1.5 1.5H3.3q-1.5 0-1.5-1.5ZM6 10h4" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        CLOSE,
        "close",
        r#"<path d="M4 4l8 8M12 4l-8 8" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#
    );
    icon!(
        PLUS,
        "plus",
        r#"<path d="M8 3v10M3 8h10" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#
    );
    icon!(
        SIDEBAR,
        "sidebar",
        r#"<rect x="2" y="3" width="12" height="10" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M6 3.5v9" stroke="currentColor" stroke-width="1.1"/>"#
    );
    icon!(
        EJECT,
        "eject",
        r#"<path d="M8 3.5L12 8H4l4-4.5Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/><path d="M4 10.5h8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#
    );
    icon!(
        STATUS_INFO,
        "status-info",
        r#"<circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M8 7.5V11M8 5v.01" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#
    );
    icon!(
        STATUS_SUCCESS,
        "status-success",
        r#"<circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M5.5 8.2L7.2 10l3.3-3.8" stroke="currentColor" stroke-width="1.6" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        STATUS_WARNING,
        "status-warning",
        r#"<circle cx="8" cy="8" r="6" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M8 5v3.5M8 11v.01" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>"#
    );
    icon!(
        WARNING,
        "warning",
        r#"<path d="M8 2.8l5.7 10.4H2.3L8 2.8Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/><path d="M8 6v3.2" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/><circle cx="8" cy="11.3" r=".7" fill="currentColor"/>"#
    );
    icon!(
        EMPTY,
        "empty-folder",
        r#"<path d="M2 4.3c0-.7.6-1.3 1.3-1.3H6l1.5 2h5.2c.7 0 1.3.6 1.3 1.3v6.4c0 .7-.6 1.3-1.3 1.3H3.3c-.7 0-1.3-.6-1.3-1.3V4.3Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-dasharray="2 1.6"/>"#
    );
    icon!(
        LAYOUT_SINGLE,
        "layout-single",
        r#"<rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/>"#
    );
    icon!(
        LAYOUT_DUAL_V,
        "layout-dual-vertical",
        r#"<rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M8 2.5v11" stroke="currentColor" stroke-width="1.1"/>"#
    );
    icon!(
        LAYOUT_DUAL_H,
        "layout-dual-horizontal",
        r#"<rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M2 8h12" stroke="currentColor" stroke-width="1.1"/>"#
    );
    icon!(
        LAYOUT_THREE,
        "layout-three",
        r#"<rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M8 2.5v11M8 8h6" stroke="currentColor" stroke-width="1.1"/>"#
    );
    icon!(
        LAYOUT_QUAD,
        "layout-quad",
        r#"<rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M8 2.5v11M2 8h12" stroke="currentColor" stroke-width="1.1"/>"#
    );
    icon!(
        GRIP,
        "grip",
        r#"<circle cx="6" cy="4.5" r="1" fill="currentColor"/><circle cx="10" cy="4.5" r="1" fill="currentColor"/><circle cx="6" cy="8" r="1" fill="currentColor"/><circle cx="10" cy="8" r="1" fill="currentColor"/><circle cx="6" cy="11.5" r="1" fill="currentColor"/><circle cx="10" cy="11.5" r="1" fill="currentColor"/>"#
    );
    icon!(
        BOOKMARK,
        "bookmark",
        r#"<path d="M4 2.5h8a.8.8 0 0 1 .8.8v10.2L8 10.6l-4.8 2.9V3.3a.8.8 0 0 1 .8-.8Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        BOOKMARK_SOLID,
        "bookmark-solid",
        r#"<path d="M4 2.5h8a.8.8 0 0 1 .8.8v10.2L8 10.6l-4.8 2.9V3.3a.8.8 0 0 1 .8-.8Z" stroke="currentColor" stroke-width="1.1" fill="currentColor" stroke-linejoin="round"/>"#
    );
    icon!(
        EXTERNAL_LINK,
        "external-link",
        r#"<path d="M9.5 2.5h4v4M13.5 2.5L7.5 8.5M12 9v3.5a1 1 0 0 1-1 1H3.5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1H7" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        GLOBE,
        "globe",
        r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M2.8 8h10.4M8 2.5c1.6 1.5 2.4 3.4 2.4 5.5S9.6 12 8 13.5M8 2.5C6.4 4 5.6 5.9 5.6 8s.8 4 2.4 5.5" stroke="currentColor" stroke-width="1.0" fill="none"/>"#
    );
    icon!(
        EDIT,
        "edit",
        r#"<path d="M10.8 2.6l2.6 2.6-7.6 7.6-3.1.5.5-3.1 7.6-7.6Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        STAR,
        "star",
        r#"<path d="M8 2.2l1.8 3.6 4 .6-2.9 2.8.7 4L8 11.3l-3.6 1.9.7-4-2.9-2.8 4-.6Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        HEART,
        "heart",
        r#"<path d="M8 13.2S2.5 9.8 2.5 5.9A3 3 0 0 1 8 4.2a3 3 0 0 1 5.5 1.7c0 3.9-5.5 7.3-5.5 7.3Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        BRIEFCASE,
        "briefcase",
        r#"<rect x="2" y="5" width="12" height="8.5" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M5.5 5V3.5a1 1 0 0 1 1-1h3a1 1 0 0 1 1 1V5M2 8.5h12" stroke="currentColor" stroke-width="1.1" fill="none"/>"#
    );
    icon!(
        CODE,
        "code",
        r#"<path d="M5.5 4.8L2.2 8l3.3 3.2M10.5 4.8L13.8 8l-3.3 3.2M9 3.5L7 12.5" stroke="currentColor" stroke-width="1.15" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        VIDEO,
        "video",
        r#"<rect x="2" y="4" width="8.5" height="8" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M10.5 6.5l3.5-2v7l-3.5-2Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        MUSIC,
        "music",
        r#"<path d="M6.5 11.5V4l7-1.5v7.5" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linecap="round" stroke-linejoin="round"/><circle cx="4.8" cy="11.5" r="1.7" stroke="currentColor" stroke-width="1.1" fill="none"/><circle cx="11.8" cy="10" r="1.7" stroke="currentColor" stroke-width="1.1" fill="none"/>"#
    );
    icon!(
        DOWNLOAD,
        "download",
        r#"<path d="M8 2.5v8M4.8 7.5L8 10.7l3.2-3.2M3 13h10" stroke="currentColor" stroke-width="1.15" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        CLOUD,
        "cloud",
        r#"<path d="M4.5 12h7.3a2.7 2.7 0 0 0 .4-5.4A3.8 3.8 0 0 0 5 5.4a2.8 2.8 0 0 0-.5 6.6Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        TAG,
        "tag",
        r#"<path d="M2.5 8V3a.5.5 0 0 1 .5-.5h5l5.5 5.5a1 1 0 0 1 0 1.4l-4.1 4.1a1 1 0 0 1-1.4 0Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/><circle cx="5.5" cy="5.5" r=".9" fill="currentColor"/>"#
    );
    icon!(
        LAYERS,
        "layers",
        r#"<path d="M8 2.5l5.5 3L8 8.5l-5.5-3ZM2.5 8.5L8 11.5l5.5-3M2.5 11.2L8 14.2l5.5-3" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        WRENCH,
        "wrench",
        r#"<path d="M10.4 2.7a3.2 3.2 0 0 0-3.7 4.2L3 10.6a1.4 1.4 0 0 0 2 2l3.7-3.7a3.2 3.2 0 0 0 4.2-3.7L11 7 9 5Z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        SPARKLES,
        "sparkles",
        r#"<path d="M8 2l1.2 3.8L13 7l-3.8 1.2L8 12l-1.2-3.8L3 7l3.8-1.2ZM12.5 11l.5 1.5L14.5 13l-1.5.5-.5 1.5-.5-1.5-1.5-.5 1.5-.5Z" stroke="currentColor" stroke-width="1" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        PACKAGE,
        "package",
        r#"<path d="M8 2l5.5 3v6L8 14l-5.5-3V5ZM2.5 5L8 8l5.5-3M8 8v6M5.2 3.5l5.6 3" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/>"#
    );
    icon!(
        CLOCK,
        "clock",
        r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M8 4.8v3.5l2.4 1.4" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        BAN,
        "ban",
        r#"<circle cx="8" cy="8" r="5.2" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M4.4 11.6L11.6 4.4" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/>"#
    );
}
