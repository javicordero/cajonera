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
pub(crate) mod sizing;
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
    pub const SIDEBAR_MAX: f32 = 480.0;
    /// Width of the sidebar while it peeks over the content.
    pub const SIDEBAR_PEEK: f32 = 280.0;
    /// Sidebar inner padding.
    pub const SIDEBAR_PADDING: f32 = 8.0;
    /// Default menu row height (configurable via `sizing::Menu`).
    pub const MENU_ROW: f32 = 26.0;
    /// Sidebar row height (default density).
    pub const SIDEBAR_ROW: f32 = 32.0;
    /// Sidebar row height (compact density).
    pub const SIDEBAR_ROW_COMPACT: f32 = 22.0;
    /// Sidebar section header height.
    pub const SECTION_HEADER: f32 = 26.0;
    /// Sidebar section header height (compact density).
    pub const SECTION_HEADER_COMPACT: f32 = 22.0;
    /// Sidebar width in icons-only rail mode.
    pub const SIDEBAR_ICON_RAIL: f32 = 52.0;
    /// Window titlebar height when the window is split into multiple panels.
    pub const WINDOW_TITLEBAR: f32 = 36.0;
    /// Tab strip height (integrated into the window titlebar for a single panel).
    pub const TAB_STRIP: f32 = 42.0;
    /// Tab height in the integrated window tab strip.
    pub const TAB_HEIGHT: f32 = 36.0;
    /// Per-panel tab strip height in split layouts.
    pub const PANE_TAB_STRIP: f32 = 36.0;
    /// Per-panel tab height in split layouts.
    pub const PANE_TAB_HEIGHT: f32 = 30.0;
    /// Tab minimum width.
    pub const TAB_MIN: f32 = 180.0;
    /// Tab maximum width.
    pub const TAB_MAX: f32 = 260.0;
    /// Free width the window tab strip always keeps after the new-tab button, so the
    /// window can still be dragged when the tabs overflow.
    pub const TAB_DRAG_MIN: f32 = 64.0;
    /// Toolbar height, per pane.
    pub const TOOLBAR: f32 = 46.0;
    /// Command bar height, per pane (under the toolbar).
    pub const COMMAND_BAR: f32 = 42.0;
    /// Toolbar icon button.
    pub const TOOLBAR_BUTTON: f32 = 34.0;
    /// Breadcrumb row height.
    pub const BREADCRUMB: f32 = 32.0;
    /// Breadcrumb segment height.
    pub const SEGMENT: f32 = 30.0;
    /// Status bar height.
    pub const STATUS: f32 = 30.0;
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
    pub const CLUSTER_GAP: f32 = 12.0;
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

/// A toolbar icon button with hover, press, focus, toggle and disabled states.
pub(crate) fn icon_button(
    appearance: theme::Appearance,
    g: &'static rune::Icon,
    help: Option<String>,
    enabled: bool,
    toggled: bool,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    sized_icon_button(appearance, g, help, enabled, toggled, 18., on_press)
}

pub(crate) fn sized_icon_button(
    appearance: theme::Appearance,
    g: &'static rune::Icon,
    help: Option<String>,
    enabled: bool,
    toggled: bool,
    icon_px: f32,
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
        .radius(theme::RADIUS_LG)
        .focusable(enabled)
        .role("button")
        .hover_fill(p.surface_hover.ink())
        .press_fill(p.surface_active.ink())
        .focus_ring(2.0, 1.0, p.focus_ring.ink())
        .child(glyph(g, icon_px, fg.ink()));
    if enabled {
        button = button.cursor(rune::Cursor::Pointer);
    }
    if !enabled {
        button = button.disabled(true);
    }
    if let Some(help) = help {
        button = button.label(help.clone()).help(help);
    }
    button.on_press(on_press)
}

