//! Cajonera design tokens and their mapping to Rune's theming API.
//!
//! Source of truth: `docs/design.md` §4 (tokens) and §8 (app icon colors). Every
//! value here is copied from that document; views must consume these constants and
//! never hardcode a color, size or duration.
//!
//! Only the tokens the views actually consume are kept, so a token that stops
//! being used is a compile warning instead of silent dead weight.

// ---------------------------------------------------------------------------
// Color
// ---------------------------------------------------------------------------

/// An sRGB color with straight alpha, exactly as written in `docs/design.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    /// Red channel (sRGB, 0-255).
    pub r: u8,
    /// Green channel (sRGB, 0-255).
    pub g: u8,
    /// Blue channel (sRGB, 0-255).
    pub b: u8,
    /// Alpha channel (0 = transparent, 255 = opaque).
    pub a: u8,
}

impl Color {
    /// Build a color from a `#rrggbb` or `#rrggbbaa` literal (const-evaluated).
    pub const fn from_hex(hex: &str) -> Self {
        let bytes = hex.as_bytes();
        assert!(
            bytes.len() == 7 || bytes.len() == 9,
            "color hex must be #rrggbb or #rrggbbaa"
        );
        assert!(bytes[0] == b'#', "color hex must start with #");
        let r = hex_pair(bytes, 1);
        let g = hex_pair(bytes, 3);
        let b = hex_pair(bytes, 5);
        let a = if bytes.len() == 9 {
            hex_pair(bytes, 7)
        } else {
            255
        };
        Self { r, g, b, a }
    }

    /// Convert to Rune's linear-sRGB `Color` for painting.
    pub fn to_rune(self) -> rune::Color {
        rune::Color {
            r: srgb_to_linear(self.r),
            g: srgb_to_linear(self.g),
            b: srgb_to_linear(self.b),
            a: self.a as f32 / 255.0,
        }
    }

    /// WCAG relative luminance in linear light (alpha is ignored).
    #[cfg(test)]
    pub fn relative_luminance(self) -> f32 {
        0.2126 * srgb_to_linear(self.r)
            + 0.7152 * srgb_to_linear(self.g)
            + 0.0722 * srgb_to_linear(self.b)
    }

