//! Configurable keyboard shortcuts: chord parsing, formatting, defaults, and resolution.
//!
//! Overrides live in `[keymap.override]` in `config.toml` (`docs/shortcuts.md` §1) keyed by
//! each action's stable catalog id (e.g. `"ops.open_terminal" = "ctrl+alt+t"`).

use std::collections::BTreeMap;
use std::fmt;

use super::Keymap;

/// Modifier keys held in a keyboard shortcut.
///
/// On Linux and Windows `mod` maps to `ctrl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyMods {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
}

impl KeyMods {
    pub const NONE: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
        super_key: false,
    };
    pub const CTRL: Self = Self {
        ctrl: true,
        ..Self::NONE
    };
    pub const ALT: Self = Self {
        alt: true,
        ..Self::NONE
    };
    pub const SHIFT: Self = Self {
        shift: true,
        ..Self::NONE
    };
    pub const CTRL_SHIFT: Self = Self {
        ctrl: true,
        shift: true,
        ..Self::NONE
    };
    pub const CTRL_ALT: Self = Self {
        ctrl: true,
        alt: true,
        ..Self::NONE
    };
    pub const ALT_SHIFT: Self = Self {
        alt: true,
        shift: true,
        ..Self::NONE
    };

    /// Whether at least one primary command modifier (`Ctrl`, `Alt`, or `Super`) is held.
    pub const fn has_primary(self) -> bool {
        self.ctrl || self.alt || self.super_key
    }
}

/// Platform- and UI-independent key identifier for shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyCode {
    /// Lowercased character key (letters, digits, punctuation).
    Char(char),
    /// Function key `F1`..=`F24`.
    Function(u8),
    Enter,
    Backspace,
    Delete,
    Insert,
    Tab,
    Space,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
}

impl KeyCode {
    /// Canonical lowercase token used in `config.toml`.
    pub fn config_name(self) -> String {
        match self {
            Self::Char(c) => c.to_ascii_lowercase().to_string(),
            Self::Function(n) => format!("f{n}"),
            Self::Enter => "enter".to_owned(),
            Self::Backspace => "backspace".to_owned(),
            Self::Delete => "delete".to_owned(),
            Self::Insert => "insert".to_owned(),
            Self::Tab => "tab".to_owned(),
            Self::Space => "space".to_owned(),
            Self::Left => "left".to_owned(),
            Self::Right => "right".to_owned(),
            Self::Up => "up".to_owned(),
            Self::Down => "down".to_owned(),
            Self::Home => "home".to_owned(),
            Self::End => "end".to_owned(),
            Self::PageUp => "pageup".to_owned(),
            Self::PageDown => "pagedown".to_owned(),
        }
    }

    /// Human-readable label shown in menus, tooltips, and Settings.
    pub fn display_name(self) -> String {
        match self {
            Self::Char(c) => c.to_ascii_uppercase().to_string(),
            Self::Function(n) => format!("F{n}"),
            Self::Enter => "Enter".to_owned(),
            Self::Backspace => "Backspace".to_owned(),
            Self::Delete => "Del".to_owned(),
            Self::Insert => "Ins".to_owned(),
            Self::Tab => "Tab".to_owned(),
            Self::Space => "Space".to_owned(),
            Self::Left => "←".to_owned(),
            Self::Right => "→".to_owned(),
            Self::Up => "↑".to_owned(),
            Self::Down => "↓".to_owned(),
            Self::Home => "Home".to_owned(),
            Self::End => "End".to_owned(),
            Self::PageUp => "PgUp".to_owned(),
            Self::PageDown => "PgDn".to_owned(),
        }
    }

    fn parse(token: &str) -> Option<Self> {
        let lower = token.trim().to_ascii_lowercase();
        match lower.as_str() {
            "enter" | "return" => Some(Self::Enter),
            "backspace" | "bksp" => Some(Self::Backspace),
            "delete" | "del" => Some(Self::Delete),
            "insert" | "ins" => Some(Self::Insert),
            "tab" => Some(Self::Tab),
            "space" => Some(Self::Space),
            "left" | "←" => Some(Self::Left),
            "right" | "→" => Some(Self::Right),
            "up" | "↑" => Some(Self::Up),
            "down" | "↓" => Some(Self::Down),
            "home" => Some(Self::Home),
            "end" => Some(Self::End),
            "pageup" | "pgup" => Some(Self::PageUp),
            "pagedown" | "pgdn" => Some(Self::PageDown),
            "plus" => Some(Self::Char('+')),
            "minus" => Some(Self::Char('-')),
            "equal" | "equals" => Some(Self::Char('=')),
            "comma" => Some(Self::Char(',')),
            "period" | "dot" => Some(Self::Char('.')),
            _ => {
                if let Some(rest) = lower.strip_prefix('f')
                    && let Ok(num) = rest.parse::<u8>()
                    && (1..=24).contains(&num)
                {
                    return Some(Self::Function(num));
                }
                let mut chars = lower.chars();
                let ch = chars.next()?;
                if chars.next().is_none() && !ch.is_whitespace() && !ch.is_control() {
                    Some(Self::Char(ch))
                } else {
                    None
                }
            }
        }
    }
}

