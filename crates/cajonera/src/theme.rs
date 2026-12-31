//! Cajonera design tokens and their mapping to Rune's theming API.
//!
//! Source of truth: `docs/design.md` §4 (tokens) and §8 (app icon colors). Every
//! value here is copied from that document; views must consume these constants and
//! never hardcode a color, size or duration.
//!
//! Only the tokens the views actually consume are kept, so a token that stops
//! being used is a compile warning instead of silent dead weight.

use cajonera_core::config::OPACITY_MIN;

// ---------------------------------------------------------------------------
// Color
// ---------------------------------------------------------------------------

/// An sRGB color with straight alpha, exactly as written in `docs/design.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

    /// Parse a user-entered `#RGB`, `RGB`, `#RRGGBB`, or `RRGGBB` hex color.
    pub fn parse_hex(raw: &str) -> Option<Self> {
        let s = raw.trim().trim_start_matches('#');
        match s.len() {
            3 => {
                let b = s.as_bytes();
                let r = parse_hex_digit(b[0])?;
                let g = parse_hex_digit(b[1])?;
                let bl = parse_hex_digit(b[2])?;
                Some(Self {
                    r: r * 17,
                    g: g * 17,
                    b: bl * 17,
                    a: 255,
                })
            }
            6 => {
                let b = s.as_bytes();
                let r = parse_hex_digit(b[0])? * 16 + parse_hex_digit(b[1])?;
                let g = parse_hex_digit(b[2])? * 16 + parse_hex_digit(b[3])?;
                let bl = parse_hex_digit(b[4])? * 16 + parse_hex_digit(b[5])?;
                Some(Self {
                    r,
                    g,
                    b: bl,
                    a: 255,
                })
            }
            _ => None,
        }
    }

    /// Format as `#RRGGBB` (ignoring alpha).
    pub fn to_hex_rgb(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Return this color with a new alpha byte.
    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// Linearly blend `self` toward `other` by `t` in `0.0..=1.0`, preserving `self.a`.
    pub fn mix(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let blend = |a: u8, b: u8| -> u8 {
            (a as f32 * (1.0 - t) + b as f32 * t)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        Self {
            r: blend(self.r, other.r),
            g: blend(self.g, other.g),
            b: blend(self.b, other.b),
            a: self.a,
        }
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
    pub fn relative_luminance(self) -> f32 {
        0.2126 * srgb_to_linear(self.r)
            + 0.7152 * srgb_to_linear(self.g)
            + 0.0722 * srgb_to_linear(self.b)
    }

    /// WCAG contrast ratio against `other`, from 1.0 (identical) to 21.0 (black on white).
    ///
    /// Used to keep both palettes legible: body text needs at least 4.5, large or
    /// non-text UI at least 3.0.
    pub fn contrast_ratio(self, other: Self) -> f32 {
        let (a, b) = (self.relative_luminance(), other.relative_luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

fn parse_hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Convert sRGB to HSL (`h` in 0..360, `s` and `l` in 0..1).
pub(crate) fn rgb_to_hsl(c: Color) -> (f32, f32, f32) {
    let r = c.r as f32 / 255.0;
    let g = c.g as f32 / 255.0;
    let b = c.b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() < 1e-5 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-5 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h *= 60.0;
    (h, s, l)
}

/// Convert HSL (`h` in 0..360, `s` and `l` in 0..1) to opaque sRGB [`Color`].
pub(crate) fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Color {
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    let to_u8 = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Color {
        r: to_u8(r1),
        g: to_u8(g1),
        b: to_u8(b1),
        a: 255,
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
    ($( $field:ident : $token:literal = $dark:literal / $dark_gray:literal / $light:literal ),+ $(,)?) => {
        /// One semantic color set for an appearance. Views reference fields by name.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct Palette {
            $( pub $field: Color, )+
        }

        /// "Cajonera Dark" - the base dark palette.
        pub const DARK: Palette = Palette { $( $field: Color::from_hex($dark), )+ };

        /// "Cajonera Dark Gray" - neutral charcoal gray dark palette.
        pub const DARK_GRAY: Palette = Palette { $( $field: Color::from_hex($dark_gray), )+ };

        /// "Cajonera Light".
        pub const LIGHT: Palette = Palette { $( $field: Color::from_hex($light), )+ };

        impl Palette {
            /// Number of semantic color tokens; all themes define the same set.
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
    bg: "color.bg" = "#141724" / "#1B1C1E" / "#FFFFFF",
    surface: "color.surface" = "#1B1F30" / "#242528" / "#F6F5F4",
    surface_hover: "color.surface.hover" = "#2B314C" / "#323438" / "#F1EBEF",
    surface_active: "color.surface.active" = "#353D5A" / "#3E4046" / "#ECE0E7",
    surface_overlay: "color.surface.overlay" = "#2A3049" / "#303236" / "#FFFFFF",
    surface_inset: "color.surface.inset" = "#111420" / "#151618" / "#FFFFFF",
    border_subtle: "color.border.subtle" = "#333A56" / "#3A3D43" / "#E6E3E2",
    border: "color.border" = "#454E6E" / "#4D5158" / "#D7D3D3",
    border_strong: "color.border.strong" = "#606B8F" / "#696E78" / "#B9B4B6",
    text_primary: "color.text.primary" = "#F0F1FB" / "#F3F4F6" / "#29272B",
    text_secondary: "color.text.secondary" = "#C4C8DF" / "#C9CCD3" / "#554F55",
    text_muted: "color.text.muted" = "#AAB0CB" / "#ADB1BA" / "#696369",
    text_disabled: "color.text.disabled" = "#8D93AB" / "#9397A1" / "#A39EAA",
    text_on_accent: "color.text.on-accent" = "#211740" / "#1F183B" / "#FFFFFF",
    accent: "color.accent" = "#B9A5FF" / "#B9A5FF" / "#5542BA",
    accent_hover: "color.accent.hover" = "#CBB9FF" / "#CBB9FF" / "#46339F",
    accent_active: "color.accent.active" = "#A590F2" / "#A590F2" / "#3C2A8D",
    accent_muted: "color.accent.muted" = "#352D55" / "#38324D" / "#E9E4FF",
    selection: "color.selection" = "#38315F" / "#3D3759" / "#E5DFFF",
    selection_inactive: "color.selection.inactive" = "#353A4E" / "#3A3C42" / "#ECE9EA",
    focus_ring: "color.focus-ring" = "#CCB9FF" / "#CCB9FF" / "#5E48C8",
    danger: "color.danger" = "#FF878F" / "#FF878F" / "#B53249",
    danger_solid: "color.danger.solid" = "#CF4058" / "#CF4058" / "#B53249",
    danger_muted: "color.danger.muted" = "#482632" / "#4A2A30" / "#FBE3E6",
    warning: "color.warning" = "#F1BE74" / "#F1BE74" / "#885414",
    warning_muted: "color.warning.muted" = "#423221" / "#453624" / "#F9EDD8",
    success: "color.success" = "#76D5AB" / "#76D5AB" / "#216C50",
    success_muted: "color.success.muted" = "#203C38" / "#233E37" / "#DCF2E8",
    info: "color.info" = "#83B8FF" / "#83B8FF" / "#265DA5",
    info_muted: "color.info.muted" = "#213453" / "#24364E" / "#DFEDFF",
    shadow: "color.shadow" = "#060814" / "#09090B" / "#211D36",
    scrim: "color.scrim" = "#090B16" / "#0C0C0E" / "#242134",
    tooltip_bg: "color.tooltip.bg" = "#363B56" / "#3A3C42" / "#302B46",
    tooltip_text: "color.tooltip.text" = "#F5F4FF" / "#F5F6F8" / "#FFFDF9",
    scrollbar_thumb: "color.scrollbar.thumb" = "#FFFFFF66" / "#FFFFFF66" / "#332F338C",
    scrollbar_thumb_hover: "color.scrollbar.thumb.hover" = "#FFFFFF80" / "#FFFFFF80" / "#332F33A6",
    skeleton_base: "color.skeleton.base" = "#222739" / "#2B2D31" / "#EBE8E3",
    skeleton_shine: "color.skeleton.shine" = "#30354F" / "#383B40" / "#F7F4EF",
}

/// Independent profile for saved legacy accent overrides.
pub const DARK_LEGACY: Palette = DARK;

/// White and raspberry preset.
pub const LIGHT_ROSE: Palette = Palette {
    accent: Color::from_hex("#D70082"),
    accent_hover: Color::from_hex("#B60063"),
    accent_active: Color::from_hex("#990052"),
    accent_muted: Color::from_hex("#F9E4EE"),
    selection: Color::from_hex("#FDE2F0"),
    focus_ring: Color::from_hex("#D70082"),
    ..LIGHT
};

/// User color customizations applied on top of the base theme palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ThemeCustom {
    /// Optional user-selected accent color.
    pub accent: Option<Color>,
    /// Optional subtle background tint mixed into surfaces.
    pub background_tint: Option<Color>,
    /// Whether a background image is active behind the window shell.
    pub has_background_image: bool,
    /// Window background opacity in percent; 100 is opaque.
    pub opacity: u8,
}

impl Default for ThemeCustom {
    fn default() -> Self {
        Self {
            accent: None,
            background_tint: None,
            has_background_image: false,
            opacity: 100,
        }
    }
}

impl ThemeCustom {
    /// Whether the window backgrounds let what is behind the window show through.
    pub const fn translucent(self) -> bool {
        self.opacity < 100
    }

    /// Alpha (0..=1) of the window backgrounds for the chosen setting.
    ///
    /// Anything bright behind a window stands out strongly, so the setting is eased:
    /// the first steps below 100 barely show and the minimum lets half through.
    pub fn background_alpha(self) -> f32 {
        let span = f32::from(100 - OPACITY_MIN);
        let step = f32::from(100 - self.opacity.clamp(OPACITY_MIN, 100)) / span;
        1.0 - 0.5 * step * step.sqrt()
    }

    /// Fill for a window region (tab strip, sidebar, toolbar, pane, status bar).
    ///
    /// Each pixel of the window gets exactly one such fill. Menus, dialogs, popovers and
    /// controls use the palette tokens directly and stay solid.
    pub fn window_fill(self, color: Color) -> Color {
        let alpha = (f32::from(color.a) * self.background_alpha()).round();
        color.with_alpha(alpha as u8)
    }

    /// Opacity of the background image, so that image plus region fill add up to
    /// [`Self::background_alpha`] and keep the mix they have in an opaque window. `fill` is the
    /// alpha (0..=1) of the region fill drawn over the image at 100%.
    pub fn image_opacity(self, fill: f32) -> f32 {
        let opacity = self.background_alpha();
        if opacity >= 1.0 {
            return 1.0;
        }
        (1.0 - fill) * opacity / (1.0 - fill * opacity)
    }
}

static ACTIVE_CUSTOM: std::sync::RwLock<ThemeCustom> = std::sync::RwLock::new(ThemeCustom {
    accent: None,
    background_tint: None,
    has_background_image: false,
    opacity: 100,
});

/// Updates the active color customization read by [`Appearance::palette`].
pub fn set_custom(custom: ThemeCustom) {
    if let Ok(mut guard) = ACTIVE_CUSTOM.write() {
        *guard = custom;
    }
}

/// Current color customization.
pub fn custom() -> ThemeCustom {
    ACTIVE_CUSTOM.read().map(|guard| *guard).unwrap_or_default()
}

/// [`ThemeCustom::window_fill`] with the active customization.
pub fn window_fill(color: Color) -> Color {
    custom().window_fill(color)
}

impl Palette {
    /// Behind selected text: the accent, as strong as the text stays legible on.
    pub fn text_selection(&self) -> Color {
        let legible = |alpha: &u8| {
            let mark = self
                .surface_overlay
                .mix(self.accent, f32::from(*alpha) / 255.0);
            self.text_secondary.contrast_ratio(mark) >= 4.5
        };
        let alpha = (32..=96).rev().step_by(8).find(legible).unwrap_or(32);
        self.accent.with_alpha(alpha)
    }

    /// The colour of a run of code, legible on every surface a preview is drawn on.
    pub fn code(&self, ink: crate::highlight::Ink) -> Color {
        use crate::highlight::Ink;
        let color = match ink {
            Ink::Comment => self.text_muted,
            Ink::Keyword => self.accent,
            Ink::Text => self.success,
            Ink::Number => self.warning,
            Ink::Name => self.info,
            Ink::Type => self.info.mix(self.success, 0.5),
            Ink::Bad => self.danger,
        };
        let grounds = [self.surface, self.surface_overlay, self.surface_inset];
        let selected = self
            .surface_overlay
            .mix(self.accent, f32::from(self.text_selection().a) / 255.0);
        (0..=10)
            .map(|step| color.mix(self.text_primary, step as f32 / 10.0))
            .find(|color| {
                grounds.iter().all(|on| color.contrast_ratio(*on) >= 4.5)
                    && color.contrast_ratio(selected) >= 3.0
            })
            .unwrap_or(self.text_primary)
    }

    /// Large decorative marks can use a brighter tint than small text on light surfaces.
    pub fn icon_accent(&self) -> Color {
        let (h, s, l) = rgb_to_hsl(self.accent);
        if l < 0.5 && s > 0.0 {
            hsl_to_rgb(h, s, (l + 0.06).min(0.5))
        } else {
            self.accent
        }
    }

    /// Apply optional accent color, background tint, and backdrop translucency while
    /// preserving WCAG contrast on every derived token.
    pub fn with_custom(mut self, custom: ThemeCustom, is_dark: bool) -> Self {
        if let Some(tint) = custom.background_tint {
            let (bg_t, surf_t, hov_t, ov_t) = if is_dark {
                (0.18, 0.14, 0.12, 0.12)
            } else {
                (0.10, 0.08, 0.07, 0.06)
            };
            self.bg = self.bg.mix(tint, bg_t);
            self.surface = self.surface.mix(tint, surf_t);
            self.surface_hover = self.surface_hover.mix(tint, hov_t);
            self.surface_active = self.surface_active.mix(tint, hov_t);
            self.surface_overlay = self.surface_overlay.mix(tint, ov_t);
            self.surface_inset = self.surface_inset.mix(tint, bg_t);
        }

        if let Some(raw_accent) = custom.accent {
            let (h, s, l) = rgb_to_hsl(raw_accent);
            let mut target_l = if is_dark {
                l.clamp(0.66, 0.80)
            } else {
                l.clamp(0.32, 0.48)
            };
            let mut accent = hsl_to_rgb(h, s, target_l);
            // Nudge lightness if needed so the accent clears 4.5:1 on surface.
            for _ in 0..8 {
                if accent.contrast_ratio(self.surface) >= 4.5 {
                    break;
                }
                target_l = if is_dark {
                    (target_l + 0.03).min(0.92)
                } else {
                    (target_l - 0.03).max(0.18)
                };
                accent = hsl_to_rgb(h, s, target_l);
            }
            let hover_l = if is_dark {
                (target_l + 0.06).min(0.94)
            } else {
                (target_l - 0.05).max(0.16)
            };
            let active_l = if is_dark {
                (target_l - 0.06).max(0.50)
            } else {
                (target_l - 0.09).max(0.14)
            };
            let accent_hover = hsl_to_rgb(h, s, hover_l);
            let accent_active = hsl_to_rgb(h, s, active_l);
            let dark_ink = Color::from_hex("#181624");
            let light_ink = Color::from_hex("#FFFFFF");
            let text_on_accent =
                if dark_ink.contrast_ratio(accent) >= light_ink.contrast_ratio(accent) {
                    dark_ink
                } else {
                    light_ink
                };
            self.accent = accent;
            self.accent_hover = accent_hover;
            self.accent_active = accent_active;
            self.text_on_accent = text_on_accent;
            // The base hover and pressed fills carry the default lavender. Rebuild them from
            // the chosen accent, below `accent_muted` so drop targets still stand out.
            let (hover_t, active_t) = if is_dark { (0.12, 0.18) } else { (0.05, 0.10) };
            self.surface_hover = self.surface.mix(accent, hover_t);
            self.surface_active = self.surface.mix(accent, active_t);
            self.accent_muted = self.surface.mix(accent, if is_dark { 0.22 } else { 0.14 });
            self.selection = self.bg.mix(accent, if is_dark { 0.28 } else { 0.12 });
            self.focus_ring = accent_hover;
        }

        if custom.has_background_image {
            self.bg = self.bg.with_alpha(if is_dark { 214 } else { 222 });
            self.surface = self.surface.with_alpha(if is_dark { 228 } else { 234 });
        }

        self
    }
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
        .webkit_parts(10.0, 3.0, 2.0)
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
    pub(crate) fn fit(self, height: f32) -> Self {
        let scale = (height / self.line_height).min(1.);
        Self {
            size: self.size * scale,
            line_height: self.line_height * scale,
            ..self
        }
    }

    const fn new(size: f32, line_height: f32, weight: u16) -> Self {
        Self {
            size,
            line_height,
            weight,
        }
    }

    /// The same style `k` times as large.
    pub fn scaled(self, k: f32) -> Self {
        Self::new(self.size * k, self.line_height * k, self.weight)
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
pub const TYPE_BODY_MEDIUM: TypeToken = TypeToken::new(13.0, 18.0, 600);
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

/// The user's theme setting: Dark (default), Light, Light Rose, Dark Gray, Dark Legacy or follow the system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeMode {
    /// "Cajonera Dark".
    #[default]
    Dark,
    /// "Cajonera Dark Gray" - neutral charcoal dark theme.
    DarkGray,
    /// Original ink and lavender theme.
    DarkLegacy,
    /// "Cajonera Light".
    Light,
    /// White surfaces with a raspberry accent.
    LightRose,
    /// Follow the OS appearance.
    System,
}

/// The resolved appearance after applying the system preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Appearance {
    /// Dark palette (ink).
    Dark,
    /// Dark gray palette (neutral charcoal).
    DarkGray,
    /// Original ink and lavender theme.
    DarkLegacy,
    /// Light palette (white).
    Light,
    /// White surfaces with a raspberry accent.
    LightRose,
}

impl Appearance {
    /// Whether this appearance is a dark theme.
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::DarkGray | Self::DarkLegacy)
    }

    /// The unmodified base palette for this appearance.
    pub const fn base_palette(self) -> &'static Palette {
        match self {
            Self::Dark => &DARK,
            Self::DarkGray => &DARK_GRAY,
            Self::DarkLegacy => &DARK_LEGACY,
            Self::Light => &LIGHT,
            Self::LightRose => &LIGHT_ROSE,
        }
    }

    /// The active palette for this appearance, including user accent/tint/backdrop settings.
    pub fn palette(self) -> Palette {
        self.base_palette().with_custom(custom(), self.is_dark())
    }
}

impl From<cajonera_core::config::Theme> for ThemeMode {
    fn from(value: cajonera_core::config::Theme) -> Self {
        use cajonera_core::config::Theme;
        match value {
            Theme::Dark => Self::Dark,
            Theme::DarkGray => Self::DarkGray,
            Theme::DarkLegacy => Self::DarkLegacy,
            Theme::Light => Self::Light,
            Theme::LightRose => Self::LightRose,
            Theme::System => Self::System,
        }
    }
}

impl ThemeMode {
    /// Resolve to an appearance, consulting the OS only for [`ThemeMode::System`].
    pub const fn resolve(self, system_dark: bool) -> Appearance {
        match self {
            Self::Dark => Appearance::Dark,
            Self::DarkGray => Appearance::DarkGray,
            Self::DarkLegacy => Appearance::DarkLegacy,
            Self::Light => Appearance::Light,
            Self::LightRose => Appearance::LightRose,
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
        assert_eq!(Palette::TOKEN_COUNT, 38);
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
    fn full_opacity_leaves_window_fills_untouched() {
        let custom = ThemeCustom::default();
        assert!(!custom.translucent());
        for palette in [DARK, DARK_GRAY, DARK_LEGACY, LIGHT, LIGHT_ROSE] {
            assert_eq!(custom.window_fill(palette.bg), palette.bg);
            assert_eq!(custom.window_fill(palette.surface), palette.surface);
        }
        assert_eq!(custom.image_opacity(0.84), 1.0);
    }

    #[test]
    fn opacity_is_eased_near_the_top_and_keeps_half_at_the_minimum() {
        let alpha = |opacity| {
            ThemeCustom {
                opacity,
                ..ThemeCustom::default()
            }
            .background_alpha()
        };
        assert_eq!(alpha(100), 1.0);
        assert!(alpha(95) > 0.98);
        assert!((alpha(OPACITY_MIN) - 0.5).abs() < 0.001);
        assert!((OPACITY_MIN..100).all(|o| alpha(o) < alpha(o + 1)));
    }

    #[test]
    fn opacity_only_fades_window_fills() {
        let custom = ThemeCustom {
            opacity: 60,
            background_tint: Some(Color::from_hex("#1E3A8A")),
            accent: Some(Color::from_hex("#FF8800")),
            ..ThemeCustom::default()
        };
        assert!(custom.translucent());
        for (palette, is_dark) in [(DARK, true), (DARK_GRAY, true), (LIGHT, false)] {
            let solid = palette.with_custom(
                ThemeCustom {
                    opacity: 100,
                    ..custom
                },
                is_dark,
            );
            // Tokens (text, menus, dialogs, controls) are the same as when opaque.
            assert_eq!(palette.with_custom(custom, is_dark), solid);
            assert_eq!(custom.window_fill(solid.bg).a, 186);
            assert_eq!(custom.window_fill(solid.surface).a, 186);
        }
    }

    #[test]
    fn opacity_with_background_image_keeps_the_total_and_the_mix() {
        let custom = ThemeCustom {
            opacity: 60,
            has_background_image: true,
            ..ThemeCustom::default()
        };
        let palette = DARK.with_custom(custom, true);
        let base = f32::from(palette.bg.a) / 255.0;
        let fill = f32::from(custom.window_fill(palette.bg).a) / 255.0;
        let image = custom.image_opacity(base);
        let total = fill + image * (1.0 - fill);
        assert!(
            (total - custom.background_alpha()).abs() < 0.01,
            "total {total}"
        );
        assert!((fill / total - base).abs() < 0.01);
    }

    #[test]
    fn design_values_are_exact() {
        assert_eq!(DARK.bg, Color::from_hex("#141724"));
        assert_eq!(DARK.surface, Color::from_hex("#1B1F30"));
        assert_eq!(DARK.accent, Color::from_hex("#B9A5FF"));
        assert_eq!(DARK.scrollbar_thumb, Color::from_hex("#FFFFFF66"));
        assert_eq!(LIGHT.bg, Color::from_hex("#FFFFFF"));
        assert_eq!(LIGHT.surface, Color::from_hex("#F6F5F4"));
        assert_eq!(LIGHT.accent, Color::from_hex("#5542BA"));
        assert_eq!(format!("{}", DARK.bg), "#141724");
        assert_eq!(format!("{}", DARK.scrollbar_thumb), "#FFFFFF66");
        assert_eq!(TYPE_BODY.rune().line_px(), TYPE_BODY.line_height);
    }

    #[test]
    fn theme_mode_defaults_to_dark_and_supports_system() {
        assert_eq!(ThemeMode::default(), ThemeMode::Dark);
        assert_eq!(ThemeMode::Dark.resolve(false), Appearance::Dark);
        assert_eq!(ThemeMode::Light.resolve(true), Appearance::Light);
        assert_eq!(ThemeMode::System.resolve(true), Appearance::Dark);
        assert_eq!(ThemeMode::System.resolve(false), Appearance::Light);
        assert_eq!(ThemeMode::LightRose.resolve(true), Appearance::LightRose);
        assert_eq!(LIGHT_ROSE.accent, Color::from_hex("#D70082"));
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
    fn filled_buttons_keep_their_label_legible() {
        let white = Color::from_hex("#FFFFFF");
        for (name, palette) in [
            ("dark", DARK),
            ("dark_gray", DARK_GRAY),
            ("dark_legacy", DARK_LEGACY),
            ("light", LIGHT),
            ("light_rose", LIGHT_ROSE),
        ] {
            for (token, ink, fill) in [
                ("accent", palette.text_on_accent, palette.accent),
                ("danger.solid", white, palette.danger_solid),
            ] {
                let ratio = ink.contrast_ratio(fill);
                assert!(ratio >= 4.5, "{name}: label on {token} is {ratio:.2}:1");
            }
        }
    }

    #[test]
    fn both_palettes_keep_text_legible() {
        for (name, palette) in [
            ("dark", DARK),
            ("dark_gray", DARK_GRAY),
            ("dark_legacy", DARK_LEGACY),
            ("light", LIGHT),
            ("light_rose", LIGHT_ROSE),
        ] {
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
    fn selected_text_is_marked_and_legible() {
        let selected =
            |p: &Palette, on: Color| on.mix(p.accent, f32::from(p.text_selection().a) / 255.0);
        let accents = std::iter::once(None).chain(
            (0..360)
                .step_by(15)
                .map(|hue| Some(hsl_to_rgb(hue as f32, 1.0, 0.5))),
        );
        for accent in accents {
            for (name, base, is_dark) in [
                ("dark", DARK, true),
                ("dark_gray", DARK_GRAY, true),
                ("dark_legacy", DARK_LEGACY, true),
                ("light", LIGHT, false),
                ("light_rose", LIGHT_ROSE, false),
            ] {
                let custom = ThemeCustom {
                    accent,
                    ..ThemeCustom::default()
                };
                let p = base.with_custom(custom, is_dark);
                let mark = selected(&p, p.surface_overlay);
                for (what, a, b, floor) in [
                    ("mark vs surface", mark, p.surface_overlay, 1.3),
                    ("primary on mark", p.text_primary, mark, 4.5),
                    ("secondary on mark", p.text_secondary, mark, 4.5),
                ] {
                    let ratio = a.contrast_ratio(b);
                    assert!(
                        ratio >= floor,
                        "{name}, accent {accent:?}: {what} is {ratio:.2}, needs {floor}"
                    );
                }
            }
        }
    }

    #[test]
    fn code_is_legible_and_its_colours_differ() {
        use crate::highlight::Ink;
        const INKS: [Ink; 7] = [
            Ink::Comment,
            Ink::Keyword,
            Ink::Text,
            Ink::Number,
            Ink::Name,
            Ink::Type,
            Ink::Bad,
        ];
        let accents = std::iter::once(None).chain(
            (0..360)
                .step_by(15)
                .map(|hue| Some(hsl_to_rgb(hue as f32, 1.0, 0.5))),
        );
        for accent in accents {
            for (name, base, is_dark) in [
                ("dark", DARK, true),
                ("dark_gray", DARK_GRAY, true),
                ("light", LIGHT, false),
                ("light_rose", LIGHT_ROSE, false),
            ] {
                let custom = ThemeCustom {
                    accent,
                    ..ThemeCustom::default()
                };
                let p = base.with_custom(custom, is_dark);
                for ink in INKS {
                    let color = p.code(ink);
                    for on in [p.surface, p.surface_overlay, p.surface_inset] {
                        let ratio = color.contrast_ratio(on);
                        assert!(ratio >= 4.5, "{name}, {accent:?}: {ink:?} is {ratio:.2}");
                    }
                    let selected = p
                        .surface_overlay
                        .mix(p.accent, f32::from(p.text_selection().a) / 255.0);
                    let ratio = color.contrast_ratio(selected);
                    assert!(
                        ratio >= 3.0,
                        "{name}, {accent:?}: selected {ink:?} is {ratio:.2}"
                    );
                }
                if accent.is_none() {
                    let colors: BTreeSet<_> = INKS.map(|ink| p.code(ink).to_string()).into();
                    assert_eq!(colors.len(), INKS.len(), "{name}");
                }
            }
        }
    }

    #[test]
    fn hover_and_pressed_fills_follow_the_custom_accent() {
        let blue = ThemeCustom {
            accent: Some(Color::from_hex("#1489FF")),
            ..ThemeCustom::default()
        };
        let light = LIGHT.with_custom(blue, false);
        for fill in [light.surface_hover, light.surface_active] {
            // The default lavender has less green than red; a blue accent has more.
            assert!(fill.g > fill.r, "{fill} is not blue");
        }
        // Without an accent the design values stay.
        let plain = LIGHT.with_custom(ThemeCustom::default(), false);
        assert_eq!(plain.surface_hover, LIGHT.surface_hover);
        assert_eq!(plain.surface_active, LIGHT.surface_active);
    }

    #[test]
    fn custom_accents_keep_text_legible_on_hover_and_pressed_fills() {
        for (name, base, is_dark) in [
            ("dark", DARK, true),
            ("dark_gray", DARK_GRAY, true),
            ("dark_legacy", DARK_LEGACY, true),
            ("light", LIGHT, false),
            ("light_rose", LIGHT_ROSE, false),
        ] {
            for hue in (0..360).step_by(15) {
                for (s, l) in [(1.0, 0.5), (1.0, 0.1), (1.0, 0.9), (0.4, 0.5), (0.0, 0.5)] {
                    let accent = hsl_to_rgb(hue as f32, s, l);
                    let custom = ThemeCustom {
                        accent: Some(accent),
                        ..ThemeCustom::default()
                    };
                    let p = base.with_custom(custom, is_dark);
                    for (what, a, b, floor) in [
                        ("secondary on hover", p.text_secondary, p.surface_hover, 4.5),
                        (
                            "secondary on active",
                            p.text_secondary,
                            p.surface_active,
                            4.5,
                        ),
                        ("muted on hover", p.text_muted, p.surface_hover, 4.0),
                        ("muted on active", p.text_muted, p.surface_active, 3.5),
                        ("hover vs surface", p.surface_hover, p.surface, 1.05),
                        ("active vs hover", p.surface_active, p.surface_hover, 1.05),
                    ] {
                        let ratio = a.contrast_ratio(b);
                        assert!(
                            ratio >= floor,
                            "{name}, accent {accent}: {what} is {ratio:.2}, needs {floor}"
                        );
                    }
                }
            }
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