    /// WCAG contrast ratio against `other`, from 1.0 (identical) to 21.0 (black on white).
    ///
    /// Used to keep both palettes legible: body text needs at least 4.5, large or
    /// non-text UI at least 3.0.
    #[cfg(test)]
    pub fn contrast_ratio(self, other: Self) -> f32 {
        let (a, b) = (self.relative_luminance(), other.relative_luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

const fn hex_pair(bytes: &[u8], start: usize) -> u8 {
    hex_digit(bytes[start]) * 16 + hex_digit(bytes[start + 1])
}

const fn hex_digit(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => panic!("invalid hex digit in color literal"),
    }
}

/// sRGB transfer function: encoded channel (0-1) to linear light.
fn srgb_to_linear(channel: u8) -> f32 {
    let c = channel as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

impl std::fmt::Display for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.r, self.g, self.b)?;
        if self.a != 255 {
            write!(f, "{:02X}", self.a)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Semantic colors
// ---------------------------------------------------------------------------

macro_rules! palette {
    ($( $field:ident : $token:literal = $dark:literal / $light:literal ),+ $(,)?) => {
        /// One semantic color set for an appearance. Views reference fields by name.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct Palette {
            $( pub $field: Color, )+
        }

        /// "Cajonera Dark" - the default palette.
        pub const DARK: Palette = Palette { $( $field: Color::from_hex($dark), )+ };

        /// "Cajonera Light".
        pub const LIGHT: Palette = Palette { $( $field: Color::from_hex($light), )+ };

        impl Palette {
            /// Number of semantic color tokens; dark and light define the same set.
            #[cfg(test)]
            pub const TOKEN_COUNT: usize = [$( stringify!($field) ),+].len();

            /// Every token as `(design name, value)`; used by the palette tests.
            #[cfg(test)]
            pub fn tokens(self) -> Vec<(&'static str, Color)> {
                vec![ $( ($token, self.$field), )+ ]
            }
        }
    };
}

palette! {
    bg: "color.bg" = "#141724" / "#FFFDF9",
    surface: "color.surface" = "#1B1F30" / "#F5F2ED",
    surface_hover: "color.surface.hover" = "#2B314C" / "#EDEAF2",
    surface_active: "color.surface.active" = "#353D5A" / "#E5E1EE",
    surface_overlay: "color.surface.overlay" = "#2A3049" / "#FFFFFF",
    surface_inset: "color.surface.inset" = "#111420" / "#FCFBF8",
    border_subtle: "color.border.subtle" = "#333A56" / "#E9E5DF",
    border: "color.border" = "#454E6E" / "#DBD6D0",
    border_strong: "color.border.strong" = "#606B8F" / "#BCB6C1",
    text_primary: "color.text.primary" = "#F0F1FB" / "#272538",
    text_secondary: "color.text.secondary" = "#C4C8DF" / "#555369",
    text_muted: "color.text.muted" = "#AAB0CB" / "#686477",
    text_disabled: "color.text.disabled" = "#8D93AB" / "#A39EAA",
    text_on_accent: "color.text.on-accent" = "#211740" / "#FFFFFF",
    accent: "color.accent" = "#B9A5FF" / "#5542BA",
    accent_hover: "color.accent.hover" = "#CBB9FF" / "#46339F",
    accent_active: "color.accent.active" = "#A590F2" / "#3C2A8D",
    accent_muted: "color.accent.muted" = "#352D55" / "#E9E4FF",
    selection: "color.selection" = "#38315F" / "#E5DFFF",
    selection_inactive: "color.selection.inactive" = "#353A4E" / "#EBE8E5",
    focus_ring: "color.focus-ring" = "#CCB9FF" / "#5E48C8",
    danger: "color.danger" = "#FF878F" / "#B53249",
    danger_muted: "color.danger.muted" = "#482632" / "#FBE3E6",
    warning: "color.warning" = "#F1BE74" / "#885414",
    warning_muted: "color.warning.muted" = "#423221" / "#F9EDD8",
    success: "color.success" = "#76D5AB" / "#216C50",
    success_muted: "color.success.muted" = "#203C38" / "#DCF2E8",
    info: "color.info" = "#83B8FF" / "#265DA5",
    info_muted: "color.info.muted" = "#213453" / "#DFEDFF",
    shadow: "color.shadow" = "#060814" / "#211D36",
    scrim: "color.scrim" = "#090B16" / "#242134",
    tooltip_bg: "color.tooltip.bg" = "#363B56" / "#302B46",
    tooltip_text: "color.tooltip.text" = "#F5F4FF" / "#FFFDF9",
    scrollbar_thumb: "color.scrollbar.thumb" = "#FFFFFF66" / "#2921478C",
    scrollbar_thumb_hover: "color.scrollbar.thumb.hover" = "#FFFFFF80" / "#292147A6",
    skeleton_base: "color.skeleton.base" = "#222739" / "#EBE8E3",
    skeleton_shine: "color.skeleton.shine" = "#30354F" / "#F7F4EF",
}

impl Palette {
    /// Scroll bar for a `.scroll(...)` viewport (design §5.11): the certified native
    /// rune-kit bar over the viewport's end edge — 10pt strip, 6pt thumb inset 2,
    /// radius 3, drawn minimum length 24, no arrows or track fill \u2014 always visible
    /// while content overflows instead of fading at rest. Mount it with
    /// `viewport.scroll_bar_styled(palette.scroll_bar_style())`.
    pub fn scroll_bar_style(&self) -> rune_kit::ScrollBarStyle {
        rune_kit::ScrollBarStyle::native(
            self.scrollbar_thumb.to_rune(),
            self.scrollbar_thumb_hover.to_rune(),
        )
        .inside()
        .always_visible()
        .webkit_parts(10.0, 2.0, 2.0)
        .min_thumb(28.0)
    }
}

// ---------------------------------------------------------------------------
// Typography
// ---------------------------------------------------------------------------

/// One entry of the type scale: size, line height (logical px) and weight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeToken {
    /// Font size in logical pixels.
    pub size: f32,
    /// Line height in logical pixels.
    pub line_height: f32,
    /// Weight: 400, 500 or 600 (the only weights allowed by the design).
    pub weight: u16,
}

impl TypeToken {
    const fn new(size: f32, line_height: f32, weight: u16) -> Self {
        Self {
            size,
            line_height,
            weight,
        }
    }

