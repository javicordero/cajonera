//! The `config.toml` schema, its defaults and its validation.
//!
//! `docs/features.md` §10 is normative for keys and defaults; `docs/architecture.md` §11
//! describes the file. Partial files work because every section and field defaults.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use toml::{Table, Value};

use super::context_menu::ContextMenu;
use super::favorites::{Favorites, normalize_absolute};
use super::home::HomeConfig;
use super::icon_overrides::IconOverrides;
use super::issue::Issue;
use super::layouts::SavedLayout;
use super::sidebar::{
    BuiltinSectionConfig, SidebarConfig, SidebarDensity, SidebarSectionConfig, normalize_hex_color,
    normalize_icon_id,
};
use super::toolbar::{TOOLBAR_SEPARATOR, ToolbarConfig};

/// Default `appearance.icon_size` (features §10).
pub const DEFAULT_ICON_SIZE: u16 = 48;
/// Smallest accepted icon size.
pub const ICON_SIZE_MIN: u16 = 16;
/// Largest accepted icon size.
pub const ICON_SIZE_MAX: u16 = 256;
/// Most transparent window allowed, in percent: below this the app gets hard to find and read.
pub const OPACITY_MIN: u8 = 40;
/// Fully opaque window, the default.
pub const OPACITY_MAX: u8 = 100;
/// `navigation.terminal` value that means "auto-detect the terminal".
pub const TERMINAL_AUTO: &str = "auto";

/// Sections and keys Cajonera understands (features §10). Anything else is reported as a
/// warning but kept in the file, so hand-written keys survive a save (architecture §11.2).
const KNOWN_KEYS: &[(&str, &[&str])] = &[
    (
        "general",
        &["language", "session_restore", "startup_folder"],
    ),
    (
        "appearance",
        &[
            "theme",
            "accent",
            "legacy_accent",
            "rose_accent",
            "background_tint",
            "background_image",
            "opacity",
            "icon_size",
            "file_density",
            "sizes",
            "show_hidden",
            "folders_first",
            "folder_sizes",
            "tag_names",
            "renderer",
        ],
    ),
    (
        "views",
        &[
            "default_mode",
            "default_sort",
            "default_sort_direction",
            "default_layout_action",
        ],
    ),
    ("search", &["recursive_default", "learn_order"]),
    (
        "navigation",
        &[
            "terminal",
            "click_mode",
            "click_area",
            "background_double_click",
        ],
    ),
    (
        "operations",
        &[
            "confirm_trash",
            "verify_after_copy",
            "archive_format",
            "archive_level",
        ],
    ),
    ("keymap", &["override"]),
    (
        "secret",
        &["idle_timeout_minutes", "absolute_timeout_minutes"],
    ),
    ("favorites", &["paths"]),
    (
        "home",
        &["new_tab", "new_tab_folder", "blocks", "hidden", "pins"],
    ),
    (
        "sidebar",
        &[
            "initialized",
            "sections",
            "order",
            "bottom_order",
            "bookmarks",
            "devices",
            "network",
            "tags",
            "recents",
            "background_color",
            "accent_color",
            "show_clean",
            "show_trash",
            "show_connect_server",
            "show_capacity",
            "show_device_bars",
            "aliases",
            "hidden_devices",
            "show_hidden_devices",
            "density",
            "show_dividers",
        ],
    ),
    ("toolbar", &["items", "labels"]),
    ("icon-overrides", &[]),
    ("context-menu", &["pinned"]),
    ("layouts", &[]),
];

macro_rules! setting_enum {
    (
        $(#[$meta:meta])*
        $name:ident {
            $( $variant:ident => $text:literal ),+ $(,)?
        }
        default $default:ident
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name {
            $( #[serde(rename = $text)] $variant, )+
        }

        impl $name {
            /// Every accepted spelling, in documentation order.
            pub const ALL: &'static [Self] = &[ $( Self::$variant, )+ ];

            /// The TOML spelling.
            pub fn name(self) -> &'static str {
                match self {
                    $( Self::$variant => $text, )+
                }
            }

            /// Case-insensitive parse; `None` for anything else.
            pub fn from_name(value: &str) -> Option<Self> {
                let value = value.trim();
                $( if value.eq_ignore_ascii_case($text) { return Some(Self::$variant); } )+
                None
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::$default
            }
        }

        impl Setting for $name {
            fn parse(value: &str) -> Option<Self> {
                $name::from_name(value)
            }

            fn label(self) -> &'static str {
                $name::name(self)
            }

            fn options() -> String {
                Self::ALL
                    .iter()
                    .map(|choice| choice.label())
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        }
    };
}

setting_enum! {
    /// UI language (`docs/i18n.md` §2).
    Language {
        En => "en",
        Es => "es",
        Fr => "fr",
        De => "de",
        It => "it",
        PtBr => "pt-BR",
        ZhCn => "zh-CN",
        ZhTw => "zh-TW",
        Ja => "ja",
        Ko => "ko",
    } default En
}

setting_enum! {
    /// `general.session_restore`: what a launch opens (features §9).
    /// `home_page` is the home page, `home` the user's home folder, `devices` the home page
    /// with the disks first and `folder` what `general.startup_folder` names.
    SessionRestore {
        Last => "last",
        HomePage => "home_page",
        Home => "home",
        Devices => "devices",
        Folder => "folder",
    }
    default Last
}

setting_enum! {
    /// Color scheme.
    Theme { Dark => "dark", DarkGray => "dark_gray", DarkLegacy => "dark_legacy", Light => "light", LightRose => "light_rose", System => "system" } default Dark
}

setting_enum! {
    /// View for new panes (the config spelling: `icons`, not the model's `grid`).
    DefaultView { Details => "details", List => "list", Icons => "icons", Columns => "columns", Photos => "photos" } default Details
}

setting_enum! {
    /// Spacing of file rows and tiles, independent of sidebar density and icon zoom.
    FileDensity { Compact => "compact", Normal => "normal", Spacious => "spacious" } default Normal
}

setting_enum! {
    /// Sort key for new panes.
    SortKey {
        Name => "name",
        Size => "size",
        Type => "type",
        Modified => "modified",
        Extension => "extension",
        Created => "created",
        Accessed => "accessed",
        Permissions => "permissions",
        Owner => "owner",
        Group => "group",
    } default Name
}

setting_enum! {
    /// Sort direction for new panes.
    SortDirection { Asc => "asc", Desc => "desc" } default Asc
}

setting_enum! {
    /// Action triggered by clicking the toolbar Layouts button directly.
    DefaultLayoutAction {
        SplitRight => "split_right",
        SplitDown => "split_down",
        Single => "single",
        DualVertical => "dual_vertical",
        ThreePanes => "three_panes",
        QuadGrid => "quad_grid"
    } default SplitRight
}

/// Enums that can be read from a TOML string with a fallback to their default.
trait Setting: Default + Copy {
    fn parse(value: &str) -> Option<Self>;
    fn label(self) -> &'static str;
    fn options() -> String;
}

/// `[general]`
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    pub language: Language,
    pub session_restore: SessionRestore,
    /// The folder a launch opens when `session_restore` is `folder`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub startup_folder: Option<PathBuf>,
}

setting_enum! {
    FolderSizes { Off => "off", Manual => "manual", Smart => "smart" } default Smart
}

setting_enum! {
    Renderer { Auto => "auto", Gpu => "gpu", Cpu => "cpu" } default Auto
}

impl Renderer {
    /// Parses a renderer preference (`auto`, `gpu`, or `cpu`, case-insensitive).
    pub fn parse_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "gpu" => Some(Self::Gpu),
            "cpu" => Some(Self::Cpu),
            _ => None,
        }
    }
}

/// `[appearance]`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: Theme,
    /// Optional custom accent hex color (`#RRGGBB`), or `None` for the theme default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Independent override for the legacy palette, which defaults to lavender.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy_accent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rose_accent: Option<String>,
    /// Optional background tint hex color (`#RRGGBB`), or `None` for no tint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_tint: Option<String>,
    /// Optional path to a background image rendered softly behind the window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_image: Option<String>,
    /// Window background opacity in percent ([`OPACITY_MIN`]..=[`OPACITY_MAX`]).
    pub opacity: u8,
    pub icon_size: u16,
    pub file_density: FileDensity,
    /// Explicit logical pixel sizes. Missing keys retain the legacy density.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub sizes: std::collections::BTreeMap<String, u16>,
    pub show_hidden: bool,
    pub folder_sizes: FolderSizes,
    pub folders_first: bool,
    /// Tagged files show the names of their tags next to the colors.
    pub tag_names: bool,
    pub renderer: Renderer,
}