/// A keyboard shortcut chord (modifiers + key).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub mods: KeyMods,
    pub key: KeyCode,
}

impl KeyChord {
    pub const fn new(mods: KeyMods, key: KeyCode) -> Self {
        Self { mods, key }
    }

    /// Whether this chord is safe to bind as a window shortcut.
    ///
    /// Bare letters, digits, arrows, Enter, Tab, Space, Backspace, Home, End, and
    /// PageUp/PageDown are reserved for text entry, type-ahead jump, and list navigation
    /// unless combined with `Ctrl`, `Alt`, or `Super`. Function keys, `Delete`, and `Insert`
    /// may be bound bare or with `Shift`.
    pub const fn is_valid_shortcut(self) -> bool {
        if self.mods.has_primary() {
            return true;
        }
        matches!(
            self.key,
            KeyCode::Function(_) | KeyCode::Delete | KeyCode::Insert
        )
    }

    /// Parse a chord string such as `"ctrl+shift+n"`, `"mod+t"`, `"alt+left"`, `"f4"`, or `"ctrl++"`.
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        // Handle trailing '+' key (e.g. "ctrl++") cleanly before splitting on '+'.
        let (head, trailing_plus) = if let Some(prefix) = trimmed.strip_suffix("++") {
            (prefix, true)
        } else if trimmed == "+" {
            ("", true)
        } else {
            (trimmed, false)
        };

        let mut mods = KeyMods::NONE;
        let mut key: Option<KeyCode> = if trailing_plus {
            Some(KeyCode::Char('+'))
        } else {
            None
        };

        for part in head.split('+').filter(|s| !s.is_empty()) {
            let token = part.trim();
            match token.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "mod" | "cmd" | "primary" => mods.ctrl = true,
                "alt" | "option" | "opt" => mods.alt = true,
                "shift" => mods.shift = true,
                "super" | "meta" | "win" | "logo" => mods.super_key = true,
                _ => {
                    if key.is_some() {
                        return None;
                    }
                    key = Some(KeyCode::parse(token)?);
                }
            }
        }

        let chord = Self { mods, key: key? };
        chord.is_valid_shortcut().then_some(chord)
    }

    /// Canonical lowercase representation written to `config.toml`.
    pub fn to_config_string(self) -> String {
        let mut parts = Vec::with_capacity(5);
        if self.mods.ctrl {
            parts.push("ctrl".to_owned());
        }
        if self.mods.alt {
            parts.push("alt".to_owned());
        }
        if self.mods.shift {
            parts.push("shift".to_owned());
        }
        if self.mods.super_key {
            parts.push("super".to_owned());
        }
        parts.push(self.key.config_name());
        parts.join("+")
    }

    /// Human-readable representation shown in the UI (e.g. `"Ctrl+Shift+N"`, `"Alt+Shift+→"`).
    pub fn display(self) -> String {
        let mut parts = Vec::with_capacity(5);
        if self.mods.ctrl {
            parts.push(if cfg!(target_os = "macos") {
                "⌘".to_owned()
            } else {
                "Ctrl".to_owned()
            });
        }
        if self.mods.alt {
            parts.push("Alt".to_owned());
        }
        if self.mods.shift {
            parts.push("Shift".to_owned());
        }
        if self.mods.super_key {
            parts.push("Super".to_owned());
        }
        parts.push(self.key.display_name());
        parts.join("+")
    }
}

impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.display())
    }
}

/// Logical category for grouping shortcuts in Settings and the Shortcuts window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShortcutGroup {
    Navigation,
    Files,
    View,
    Tabs,
    Panes,
}

impl ShortcutGroup {
    /// Display order of groups in the Settings screen.
    pub const ALL: &'static [Self] = &[
        Self::Navigation,
        Self::Files,
        Self::View,
        Self::Tabs,
        Self::Panes,
    ];

    /// i18n catalog key for the group heading.
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Navigation => "shortcuts.group.navigation",
            Self::Files => "shortcuts.group.files",
            Self::View => "shortcuts.group.view",
            Self::Tabs => "shortcuts.group.tabs",
            Self::Panes => "shortcuts.group.panes",
        }
    }
}

