//! Draft changes stay local until the atomic configuration write succeeds.

use super::*;
use cajonera_core::config::{Config, ICON_SIZE_MAX, ICON_SIZE_MIN, Language, Theme};

#[derive(Clone, Debug)]
pub enum Panel {
    Settings(Box<Config>),
    Shortcuts,
    Saving(Theme),
}

impl Panel {
    pub fn preview_theme(&self) -> Option<theme::ThemeMode> {
        match self {
            Self::Settings(c) => Some(c.appearance.theme.into()),
            Self::Saving(t) => Some((*t).into()),
            Self::Shortcuts => None,
        }
    }
}

/// Sizes the icon-size option steps through (config range 16..=256).
const ICON_SIZE_PRESETS: [u16; 9] = [16, 24, 32, 48, 64, 96, 128, 192, 256];

fn icon_size_up(current: u16) -> u16 {
    ICON_SIZE_PRESETS
        .iter()
        .copied()
        .find(|&v| v > current)
        .unwrap_or(ICON_SIZE_MAX)
}

fn icon_size_down(current: u16) -> u16 {
    ICON_SIZE_PRESETS
        .iter()
        .rev()
        .copied()
        .find(|&v| v < current)
        .unwrap_or(ICON_SIZE_MIN)
}

pub fn open(s: &mut AppState, settings: bool) {
    let panel = if !settings {
        Panel::Shortcuts
    } else if s.saving.is_some() {
        return;
    } else {
        let mut config = s
            .config
            .as_ref()
            .map(|f| f.config().clone())
            .unwrap_or_default();
        config.general.language = match i18n::current() {
            i18n::Locale::Es => Language::Es,
            i18n::Locale::En => Language::En,
        };
        Panel::Settings(Box::new(config))
    };
    s.shell.overlays.preferences = Some(panel);
}

fn save(s: &mut AppState, tx: &mut Tx) {
    let Some(Panel::Settings(draft)) = &s.shell.overlays.preferences else {
        return;
    };
    let Some(mut file) = s.config.clone() else {
        s.push_toast(t("settings.unavailable"));
        return;
    };
    let theme = draft.appearance.theme;
    file.set((**draft).clone());
    match rune::task::spawn_reply("save-settings", s.wake.clone(), move || {
        file.save().map_err(|e| e.to_string())?;
        Ok(file)
    }) {
        Ok(job) => {
            s.saving = Some(job);
            if s.shell.overlays.window.visible {
                tx.close_window()
            }
            s.shell.overlays.preferences = Some(Panel::Saving(theme));
        }
        Err(error) => s.push_toast(error.to_string()),
    }
}

pub fn settle(s: &mut AppState) -> bool {
    let Some(result) = s.saving.as_mut().and_then(|job| job.take()) else {
        return false;
    };
    s.saving = None;
    if matches!(s.shell.overlays.preferences, Some(Panel::Saving(_))) {
        s.shell.overlays.preferences = None;
    }
    match result.unwrap_or_else(|e| Err(e.to_string())) {
        Err(error) => s.push_toast(error),
        Ok(file) => {
            let config = file.config();
            i18n::init(Some(config.general.language.name()));
            s.set_icon_size(config.appearance.icon_size);
            s.recursive_search = config.search.recursive_default;
            let hidden = config.appearance.show_hidden;
            s.config = Some(file);
            crate::poll::apply_theme(s);
            let appearance = s.appearance();
            for files in s.files.values_mut() {
                files.set_appearance(appearance);
            }
            s.shell.localize_sidebar();
            if hidden != s.show_hidden {
                s.set_show_hidden(hidden);
            } else {
                s.sync_shell();
            }
            s.push_toast(t("settings.saved"));
        }
    }
    true
}

fn pick_language(s: &mut AppState, es: bool) {
    if let Some(Panel::Settings(d)) = &mut s.shell.overlays.preferences {
        d.general.language = if es { Language::Es } else { Language::En };
    }
}

fn pick_theme(s: &mut AppState, dark: Option<bool>) {
    if let Some(Panel::Settings(d)) = &mut s.shell.overlays.preferences {
        d.appearance.theme = match dark {
            None => Theme::System,
            Some(true) => Theme::Dark,
            Some(false) => Theme::Light,
        };
    }
}

fn dark_of(theme: Theme) -> Option<bool> {
    match theme {
        Theme::System => None,
        Theme::Dark => Some(true),
        Theme::Light => Some(false),
    }
}

