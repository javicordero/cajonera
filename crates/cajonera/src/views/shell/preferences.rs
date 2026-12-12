//! Draft changes stay local until the atomic configuration write succeeds.
use super::layout::text_button;
use super::*;
use cajonera_core::config::{Config, Language, Theme};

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

fn save(s: &mut AppState, _: &mut Tx) {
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
            s.shell.localize_places();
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

pub(super) fn view(panel: &Panel, a: theme::Appearance) -> El {
    let p = a.palette();
    let title = t(if matches!(panel, Panel::Shortcuts) {
        "app.shortcuts"
    } else {
        "app.settings"
    });
    let mut body = col()
        .key("preferences")
        .w(456.0)
        .padding(20.0)
        .gap(10.0)
        .radius(theme::RADIUS_XL)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("dialog")
        .label(title.clone())
        .modal(true, |s: &mut AppState| s.shell.overlays.preferences = None)
        .child(txt(title, TYPE_HEADING, p.text_primary.ink()));
    let mut buttons = row().justify_end().gap(8.0);
    let cancel = matches!(panel, Panel::Settings(_));
    buttons = buttons.child(
        text_button(
            t(if cancel {
                "common.cancel"
            } else {
                "common.close"
            }),
            a,
            false,
            |s, tx| {
                s.shell.overlays.preferences = None;
                super::keys::focus_file_view(s, tx);
            },
        )
        .key("preferences/close")
        .autofocus(),
    );
    match panel {
        Panel::Shortcuts => {
            for (key, chord) in [
                ("app.settings", "Ctrl+,"),
                ("panes.split", "F3"),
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
                body = body.child(
                    row()
                        .center_y()
                        .h(21.0)
                        .child(txt(t(key), TYPE_BODY, p.text_primary.ink()).grow(1.0))
                        .child(mono(chord, TYPE_MONO, p.text_secondary.ink())),
                );
            }
        }
        Panel::Saving(_) => {
            body = body.child(txt(t("common.loading"), TYPE_BODY, p.text_primary.ink()))
        }
        Panel::Settings(c) => {
            let option = |key: &'static str, value: String, change: fn(&mut Config)| {
                row()
                    .w_full()
                    .h(34.0)
                    .center_y()
                    .gap(6.0)
                    .child(
                        txt(t(key), TYPE_BODY, p.text_primary.ink())
                            .grow(1.0)
                            .truncate(),
                    )
                    .child(
                        text_button(value, a, false, move |s, _| {
                            if let Some(Panel::Settings(c)) = &mut s.shell.overlays.preferences {
                                change(c);
                            }
                        })
                        .key(key),
                    )
            };
            let check = |v: bool| {
                if v {
                    "✓".to_owned()
                } else {
                    "—".to_owned()
                }
            };
            let mut themes = row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(txt(t("settings.theme"), TYPE_BODY, p.text_primary.ink()).grow(1.0));
            for mode in [Theme::Dark, Theme::Light, Theme::System] {
                let key = format!("settings.theme.{}", mode.name());
                let selected = c.appearance.theme == mode;
                themes = themes.child(
                    text_button(t(&key), a, selected, move |s, _| {
                        if let Some(Panel::Settings(c)) = &mut s.shell.overlays.preferences {
                            c.appearance.theme = mode;
                        }
                    })
                    .key(key)
                    .a11y_selected(selected),
                );
            }
            body = body
                .child(themes)
                .child(option(
                    "settings.language",
                    t(&format!("settings.language.{}", c.general.language.name())),
                    |c| {
                        c.general.language = match c.general.language {
                            Language::En => Language::Es,
                            Language::Es => Language::En,
                        }
                    },
                ))
                .child(option(
                    "settings.icon_size",
                    format!("{} px", c.appearance.icon_size),
                    |c| {
                        c.appearance.icon_size = [24, 32, 48, 64, 96, 128, 192, 256]
                            .into_iter()
                            .find(|&v| v > c.appearance.icon_size)
                            .unwrap_or(16)
                    },
                ))
                .child(option(
                    "settings.show_hidden",
                    check(c.appearance.show_hidden),
                    |c| c.appearance.show_hidden = !c.appearance.show_hidden,
                ))
                .child(option(
                    "settings.search_recursive",
                    check(c.search.recursive_default),
                    |c| c.search.recursive_default = !c.search.recursive_default,
                ));
            buttons = buttons.child(
                text_button(t("common.ok"), a, true, save)
                    .key("preferences/save")
                    .default_button(),
            );
        }
    }
    el().key("overlay/preferences")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG))
        .child(body.child(buttons))
}
