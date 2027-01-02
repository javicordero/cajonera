use super::{AppState, Path, ToastLevel, favorite_icon_key, t};
use crate::theme::{Appearance, Color, Palette, TYPE_BODY};
use crate::views::shell::sidebar_sections::{SECTION_ICONS, resolve_icon};
use crate::views::{Ink, glyph, icons, txt};
use rune::{El, el, row};

#[derive(Default, Clone, Copy)]
pub(crate) struct FolderStyle {
    pub color: Option<Color>,
    pub badge: Option<&'static rune::Icon>,
}

// Separate namespaces keep style tokens out of the path: PNG loader and
// allow resetting an image without losing the underlying folder style.
pub(crate) fn style(s: &AppState, path: &Path) -> FolderStyle {
    let Some(file) = &s.config else {
        return FolderStyle::default();
    };
    let map = &file.config().icon_overrides;
    if map.is_empty() {
        return FolderStyle::default();
    }
    let Some(key) = favorite_icon_key(path) else {
        return FolderStyle::default();
    };
    FolderStyle {
        color: map.get(&format!("color:{key}")).and_then(Color::parse_hex),
        badge: resolve_icon(map.get(&format!("badge:{key}"))),
    }
}

/// Stored hex color for `path`, when set.
pub(crate) fn color_hex(s: &AppState, path: &Path) -> Option<String> {
    let key = favorite_icon_key(path)?;
    s.config
        .as_ref()?
        .config()
        .icon_overrides
        .get(&format!("color:{key}"))
        .map(str::to_owned)
}

/// Stored badge icon id for `path`, when set.
pub(crate) fn badge_id(s: &AppState, path: &Path) -> Option<String> {
    let key = favorite_icon_key(path)?;
    s.config
        .as_ref()?
        .config()
        .icon_overrides
        .get(&format!("badge:{key}"))
        .map(str::to_owned)
}

/// Atomically persist both folder color and badge for `path`.
pub(crate) fn apply_style(
    s: &mut AppState,
    path: &Path,
    color: Option<&str>,
    badge: Option<&str>,
) -> bool {
    let Some(key) = favorite_icon_key(path) else {
        return false;
    };
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return false;
    };
    let previous = file.config().icon_overrides.clone();
    let map = &mut file.config_mut().icon_overrides;
    let color_key = format!("color:{key}");
    let badge_key = format!("badge:{key}");
    let mut changed = false;
    if let Some(hex) = color.and_then(|raw| Color::parse_hex(raw).map(|c| c.to_hex_rgb())) {
        changed |= map.set(&color_key, &hex);
    } else {
        changed |= map.remove(&color_key).is_some();
    }
    if let Some(id) = badge.map(str::trim).filter(|id| !id.is_empty()) {
        changed |= map.set(&badge_key, id);
    } else {
        changed |= map.remove(&badge_key).is_some();
    }
    if !changed {
        return false;
    }
    if let Err(error) = file.save() {
        file.config_mut().icon_overrides = previous;
        s.push_toast(ToastLevel::Error, error.to_string());
        return false;
    }
    true
}

fn save(s: &mut AppState, key: &str, value: Option<&str>) {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return;
    };
    let map = &mut file.config_mut().icon_overrides;
    let previous = map.clone();
    if let Some(value) = value {
        map.set(key, value);
    } else {
        map.remove(key);
    }
    if let Err(error) = file.save() {
        file.config_mut().icon_overrides = previous;
        s.push_toast(ToastLevel::Error, error.to_string());
    }
}

impl FolderStyle {
    pub(crate) fn decorate(self, art: El, size: f32, p: &Palette) -> El {
        let Some(icon) = self.badge else { return art };
        let d = if size < 32.0 {
            size * 0.62
        } else {
            (size * 0.34).clamp(15., 34.)
        };
        el().size(size, size).child(art).child(
            row()
                .pin(None, None, Some(0.), Some(0.))
                .size(d, d)
                .center()
                .radius(d / 2.)
                .fill(p.surface.ink())
                .border(1., p.border.ink())
                .child(glyph(icon, d * 0.67, p.text_primary.ink()))
                .a11y_hidden(),
        )
    }
}

fn set_color(s: &mut AppState, color: Option<Color>) {
    let Some(key) = s
        .shell
        .overlays
        .properties
        .as_ref()
        .and_then(|v| v.paths.first())
        .and_then(|path| favorite_icon_key(path))
    else {
        return;
    };
    let hex = color.map(|c| c.to_hex_rgb());
    save(s, &format!("color:{key}"), hex.as_deref());
    if let Some(v) = s.shell.overlays.properties.as_mut() {
        v.folder_hex = rune::TextEdit::new(hex.unwrap_or_default());
    }
}