pub fn launch(s: &mut AppState, tx: &mut Tx, settings: bool) {
    if s.shell.overlays.window.visible {
        tx.focus_window("settings");
        return;
    }
    open(s, settings);
    if s.shell.overlays.preferences.is_none() {
        return;
    }
    rune_settings::Window::open(
        s,
        tx,
        &t(if settings {
            "app.settings"
        } else {
            "app.shortcuts"
        }),
        |s| &mut s.shell.overlays.window,
        |s, _| {
            s.shell.overlays.window = Default::default();
            if s.saving.is_none() {
                s.shell.overlays.preferences = None;
            }
        },
        |s, _| view(s, s.appearance()),
    );
}

pub(super) fn view(s: &AppState, a: theme::Appearance) -> El {
    let p = a.palette();
    let look = rune_settings::Look {
        family: rune::Family::Sans,
        background: p.surface.ink(),
        surface: p.surface_overlay.ink(),
        text: p.text_primary.ink(),
        muted: p.text_secondary.ink(),
        accent: p.accent.ink(),
        border: p.border.ink(),
    };
    let mut form =
        rune_settings::Form::new(look, s.shell.overlays.window.choice, |s: &mut AppState| {
            &mut s.shell.overlays.window.choice
        });
    let Some(panel) = &s.shell.overlays.preferences else {
        return el();
    };
    let title = t("app.settings");
    let section = if matches!(panel, Panel::Shortcuts) {
        t("app.shortcuts")
    } else {
        "General".to_string()
    };
    let close = |s: &mut AppState, tx: &mut Tx| {
        s.shell.overlays.preferences = None;
        if s.shell.overlays.window.visible {
            tx.close_window()
        } else {
            super::keys::focus_file_view(s, tx)
        }
    };
    let mut body = look.group(&section).key("preferences").py(4.);
    match panel {
        Panel::Shortcuts => {
            for (key, chord) in [
                ("app.settings", "Ctrl+,"),
                ("panes.split", "F3"),
                ("panes.focus_pane", "Alt+1..4"),
                ("layouts.split_right", "Alt+Shift+→"),
                ("layouts.split_down", "Alt+Shift+↓"),
                ("layouts.close_pane", "Alt+Shift+W"),
                ("layouts.preset.single", "Alt+Shift+U"),
                ("layouts.preset.dual_vertical", "Alt+Shift+V"),
                ("layouts.preset.dual_horizontal", "Alt+Shift+H"),
                ("layouts.preset.three", "Alt+Shift+T"),
                ("layouts.preset.quad", "Alt+Shift+C"),
                ("preview.title", "F11"),
                ("nav.reload", "F5"),
                ("ops.open_terminal", "F4"),
                ("ops.new_folder", "Ctrl+Shift+N"),
                ("ops.new_file", "Ctrl+Alt+N"),
                ("ops.rename", "F2"),
                ("ops.duplicate", "Ctrl+D"),
                ("ops.copy_path", "Ctrl+Shift+C"),
                ("ops.trash", "Del"),
                ("ops.delete", "Shift+Del"),
                ("view.show_hidden", "Ctrl+H"),
            ] {
                body = body.child(rune_settings::shortcut(
                    txt(t(key), TYPE_BODY, look.text),
                    mono(chord, TYPE_MONO, look.muted),
                ));
            }
        }
        Panel::Saving(_) => {
            body = body.child(txt(t("common.loading"), TYPE_BODY, p.text_primary.ink()))
        }
        Panel::Settings(c) => {
            let es = matches!(c.general.language, Language::Es);
            body = form.application(es, dark_of(c.appearance.theme), pick_language, pick_theme);
            let title = t("settings.folder_sizes");
            let sizes = form.select(
                "settings-folder-sizes",
                &title,
                &[&t("sizes.off"), &t("sizes.manual"), &t("sizes.smart")],
                c.appearance.folder_sizes as usize,
                |s, i| {
                    if let Some(Panel::Settings(d)) = &mut s.shell.overlays.preferences {
                        d.appearance.folder_sizes = cajonera_core::config::FolderSizes::ALL[i];
                    }
                },
            );
            let option = |key: &'static str, value: bool, change: fn(&mut Config)| {
                let title = t(key);
                look.row(
                    &title,
                    rune_settings::toggle(&title, value, look)
                        .key(key)
                        .on_press(move |s: &mut AppState| {
                            if let Some(Panel::Settings(d)) = &mut s.shell.overlays.preferences {
                                change(d)
                            }
                        }),
                )
            };
            let icon_size = c.appearance.icon_size;
            let mut decrease = look
                .step("−")
                .on_press(|s: &mut AppState| {
                    if let Some(Panel::Settings(c)) = &mut s.shell.overlays.preferences {
                        c.appearance.icon_size = icon_size_down(c.appearance.icon_size);
                    }
                })
                .key("settings.icon_size.decrease");
            if icon_size <= ICON_SIZE_MIN {
                decrease = decrease
                    .disabled(true)
                    .focusable(false)
                    .opacity(theme::OPACITY_MUTED);
            }
            let mut increase = look
                .step("+")
                .on_press(|s: &mut AppState| {
                    if let Some(Panel::Settings(c)) = &mut s.shell.overlays.preferences {
                        c.appearance.icon_size = icon_size_up(c.appearance.icon_size);
                    }
                })
                .key("settings.icon_size.increase");
            if icon_size >= ICON_SIZE_MAX {
                increase = increase
                    .disabled(true)
                    .focusable(false)
                    .opacity(theme::OPACITY_MUTED);
            }
            let icon_size_row = rune_settings::field()
                .child(
                    txt(t("settings.icon_size"), TYPE_BODY, p.text_primary.ink())
                        .grow(1.0)
                        .truncate(),
                )
                .child(decrease)
                .child(mono(format!("{icon_size} px"), TYPE_MONO, look.text))
                .child(increase);
            body = body
                .child(rune_settings::divider(look.border))
                .child(icon_size_row)
                .child(rune_settings::divider(look.border))
                .child(look.row(&title, sizes))
                .child(rune_settings::divider(look.border))
                .child(option(
                    "settings.show_hidden",
                    c.appearance.show_hidden,
                    |c| c.appearance.show_hidden = !c.appearance.show_hidden,
                ))
                .child(rune_settings::divider(look.border))
                .child(option(
                    "settings.search_recursive",
                    c.search.recursive_default,
                    |c| c.search.recursive_default = !c.search.recursive_default,
                ));
        }
    }
    let content = col()
        .min_h(0.)
        .grow(1.)
        .scroll(rune::ScrollSpec::default())
        .w_full()
        .gap(14.)
        .child(body);
    let es = matches!(i18n::current(), i18n::Locale::Es);
    let content = if matches!(panel, Panel::Settings(_)) {
        look.confirm(
            content,
            es,
            "preferences/close",
            "preferences/save",
            close,
            save,
        )
    } else {
        look.frame(
            content,
            look.bar("").child(
                look.button(&t("common.close"), true)
                    .key("preferences/close")
                    .on_press(close),
            ),
        )
    };
    let footer = rune_settings::version(
        matches!(i18n::current(), i18n::Locale::Es),
        env!("CARGO_PKG_VERSION"),
        look.muted,
    );
    form.finish(
        look.single(
            &title,
            if matches!(panel, Panel::Shortcuts) {
                rune_settings::Section::Shortcuts
            } else {
                rune_settings::Section::General
            },
            &section,
            footer,
            content,
        )
        .on_escape(close),
    )
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_size_steppers_walk_the_presets() {
        assert_eq!(icon_size_up(16), 24);
        assert_eq!(icon_size_up(32), 48);
        assert_eq!(icon_size_up(128), 192);
        assert_eq!(icon_size_down(48), 32);
        assert_eq!(icon_size_down(24), 16);
    }

    #[test]
    fn icon_size_steppers_saturate_at_the_config_ends() {
        assert_eq!(icon_size_up(256), 256);
        assert_eq!(icon_size_up(999), 256);
        assert_eq!(icon_size_down(16), 16);
        assert_eq!(icon_size_down(0), 16);
    }

    #[test]
    fn icon_size_steppers_snap_non_preset_values_to_the_nearest_preset() {
        assert_eq!(icon_size_up(40), 48);
        assert_eq!(icon_size_down(40), 32);
        assert_eq!(icon_size_up(20), 24);
        assert_eq!(icon_size_down(20), 16);
        assert_eq!(icon_size_up(250), 256);
        assert_eq!(icon_size_down(250), 192);
    }
}