/// Every configurable keyboard shortcut action in Cajonera.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShortcutAction {
    // Navigation
    Back,
    Forward,
    Up,
    Home,
    HomePage,
    Reload,
    EditLocation,
    Search,
    SearchRecursive,
    QuickOpen,
    CommandPalette,

    // Files & Editing
    Copy,
    Cut,
    Paste,
    Duplicate,
    CopyPath,
    Rename,
    NewFolder,
    NewFile,
    Trash,
    Delete,
    Properties,
    OpenTerminal,
    AddToDrawer,
    TagPanel,
    Undo,
    Redo,
    UndoHistory,
    OpenTrash,
    DiskUsageMap,

    // View & Interface
    FilterMenu,
    ToggleHidden,
    ToggleSidebar,
    TogglePreview,
    FolderViewMenu,
    ViewDetails,
    ViewList,
    ViewIcons,
    ViewColumns,
    ViewPhotos,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Settings,
    Shortcuts,

    // Tabs
    NewWindow,
    NewTab,
    CloseTab,
    ReopenTab,
    MoveTabLeft,
    MoveTabRight,
    NextTab,
    PrevTab,

    // Panes & Layouts
    ToggleSplit,
    ToggleSplitOrientation,
    SplitRight,
    SplitDown,
    ClosePane,
    PresetSingle,
    PresetDualVertical,
    PresetDualHorizontal,
    PresetThree,
    PresetQuad,
    FocusPane1,
    FocusPane2,
    FocusPane3,
    FocusPane4,
}

/// Static metadata for one configurable shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortcutDef {
    pub action: ShortcutAction,
    /// Stable config key under `[keymap.override]` and i18n label key.
    pub id: &'static str,
    pub group: ShortcutGroup,
    pub default: KeyChord,
    /// Optional built-in alias active when this action has not been overridden
    /// (for example `Ctrl+R` for Reload and `Ctrl++` for Zoom In).
    pub secondary_default: Option<KeyChord>,
    /// True when the action must not fire while a text input owns focus.
    pub requires_ops: bool,
}

const fn def(
    action: ShortcutAction,
    id: &'static str,
    group: ShortcutGroup,
    mods: KeyMods,
    key: KeyCode,
    requires_ops: bool,
) -> ShortcutDef {
    ShortcutDef {
        action,
        id,
        group,
        default: KeyChord::new(mods, key),
        secondary_default: None,
        requires_ops,
    }
}

const fn def_with_alt(
    action: ShortcutAction,
    id: &'static str,
    group: ShortcutGroup,
    default: KeyChord,
    secondary: KeyChord,
    requires_ops: bool,
) -> ShortcutDef {
    ShortcutDef {
        action,
        id,
        group,
        default,
        secondary_default: Some(secondary),
        requires_ops,
    }
}