pub(crate) fn controls(
    s: &AppState,
    key: &str,
    a: Appearance,
    custom: bool,
    edit: &rune::TextEdit,
) -> El {
    let p = a.palette();
    let get = |field: &str| {
        s.config
            .as_ref()
            .and_then(|f| f.config().icon_overrides.get(&format!("{field}:{key}")))
    };
    let color = get("color").and_then(Color::parse_hex);
    let mut group = rune::col().w_full().gap(10.).py(10.);
    if !custom {
        group = group.child(super::super::preferences::color_wheel_card_opt(
            "properties/color",
            t("dialog.properties.folder_color"),
            color,
            p.accent,
            edit,
            "#RRGGBB",
            false,
            &p,
            |s, c| set_color(s, Some(c)),
            |s| set_color(s, None),
            |s| Some(&mut s.shell.overlays.properties.as_mut()?.folder_hex),
            |s, _| {
                let Some(v) = s.shell.overlays.properties.as_ref() else {
                    return;
                };
                let raw = v.folder_hex.text.trim();
                if raw.is_empty() {
                    set_color(s, None)
                } else if let Some(c) = Color::parse_hex(raw) {
                    set_color(s, Some(c))
                }
            },
        ));
    }
    group = group.child(
        txt(
            t("dialog.properties.folder_badge"),
            TYPE_BODY,
            p.text_primary.ink(),
        )
        .px(14.),
    );
    let current = get("badge");
    let accent = color.unwrap_or(p.accent);
    for chunk in (0..=SECTION_ICONS.len()).collect::<Vec<_>>().chunks(8) {
        let mut line = row().w_full().px(14.).gap(6.);
        for &idx in chunk {
            let item = idx.checked_sub(1).map(|i| &SECTION_ICONS[i]);
            let value = item.map(|x| x.id);
            let name = t(item.map_or("sidebar.color_default", |x| x.label_key));
            let selected = current == value;
            let target = format!("badge:{key}");
            let button = row()
                .grow(1.)
                .min_w(0.)
                .h(32.)
                .center()
                .radius(7.)
                .key(format!("properties/badge/{}", value.unwrap_or("default")))
                .role("button")
                .focusable(true)
                .checked(selected)
                .focus_ring(2., 1., p.focus_ring.ink())
                .label(name.clone())
                .help(name)
                .cursor(rune::Cursor::Pointer)
                .fill(p.surface_hover.ink())
                .hover_fill(p.surface_active.ink())
                .child(glyph(
                    item.map_or(&icons::CLOSE, |x| x.icon),
                    16.,
                    accent.ink(),
                ))
                .on_press(move |s: &mut AppState| save(s, &target, value));
            line = line.child(if selected {
                button
                    .fill(accent.ink().alpha(0.13))
                    .border(1., accent.ink())
            } else {
                button
            });
        }
        for _ in chunk.len()..8 {
            line = line.child(el().grow(1.).w(16.));
        }
        group = group.child(line);
    }
    group
}

#[cfg(test)]
mod tests {
    use super::*;
    use cajonera_core::config::ConfigFile;

    #[test]
    fn folder_style_round_trip_and_independent_resets() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let config = root.join("config.toml");
        let path = root.join("photos");
        let key = favorite_icon_key(&path).unwrap();
        let color = format!("color:{key}");
        let badge = format!("badge:{key}");
        let mut state = AppState {
            config: Some(ConfigFile::load(config.clone())),
            ..Default::default()
        };
        save(&mut state, &key, Some("image.png"));
        save(&mut state, &color, Some("#14B8A6"));
        save(&mut state, &badge, Some("heart"));
        state.config = Some(ConfigFile::load(config.clone()));
        let current = style(&state, &path);
        assert_eq!(current.color, Some(Color::from_hex("#14B8A6")));
        assert_eq!(current.badge.unwrap().name, icons::HEART.name);
        assert!(style(&state, root).badge.is_none());
        save(&mut state, &color, None);
        assert!(style(&state, &path).color.is_none());
        assert!(style(&state, &path).badge.is_some());
        save(&mut state, &badge, None);
        assert!(style(&state, &path).badge.is_none());
        assert_eq!(
            state.config.unwrap().config().icon_overrides.get(&key),
            Some("image.png")
        );
    }
}