impl Appearance {
    /// Override for the selected palette. Missing values use the palette's native accent.
    pub fn active_accent(&self) -> Option<&str> {
        if self.theme == Theme::DarkLegacy {
            self.legacy_accent.as_deref()
        } else if self.theme == Theme::LightRose {
            self.rose_accent.as_deref()
        } else {
            self.accent.as_deref()
        }
    }

    /// Edit only the current palette's accent.
    pub fn set_active_accent(&mut self, value: Option<String>) {
        if self.theme == Theme::DarkLegacy {
            self.legacy_accent = value;
        } else if self.theme == Theme::LightRose {
            self.rose_accent = value;
        } else {
            self.accent = value;
        }
    }
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            accent: None,
            legacy_accent: None,
            rose_accent: None,
            background_tint: None,
            background_image: None,
            opacity: OPACITY_MAX,
            icon_size: DEFAULT_ICON_SIZE,
            file_density: FileDensity::default(),
            sizes: Default::default(),
            show_hidden: false,
            folder_sizes: FolderSizes::default(),
            folders_first: true,
            tag_names: false,
            renderer: Renderer::default(),
        }
    }
}

/// `[views]`
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Views {
    pub default_mode: DefaultView,
    pub default_sort: SortKey,
    pub default_sort_direction: SortDirection,
    pub default_layout_action: DefaultLayoutAction,
}

/// `[search]`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Search {
    pub recursive_default: bool,
    /// The search across the PC shows first what is opened most.
    pub learn_order: bool,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            recursive_default: false,
            learn_order: true,
        }
    }
}

setting_enum! {
    /// `home.new_tab`: what the `+` button and Ctrl+T open.
    NewTab {
        Home => "home",
        Current => "current",
        Folder => "folder",
    }
    default Home
}

setting_enum! {
    /// One block of the home page, in the default order.
    HomeBlock {
        Pinned => "pinned",
        Favorites => "favorites",
        Continue => "continue",
        Recent => "recent",
        Disks => "disks",
        Tags => "tags",
    }
    default Pinned
}

setting_enum! {
    /// How clicks open files and folders.
    ClickMode { Double => "double", Single => "single" } default Double
}

setting_enum! {
    /// The part of a List or Details row that stands for its entry.
    ClickArea { Row => "row", Name => "name" } default Row
}

setting_enum! {
    /// Action triggered by double-clicking empty background space inside a file pane.
    BackgroundDoubleClick { None => "none", OpenTerminal => "open_terminal" } default None
}

/// `[navigation]`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Navigation {
    pub terminal: String,
    pub click_mode: ClickMode,
    pub click_area: ClickArea,
    pub background_double_click: BackgroundDoubleClick,
}

impl Default for Navigation {
    fn default() -> Self {
        Self {
            terminal: TERMINAL_AUTO.to_owned(),
            click_mode: ClickMode::default(),
            click_area: ClickArea::default(),
            background_double_click: BackgroundDoubleClick::default(),
        }
    }
}

/// `[operations]`
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Operations {
    /// Ask for confirmation before moving items to the Trash.
    pub confirm_trash: bool,
    /// Flush, re-read from disk and verify SHA-256 hash after copying each file.
    pub verify_after_copy: bool,
    /// Last chosen archive format for custom compression.
    pub archive_format: crate::archive::CompressFormat,
    /// Last chosen compression level preset for custom compression.
    pub archive_level: crate::archive::CompressionLevel,
}

impl Navigation {
    /// The configured terminal command, or `None` when auto-detection should run.
    pub fn terminal_command(&self) -> Option<&str> {
        let command = self.terminal.trim();
        (!command.is_empty() && !command.eq_ignore_ascii_case(TERMINAL_AUTO)).then_some(command)
    }
}

/// `[secret]` Secret Folders session policy. Minutes are clamped to
/// 1..=1440 (idle) and 1..=10080 (absolute) when read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SecretConfig {
    /// Lock an untouched decrypted pane after this many minutes.
    pub idle_timeout_minutes: u32,
    /// Lock a decrypted pane this many minutes after unlocking,
    /// however active it stays.
    pub absolute_timeout_minutes: u32,
}

impl Default for SecretConfig {
    fn default() -> Self {
        Self {
            idle_timeout_minutes: 15,
            absolute_timeout_minutes: 480,
        }
    }
}

/// `[keymap]`
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keymap {
    /// Action → chord overrides (`docs/shortcuts.md`).
    #[serde(rename = "override")]
    pub overrides: BTreeMap<String, String>,
}

/// The complete user configuration: exactly the keys of features §10.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// `[favorites]` pinned sidebar folders (stored in `config.toml`).
    pub favorites: Favorites,
    /// `[home]` the home page and what a new tab opens.
    pub home: HomeConfig,
    /// `[sidebar]` user-defined collapsible folder sections (stored in `config.toml`).
    pub sidebar: SidebarConfig,
    /// `[toolbar]` order and names of the command bar.
    pub toolbar: ToolbarConfig,
    /// `[icon-overrides]` per-target custom sidebar icon file names.
    #[serde(rename = "icon-overrides")]
    pub icon_overrides: IconOverrides,
    /// `[context-menu]` pinned file-menu entries.
    #[serde(rename = "context-menu")]
    pub context_menu: ContextMenu,
    /// `[[layouts]]` named multi-pane layouts.
    pub layouts: Vec<SavedLayout>,
    pub general: General,
    pub appearance: Appearance,
    pub views: Views,
    pub search: Search,
    pub navigation: Navigation,
    pub operations: Operations,
    pub keymap: Keymap,
    /// `[secret]` Secret Folders session timeouts.
    pub secret: SecretConfig,
}