/// All configurable shortcuts, ordered by group and importance.
pub const SHORTCUTS: &[ShortcutDef] = &[
    // Navigation
    def(
        ShortcutAction::Back,
        "nav.back",
        ShortcutGroup::Navigation,
        KeyMods::ALT,
        KeyCode::Left,
        false,
    ),
    def(
        ShortcutAction::Forward,
        "nav.forward",
        ShortcutGroup::Navigation,
        KeyMods::ALT,
        KeyCode::Right,
        false,
    ),
    def(
        ShortcutAction::Up,
        "nav.up",
        ShortcutGroup::Navigation,
        KeyMods::ALT,
        KeyCode::Up,
        false,
    ),
    def(
        ShortcutAction::Home,
        "nav.home",
        ShortcutGroup::Navigation,
        KeyMods::ALT,
        KeyCode::Home,
        false,
    ),
    def(
        ShortcutAction::HomePage,
        "home.title",
        ShortcutGroup::Navigation,
        KeyMods::ALT_SHIFT,
        KeyCode::Home,
        false,
    ),
    def_with_alt(
        ShortcutAction::Reload,
        "nav.reload",
        ShortcutGroup::Navigation,
        KeyChord::new(KeyMods::NONE, KeyCode::Function(5)),
        KeyChord::new(KeyMods::CTRL, KeyCode::Char('r')),
        false,
    ),
    def(
        ShortcutAction::EditLocation,
        "nav.path.edit",
        ShortcutGroup::Navigation,
        KeyMods::CTRL,
        KeyCode::Char('l'),
        false,
    ),
    def(
        ShortcutAction::Search,
        "search.open",
        ShortcutGroup::Navigation,
        KeyMods::CTRL,
        KeyCode::Char('f'),
        false,
    ),
    def(
        ShortcutAction::SearchRecursive,
        "search.recursive",
        ShortcutGroup::Navigation,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('f'),
        false,
    ),
    def(
        ShortcutAction::QuickOpen,
        "quick_open.title",
        ShortcutGroup::Navigation,
        KeyMods::CTRL,
        KeyCode::Char('p'),
        false,
    ),
    def(
        ShortcutAction::CommandPalette,
        "command_palette.title",
        ShortcutGroup::Navigation,
        KeyMods::CTRL,
        KeyCode::Char('j'),
        false,
    ),
    // Files & Editing
    def(
        ShortcutAction::Copy,
        "ops.copy",
        ShortcutGroup::Files,
        KeyMods::CTRL,
        KeyCode::Char('c'),
        true,
    ),
    def(
        ShortcutAction::Cut,
        "ops.cut",
        ShortcutGroup::Files,
        KeyMods::CTRL,
        KeyCode::Char('x'),
        true,
    ),
    def(
        ShortcutAction::Paste,
        "ops.paste",
        ShortcutGroup::Files,
        KeyMods::CTRL,
        KeyCode::Char('v'),
        true,
    ),
    def(
        ShortcutAction::Duplicate,
        "ops.duplicate",
        ShortcutGroup::Files,
        KeyMods::CTRL,
        KeyCode::Char('d'),
        true,
    ),
    def(
        ShortcutAction::CopyPath,
        "ops.copy_path",
        ShortcutGroup::Files,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('c'),
        true,
    ),
    def(
        ShortcutAction::Rename,
        "ops.rename",
        ShortcutGroup::Files,
        KeyMods::NONE,
        KeyCode::Function(2),
        true,
    ),
    def(
        ShortcutAction::NewFolder,
        "ops.new_folder",
        ShortcutGroup::Files,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('n'),
        false,
    ),
    def(
        ShortcutAction::NewFile,
        "ops.new_file",
        ShortcutGroup::Files,
        KeyMods::CTRL_ALT,
        KeyCode::Char('n'),
        false,
    ),
    def(
        ShortcutAction::Trash,
        "ops.trash",
        ShortcutGroup::Files,
        KeyMods::NONE,
        KeyCode::Delete,
        true,
    ),
    def(
        ShortcutAction::Delete,
        "ops.delete",
        ShortcutGroup::Files,
        KeyMods::SHIFT,
        KeyCode::Delete,
        true,
    ),
    def(
        ShortcutAction::Properties,
        "ops.properties",
        ShortcutGroup::Files,
        KeyMods::ALT,
        KeyCode::Enter,
        true,
    ),
    def(
        ShortcutAction::OpenTerminal,
        "ops.open_terminal",
        ShortcutGroup::Files,
        KeyMods::NONE,
        KeyCode::Function(4),
        false,
    ),
    def(
        ShortcutAction::AddToDrawer,
        "drawer.add",
        ShortcutGroup::Files,
        KeyMods::CTRL_ALT,
        KeyCode::Char('b'),
        true,
    ),
    def(
        ShortcutAction::TagPanel,
        "tags.menu",
        ShortcutGroup::Files,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('t'),
        true,
    ),
    def(
        ShortcutAction::Undo,
        "ops.undo",
        ShortcutGroup::Files,
        KeyMods::CTRL,
        KeyCode::Char('z'),
        true,
    ),
    def(
        ShortcutAction::Redo,
        "ops.redo",
        ShortcutGroup::Files,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('z'),
        true,
    ),
    def(
        ShortcutAction::UndoHistory,
        "undo.title",
        ShortcutGroup::Files,
        KeyMods::CTRL_ALT,
        KeyCode::Char('z'),
        true,
    ),
    def(
        ShortcutAction::OpenTrash,
        "nav.sidebar.trash",
        ShortcutGroup::Files,
        KeyMods::CTRL_SHIFT,
        KeyCode::Delete,
        true,
    ),
    def(
        ShortcutAction::DiskUsageMap,
        "ops.disk_usage_map",
        ShortcutGroup::Files,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('u'),
        false,
    ),
    // View & Interface
    def(
        ShortcutAction::FilterMenu,
        "filter_menu.title",
        ShortcutGroup::View,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('l'),
        false,
    ),
    #[cfg(target_os = "macos")]
    def(
        ShortcutAction::ToggleHidden,
        "view.show_hidden",
        ShortcutGroup::View,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('.'),
        true,
    ),
    #[cfg(not(target_os = "macos"))]
    def(
        ShortcutAction::ToggleHidden,
        "view.show_hidden",
        ShortcutGroup::View,
        KeyMods::CTRL,
        KeyCode::Char('h'),
        true,
    ),
    def(
        ShortcutAction::ToggleSidebar,
        "nav.sidebar.toggle",
        ShortcutGroup::View,
        KeyMods::CTRL,
        KeyCode::Char('b'),
        false,
    ),
    def(
        ShortcutAction::TogglePreview,
        "preview.title",
        ShortcutGroup::View,
        KeyMods::NONE,
        KeyCode::Function(11),
        false,
    ),
    def(
        ShortcutAction::FolderViewMenu,
        "folder_view.menu",
        ShortcutGroup::View,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('s'),
        true,
    ),
    def(
        ShortcutAction::ViewDetails,
        "view.mode.details",
        ShortcutGroup::View,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('1'),
        false,
    ),
    def(
        ShortcutAction::ViewList,
        "view.mode.list",
        ShortcutGroup::View,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('2'),
        false,
    ),
    def(
        ShortcutAction::ViewIcons,
        "view.mode.icons",
        ShortcutGroup::View,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('3'),
        false,
    ),
    def(
        ShortcutAction::ViewColumns,
        "view.mode.columns",
        ShortcutGroup::View,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('4'),
        false,
    ),
    def(
        ShortcutAction::ViewPhotos,
        "view.mode.photos",
        ShortcutGroup::View,
        KeyMods::CTRL_SHIFT,
        KeyCode::Char('5'),
        false,
    ),
    def_with_alt(
        ShortcutAction::ZoomIn,
        "view.zoom.in",
        ShortcutGroup::View,
        KeyChord::new(KeyMods::CTRL, KeyCode::Char('=')),
        KeyChord::new(KeyMods::CTRL, KeyCode::Char('+')),
        true,
    ),
    def(
        ShortcutAction::ZoomOut,
        "view.zoom.out",
        ShortcutGroup::View,
        KeyMods::CTRL,
        KeyCode::Char('-'),
        true,
    ),
    def(
        ShortcutAction::ZoomReset,
        "view.zoom.reset",
        ShortcutGroup::View,
        KeyMods::CTRL,
        KeyCode::Char('0'),
        true,
    ),
    def(
        ShortcutAction::Settings,
        "app.settings",
        ShortcutGroup::View,
        KeyMods::CTRL,
        KeyCode::Char(','),
        false,
    ),
    def(
        ShortcutAction::Shortcuts,
        "app.shortcuts",
        ShortcutGroup::View,
        KeyMods::NONE,
        KeyCode::Function(1),
        false,
    ),
    // Tabs
    def(
        ShortcutAction::NewWindow,
        "app.new_window",
        ShortcutGroup::Tabs,
        KeyMods::CTRL,
        KeyCode::Char('n'),
        false,
    ),
    def(
        ShortcutAction::NewTab,
        "tabs.new",
        ShortcutGroup::Tabs,
        KeyMods::CTRL,
        KeyCode::Char('t'),
        false,
    ),
    def(
        ShortcutAction::CloseTab,
        "tabs.close",
        ShortcutGroup::Tabs,
        KeyMods::CTRL,
        KeyCode::Char('w'),
        false,
    ),
    def(
        ShortcutAction::ReopenTab,
        "tabs.reopen",
        ShortcutGroup::Tabs,
        KeyMods::CTRL_ALT,
        KeyCode::Char('w'),
        false,
    ),
    def(
        ShortcutAction::MoveTabLeft,
        "tabs.move_left",
        ShortcutGroup::Tabs,
        KeyMods::CTRL_SHIFT,
        KeyCode::PageUp,
        false,
    ),
    def(
        ShortcutAction::MoveTabRight,
        "tabs.move_right",
        ShortcutGroup::Tabs,
        KeyMods::CTRL_SHIFT,
        KeyCode::PageDown,
        false,
    ),
    def(
        ShortcutAction::NextTab,
        "tabs.next",
        ShortcutGroup::Tabs,
        KeyMods::CTRL,
        KeyCode::Tab,
        false,
    ),
    def(
        ShortcutAction::PrevTab,
        "tabs.previous",
        ShortcutGroup::Tabs,
        KeyMods::CTRL_SHIFT,
        KeyCode::Tab,
        false,
    ),
    // Panes & Layouts
    def(
        ShortcutAction::ToggleSplit,
        "panes.split",
        ShortcutGroup::Panes,
        KeyMods::NONE,
        KeyCode::Function(3),
        false,
    ),
    def(
        ShortcutAction::ToggleSplitOrientation,
        "panes.toggle_orientation",
        ShortcutGroup::Panes,
        KeyMods::SHIFT,
        KeyCode::Function(3),
        false,
    ),
    def(
        ShortcutAction::SplitRight,
        "layouts.split_right",
        ShortcutGroup::Panes,
        KeyMods::ALT_SHIFT,
        KeyCode::Right,
        false,
    ),
    def(
        ShortcutAction::SplitDown,
        "layouts.split_down",
        ShortcutGroup::Panes,
        KeyMods::ALT_SHIFT,
        KeyCode::Down,
        false,
    ),
    def(
        ShortcutAction::ClosePane,
        "layouts.close_pane",
        ShortcutGroup::Panes,
        KeyMods::ALT_SHIFT,
        KeyCode::Char('w'),
        false,
    ),
    def(
        ShortcutAction::PresetSingle,
        "layouts.preset.single",
        ShortcutGroup::Panes,
        KeyMods::ALT_SHIFT,
        KeyCode::Char('u'),
        false,
    ),
    def(
        ShortcutAction::PresetDualVertical,
        "layouts.preset.dual_vertical",
        ShortcutGroup::Panes,
        KeyMods::ALT_SHIFT,
        KeyCode::Char('v'),
        false,
    ),
    def(
        ShortcutAction::PresetDualHorizontal,
        "layouts.preset.dual_horizontal",
        ShortcutGroup::Panes,
        KeyMods::ALT_SHIFT,
        KeyCode::Char('h'),
        false,
    ),
    def(
        ShortcutAction::PresetThree,
        "layouts.preset.three",
        ShortcutGroup::Panes,
        KeyMods::ALT_SHIFT,
        KeyCode::Char('t'),
        false,
    ),
    def(
        ShortcutAction::PresetQuad,
        "layouts.preset.quad",
        ShortcutGroup::Panes,
        KeyMods::ALT_SHIFT,
        KeyCode::Char('c'),
        false,
    ),
    def(
        ShortcutAction::FocusPane1,
        "panes.focus_first",
        ShortcutGroup::Panes,
        KeyMods::ALT,
        KeyCode::Char('1'),
        false,
    ),
    def(
        ShortcutAction::FocusPane2,
        "panes.focus_second",
        ShortcutGroup::Panes,
        KeyMods::ALT,
        KeyCode::Char('2'),
        false,
    ),
    def(
        ShortcutAction::FocusPane3,
        "panes.focus_third",
        ShortcutGroup::Panes,
        KeyMods::ALT,
        KeyCode::Char('3'),
        false,
    ),
    def(
        ShortcutAction::FocusPane4,
        "panes.focus_fourth",
        ShortcutGroup::Panes,
        KeyMods::ALT,
        KeyCode::Char('4'),
        false,
    ),
];