    /// Map to Rune's text style (`rune::tok::TextStyle`).
    pub const fn rune(self) -> rune::tok::TextStyle {
        rune::tok::TextStyle::new(self.size, self.weight as f32).lh(self.line_height)
    }
}

/// Badges, counts, kbd hints.
pub const TYPE_MICRO: TypeToken = TypeToken::new(11.0, 14.0, 500);
/// Thumbnail meta, fine print.
pub const TYPE_CAPTION: TypeToken = TypeToken::new(11.0, 14.0, 400);
/// Status bar, secondary metadata, tab subtitle.
pub const TYPE_SMALL: TypeToken = TypeToken::new(12.0, 16.0, 400);
/// Table headers, active tab title.
pub const TYPE_SMALL_MEDIUM: TypeToken = TypeToken::new(12.0, 16.0, 500);
/// Rows, labels, menus.
pub const TYPE_BODY: TypeToken = TypeToken::new(13.0, 18.0, 400);
/// Buttons, breadcrumb current, selected labels.
pub const TYPE_BODY_MEDIUM: TypeToken = TypeToken::new(13.0, 18.0, 500);
/// Dialog titles, empty-state headline.
pub const TYPE_HEADING: TypeToken = TypeToken::new(16.0, 22.0, 600);
/// Sizes, path field, permissions, dates in tables.
pub const TYPE_MONO: TypeToken = TypeToken::new(12.0, 16.0, 400);
/// Dense metadata, status details.
pub const TYPE_MONO_SMALL: TypeToken = TypeToken::new(11.0, 14.0, 400);

// ---------------------------------------------------------------------------
// Radii
// ---------------------------------------------------------------------------

/// `radius.xs` - badges, checkbox, thumbnail corners.
pub const RADIUS_XS: f32 = 3.0;
/// `radius.sm` - buttons, menu items, inputs, list row hover.
pub const RADIUS_SM: f32 = 4.0;
/// `radius.md` - tabs, sidebar rows, chips, grid cells.
pub const RADIUS_MD: f32 = 6.0;
/// `radius.lg` - menus, popovers, toasts, tooltips.
pub const RADIUS_LG: f32 = 8.0;
/// `radius.xl` - dialogs, settings, command surfaces.
pub const RADIUS_XL: f32 = 10.0;
/// `radius.pill` - chips, switches, badges.
pub const RADIUS_PILL: f32 = 999.0;

// ---------------------------------------------------------------------------
// Opacity
// ---------------------------------------------------------------------------

/// Dimmed rows and controls that are present but not actionable (a cut entry, an
/// unmounted device): readable but clearly secondary.
pub const OPACITY_MUTED: f32 = 0.55;
/// The pane that does not own the keyboard in a split view.
pub const OPACITY_INACTIVE: f32 = 0.8;
/// Scrim behind a peeking sidebar or a sheet.
pub const SCRIM_SOFT: f32 = 0.4;
/// Scrim behind a modal dialog or a context menu.
pub const SCRIM_STRONG: f32 = 0.55;

// ---------------------------------------------------------------------------
// Theme selection
// ---------------------------------------------------------------------------

/// The user's theme setting: Dark (default), Light, or follow the system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    /// "Cajonera Dark" - the product default.
    #[default]
    Dark,
    /// "Cajonera Light".
    Light,
    /// Follow the OS appearance.
    System,
}

/// The resolved appearance after applying the system preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    /// Dark palette.
    Dark,
    /// Light palette.
    Light,
}

impl Appearance {
    /// The palette for this appearance.
    pub const fn palette(self) -> &'static Palette {
        match self {
            Self::Dark => &DARK,
            Self::Light => &LIGHT,
        }
    }
}

impl From<cajonera_core::config::Theme> for ThemeMode {
    fn from(value: cajonera_core::config::Theme) -> Self {
        use cajonera_core::config::Theme;
        match value {
            Theme::Dark => Self::Dark,
            Theme::Light => Self::Light,
            Theme::System => Self::System,
        }
    }
}