/// The colours the shared settings components and every text button paint with.
pub(crate) fn look(p: &theme::Palette) -> rune_settings::Look {
    rune_settings::Look {
        family: rune::Family::Sans,
        background: p.surface.ink(),
        surface: p.surface_overlay.ink(),
        text: p.text_primary.ink(),
        muted: p.text_secondary.ink(),
        accent: p.accent.ink(),
        on_accent: p.text_on_accent.ink(),
        danger: p.danger_solid.ink(),
        border: p.border.ink(),
    }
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
        r#"<path d="M1.5 4.2Q1.5 2.6 3.1 2.6H6L7.8 4.4H13Q14.5 4.4 14.5 6V12Q14.5 13.5 13 13.5H3Q1.5 13.5 1.5 12ZM1.5 6.6H14.5" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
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
        PLAY,
        "media-play",
        r#"<path d="M4.5 3.2L13 8l-8.5 4.8Z" fill="currentColor" stroke="currentColor" stroke-width="1" stroke-linejoin="round"/>"#
    );
    icon!(
        PAUSE,
        "media-pause",
        r#"<rect x="3.8" y="3.2" width="3" height="9.6" rx=".7" fill="currentColor"/><rect x="9.2" y="3.2" width="3" height="9.6" rx=".7" fill="currentColor"/>"#
    );
    icon!(
        VOLUME_ON,
        "media-volume-on",
        r#"<path d="M2.5 6h2.6l3.4-2.8v9.6L5.1 10H2.5Z" fill="none" stroke="currentColor" stroke-width="1.15" stroke-linejoin="round"/><path d="M10.8 5.6a3.4 3.4 0 0 1 0 4.8M12.6 3.8a5.8 5.8 0 0 1 0 8.4" fill="none" stroke="currentColor" stroke-width="1.15" stroke-linecap="round"/>"#
    );
    icon!(
        VOLUME_OFF,
        "media-volume-off",
        r#"<path d="M2.5 6h2.6l3.4-2.8v9.6L5.1 10H2.5Z" fill="none" stroke="currentColor" stroke-width="1.15" stroke-linejoin="round"/><path d="M10.8 5.8l3.4 4.4m0-4.4-3.4 4.4" fill="none" stroke="currentColor" stroke-width="1.15" stroke-linecap="round"/>"#
    );
    icon!(
        ARCHIVE,
        "cajonera-archive",
        r#"<path d="M2 2.5h12v3H2zM3 5.5v8h10v-8M6.5 8h3" stroke="currentColor" stroke-width="1.1" stroke-linecap="round" fill="none" stroke-linejoin="round"/>"#
    );
    // Small folders share the grid silhouette with a single accent tint.
    icon!(
        FOLDER_SOLID,
        "cajonera-folder",
        r#"<path fill="currentColor" fill-opacity=".72" d="M1 4Q1 2.2 2.8 2.2H6L8 4H13Q15 4 15 6V12H1Z"/>
        <path fill="currentColor" d="M.6 7Q.5 5.7 2 5.7H14Q15.5 5.7 15.4 7L14.9 12.4Q14.8 14 13.2 14H2.8Q1.2 14 1.1 12.4Z"/>"#
    );
    // Back plate + tab layer for the interactive open-flap folder icon in Icons view.
    icon!(
        FOLDER_BACK,
        "cajonera-folder-back",
        r#"<path fill="currentColor" d="M1 4Q1 2.1 2.9 2.1H5.1Q5.95 2.1 6.55 2.7L7.35 3.5Q7.9 4.05 8.7 4.05H13.2Q15 3.9 15 5.7V12.1Q15 14 13.1 14H2.9Q1 14 1 12.1Z"/>"#
    );
    // The lip overhangs the back plate and tapers toward the bottom.
    icon!(
        FOLDER_FRONT,
        "cajonera-folder-front",
        r##"<defs>
          <linearGradient id="face" x1="0" y1="0" x2="0.15" y2="1">
            <stop stop-color="#fff" stop-opacity=".38"/>
            <stop offset="1" stop-color="#fff" stop-opacity=".06"/>
          </linearGradient>
        </defs>
        <g fill="currentColor"><path id="front" d="M.45 7.5Q.3 5.95 2 5.95H14Q15.7 5.95 15.55 7.5L15 12.6Q14.85 14.25 13.1 14.25H2.9Q1.15 14.25 1 12.6Z"/></g>
        <use xlink:href="#front" fill="url(#face)"/>
        <path d="M1 6.55Q1.3 6.05 2 6.05H14Q14.7 6.05 15 6.55" stroke="#fff" stroke-opacity=".42" stroke-width=".2" fill="none"/>"##
    );
    icon!(
        DRIVE,
        "drive",
        r#"<path d="M1.6 9.5L3.4 3.8Q3.7 2.9 4.7 2.9H11.3Q12.3 2.9 12.6 3.8L14.4 9.5M3 8.6H13Q14.5 8.6 14.5 10V11.9Q14.5 13.3 13 13.3H3Q1.5 13.3 1.5 11.9V10Q1.5 8.6 3 8.6ZM4 11H6.5" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" stroke-linecap="round" fill="none"/><circle cx="11.8" cy="11" r=".8" fill="currentColor"/>"#
    );
    icon!(
        TRASH,
        "trash",
        r#"<path d="M1.9 4.3H14.1M5.5 4.3V3.1Q5.5 1.9 6.7 1.9H9.3Q10.5 1.9 10.5 3.1V4.3M3.3 4.3L4 12.5Q4.1 14 5.7 14H10.3Q11.9 14 12 12.5L12.7 4.3M6.4 7.1L6.6 11.2M9.6 7.1L9.4 11.2" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        CLEAN,
        "clean",
        r#"<path d="M6.2 4.1Q7 9 11.2 9.5Q7 10.1 6.2 14.6Q5.5 10.1 1.3 9.5Q5.5 9 6.2 4.1ZM11.8 1.4V6.2M9.4 3.8H14.2M12.5 11.9V14.3M11.3 13.1H13.7" fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.2"/>"#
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
        FILTER,
        "filter",
        r#"<path d="M1.8 2.5h12.4L9.4 8v4.3L6.6 14V8Z" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linejoin="round"/>"#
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
        r#"<path d="M2 3.5H9M2 8H8M2 12.5H9M12 3.5H14M12 8H14M12 12.5H14" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" fill="none"/>"#
    );
    icon!(
        LIST,
        "view-list",
        r#"<path d="M5.7 3.5H14M5.7 8H12M5.7 12.5H14" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/><circle cx="2.5" cy="3.5" r="1" fill="currentColor"/><circle cx="2.5" cy="8" r="1" fill="currentColor"/><circle cx="2.5" cy="12.5" r="1" fill="currentColor"/>"#
    );
    icon!(
        GRID,
        "view-grid",
        r#"<rect x="2" y="2" width="4.7" height="4.7" rx="1.15" fill="none" stroke="currentColor" stroke-width="1.25"/><rect x="2" y="9.3" width="4.7" height="4.7" rx="1.15" fill="none" stroke="currentColor" stroke-width="1.25"/><rect x="9.3" y="2" width="4.7" height="4.7" rx="1.15" fill="none" stroke="currentColor" stroke-width="1.25"/><rect x="9.3" y="9.3" width="4.7" height="4.7" rx="1.15" fill="none" stroke="currentColor" stroke-width="1.25"/>"#
    );
    icon!(
        PHOTOS,
        "view-photos",
        r#"<rect x="1.5" y="2.4" width="13" height="11.2" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.25"/><circle cx="5.1" cy="5.9" r="1.25" fill="currentColor"/><path d="M2.1 12.8L6 9L8.1 11L11.1 7.9L14.5 11.3" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        COLUMNS,
        "view-columns",
        r#"<rect x="1.5" y="2.5" width="13" height="11" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.25"/><path d="M5.8 2.5V13.5M10.2 2.5V13.5" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        GROUP_BY_KIND,
        "group-by-kind",
        r#"<path d="M1.5 4.2Q1.5 2.6 3.1 2.6H6L7.8 4.4H13Q14.5 4.4 14.5 6V12Q14.5 13.5 13 13.5H3Q1.5 13.5 1.5 12Z" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/><circle cx="5" cy="9" r="0.9" fill="currentColor"/><circle cx="8" cy="9" r="0.9" fill="currentColor"/><circle cx="11" cy="9" r="0.9" fill="currentColor"/>"#
    );
    icon!(
        FOLDER_VIEW,
        "folder-view",
        r#"<path d="M1.5 4.2Q1.5 2.6 3.1 2.6H6L7.8 4.4H13Q14.5 4.4 14.5 6V12Q14.5 13.5 13 13.5H3Q1.5 13.5 1.5 12ZM4.6 7.6H11.4M4.6 10.4H9" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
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
        r#"<path d="M6.2 10.1L12.5 2M3.5 2L6.6 6M9.4 8.5L10.2 10.1M6.5 11.6a2.1 2.1 0 1 1-4.2 0a2.1 2.1 0 1 1 4.2 0M13.7 11.6a2.1 2.1 0 1 1-4.2 0a2.1 2.1 0 1 1 4.2 0" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        COPY,
        "copy",
        r#"<rect x="5.5" y="5.5" width="8.5" height="8.5" rx="1.8" fill="none" stroke="currentColor" stroke-width="1.25"/><path d="M3.1 10.4Q1.9 10.2 1.9 8.8V3.6Q1.9 1.9 3.6 1.9H8.8Q10.2 1.9 10.4 3.1" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        PASTE,
        "paste",
        r#"<rect x="5.6" y="1.6" width="4.8" height="2.8" rx="0.85" fill="none" stroke="currentColor" stroke-width="1.25"/><path d="M5.6 3H4Q2.8 3 2.8 4.3V13Q2.8 14.2 4 14.2H12Q13.2 14.2 13.2 13V4.3Q13.2 3 12 3H10.4M5.8 7.5H10.2M5.8 10.5H9" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        RENAME,
        "rename",
        r#"<path d="M2 14L5.3 13.2L14 4.5L11.5 2L2.8 10.7ZM9.7 3.8L12.2 6.3M9 14H14" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        SHARE,
        "share",
        r#"<path d="M5.3 7L10.7 4M5.3 9L10.7 12" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/><circle cx="3.8" cy="8" r="2.15" fill="currentColor"/><circle cx="12" cy="3.3" r="2.15" fill="currentColor"/><circle cx="12" cy="12.7" r="2.15" fill="currentColor"/>"#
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
        r#"<rect x="1.5" y="2.5" width="13" height="11" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.25"/><path d="M8 2.5V13.5" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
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
        DOCK_LEFT,
        "dock-left",
        r#"<rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><rect x="2" y="2.5" width="5.5" height="11" rx="1" fill="currentColor"/>"#
    );
    icon!(
        DOCK_RIGHT,
        "dock-right",
        r#"<rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><rect x="8.5" y="2.5" width="5.5" height="11" rx="1" fill="currentColor"/>"#
    );
    icon!(
        DOCK_TOP,
        "dock-top",
        r#"<rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><rect x="2" y="2.5" width="12" height="5" rx="1" fill="currentColor"/>"#
    );
    icon!(
        DOCK_BOTTOM,
        "dock-bottom",
        r#"<rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><rect x="2" y="8.5" width="12" height="5" rx="1" fill="currentColor"/>"#
    );
    icon!(
        DOCK_CENTER,
        "dock-center",
        r#"<rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><rect x="4.5" y="5" width="7" height="6" rx="1" fill="currentColor"/>"#
    );
    icon!(
        NEW_WINDOW,
        "new-window",
        r#"<rect x="2" y="3" width="12" height="10" rx="1.75" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M2 6h12" stroke="currentColor" stroke-width="1.1"/><path d="M8.5 8.5h3v3M11.5 8.5L7.5 12.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#
    );
    icon!(
        GRIP,
        "grip",
        r#"<circle cx="6" cy="4.5" r="1" fill="currentColor"/><circle cx="10" cy="4.5" r="1" fill="currentColor"/><circle cx="6" cy="8" r="1" fill="currentColor"/><circle cx="10" cy="8" r="1" fill="currentColor"/><circle cx="6" cy="11.5" r="1" fill="currentColor"/><circle cx="10" cy="11.5" r="1" fill="currentColor"/>"#
    );
    icon!(
        BOOKMARK,
        "bookmark",
        r#"<path d="M3.8 13.9V3.6Q3.8 2 5.4 2H10.6Q12.2 2 12.2 3.6V13.9L8 11ZM6.5 5.2H9.5" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        PIN,
        "cajonera-pin",
        r#"<path d="M5.6 2h4.8l-.6 4.2 2.4 2.5v1.1H3.8V8.7l2.4-2.5ZM8 9.8V14" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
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
        UNDO,
        "undo",
        r#"<path d="M5.4 2.8L2.4 5.8L5.4 8.8M2.4 5.8H9.8Q13.6 5.8 13.6 9.4T9.8 13H6.4" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        REDO,
        "redo",
        r#"<path d="M10.6 2.8L13.6 5.8L10.6 8.8M13.6 5.8H6.2Q2.4 5.8 2.4 9.4T6.2 13H9.6" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        TAB_LEFT,
        "tab-left",
        r#"<path d="M0 16Q16 16 16 0V16Z" fill="currentColor"/>"#
    );
    icon!(
        TAB_RIGHT,
        "tab-right",
        r#"<path d="M0 0Q0 16 16 16H0Z" fill="currentColor"/>"#
    );
    icon!(
        STAR,
        "star",
        r#"<path d="M8 1.7L10 5.7L14.4 6.3L11.2 9.4L12 13.9L8 11.8L4 13.9L4.8 9.4L1.6 6.3L6 5.7Z" stroke="currentColor" stroke-width="1.25" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        STAR_FILLED,
        "star-filled",
        r#"<path d="M8 1.7L10 5.7L14.4 6.3L11.2 9.4L12 13.9L8 11.8L4 13.9L4.8 9.4L1.6 6.3L6 5.7Z" stroke="currentColor" stroke-width="1.25" fill="currentColor" stroke-linecap="round" stroke-linejoin="round"/>"#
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
        LOCK,
        "lock",
        r#"<rect x="3.5" y="7" width="9" height="6.5" rx="1.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M5.5 7V5a2.5 2.5 0 0 1 5 0v2" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linecap="round"/><circle cx="8" cy="10.2" r="1" fill="currentColor"/>"#
    );
    icon!(
        BAN,
        "ban",
        r#"<circle cx="8" cy="8" r="5.2" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M4.4 11.6L11.6 4.4" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/>"#
    );
    icon!(
        COPY_PATH,
        "copy-path",
        r#"<g fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><rect x="5.5" y="5.5" width="8.5" height="8.5" rx="1.8"/><path d="M3.1 10.4Q1.9 10.2 1.9 8.8V3.6Q1.9 1.9 3.6 1.9H8.8Q10.2 1.9 10.4 3.1M8.5 11.8L11 7.7"/></g>"#
    );
    icon!(
        SEPARATOR,
        "separator",
        r#"<path d="M8 2.8V13.2M3.4 8H4.6M11.4 8H12.6" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round"/>"#
    );
    icon!(
        TEXT,
        "text",
        r#"<path d="M3.2 4.6V3.2H12.8V4.6M8 3.2V12.8M6.4 12.8H9.6" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        DUPLICATE,
        "duplicate",
        r#"<g fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><rect x="5.5" y="5.5" width="8.5" height="8.5" rx="1.8"/><path d="M3.1 10.4Q1.9 10.2 1.9 8.8V3.6Q1.9 1.9 3.6 1.9H8.8Q10.2 1.9 10.4 3.1M9.75 7.9V11.6M7.9 9.75H11.6"/></g>"#
    );
    icon!(
        DELETE,
        "delete",
        r#"<path d="M1.9 4.3H14.1M5.5 4.3V3.1Q5.5 1.9 6.7 1.9H9.3Q10.5 1.9 10.5 3.1V4.3M3.3 4.3L4 12.5Q4.1 14 5.7 14H10.3Q11.9 14 12 12.5L12.7 4.3M6.5 7.4L9.5 10.9M9.5 7.4L6.5 10.9" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        NEW_TAB,
        "new-tab",
        r#"<path d="M3.6 2.6H12.4Q14.2 2.6 14.2 4.4V11.6Q14.2 13.4 12.4 13.4H3.6Q1.8 13.4 1.8 11.6V4.4Q1.8 2.6 3.6 2.6ZM1.8 5.8H7.2V2.6M8 7.6V11.6M6 9.6H10" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        OPEN_WITH,
        "open-with",
        r#"<g fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><rect x="2" y="2" width="4.8" height="4.8" rx="1.2"/><rect x="9.2" y="2" width="4.8" height="4.8" rx="1.2"/><rect x="2" y="9.2" width="4.8" height="4.8" rx="1.2"/><path d="M9.4 14L13.8 9.6M10.6 9.4H14V12.8"/></g>"#
    );
    icon!(
        TERMINAL,
        "terminal",
        r#"<g fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><rect x="1.8" y="2.8" width="12.4" height="10.4" rx="1.8"/><path d="M4.4 6.1L6.6 8.1L4.4 10.1M8.2 10.4H11.4"/></g>"#
    );
    icon!(
        SELECT_ALL,
        "select-all",
        r#"<path d="M2.2 4.4V3.4Q2.2 2.2 3.4 2.2H4.4M7 2.2H9M11.6 2.2H12.6Q13.8 2.2 13.8 3.4V4.4M13.8 7V9M13.8 11.6V12.6Q13.8 13.8 12.6 13.8H11.6M9 13.8H7M4.4 13.8H3.4Q2.2 13.8 2.2 12.6V11.6M2.2 9V7M5.4 8.2L7.2 10L10.6 6.2" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        DESELECT_ALL,
        "deselect-all",
        r#"<path d="M2.2 4.4V3.4Q2.2 2.2 3.4 2.2H4.4M7 2.2H9M11.6 2.2H12.6Q13.8 2.2 13.8 3.4V4.4M13.8 7V9M13.8 11.6V12.6Q13.8 13.8 12.6 13.8H11.6M9 13.8H7M4.4 13.8H3.4Q2.2 13.8 2.2 12.6V11.6M2.2 9V7M6 6L10 10M10 6L6 10" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>"#
    );
    icon!(
        DEVICE,
        "device",
        r#"<g fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"><rect x="4.4" y="1.8" width="7.2" height="12.4" rx="1.6"/><path d="M7.2 11.8H8.8"/></g>"#
    );
}