impl ShortcutAction {
    /// Static definition for this action.
    pub const fn def(self) -> &'static ShortcutDef {
        let mut index = 0;
        while index < SHORTCUTS.len() {
            // `==` is not available in a `const fn`.
            if SHORTCUTS[index].action as u8 == self as u8 {
                return &SHORTCUTS[index];
            }
            index += 1;
        }
        panic!("every ShortcutAction has a SHORTCUTS entry")
    }

    /// Stable config id and i18n catalog key.
    pub const fn id(self) -> &'static str {
        self.def().id
    }

    /// Default chord when no override is configured.
    pub fn default_chord(self) -> KeyChord {
        self.def().default
    }

    /// Look up an action by its config id.
    pub fn from_id(id: &str) -> Option<Self> {
        SHORTCUTS
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.action)
    }
}

/// Active keymap built from defaults plus `[keymap.override]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedKeymap {
    /// Effective primary chord per action, indexed in `SHORTCUTS` order.
    bindings: Vec<KeyChord>,
    /// Whether each action differs from its default chord.
    overridden: Vec<bool>,
}

impl Default for ResolvedKeymap {
    fn default() -> Self {
        Self::from_overrides(&BTreeMap::new())
    }
}

impl ResolvedKeymap {
    /// Build a resolved keymap from a `Keymap` config section.
    pub fn from_config(keymap: &Keymap) -> Self {
        Self::from_overrides(&keymap.overrides)
    }