impl Config {
    /// Read every known key from a TOML document.
    ///
    /// Unknown keys are ignored here (the caller keeps the document for the next save).
    /// Broken values are reported and replaced by their defaults; out-of-range numbers
    /// are clamped. This never fails.
    pub fn from_document(document: &Table) -> (Self, Vec<Issue>) {
        let mut issues = Vec::new();
        let mut config = Self::default();

        let general = section(document, "general", &mut issues);
        config.general.language =
            take_setting(general, "language", "general.language", &mut issues);
        config.general.session_restore = take_setting(
            general,
            "session_restore",
            "general.session_restore",
            &mut issues,
        );
        config.general.startup_folder = take_folder(
            general,
            "startup_folder",
            "general.startup_folder",
            &mut issues,
        );

        let appearance = section(document, "appearance", &mut issues);
        config.appearance.theme =
            take_setting(appearance, "theme", "appearance.theme", &mut issues);
        config.appearance.accent =
            take_string(appearance, "accent", "appearance.accent", &mut issues)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
        config.appearance.legacy_accent = take_string(
            appearance,
            "legacy_accent",
            "appearance.legacy_accent",
            &mut issues,
        )
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
        config.appearance.rose_accent = take_string(
            appearance,
            "rose_accent",
            "appearance.rose_accent",
            &mut issues,
        )
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
        config.appearance.background_tint = take_string(
            appearance,
            "background_tint",
            "appearance.background_tint",
            &mut issues,
        )
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
        config.appearance.background_image = take_string(
            appearance,
            "background_image",
            "appearance.background_image",
            &mut issues,
        )
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
        config.appearance.opacity = take_opacity(appearance, &mut issues);
        if let Some(table) = appearance
            .and_then(|a| a.get("sizes"))
            .and_then(|v| v.as_table())
        {
            for (key, value) in table {
                if let Some(px) = value.as_integer().and_then(|n| u16::try_from(n).ok()) {
                    config.appearance.sizes.insert(key.clone(), px);
                } else {
                    issues.push(Issue::warning(
                        format!("appearance.sizes.{key}"),
                        "expected a non-negative integer",
                    ));
                }
            }
        }
        config.appearance.icon_size = take_icon_size(appearance, &mut issues);
        config.appearance.file_density = take_setting(
            appearance,
            "file_density",
            "appearance.file_density",
            &mut issues,
        );
        config.appearance.folder_sizes = take_setting(
            appearance,
            "folder_sizes",
            "appearance.folder_sizes",
            &mut issues,
        );
        config.appearance.renderer =
            take_setting(appearance, "renderer", "appearance.renderer", &mut issues);
        config.appearance.show_hidden = take_bool(
            appearance,
            "show_hidden",
            "appearance.show_hidden",
            false,
            &mut issues,
        );
        config.appearance.folders_first = take_bool(
            appearance,
            "folders_first",
            "appearance.folders_first",
            true,
            &mut issues,
        );
        config.appearance.tag_names = take_bool(
            appearance,
            "tag_names",
            "appearance.tag_names",
            false,
            &mut issues,
        );

        let views = section(document, "views", &mut issues);
        config.views.default_mode =
            take_setting(views, "default_mode", "views.default_mode", &mut issues);
        config.views.default_sort =
            take_setting(views, "default_sort", "views.default_sort", &mut issues);
        config.views.default_sort_direction = take_setting(
            views,
            "default_sort_direction",
            "views.default_sort_direction",
            &mut issues,
        );
        config.views.default_layout_action = take_setting(
            views,
            "default_layout_action",
            "views.default_layout_action",
            &mut issues,
        );

        let search = section(document, "search", &mut issues);
        config.search.recursive_default = take_bool(
            search,
            "recursive_default",
            "search.recursive_default",
            false,
            &mut issues,
        );
        config.search.learn_order = take_bool(
            search,
            "learn_order",
            "search.learn_order",
            true,
            &mut issues,
        );

        let navigation = section(document, "navigation", &mut issues);
        config.navigation.terminal =
            take_string(navigation, "terminal", "navigation.terminal", &mut issues)
                .unwrap_or_else(|| TERMINAL_AUTO.to_owned());
        config.navigation.click_mode = take_setting(
            navigation,
            "click_mode",
            "navigation.click_mode",
            &mut issues,
        );
        config.navigation.click_area = take_setting(
            navigation,
            "click_area",
            "navigation.click_area",
            &mut issues,
        );
        config.navigation.background_double_click = take_setting(
            navigation,
            "background_double_click",
            "navigation.background_double_click",
            &mut issues,
        );

        let secret = section(document, "secret", &mut issues);
        config.secret.idle_timeout_minutes = take_minutes(
            secret,
            "idle_timeout_minutes",
            "secret.idle_timeout_minutes",
            15,
            1,
            1440,
            &mut issues,
        );
        config.secret.absolute_timeout_minutes = take_minutes(
            secret,
            "absolute_timeout_minutes",
            "secret.absolute_timeout_minutes",
            480,
            1,
            10080,
            &mut issues,
        );

        let operations = section(document, "operations", &mut issues);
        config.operations.confirm_trash = take_bool(
            operations,
            "confirm_trash",
            "operations.confirm_trash",
            false,
            &mut issues,
        );
        config.operations.verify_after_copy = take_bool(
            operations,
            "verify_after_copy",
            "operations.verify_after_copy",
            false,
            &mut issues,
        );
        if let Some(raw) = operations
            .and_then(|t| t.get("archive_format"))
            .and_then(Value::as_str)
        {
            if let Some(fmt) = crate::archive::CompressFormat::from_name(raw) {
                config.operations.archive_format = fmt;
            } else {
                issues.push(Issue::warning(
                    "operations.archive_format",
                    format!("unknown archive format {raw:?}; using default"),
                ));
            }
        }
        if let Some(raw) = operations
            .and_then(|t| t.get("archive_level"))
            .and_then(Value::as_str)
        {
            if let Some(level) = crate::archive::CompressionLevel::from_name(raw) {
                config.operations.archive_level = level;
            } else {
                issues.push(Issue::warning(
                    "operations.archive_level",
                    format!("unknown compression level {raw:?}; using default"),
                ));
            }
        }

        let keymap = section(document, "keymap", &mut issues);
        config.keymap.overrides = take_keymap(keymap, &mut issues);

        let favorites = section(document, "favorites", &mut issues);
        config.favorites = take_favorites(favorites, &mut issues);

        let home = section(document, "home", &mut issues);
        config.home = take_home(home, &mut issues);

        let sidebar = section(document, "sidebar", &mut issues);
        config.sidebar = take_sidebar(sidebar, &mut issues);

        let toolbar = section(document, "toolbar", &mut issues);
        config.toolbar = take_toolbar(toolbar, &mut issues);

        let icon_overrides = section(document, "icon-overrides", &mut issues);
        config.icon_overrides = take_icon_overrides(icon_overrides, &mut issues);

        let context_menu = section(document, "context-menu", &mut issues);
        config.context_menu = take_context_menu(context_menu, &mut issues);

        config.layouts = take_layouts(document, &mut issues);

        note_unknown_keys(document, &mut issues);

        (config, issues)
    }

    /// The full TOML document for this configuration (all known keys).
    pub fn to_document(&self) -> Result<Table, toml::ser::Error> {
        Table::try_from(self)
    }

    /// Clamp values that can be fixed programmatically, reporting each fix.
    pub fn validate(&mut self) -> Vec<Issue> {
        let mut issues = Vec::new();
        if !(ICON_SIZE_MIN..=ICON_SIZE_MAX).contains(&self.appearance.icon_size) {
            let clamped = self
                .appearance
                .icon_size
                .clamp(ICON_SIZE_MIN, ICON_SIZE_MAX);
            issues.push(Issue::warning(
                "appearance.icon_size",
                format!(
                    "{} is outside {ICON_SIZE_MIN}..={ICON_SIZE_MAX}; using {clamped}",
                    self.appearance.icon_size
                ),
            ));
            self.appearance.icon_size = clamped;
        }
        issues
    }
}

fn section<'a>(document: &'a Table, name: &str, issues: &mut Vec<Issue>) -> Option<&'a Table> {
    match document.get(name) {
        None => None,
        Some(Value::Table(table)) => Some(table),
        Some(other) => {
            issues.push(Issue::warning(
                name,
                format!(
                    "expected a table, found {}; using defaults",
                    describe(other)
                ),
            ));
            None
        }
    }
}

fn describe(value: &Value) -> &'static str {
    match value {
        Value::String(_) => "a string",
        Value::Integer(_) => "an integer",
        Value::Float(_) => "a float",
        Value::Boolean(_) => "a boolean",
        Value::Datetime(_) => "a datetime",
        Value::Array(_) => "an array",
        Value::Table(_) => "a table",
    }
}

fn take_bool(
    section: Option<&Table>,
    key: &str,
    path: &str,
    default: bool,
    issues: &mut Vec<Issue>,
) -> bool {
    match section.and_then(|table| table.get(key)) {
        None => default,
        Some(Value::Boolean(value)) => *value,
        Some(other) => {
            issues.push(Issue::warning(
                path,
                format!("expected a boolean, found {}", describe(other)),
            ));
            default
        }
    }
}

/// An absolute folder. Empty text means unset; a relative path is reported and ignored.
fn take_folder(
    section: Option<&Table>,
    key: &str,
    path: &str,
    issues: &mut Vec<Issue>,
) -> Option<PathBuf> {
    let text = take_string(section, key, path, issues).filter(|text| !text.trim().is_empty())?;
    let folder = normalize_absolute(&PathBuf::from(&text));
    if folder.is_none() {
        issues.push(Issue::warning(
            path,
            format!("`{text}` is not an absolute path; ignoring it"),
        ));
    }
    folder
}

fn take_string(
    section: Option<&Table>,
    key: &str,
    path: &str,
    issues: &mut Vec<Issue>,
) -> Option<String> {
    match section.and_then(|table| table.get(key)) {
        None => None,
        Some(Value::String(value)) => Some(value.clone()),
        Some(other) => {
            issues.push(Issue::warning(
                path,
                format!("expected a string, found {}", describe(other)),
            ));
            None
        }
    }
}

fn take_setting<T: Setting>(
    section: Option<&Table>,
    key: &str,
    path: &str,
    issues: &mut Vec<Issue>,
) -> T {
    let Some(text) = take_string(section, key, path, issues) else {
        return T::default();
    };
    match T::parse(&text) {
        Some(value) => value,
        None => {
            let default = T::default();
            issues.push(Issue::warning(
                path,
                format!(
                    "unknown value `{text}` (expected {}); using `{}`",
                    T::options(),
                    default.label()
                ),
            ));
            default
        }
    }
}

fn take_opacity(section: Option<&Table>, issues: &mut Vec<Issue>) -> u8 {
    match section.and_then(|table| table.get("opacity")) {
        None => OPACITY_MAX,
        Some(Value::Integer(percent)) => {
            let clamped = (*percent).clamp(i64::from(OPACITY_MIN), i64::from(OPACITY_MAX)) as u8;
            if i64::from(clamped) != *percent {
                issues.push(Issue::warning(
                    "appearance.opacity",
                    format!("{percent} is outside {OPACITY_MIN}..={OPACITY_MAX}; using {clamped}"),
                ));
            }
            clamped
        }
        Some(other) => {
            issues.push(Issue::warning(
                "appearance.opacity",
                format!("expected an integer, found {}", describe(other)),
            ));
            OPACITY_MAX
        }
    }
}