impl ThemeMode {
    /// Resolve to an appearance, consulting the OS only for [`ThemeMode::System`].
    pub const fn resolve(self, system_dark: bool) -> Appearance {
        match self {
            Self::Dark => Appearance::Dark,
            Self::Light => Appearance::Light,
            Self::System if system_dark => Appearance::Dark,
            Self::System => Appearance::Light,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn palettes_define_the_same_tokens() {
        assert_eq!(Palette::TOKEN_COUNT, 37);
        let dark = DARK.tokens();
        let light = LIGHT.tokens();
        assert_eq!(dark.len(), Palette::TOKEN_COUNT);
        assert_eq!(light.len(), Palette::TOKEN_COUNT);
        let dark_names: Vec<_> = dark.iter().map(|(name, _)| *name).collect();
        let light_names: Vec<_> = light.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            dark_names, light_names,
            "dark and light must expose the same token names"
        );
        let unique: BTreeSet<_> = dark_names.iter().collect();
        assert_eq!(unique.len(), dark_names.len(), "token names must be unique");
    }

    #[test]
    fn design_values_are_exact() {
        assert_eq!(DARK.bg, Color::from_hex("#141724"));
        assert_eq!(DARK.surface, Color::from_hex("#1B1F30"));
        assert_eq!(DARK.accent, Color::from_hex("#B9A5FF"));
        assert_eq!(DARK.scrollbar_thumb, Color::from_hex("#FFFFFF66"));
        assert_eq!(LIGHT.bg, Color::from_hex("#FFFDF9"));
        assert_eq!(LIGHT.surface, Color::from_hex("#F5F2ED"));
        assert_eq!(LIGHT.accent, Color::from_hex("#5542BA"));
        assert_eq!(format!("{}", DARK.bg), "#141724");
        assert_eq!(format!("{}", DARK.scrollbar_thumb), "#FFFFFF66");
        assert_eq!(TYPE_BODY.rune().line_px(), TYPE_BODY.line_height);
    }

    #[test]
    fn theme_mode_resolves_with_dark_default() {
        assert_eq!(ThemeMode::default(), ThemeMode::Dark);
        assert_eq!(ThemeMode::Dark.resolve(false), Appearance::Dark);
        assert_eq!(ThemeMode::Light.resolve(true), Appearance::Light);
        assert_eq!(ThemeMode::System.resolve(true), Appearance::Dark);
        assert_eq!(ThemeMode::System.resolve(false), Appearance::Light);
        assert_eq!(ThemeMode::System.resolve(false), Appearance::Light);
    }

    #[test]
    fn contrast_ratio_matches_wcag_reference_points() {
        let black = Color::from_hex("#000000");
        let white = Color::from_hex("#FFFFFF");
        assert!((black.contrast_ratio(white) - 21.0).abs() < 0.01);
        assert!((black.contrast_ratio(black) - 1.0).abs() < f32::EPSILON);
        // Symmetric.
        assert_eq!(black.contrast_ratio(white), white.contrast_ratio(black));
    }

    #[test]
    fn both_palettes_keep_text_legible() {
        for (name, palette) in [("dark", DARK), ("light", LIGHT)] {
            for (token, color) in [
                ("text.primary", palette.text_primary),
                ("text.secondary", palette.text_secondary),
            ] {
                for (surface, bg) in [
                    ("surface", palette.surface),
                    ("bg", palette.bg),
                    ("surface.hover", palette.surface_hover),
                    ("surface.active", palette.surface_active),
                ] {
                    let ratio = color.contrast_ratio(bg);
                    assert!(
                        ratio >= 4.5,
                        "{name}: {token} on {surface} is {ratio:.2}, needs 4.5"
                    );
                }
            }
            // Muted is the smallest metadata text: 4.5 on the raised surface,
            // and the 3.0 WCAG floor is still cleared on the window bg and the
            // transient hover/press fills.
            for (surface, bg, floor) in [
                ("surface", palette.surface, 4.5),
                ("bg", palette.bg, 4.0),
                ("surface.hover", palette.surface_hover, 4.0),
                ("surface.active", palette.surface_active, 3.5),
            ] {
                let ratio = palette.text_muted.contrast_ratio(bg);
                assert!(
                    ratio >= floor,
                    "{name}: text.muted on {surface} is {ratio:.2}, needs {floor}"
                );
            }
            // Accent and semantic colours are UI text/icons: 3.0 is the WCAG floor,
            // and on the selected fill they must stay readable too.
            for (token, color) in [
                ("accent", palette.accent),
                ("danger", palette.danger),
                ("warning", palette.warning),
                ("success", palette.success),
            ] {
                let on_surface = color.contrast_ratio(palette.surface);
                assert!(
                    on_surface >= 3.0,
                    "{name}: {token} on surface is {on_surface:.2}, needs 3.0"
                );
            }
            for fill in [palette.accent_hover, palette.accent_active] {
                assert!(
                    palette.text_on_accent.contrast_ratio(fill) >= 4.5,
                    "{name}: pressed/hovered accent contrast"
                );
            }
            let on_accent = palette.text_on_accent.contrast_ratio(palette.accent);
            assert!(
                on_accent >= 4.5,
                "{name}: text.on-accent on accent is {on_accent:.2}, needs 4.5"
            );
            let on_selection = palette.text_primary.contrast_ratio(palette.selection);
            assert!(
                on_selection >= 4.5,
                "{name}: text.primary on selection is {on_selection:.2}, needs 4.5"
            );
        }
    }

    #[test]
    fn dark_chrome_layers_and_disabled_text_stay_visible() {
        // Disabled text is WCAG-exempt, but in dark it was the one text tier
        // below 4.5 on the chrome surface (3.24); keep it legible on the
        // surfaces disabled controls actually sit on.
        for (surface, bg) in [("surface", DARK.surface), ("bg", DARK.bg)] {
            let ratio = DARK.text_disabled.contrast_ratio(bg);
            assert!(
                ratio >= 4.5,
                "dark: text.disabled on {surface} is {ratio:.2}, needs 4.5"
            );
        }
        // Layer steps: hover/active/overlay must stay separable from the
        // surface they sit on, inactive selection from the content bg, and
        // the border tiers must define their regions (design §4.1).
        for (name, a, b, floor) in [
            (
                "surface.hover vs surface",
                DARK.surface_hover,
                DARK.surface,
                1.25,
            ),
            (
                "surface.active vs surface.hover",
                DARK.surface_active,
                DARK.surface_hover,
                1.15,
            ),
            (
                "surface.overlay vs surface",
                DARK.surface_overlay,
                DARK.surface,
                1.2,
            ),
            (
                "selection.inactive vs bg",
                DARK.selection_inactive,
                DARK.bg,
                1.5,
            ),
            (
                "border.subtle vs surface",
                DARK.border_subtle,
                DARK.surface,
                1.4,
            ),
            ("border vs surface", DARK.border, DARK.surface, 1.9),
            (
                "border.strong vs surface",
                DARK.border_strong,
                DARK.surface,
                3.0,
            ),
        ] {
            let ratio = a.contrast_ratio(b);
            assert!(ratio >= floor, "dark: {name} is {ratio:.2}, needs {floor}");
        }
        // Scrollbar thumbs carry alpha: composite over the bg before measuring.
        fn composite(over: Color, under: Color) -> Color {
            let a = over.a as f32 / 255.0;
            let blend = |fg: u8, bg: u8| (fg as f32 * a + bg as f32 * (1.0 - a)).round() as u8;
            Color {
                r: blend(over.r, under.r),
                g: blend(over.g, under.g),
                b: blend(over.b, under.b),
                a: 255,
            }
        }
        for (name, palette) in [("dark", &DARK), ("light", &LIGHT)] {
            for (token, thumb, floor) in [
                ("scrollbar.thumb", palette.scrollbar_thumb, 3.0),
                ("scrollbar.thumb.hover", palette.scrollbar_thumb_hover, 3.4),
            ] {
                let ratio = composite(thumb, palette.bg).contrast_ratio(palette.bg);
                assert!(
                    ratio >= floor,
                    "{name}: {token} composited on bg is {ratio:.2}, needs {floor}"
                );
            }
        }
    }

    fn scroll_bar_viewport(state: &bool, _cx: &mut rune::Cx<bool>) -> rune::El {
        use rune::{ScrollSpec, col, el};
        use rune_kit::ScrollBar as _;

        let viewport = col()
            .key("scroll")
            .w_full()
            .h(100.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(col().children((0..40).map(|i| el().key(format!("row{i}")).w(100.0).h(20.0))));
        let viewport = if *state {
            viewport.scroll_bar_styled(DARK.scroll_bar_style())
        } else {
            viewport
        };
        col().size(200.0, 100.0).child(viewport)
    }

    #[test]
    fn scroll_bar_thumb_shows_at_rest_only_when_mounted() {
        use rune::{Env, Runtime, ScrollBars};

        for mounted in [false, true] {
            let mut rt = Runtime::new(
                mounted,
                scroll_bar_viewport,
                (200.0, 100.0),
                Env::new(true, 1.0),
            );
            // Even with the system pref hiding bars at rest, the mounted bar stays up.
            rt.set_system_scroll_bars(ScrollBars::WhenScrolling);
            let _ = rt.frame(0.0);
            let thumb = rt
                .elements()
                .into_iter()
                .find(|e| e.key.as_deref() == Some("thumb"));
            if mounted {
                let thumb = thumb.expect("mounted scroll bar draws a thumb");
                assert!(
                    thumb.opacity > 0.99,
                    "thumb visible at rest, opacity {}",
                    thumb.opacity
                );
                assert!(thumb.rect[2] >= 4.0, "thumb width {}", thumb.rect[2]);
                assert!(thumb.rect[3] >= 20.0, "thumb length {}", thumb.rect[3]);
            } else {
                assert!(thumb.is_none(), "plain scroll viewport draws no thumb");
            }
        }
    }

    #[test]
    fn opacity_tokens_stay_in_range() {
        for value in [OPACITY_MUTED, OPACITY_INACTIVE, SCRIM_SOFT, SCRIM_STRONG] {
            assert!((0.0..=1.0).contains(&value), "{value} is not an opacity");
        }
        const { assert!(OPACITY_MUTED < OPACITY_INACTIVE, "muted is the dimmer one") };
        const { assert!(SCRIM_SOFT < SCRIM_STRONG, "dialogs scrim harder than peeks") };
    }
}