    /// Build a resolved keymap from raw `action_id -> chord` overrides.
    ///
    /// Invalid chords or unknown action ids are ignored so defaults remain intact.
    pub fn from_overrides(overrides: &BTreeMap<String, String>) -> Self {
        let mut bindings = Vec::with_capacity(SHORTCUTS.len());
        let mut overridden = Vec::with_capacity(SHORTCUTS.len());

        for entry in SHORTCUTS {
            if let Some(raw) = overrides.get(entry.id)
                && let Some(parsed) = KeyChord::parse(raw)
            {
                bindings.push(parsed);
                overridden.push(parsed != entry.default);
            } else {
                bindings.push(entry.default);
                overridden.push(false);
            }
        }

        Self {
            bindings,
            overridden,
        }
    }

    fn index_of(action: ShortcutAction) -> usize {
        SHORTCUTS
            .iter()
            .position(|entry| entry.action == action)
            .expect("every ShortcutAction has a SHORTCUTS entry")
    }

    /// Effective chord for `action`.
    pub fn chord(&self, action: ShortcutAction) -> KeyChord {
        self.bindings[Self::index_of(action)]
    }

    /// Human-readable chord label for `action`.
    pub fn display(&self, action: ShortcutAction) -> String {
        self.chord(action).display()
    }