fn take_icon_size(section: Option<&Table>, issues: &mut Vec<Issue>) -> u16 {
    match section.and_then(|table| table.get("icon_size")) {
        None => DEFAULT_ICON_SIZE,
        Some(Value::Integer(size)) => {
            let clamped = (*size).clamp(i64::from(ICON_SIZE_MIN), i64::from(ICON_SIZE_MAX)) as u16;
            if i64::from(clamped) != *size {
                issues.push(Issue::warning(
                    "appearance.icon_size",
                    format!("{size} is outside {ICON_SIZE_MIN}..={ICON_SIZE_MAX}; using {clamped}"),
                ));
            }
            clamped
        }
        Some(other) => {
            issues.push(Issue::warning(
                "appearance.icon_size",
                format!("expected an integer, found {}", describe(other)),
            ));
            DEFAULT_ICON_SIZE
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn take_minutes(
    section: Option<&Table>,
    key: &str,
    path: &str,
    default: u32,
    min: u32,
    max: u32,
    issues: &mut Vec<Issue>,
) -> u32 {
    match section.and_then(|table| table.get(key)) {
        None => default,
        Some(Value::Integer(value)) => {
            let clamped = (*value).clamp(i64::from(min), i64::from(max)) as u32;
            if i64::from(clamped) != *value {
                issues.push(Issue::warning(
                    path,
                    format!("{value} is outside {min}..={max}; using {clamped}"),
                ));
            }
            clamped
        }
        Some(other) => {
            issues.push(Issue::warning(
                path,
                format!("expected an integer, found {}", describe(other)),
            ));
            default
        }
    }
}

fn take_favorites(section: Option<&Table>, issues: &mut Vec<Issue>) -> Favorites {
    match section.and_then(|table| table.get("paths")) {
        None => Favorites::default(),
        Some(Value::Array(items)) => {
            let mut paths = Vec::new();
            let mut dropped = 0u32;
            for item in items {
                match item.as_str() {
                    Some(text) => paths.push(PathBuf::from(text)),
                    None => dropped += 1,
                }
            }
            let favorites = Favorites::from_paths(paths);
            if dropped > 0 {
                issues.push(Issue::warning(
                    "favorites.paths",
                    format!("ignoring {dropped} non-string favorite path(s); expected strings"),
                ));
            }
            favorites
        }
        Some(other) => {
            issues.push(Issue::warning(
                "favorites.paths",
                format!(
                    "expected an array of strings, found {}; using none",
                    describe(other)
                ),
            ));
            Favorites::default()
        }
    }
}

fn take_home(section: Option<&Table>, issues: &mut Vec<Issue>) -> HomeConfig {
    let mut home = HomeConfig {
        new_tab: take_setting(section, "new_tab", "home.new_tab", issues),
        ..HomeConfig::default()
    };
    home.new_tab_folder = take_folder(section, "new_tab_folder", "home.new_tab_folder", issues);
    if let Some(blocks) = take_blocks(section, "blocks", "home.blocks", issues) {
        home.blocks = blocks;
        home.complete_blocks();
    }
    for block in take_blocks(section, "hidden", "home.hidden", issues).unwrap_or_default() {
        home.set_hidden(block, true);
    }
    match section.and_then(|table| table.get("pins")) {
        None => {}
        Some(Value::Array(items)) => {
            let mut dropped = 0u32;
            for item in items {
                match item.get("path").and_then(Value::as_str) {
                    Some(path) => {
                        let folder = item.get("folder").and_then(Value::as_bool);
                        home.pin(&PathBuf::from(path), folder.unwrap_or(false), None);
                    }
                    None => dropped += 1,
                }
            }
            if dropped > 0 {
                issues.push(Issue::warning(
                    "home.pins",
                    format!("ignoring {dropped} pin(s) without a `path`"),
                ));
            }
        }
        Some(other) => issues.push(Issue::warning(
            "home.pins",
            format!("expected an array of tables, found {}", describe(other)),
        )),
    }
    home
}

/// A list of home page blocks; unknown names are reported and left out.
fn take_blocks(
    section: Option<&Table>,
    key: &str,
    path: &str,
    issues: &mut Vec<Issue>,
) -> Option<Vec<HomeBlock>> {
    match section?.get(key)? {
        Value::Array(items) => {
            let blocks: Vec<_> = items
                .iter()
                .filter_map(|item| HomeBlock::from_name(item.as_str()?))
                .collect();
            if blocks.len() != items.len() {
                issues.push(Issue::warning(
                    path,
                    format!(
                        "ignoring unknown blocks (expected {})",
                        HomeBlock::options()
                    ),
                ));
            }
            Some(blocks)
        }
        other => {
            issues.push(Issue::warning(
                path,
                format!("expected an array of strings, found {}", describe(other)),
            ));
            None
        }
    }
}

fn take_builtin_sidebar_section(
    parent: Option<&Table>,
    key: &str,
    default_hidden: bool,
    issues: &mut Vec<Issue>,
) -> BuiltinSectionConfig {
    let default_cfg = if default_hidden {
        BuiltinSectionConfig::default_hidden()
    } else {
        BuiltinSectionConfig::default()
    };
    let Some(value) = parent.and_then(|table| table.get(key)) else {
        return default_cfg;
    };
    let Some(table) = value.as_table() else {
        issues.push(Issue::warning(
            format!("sidebar.{key}"),
            format!(
                "expected a table, found {}; using defaults",
                describe(value)
            ),
        ));
        return default_cfg;
    };
    let prefix = format!("sidebar.{key}");
    let hidden = take_bool(
        Some(table),
        "hidden",
        &format!("{prefix}.hidden"),
        default_hidden,
        issues,
    );
    let collapsed = take_bool(
        Some(table),
        "collapsed",
        &format!("{prefix}.collapsed"),
        false,
        issues,
    );
    let icon = normalize_icon_id(
        take_string(Some(table), "icon", &format!("{prefix}.icon"), issues).as_deref(),
    );
    let color = normalize_hex_color(
        take_string(Some(table), "color", &format!("{prefix}.color"), issues).as_deref(),
    );
    BuiltinSectionConfig {
        hidden,
        collapsed,
        icon,
        color,
    }
}

fn take_sidebar(section: Option<&Table>, issues: &mut Vec<Issue>) -> SidebarConfig {
    let initialized = take_bool(section, "initialized", "sidebar.initialized", false, issues);
    let bookmarks = take_builtin_sidebar_section(section, "bookmarks", false, issues);
    let devices = take_builtin_sidebar_section(section, "devices", false, issues);
    let network = take_builtin_sidebar_section(section, "network", false, issues);
    let tags = take_builtin_sidebar_section(section, "tags", true, issues);
    let recents = take_builtin_sidebar_section(section, "recents", true, issues);
    let bottom_order = match section.and_then(|table| table.get("bottom_order")) {
        None => None,
        Some(Value::Array(list)) => Some(
            list.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect(),
        ),
        Some(other) => {
            issues.push(Issue::warning(
                "sidebar.bottom_order",
                format!(
                    "expected an array of strings, found {}; using default",
                    describe(other)
                ),
            ));
            None
        }
    };
    let show_clean = take_bool(section, "show_clean", "sidebar.show_clean", true, issues);
    let show_trash = take_bool(section, "show_trash", "sidebar.show_trash", true, issues);
    let show_connect_server = take_bool(
        section,
        "show_connect_server",
        "sidebar.show_connect_server",
        true,
        issues,
    );
    let show_capacity = take_bool(
        section,
        "show_capacity",
        "sidebar.show_capacity",
        true,
        issues,
    );
    let show_device_bars = take_bool(
        section,
        "show_device_bars",
        "sidebar.show_device_bars",
        true,
        issues,
    );
    let show_hidden_devices = take_bool(
        section,
        "show_hidden_devices",
        "sidebar.show_hidden_devices",
        false,
        issues,
    );
    let show_dividers = take_bool(
        section,
        "show_dividers",
        "sidebar.show_dividers",
        false,
        issues,
    );
    let density = match take_string(section, "density", "sidebar.density", issues) {
        None => SidebarDensity::default(),
        Some(text) => match SidebarDensity::from_name(&text) {
            Some(mode) => mode,
            None => {
                issues.push(Issue::warning(
                    "sidebar.density",
                    format!(
                        "unknown value `{text}` (expected normal, compact, icons_only); using `normal`"
                    ),
                ));
                SidebarDensity::default()
            }
        },
    };
    let mut aliases = BTreeMap::new();
    match section.and_then(|table| table.get("aliases")) {
        None => {}
        Some(Value::Table(table)) => {
            for (raw_path, value) in table {
                let Some(label) = value.as_str() else {
                    issues.push(Issue::warning(
                        format!("sidebar.aliases.{raw_path}"),
                        format!("expected a string alias, found {}", describe(value)),
                    ));
                    continue;
                };
                let label = label.trim();
                if label.is_empty() {
                    continue;
                }
                if let Some(normalized) = normalize_absolute(std::path::Path::new(raw_path)) {
                    aliases.insert(normalized.to_string_lossy().into_owned(), label.to_owned());
                }
            }
        }
        Some(other) => {
            issues.push(Issue::warning(
                "sidebar.aliases",
                format!("expected a table, found {}; using none", describe(other)),
            ));
        }
    }
    let mut hidden_devices = Vec::new();
    match section.and_then(|table| table.get("hidden_devices")) {
        None => {}
        Some(Value::Array(list)) => {
            let mut dropped = 0u32;
            for entry in list {
                match entry.as_str() {
                    Some(text) => {
                        let key = text.trim();
                        if !key.is_empty() && !hidden_devices.iter().any(|item| item == key) {
                            hidden_devices.push(key.to_owned());
                        }
                    }
                    None => dropped += 1,
                }
            }
            if dropped > 0 {
                issues.push(Issue::warning(
                    "sidebar.hidden_devices",
                    format!("ignoring {dropped} non-string device key(s); expected strings"),
                ));
            }
        }
        Some(other) => {
            issues.push(Issue::warning(
                "sidebar.hidden_devices",
                format!(
                    "expected an array of strings, found {}; using none",
                    describe(other)
                ),
            ));
        }
    }
    let background_color = normalize_hex_color(
        take_string(
            section,
            "background_color",
            "sidebar.background_color",
            issues,
        )
        .as_deref(),
    );
    let accent_color = normalize_hex_color(
        take_string(section, "accent_color", "sidebar.accent_color", issues).as_deref(),
    );
    let order = match section.and_then(|table| table.get("order")) {
        None => Vec::new(),
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        Some(other) => {
            issues.push(Issue::warning(
                "sidebar.order",
                format!(
                    "expected an array of strings, found {}; using default order",
                    describe(other)
                ),
            ));
            Vec::new()
        }
    };

    let mut raw = Vec::new();
    match section.and_then(|table| table.get("sections")) {
        None => {}
        Some(Value::Array(items)) => {
            for (index, item) in items.iter().enumerate() {
                let Some(table) = item.as_table() else {
                    issues.push(Issue::warning(
                        format!("sidebar.sections[{index}]"),
                        format!("expected a table, found {}; skipping", describe(item)),
                    ));
                    continue;
                };
                let path_prefix = format!("sidebar.sections[{index}]");
                let id = take_string(Some(table), "id", &format!("{path_prefix}.id"), issues)
                    .unwrap_or_default();
                let name = take_string(Some(table), "name", &format!("{path_prefix}.name"), issues)
                    .unwrap_or_default();
                if name.trim().is_empty() {
                    issues.push(Issue::warning(
                        format!("{path_prefix}.name"),
                        "section name is empty; skipping",
                    ));
                    continue;
                }
                let icon = take_string(Some(table), "icon", &format!("{path_prefix}.icon"), issues);
                let color = normalize_hex_color(
                    take_string(
                        Some(table),
                        "color",
                        &format!("{path_prefix}.color"),
                        issues,
                    )
                    .as_deref(),
                );
                let hidden = take_bool(
                    Some(table),
                    "hidden",
                    &format!("{path_prefix}.hidden"),
                    false,
                    issues,
                );
                let collapsed = take_bool(
                    Some(table),
                    "collapsed",
                    &format!("{path_prefix}.collapsed"),
                    false,
                    issues,
                );
                let paths = match table.get("paths") {
                    None => Vec::new(),
                    Some(Value::Array(list)) => {
                        let mut out = Vec::new();
                        let mut dropped = 0u32;
                        for entry in list {
                            match entry.as_str() {
                                Some(text) => out.push(PathBuf::from(text)),
                                None => dropped += 1,
                            }
                        }
                        if dropped > 0 {
                            issues.push(Issue::warning(
                                format!("{path_prefix}.paths"),
                                format!("ignoring {dropped} non-string path(s); expected strings"),
                            ));
                        }
                        out
                    }
                    Some(other) => {
                        issues.push(Issue::warning(
                            format!("{path_prefix}.paths"),
                            format!(
                                "expected an array of strings, found {}; using none",
                                describe(other)
                            ),
                        ));
                        Vec::new()
                    }
                };
                raw.push(SidebarSectionConfig {
                    id,
                    name,
                    icon,
                    color,
                    hidden,
                    collapsed,
                    paths,
                });
            }
        }
        Some(other) => {
            issues.push(Issue::warning(
                "sidebar.sections",
                format!(
                    "expected an array of tables, found {}; using none",
                    describe(other)
                ),
            ));
        }
    }

    let mut cfg = SidebarConfig::from_sections(raw);
    cfg.initialized = initialized;
    cfg.order = order;
    cfg.bottom_order = bottom_order;
    cfg.bookmarks = bookmarks;
    cfg.devices = devices;
    cfg.network = network;
    cfg.tags = tags;
    cfg.recents = recents;
    cfg.background_color = background_color;
    cfg.accent_color = accent_color;
    cfg.show_clean = show_clean;
    cfg.show_trash = show_trash;
    cfg.show_connect_server = show_connect_server;
    cfg.show_capacity = show_capacity;
    cfg.show_device_bars = show_device_bars;
    cfg.aliases = aliases;
    cfg.hidden_devices = hidden_devices;
    cfg.show_hidden_devices = show_hidden_devices;
    cfg.density = density;
    cfg.show_dividers = show_dividers;
    cfg
}

fn take_icon_overrides(section: Option<&Table>, issues: &mut Vec<Issue>) -> IconOverrides {
    let Some(table) = section else {
        return IconOverrides::default();
    };
    let mut pairs = Vec::new();
    for (key, value) in table {
        match value.as_str() {
            Some(file) => pairs.push((key.clone(), file.to_owned())),
            None => issues.push(Issue::warning(
                format!("icon-overrides.{key}"),
                format!("expected a string file name, found {}", describe(value)),
            )),
        }
    }
    let overrides = IconOverrides::from_entries(pairs);
    for (key, value) in table {
        let Some(file) = value.as_str() else { continue };
        if !overrides.contains(key) {
            issues.push(Issue::warning(
                format!("icon-overrides.{key}"),
                format!("ignoring `{file}`: not a plain file name"),
            ));
        }
    }
    overrides
}

/// Read `[toolbar]`. The core does not know the actions, so unknown ids are not issues.
fn take_toolbar(section: Option<&Table>, issues: &mut Vec<Issue>) -> ToolbarConfig {
    let mut ids = |key: &str| {
        let path = format!("toolbar.{key}");
        let value = section?.get(key)?;
        let Some(list) = value.as_array() else {
            issues.push(Issue::warning(
                path,
                format!(
                    "expected an array of action ids, found {}; using default",
                    describe(value)
                ),
            ));
            return None;
        };
        let mut ids: Vec<String> = Vec::with_capacity(list.len());
        for value in list {
            let Some(id) = value.as_str().map(str::trim) else {
                issues.push(Issue::warning(
                    path.clone(),
                    format!("expected an action id, found {}; ignored", describe(value)),
                ));
                continue;
            };
            if id != TOOLBAR_SEPARATOR && ids.iter().any(|known| known == id) {
                issues.push(Issue::warning(
                    path.clone(),
                    format!("`{id}` is repeated; only the first one counts"),
                ));
                continue;
            }
            ids.push(id.to_owned());
        }
        Some(ids)
    };
    let items = ids("items");
    let labels = ids("labels");
    ToolbarConfig::new(items, labels)
}

/// Unknown ids are kept without a warning: the menu decides what it can show.
fn take_context_menu(section: Option<&Table>, issues: &mut Vec<Issue>) -> ContextMenu {
    match section.and_then(|table| table.get("pinned")) {
        None => ContextMenu::default(),
        Some(Value::Array(items)) => {
            let ids = items.iter().filter_map(Value::as_str).map(str::to_owned);
            let dropped = items.iter().filter(|item| !item.is_str()).count();
            if dropped > 0 {
                issues.push(Issue::warning(
                    "context-menu.pinned",
                    format!("ignoring {dropped} non-string id(s); expected strings"),
                ));
            }
            ContextMenu::from_ids(ids)
        }
        Some(other) => {
            issues.push(Issue::warning(
                "context-menu.pinned",
                format!(
                    "expected an array of strings, found {}; using none",
                    describe(other)
                ),
            ));
            ContextMenu::default()
        }
    }
}

fn take_keymap(section: Option<&Table>, issues: &mut Vec<Issue>) -> BTreeMap<String, String> {
    let Some(value) = section.and_then(|table| table.get("override")) else {
        return BTreeMap::new();
    };
    let Some(table) = value.as_table() else {
        issues.push(Issue::warning(
            "keymap.override",
            format!("expected a table, found {}", describe(value)),
        ));
        return BTreeMap::new();
    };
    let mut overrides = BTreeMap::new();
    for (action, chord) in table {
        match chord.as_str() {
            Some(chord) => {
                overrides.insert(action.clone(), chord.to_owned());
            }
            None => issues.push(Issue::warning(
                format!("keymap.override.{action}"),
                format!("expected a string chord, found {}", describe(chord)),
            )),
        }
    }
    overrides
}

fn take_layouts(document: &Table, issues: &mut Vec<Issue>) -> Vec<SavedLayout> {
    let Some(value) = document.get("layouts") else {
        return Vec::new();
    };
    let Some(items) = value.as_array() else {
        issues.push(Issue::warning(
            "layouts",
            format!(
                "expected an array of tables, found {}; using none",
                describe(value)
            ),
        ));
        return Vec::new();
    };
    let mut layouts = Vec::new();
    for (index, item) in items.iter().enumerate() {
        match item.clone().try_into::<SavedLayout>() {
            Ok(layout) => {
                let name = layout.name.trim().to_owned();
                if name.is_empty() {
                    issues.push(Issue::warning(
                        format!("layouts[{index}].name"),
                        "ignoring saved layout with empty name",
                    ));
                    continue;
                }
                match layout.root.sanitized() {
                    Some(root) => layouts.push(SavedLayout { name, root }),
                    None => issues.push(Issue::warning(
                        format!("layouts[{index}].root"),
                        "ignoring saved layout exceeding pane or nesting limits",
                    )),
                }
            }
            Err(error) => issues.push(Issue::warning(
                format!("layouts[{index}]"),
                format!("ignoring invalid saved layout: {error}"),
            )),
        }
    }
    layouts
}

/// Report keys outside the features §10 schema. They stay in the document (the save
/// merges known keys only) and are usually from a newer version, so they are only logged.
fn note_unknown_keys(document: &Table, issues: &mut Vec<Issue>) {
    for (section, value) in document {
        let known = KNOWN_KEYS
            .iter()
            .find(|(name, _)| *name == section.as_str())
            .map(|(_, keys)| *keys);
        let Some(known) = known else {
            issues.push(Issue::info(section, "unknown key; ignored (kept on save)"));
            continue;
        };
        let Some(table) = value.as_table() else {
            continue; // already reported as "expected a table"
        };
        for key in table.keys() {
            if section == "icon-overrides" {
                continue; // target keys are user data, not schema keys
            }
            if section == "keymap" && key == "override" {
                continue; // action names are user data, not schema keys
            }
            if !known.contains(&key.as_str()) {
                issues.push(Issue::info(
                    format!("{section}.{key}"),
                    "unknown key; ignored (kept on save)",
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Severity;

    fn parse(source: &str) -> (Config, Vec<Issue>) {
        let document: Table = source.parse().expect("test TOML must be valid");
        Config::from_document(&document)
    }

    #[test]
    fn folder_size_modes_roundtrip() {
        assert_eq!(parse("").0.appearance.folder_sizes, FolderSizes::Smart);
        for mode in FolderSizes::ALL {
            let (config, issues) =
                parse(&format!("[appearance]\nfolder_sizes = '{}'", mode.name()));
            assert!(issues.is_empty());
            assert_eq!(config.appearance.folder_sizes, *mode);
            assert_eq!(parse(&toml::to_string(&config).unwrap()).0, config);
        }
    }

    #[test]
    fn renderer_modes_roundtrip_and_parse() {
        assert_eq!(parse("").0.appearance.renderer, Renderer::Auto);
        for mode in Renderer::ALL {
            let (config, issues) = parse(&format!("[appearance]\nrenderer = '{}'", mode.name()));
            assert!(issues.is_empty());
            assert_eq!(config.appearance.renderer, *mode);
            assert_eq!(parse(&toml::to_string(&config).unwrap()).0, config);
            assert_eq!(Renderer::parse_str(mode.name()), Some(*mode));
        }
        assert_eq!(Renderer::parse_str("CPU"), Some(Renderer::Cpu));
        assert_eq!(Renderer::parse_str("bogus"), None);
    }

    #[test]
    fn window_opacity_defaults_clamps_and_roundtrips() {
        assert_eq!(parse("").0.appearance.opacity, OPACITY_MAX);
        for (source, expected, warns) in [
            ("85", 85, false),
            ("40", 40, false),
            ("100", 100, false),
            ("0", OPACITY_MIN, true),
            ("-5", OPACITY_MIN, true),
            ("250", OPACITY_MAX, true),
            ("0.5", OPACITY_MAX, true),
            ("'half'", OPACITY_MAX, true),
        ] {
            let (config, issues) = parse(&format!("[appearance]\nopacity = {source}"));
            assert_eq!(config.appearance.opacity, expected, "{source}");
            assert_eq!(!issues.is_empty(), warns, "{source}");
            assert_eq!(parse(&toml::to_string(&config).unwrap()).0, config);
        }
    }

    #[test]
    fn defaults_match_the_settings_table() {
        let config = Config::default();
        assert_eq!(config.general.language, Language::En);
        assert_eq!(config.general.session_restore, SessionRestore::Last);
        assert_eq!(config.appearance.theme, Theme::Dark);
        assert_eq!(config.appearance.icon_size, 48);
        assert!(!config.appearance.show_hidden);
        assert!(config.appearance.folders_first);
        assert_eq!(config.views.default_mode, DefaultView::Details);
        assert_eq!(config.views.default_sort, SortKey::Name);
        assert_eq!(config.views.default_sort_direction, SortDirection::Asc);
        assert_eq!(
            config.views.default_layout_action,
            DefaultLayoutAction::SplitRight
        );
        assert!(!config.search.recursive_default);
        assert!(config.search.learn_order);
        assert_eq!(config.navigation.terminal, "auto");
        assert_eq!(config.navigation.terminal_command(), None);
        assert!(config.keymap.overrides.is_empty());
    }

    #[test]
    fn defaults_roundtrip_through_toml() {
        let config = Config::default();
        let document = config.to_document().unwrap();
        let text = toml::to_string_pretty(&document).unwrap();
        let reparsed: Config = toml::from_str(&text).unwrap();
        assert_eq!(reparsed, config);

        let (from_document, issues) = Config::from_document(&document);
        assert_eq!(from_document, config);
        assert!(issues.is_empty());
    }

    #[test]
    fn partial_file_keeps_defaults() {
        let (config, issues) = parse("[general]\nlanguage = \"es\"\n");
        assert_eq!(config.general.language, Language::Es);
        assert_eq!(config.general.session_restore, SessionRestore::Last);
        assert_eq!(config.appearance.icon_size, 48);
        assert!(issues.is_empty());
    }

    #[test]
    fn icon_size_is_clamped() {
        let (config, issues) = parse("[appearance]\nicon_size = 9999\n");
        assert_eq!(config.appearance.icon_size, 256);
        assert_eq!(issues.len(), 1);

        let (config, issues) = parse("[appearance]\nicon_size = 4\n");
        assert_eq!(config.appearance.icon_size, 16);
        assert_eq!(issues.len(), 1);

        let (config, issues) = parse("[appearance]\nicon_size = \"big\"\n");
        assert_eq!(config.appearance.icon_size, 48);
        assert_eq!(issues.len(), 1);
    }

    #[test]
    fn invalid_enums_fall_back_to_defaults() {
        let (config, issues) = parse(
            "[general]\nlanguage = \"xx\"\n[appearance]\ntheme = \"neon\"\n[views]\ndefault_mode = 3\n",
        );
        assert_eq!(config.general.language, Language::En);
        assert_eq!(config.appearance.theme, Theme::Dark);
        assert_eq!(config.views.default_mode, DefaultView::Details);
        assert_eq!(issues.len(), 3);
    }

    #[test]
    fn enums_accept_any_case() {
        let (config, issues) =
            parse("[general]\nlanguage = \"ES\"\n[appearance]\ntheme = \"Light\"\n");
        assert_eq!(config.general.language, Language::Es);
        assert_eq!(config.appearance.theme, Theme::Light);
        assert!(issues.is_empty());

        let (config, issues) = parse("[general]\nlanguage = \"zh-cn\"\n");
        assert_eq!(config.general.language, Language::ZhCn);
        assert!(issues.is_empty());
    }

    #[test]
    fn unknown_keys_are_noted_but_are_not_a_problem() {
        let (config, issues) = parse(
            "[general]\nlanguage = \"es\"\nhand_written = 1\n[custom]\nx = 2\n[keymap.override]\n\"app.quit\" = \"ctrl+q\"\n",
        );
        assert_eq!(config.general.language, Language::Es);
        assert_eq!(issues.len(), 2);
        assert!(issues.iter().all(|issue| issue.severity == Severity::Info));
        assert!(
            issues
                .iter()
                .any(|issue| issue.key.as_deref() == Some("general.hand_written"))
        );
        assert!(
            issues
                .iter()
                .any(|issue| issue.key.as_deref() == Some("custom"))
        );
    }

    #[test]
    fn negative_icon_size_is_clamped() {
        let (config, issues) = parse("[appearance]\nicon_size = -5\n");
        assert_eq!(config.appearance.icon_size, 16);
        assert_eq!(issues.len(), 1);
    }

    fn normalized_path(raw: &str) -> PathBuf {
        crate::config::favorites::normalize_absolute(std::path::Path::new(raw)).unwrap()
    }

    #[test]
    fn favorites_parse_dedup_and_drop_relative_paths() {
        let root = if cfg!(windows) { "C:/tmp" } else { "/tmp" };
        let a = format!("{root}/a");
        let b = format!("{root}/b");
        let (config, issues) = parse(&format!(
            "[favorites]\npaths = [\"{a}\", \"{a}\", \"rel\", \"{b}\"]\n"
        ));
        assert_eq!(
            config.favorites.paths(),
            [normalized_path(&a), normalized_path(&b)]
        );
        assert!(issues.is_empty());
    }

    #[test]
    fn favorites_with_wrong_types_fall_back_to_none() {
        let (config, issues) = parse("[favorites]\npaths = 3\n");
        assert!(config.favorites.paths().is_empty());
        assert_eq!(issues.len(), 1);

        let root = if cfg!(windows) { "C:/tmp" } else { "/tmp" };
        let a = format!("{root}/a");
        let (config, issues) = parse(&format!("[favorites]\npaths = [\"{a}\", 7]\n"));
        assert_eq!(config.favorites.paths(), [normalized_path(&a)]);
        assert_eq!(issues.len(), 1);
    }

    #[test]
    fn booleans_with_wrong_type_keep_default() {
        let (config, issues) = parse("[appearance]\nfolders_first = \"yes\"\nshow_hidden = 1\n");
        assert!(config.appearance.folders_first);
        assert!(!config.appearance.show_hidden);
        assert_eq!(issues.len(), 2);
    }

    #[test]
    fn keymap_override_parses_and_skips_bad_chords() {
        let (config, issues) =
            parse("[keymap.override]\n\"app.quit\" = \"ctrl+q\"\n\"app.open\" = 7\n");
        assert_eq!(config.keymap.overrides.len(), 1);
        assert_eq!(
            config.keymap.overrides.get("app.quit").map(String::as_str),
            Some("ctrl+q")
        );
        assert_eq!(issues.len(), 1);
    }

    #[test]
    fn terminal_auto_means_detect() {
        assert_eq!(Navigation::default().terminal_command(), None);
        let navigation = Navigation {
            terminal: "konsole --workdir %d".to_owned(),
            ..Navigation::default()
        };
        assert_eq!(navigation.terminal_command(), Some("konsole --workdir %d"));
    }

    #[test]
    fn validate_clamps_programmatic_values() {
        let mut config = Config::default();
        config.appearance.icon_size = 1000;
        let issues = config.validate();
        assert_eq!(config.appearance.icon_size, 256);
        assert_eq!(issues.len(), 1);
        assert!(config.validate().is_empty());
    }

    #[test]
    fn icon_overrides_parse_flat_section_and_drop_path_like_values() {
        let (config, issues) = parse(
            "[icon-overrides]\n\"path:/tmp/a\" = \"one.png\"\n\"uuid:U1\" = \"two.png\"\n\"bad\" = \"../x.png\"\n",
        );
        assert_eq!(config.icon_overrides.len(), 2);
        assert_eq!(config.icon_overrides.get("path:/tmp/a"), Some("one.png"));
        assert_eq!(config.icon_overrides.get("uuid:U1"), Some("two.png"));
        assert_eq!(
            issues.len(),
            1,
            "the path-like value is reported: {issues:?}"
        );
    }

    #[test]
    fn pinned_menu_entries_keep_their_order_and_tolerate_unknown_ids() {
        let (config, issues) =
            parse("[context-menu]\npinned = [\"rename\", \"from-the-future\", \"copy\", \"copy\"]");
        assert!(
            issues.is_empty(),
            "unknown ids are not a problem: {issues:?}"
        );
        assert_eq!(
            config.context_menu.pinned,
            ["rename", "from-the-future", "copy"]
        );
        let document = config.to_document().unwrap();
        assert_eq!(Config::from_document(&document).0, config);
    }

    #[test]
    fn broken_pinned_menu_entries_warn_and_keep_the_rest() {
        let (config, issues) = parse("[context-menu]\npinned = [\"copy\", 3]");
        assert_eq!(config.context_menu.pinned, ["copy"]);
        assert_eq!(issues.len(), 1);
        let (config, issues) = parse("[context-menu]\npinned = \"copy\"");
        assert!(config.context_menu.pinned.is_empty());
        assert_eq!(issues.len(), 1);
    }

    #[test]
    fn icon_overrides_survive_a_document_round_trip() {
        let mut config = Config::default();
        config
            .icon_overrides
            .set("mount:/run/media/me/USB", "hash.png");
        let document = config.to_document().expect("serializes");
        let section = document
            .get("icon-overrides")
            .and_then(|value| value.as_table())
            .expect("flat section");
        assert_eq!(
            section
                .get("mount:/run/media/me/USB")
                .and_then(|value| value.as_str()),
            Some("hash.png")
        );
        let (parsed, issues) = Config::from_document(&document);
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(parsed.icon_overrides, config.icon_overrides);
    }

    #[test]
    fn saved_layouts_roundtrip_through_toml() {
        use crate::config::SavedLayoutNode;
        use crate::model::SplitAxis;

        let mut config = Config::default();
        config.layouts.push(SavedLayout {
            name: "Dev 3-pane".to_owned(),
            root: SavedLayoutNode::Split {
                axis: SplitAxis::Horizontal,
                ratio: 0.45,
                first: Box::new(SavedLayoutNode::Leaf {
                    path: PathBuf::from("/tmp/src"),
                }),
                second: Box::new(SavedLayoutNode::Split {
                    axis: SplitAxis::Vertical,
                    ratio: 0.6,
                    first: Box::new(SavedLayoutNode::Leaf {
                        path: PathBuf::from("/tmp/tests"),
                    }),
                    second: Box::new(SavedLayoutNode::Leaf {
                        path: PathBuf::from("/tmp/docs"),
                    }),
                }),
            },
        });
        config.layouts.push(SavedLayout {
            name: "Quad".to_owned(),
            root: SavedLayoutNode::Split {
                axis: SplitAxis::Vertical,
                ratio: 0.5,
                first: Box::new(SavedLayoutNode::Split {
                    axis: SplitAxis::Horizontal,
                    ratio: 0.5,
                    first: Box::new(SavedLayoutNode::Leaf {
                        path: PathBuf::from("/tmp/a"),
                    }),
                    second: Box::new(SavedLayoutNode::Leaf {
                        path: PathBuf::from("/tmp/b"),
                    }),
                }),
                second: Box::new(SavedLayoutNode::Split {
                    axis: SplitAxis::Horizontal,
                    ratio: 0.5,
                    first: Box::new(SavedLayoutNode::Leaf {
                        path: PathBuf::from("/tmp/c"),
                    }),
                    second: Box::new(SavedLayoutNode::Leaf {
                        path: PathBuf::from("/tmp/d"),
                    }),
                }),
            },
        });

        let document = config.to_document().expect("serializes");
        let text = toml::to_string_pretty(&document).expect("toml");
        let (parsed, issues) = parse(&text);
        assert!(issues.is_empty(), "issues: {issues:?}");
        assert_eq!(parsed.layouts, config.layouts);
    }

    #[test]
    fn invalid_saved_layouts_warn_and_are_skipped() {
        let (config, issues) = parse("layouts = 42\n");
        assert!(config.layouts.is_empty());
        assert_eq!(issues.len(), 1);

        let (config, issues) = parse(
            r#"
[[layouts]]
name = "   "
[layouts.root]
type = "leaf"
path = "/tmp"

[[layouts]]
name = "Valid"
[layouts.root]
type = "leaf"
path = "/tmp/ok"
"#,
        );
        assert_eq!(config.layouts.len(), 1);
        assert_eq!(config.layouts[0].name, "Valid");
        assert_eq!(issues.len(), 1);
    }

    #[test]
    fn sidebar_sections_roundtrip_and_warn_on_bad_entries() {
        let root = if cfg!(windows) { "C:/tmp" } else { "/tmp" };
        let work = format!("{root}/work");
        let (config, issues) = parse(&format!(
            "[sidebar]\ninitialized = true\n\n[[sidebar.sections]]\nid = \"s1\"\nname = \"Work\"\nicon = \"briefcase\"\ncollapsed = true\npaths = [\"{work}\", \"rel\"]\n\n[[sidebar.sections]]\nname = \"  \"\npaths = []\n"
        ));
        assert!(config.sidebar.initialized);
        assert_eq!(config.sidebar.sections().len(), 1);
        let section = &config.sidebar.sections()[0];
        assert_eq!(section.id, "s1");
        assert_eq!(section.name, "Work");
        assert_eq!(section.icon.as_deref(), Some("briefcase"));
        assert!(section.collapsed);
        assert_eq!(section.paths, [normalized_path(&work)]);
        assert_eq!(issues.len(), 1, "empty name warns: {issues:?}");

        let document = config.to_document().expect("serializes");
        let (parsed, issues) = Config::from_document(&document);
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(parsed.sidebar, config.sidebar);
    }

    #[test]
    fn sidebar_customization_roundtrip_and_opt_in_defaults() {
        let (defaults, issues) = parse("");
        assert!(issues.is_empty(), "{issues:?}");
        assert!(defaults.sidebar.show_clean);
        assert!(defaults.sidebar.show_trash);
        assert!(defaults.sidebar.show_connect_server);
        assert!(defaults.sidebar.show_capacity);
        assert!(defaults.sidebar.show_device_bars);
        assert!(!defaults.sidebar.show_hidden_devices);
        assert!(!defaults.sidebar.show_dividers);
        assert_eq!(defaults.sidebar.density, SidebarDensity::Normal);
        assert!(defaults.sidebar.tags.hidden);
        assert!(defaults.sidebar.recents.hidden);
        assert!(defaults.sidebar.aliases.is_empty());
        assert!(defaults.sidebar.hidden_devices.is_empty());

        let root = if cfg!(windows) { "C:/tmp" } else { "/tmp" };
        let folder = format!("{root}/work");
        let (config, issues) = parse(&format!(
            r##"
[sidebar]
show_clean = false
show_trash = false
show_connect_server = false
show_capacity = false
show_device_bars = false
show_hidden_devices = true
show_dividers = true
density = "icons_only"
hidden_devices = ["UUID-1", "UUID-1", "  /mnt/data  "]

[sidebar.network]
hidden = true
icon = "cloud"

[sidebar.tags]
hidden = false
icon = "tag"
color = "#ff5500"

[sidebar.recents]
hidden = false
collapsed = true

[sidebar.aliases]
"{folder}" = "  Client Work  "
"##
        ));
        assert!(issues.is_empty(), "{issues:?}");
        assert!(!config.sidebar.show_clean);
        assert!(!config.sidebar.show_trash);
        assert!(!config.sidebar.show_connect_server);
        assert!(!config.sidebar.show_capacity);
        assert!(!config.sidebar.show_device_bars);
        assert!(config.sidebar.show_hidden_devices);
        assert!(config.sidebar.show_dividers);
        assert_eq!(config.sidebar.density, SidebarDensity::IconsOnly);
        assert_eq!(config.sidebar.hidden_devices, ["UUID-1", "/mnt/data"]);
        assert!(config.sidebar.network.hidden);
        assert_eq!(config.sidebar.network.icon.as_deref(), Some("cloud"));
        assert!(!config.sidebar.tags.hidden);
        assert_eq!(config.sidebar.tags.color.as_deref(), Some("#FF5500"));
        assert!(!config.sidebar.recents.hidden);
        assert!(config.sidebar.recents.collapsed);
        assert_eq!(
            config.sidebar.alias_for(std::path::Path::new(&folder)),
            Some("Client Work")
        );

        let document = config.to_document().expect("serializes");
        let text = toml::to_string_pretty(&document).expect("toml");
        let (parsed, issues) = parse(&text);
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(parsed.sidebar, config.sidebar);
    }

    #[test]
    fn tag_names_are_off_unless_asked_for() {
        assert!(!parse("").0.appearance.tag_names);
        let (config, issues) = parse("[appearance]\ntag_names = true\n");
        assert!(issues.is_empty(), "{issues:?}");
        assert!(config.appearance.tag_names);
        let text = toml::to_string_pretty(&config.to_document().unwrap()).unwrap();
        assert!(parse(&text).0.appearance.tag_names);
        let (bad, issues) = parse("[appearance]\ntag_names = \"yes\"\n");
        assert!(!bad.appearance.tag_names);
        assert_eq!(issues.len(), 1, "{issues:?}");
    }

    #[test]
    fn click_mode_and_confirm_trash_roundtrip_and_validate() {
        let (defaults, issues) = parse("");
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(defaults.navigation.click_mode, ClickMode::Double);
        assert!(!defaults.operations.confirm_trash);

        let (config, issues) = parse(
            r#"
[navigation]
click_mode = "single"

[operations]
confirm_trash = true
"#,
        );
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(config.navigation.click_mode, ClickMode::Single);
        assert!(config.operations.confirm_trash);

        let document = config.to_document().expect("serializes");
        let text = toml::to_string_pretty(&document).expect("toml");
        let (parsed, issues) = parse(&text);
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(parsed.navigation.click_mode, ClickMode::Single);
        assert!(parsed.operations.confirm_trash);

        let (bad, issues) = parse(
            r#"
[navigation]
click_mode = "triple"

[operations]
confirm_trash = "yes"
"#,
        );
        assert_eq!(bad.navigation.click_mode, ClickMode::Double);
        assert!(!bad.operations.confirm_trash);
        assert_eq!(issues.len(), 2, "issues: {issues:?}");
    }

    #[test]
    fn click_area_roundtrips_and_rejects_unknown_values() {
        let (defaults, issues) = parse("");
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(defaults.navigation.click_area, ClickArea::Row);

        let (config, issues) = parse("[navigation]\nclick_area = \"name\"\n");
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(config.navigation.click_area, ClickArea::Name);
        let document = config.to_document().expect("serializes");
        let (parsed, issues) = parse(&toml::to_string_pretty(&document).expect("toml"));
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(parsed.navigation.click_area, ClickArea::Name);

        let (bad, issues) = parse("[navigation]\nclick_area = \"icon\"\n");
        assert_eq!(bad.navigation.click_area, ClickArea::Row);
        assert_eq!(issues.len(), 1, "{issues:?}");
    }

    #[test]
    fn background_double_click_roundtrip_and_validate() {
        let (defaults, issues) = parse("");
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(
            defaults.navigation.background_double_click,
            BackgroundDoubleClick::None
        );

        let (config, issues) = parse(
            r#"
[navigation]
background_double_click = "open_terminal"
"#,
        );
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(
            config.navigation.background_double_click,
            BackgroundDoubleClick::OpenTerminal
        );

        let document = config.to_document().expect("serializes");
        let text = toml::to_string_pretty(&document).expect("toml");
        let (parsed, issues) = parse(&text);
        assert!(issues.is_empty(), "{issues:?}");
        assert_eq!(
            parsed.navigation.background_double_click,
            BackgroundDoubleClick::OpenTerminal
        );

        let (bad, issues) = parse(
            r#"
[navigation]
background_double_click = "launch_rocket"
"#,
        );
        assert_eq!(
            bad.navigation.background_double_click,
            BackgroundDoubleClick::None
        );
        assert_eq!(issues.len(), 1, "issues: {issues:?}");
    }
}