    /// Whether `action` has a custom binding different from its default.
    pub fn is_overridden(&self, action: ShortcutAction) -> bool {
        self.overridden[Self::index_of(action)]
    }

    /// Whether any shortcut has a custom binding.
    pub fn has_any_override(&self) -> bool {
        self.overridden.iter().any(|&v| v)
    }

    /// Returns another action already bound to `chord`, if any.
    pub fn conflict_for(&self, action: ShortcutAction, chord: KeyChord) -> Option<ShortcutAction> {
        for (idx, entry) in SHORTCUTS.iter().enumerate() {
            if entry.action == action {
                continue;
            }
            if self.bindings[idx] == chord {
                return Some(entry.action);
            }
        }
        None
    }

    /// Resolve a pressed `chord` to a matching action.
    ///
    /// The user's own bindings are checked first, so a default added by a later version
    /// never takes a chord they already use. The other primary bindings come next,
    /// followed by secondary default aliases (e.g. `Ctrl+R` for Reload) when their action
    /// has not been overridden.
    pub fn resolve(&self, chord: KeyChord) -> Option<ShortcutAction> {
        for overridden in [true, false] {
            for (idx, entry) in SHORTCUTS.iter().enumerate() {
                if self.overridden[idx] == overridden && self.bindings[idx] == chord {
                    return Some(entry.action);
                }
            }
        }
        for (idx, entry) in SHORTCUTS.iter().enumerate() {
            if !self.overridden[idx]
                && let Some(secondary) = entry.secondary_default
                && secondary == chord
            {
                return Some(entry.action);
            }
        }
        // Where `+` is typed with Shift, `Ctrl++` arrives with it held.
        if chord.key == KeyCode::Char('+') && chord.mods.shift {
            let mods = KeyMods {
                shift: false,
                ..chord.mods
            };
            return self.resolve(KeyChord::new(mods, chord.key));
        }
        None
    }

    /// Apply a new chord to `overrides`, removing the entry when it matches the default.
    pub fn set_override(
        overrides: &mut BTreeMap<String, String>,
        action: ShortcutAction,
        chord: KeyChord,
    ) {
        if chord == action.default_chord() {
            overrides.remove(action.id());
        } else {
            overrides.insert(action.id().to_owned(), chord.to_config_string());
        }
    }

    /// Reset a single action back to its default chord.
    pub fn reset_override(overrides: &mut BTreeMap<String, String>, action: ShortcutAction) {
        overrides.remove(action.id());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn default_shortcuts_have_unique_ids_and_chords() {
        let mut ids = HashSet::new();
        let mut chords = HashSet::new();
        for entry in SHORTCUTS {
            assert!(ids.insert(entry.id), "duplicate id: {}", entry.id);
            assert!(
                entry.default.is_valid_shortcut(),
                "default chord for {} must be valid",
                entry.id
            );
            assert!(
                chords.insert(entry.default),
                "duplicate default chord {:?} on {}",
                entry.default,
                entry.id
            );
        }
    }

    #[test]
    fn chord_parse_and_format_roundtrip() {
        for raw in [
            "ctrl+t",
            "mod+shift+n",
            "ctrl+alt+w",
            "alt+shift+right",
            "alt+left",
            "f4",
            "shift+f3",
            "delete",
            "shift+del",
            "ctrl+,",
            "ctrl+=",
            "ctrl++",
            "ctrl+-",
            "ctrl+0",
            "alt+enter",
            "ctrl+tab",
            "ctrl+shift+tab",
        ] {
            let parsed = KeyChord::parse(raw).unwrap_or_else(|| panic!("should parse {raw}"));
            let serialized = parsed.to_config_string();
            let reparsed = KeyChord::parse(&serialized)
                .unwrap_or_else(|| panic!("should reparse {serialized}"));
            assert_eq!(parsed, reparsed, "{raw} -> {serialized}");
        }
    }

    #[test]
    fn bare_printable_and_nav_keys_are_rejected() {
        for invalid in ["a", "shift+a", "1", "enter", "space", "left", "tab", ""] {
            assert!(
                KeyChord::parse(invalid).is_none(),
                "{invalid} should not be a valid shortcut"
            );
        }
    }

    #[test]
    fn overrides_replace_default_and_detect_conflicts() {
        let mut overrides = BTreeMap::new();
        let custom = KeyChord::parse("ctrl+alt+t").unwrap();
        ResolvedKeymap::set_override(&mut overrides, ShortcutAction::OpenTerminal, custom);

        let keymap = ResolvedKeymap::from_overrides(&overrides);
        assert_eq!(keymap.chord(ShortcutAction::OpenTerminal), custom);
        assert!(keymap.is_overridden(ShortcutAction::OpenTerminal));
        assert_eq!(keymap.resolve(custom), Some(ShortcutAction::OpenTerminal));
        // Old default F4 no longer triggers OpenTerminal.
        assert_eq!(
            keymap.resolve(KeyChord::new(KeyMods::NONE, KeyCode::Function(4))),
            None
        );
        // Conflict detection spots another action trying to claim ctrl+alt+t.
        assert_eq!(
            keymap.conflict_for(ShortcutAction::NewTab, custom),
            Some(ShortcutAction::OpenTerminal)
        );
        assert_eq!(
            keymap.conflict_for(ShortcutAction::OpenTerminal, custom),
            None
        );
    }

    #[test]
    fn secondary_default_yields_to_override() {
        let default_map = ResolvedKeymap::default();
        let ctrl_r = KeyChord::new(KeyMods::CTRL, KeyCode::Char('r'));
        assert_eq!(default_map.resolve(ctrl_r), Some(ShortcutAction::Reload));

        // If another action claims Ctrl+R, the primary override wins.
        let mut overrides = BTreeMap::new();
        ResolvedKeymap::set_override(&mut overrides, ShortcutAction::Rename, ctrl_r);
        let custom_map = ResolvedKeymap::from_overrides(&overrides);
        assert_eq!(custom_map.resolve(ctrl_r), Some(ShortcutAction::Rename));
    }

    #[test]
    fn a_new_default_does_not_take_a_chord_the_user_already_assigned() {
        let palette = ShortcutAction::CommandPalette.default_chord();
        assert_eq!(
            ResolvedKeymap::default().resolve(palette),
            Some(ShortcutAction::CommandPalette)
        );
        // Written before the palette existed, on an action listed after it.
        let overrides = BTreeMap::from([(
            ShortcutAction::OpenTerminal.id().to_owned(),
            palette.to_config_string(),
        )]);
        assert_eq!(
            ResolvedKeymap::from_overrides(&overrides).resolve(palette),
            Some(ShortcutAction::OpenTerminal)
        );
    }

    #[test]
    fn display_uses_expected_symbols() {
        assert_eq!(
            KeyChord::new(KeyMods::ALT_SHIFT, KeyCode::Right).display(),
            "Alt+Shift+→"
        );
        assert_eq!(
            KeyChord::new(KeyMods::CTRL_SHIFT, KeyCode::Char('n')).display(),
            if cfg!(target_os = "macos") {
                "⌘+Shift+N"
            } else {
                "Ctrl+Shift+N"
            }
        );
        assert_eq!(
            KeyChord::new(KeyMods::NONE, KeyCode::Delete).display(),
            "Del"
        );
        assert_eq!(
            KeyChord::new(KeyMods::SHIFT, KeyCode::Delete).display(),
            "Shift+Del"
        );
    }

    #[test]
    fn plus_zooms_in_with_and_without_shift() {
        let keymap = ResolvedKeymap::default();
        for mods in [KeyMods::CTRL, KeyMods::CTRL_SHIFT] {
            let plus = KeyChord::new(mods, KeyCode::Char('+'));
            assert_eq!(keymap.resolve(plus), Some(ShortcutAction::ZoomIn));
        }
        let minus = KeyChord::new(KeyMods::CTRL, KeyCode::Char('-'));
        assert_eq!(keymap.resolve(minus), Some(ShortcutAction::ZoomOut));
    }
}
