//! Settings and Shortcuts window with separated sidebar tabs and interactive HSV color wheels.
//!
//! Draft changes stay local until the atomic configuration write succeeds.

use std::sync::OnceLock;

use super::folder_picker::Wanted;
use super::*;
use crate::windows::Ask;
use cajonera_core::config::{
    Appearance as AppearanceConfig, BackgroundDoubleClick, ClickArea, ClickMode, Config,
    DefaultView, Language, NewTab, OPACITY_MAX, OPACITY_MIN, SessionRestore, SortDirection,
    SortKey, Theme,
};
use cajonera_core::desktop::show_in_folder::{self, ShowInFolder};
use cajonera_core::desktop::win_e::{self, WinE};
use rune::{Phase, Pixels, SurfaceFit};

/// State and background task for the system association controls.
#[derive(Default)]
pub struct DefaultFileManagerUi {
    current: Option<bool>,
    /// Who answers "Show in folder" for other programs; `None` where nobody has to.
    show: Option<ShowInFolder>,
    /// What `Win+E` opens; `None` outside Windows.
    win_e: Option<WinE>,
    confirming: bool,
    message: Option<(bool, String)>,
    job: Option<rune::task::Reply<DefaultFmReply>>,
}

/// What was asked and what the system answers now.
type DefaultFmReply = (DefaultFmAction, Result<DefaultFmStatus, String>);

struct DefaultFmStatus {
    current: bool,
    show: Option<ShowInFolder>,
    win_e: Option<WinE>,
    /// Why "Show in folder" or `Win+E` could not change, with the message that says so.
    failed: Option<(&'static str, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DefaultFmAction {
    Query,
    Set,
    Restore,
    ShowInFolder(bool),
    WinE(bool),
}

fn start_default_fm(s: &mut AppState, action: DefaultFmAction) {
    if s.default_file_manager.job.is_some() {
        return;
    }
    s.default_file_manager.confirming = false;
    s.default_file_manager.message = None;
    let worker = move || {
        use cajonera_core::desktop::default_file_manager as fm;
        let result = (|| {
            // The folder association and the others are independent: one can fail alone.
            let mut failed = "integration.show_in_folder_failed";
            let other = match action {
                DefaultFmAction::Query => Ok(()),
                DefaultFmAction::Set => {
                    fm::set_default()?;
                    show_in_folder::enable()
                }
                DefaultFmAction::Restore => {
                    let show = show_in_folder::disable();
                    fm::restore()?;
                    show
                }
                DefaultFmAction::ShowInFolder(true) => show_in_folder::enable(),
                DefaultFmAction::ShowInFolder(false) => show_in_folder::disable(),
                DefaultFmAction::WinE(on) => {
                    failed = "integration.win_e_failed";
                    if on {
                        win_e::enable()
                    } else {
                        win_e::disable()
                    }
                }
            };
            let current = fm::is_default()?;
            if (action == DefaultFmAction::Set && !current)
                || (action == DefaultFmAction::Restore && current)
            {
                return Err(std::io::Error::other(
                    "the system association did not change",
                ));
            }
            Ok(DefaultFmStatus {
                current,
                show: show_in_folder::status(),
                win_e: win_e::status(),
                failed: other.err().map(|error| (failed, error.to_string())),
            })
        })()
        .map_err(|e: std::io::Error| e.to_string());
        (action, result)
    };
    match rune::task::spawn_reply("default-file-manager", s.wake.clone(), worker) {
        Ok(job) => s.default_file_manager.job = Some(job),
        Err(error) => s.default_file_manager.message = Some((false, error.to_string())),
    }
}

pub fn settle_default_file_manager(s: &mut AppState) -> bool {
    let Some(result) = s
        .default_file_manager
        .job
        .as_mut()
        .and_then(|job| job.take())
    else {
        return false;
    };
    s.default_file_manager.job = None;
    match result {
        Ok((action, Ok(status))) => {
            s.default_file_manager.current = Some(status.current);
            s.default_file_manager.show = status.show;
            s.default_file_manager.win_e = status.win_e;
            // Setting it is already reflected by the active status line.
            if let Some((key, error)) = status.failed {
                s.default_file_manager.message = Some((false, t_args(key, &[("error", error)])));
            } else if action == DefaultFmAction::Restore {
                s.default_file_manager.message = Some((true, t("integration.default_fm_restored")));
            }
        }
        Ok((action, Err(error))) => {
            s.default_file_manager.current = None;
            let key = if action == DefaultFmAction::Restore {
                "integration.default_fm_restore_failed"
            } else {
                "integration.default_fm_failed"
            };
            s.default_file_manager.message = Some((false, t_args(key, &[("error", error)])));
        }
        Err(error) => {
            s.default_file_manager.current = None;
            s.default_file_manager.message = Some((false, error.to_string()));
        }
    }
    true
}

/// State and background task for the optional Linux `termfilechooser` portal integration.
#[derive(Default)]
pub struct TermFileChooserUi {
    available: bool,
    current: Option<bool>,
    confirming: bool,
    message: Option<(bool, String)>,
    job: Option<rune::task::Reply<TermFileChooserReply>>,
}

/// What was asked, and whether the portal is installed and Cajonera is its chooser.
type TermFileChooserReply = (TermFileChooserAction, Result<(bool, bool), String>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum TermFileChooserAction {
    Query,
    Enable,
    Restore,
}

fn start_termfilechooser(s: &mut AppState, action: TermFileChooserAction) {
    if s.termfilechooser.job.is_some() {
        return;
    }
    s.termfilechooser.confirming = false;
    s.termfilechooser.message = None;
    let worker = move || {
        use cajonera_core::desktop::termfilechooser as tfc;
        let result = (|| {
            let available = tfc::available();
            if !available {
                return Ok((false, false));
            }
            match action {
                TermFileChooserAction::Query => {}
                TermFileChooserAction::Enable => tfc::enable()?,
                TermFileChooserAction::Restore => tfc::restore()?,
            }
            let current = tfc::is_enabled()?;
            Ok((true, current))
        })()
        .map_err(|e: std::io::Error| e.to_string());
        (action, result)
    };
    match rune::task::spawn_reply("termfilechooser", s.wake.clone(), worker) {
        Ok(job) => s.termfilechooser.job = Some(job),
        Err(error) => s.termfilechooser.message = Some((false, error.to_string())),
    }
}

pub fn settle_termfilechooser(s: &mut AppState) -> bool {
    let Some(result) = s.termfilechooser.job.as_mut().and_then(|job| job.take()) else {
        return false;
    };
    s.termfilechooser.job = None;
    match result {
        Ok((action, Ok((available, current)))) => {
            s.termfilechooser.available = available;
            s.termfilechooser.current = Some(current);
            if action == TermFileChooserAction::Restore {
                s.termfilechooser.message = Some((true, t("integration.portal_picker_restored")));
            }
        }
        Ok((action, Err(error))) => {
            s.termfilechooser.current = None;
            let key = if action == TermFileChooserAction::Restore {
                "integration.portal_picker_restore_failed"
            } else {
                "integration.portal_picker_failed"
            };
            s.termfilechooser.message = Some((false, t_args(key, &[("error", error)])));
        }
        Err(error) => {
            s.termfilechooser.current = None;
            s.termfilechooser.message = Some((false, error.to_string()));
        }
    }
    true
}

fn default_fm_group(
    look: rune_settings::Look,
    state: &DefaultFileManagerUi,
    tfc: &TermFileChooserUi,
) -> El {
    let mut group = look
        .group(&t("settings.system_integration"))
        .key("preferences/system-integration")
        .py(4.);
    let status = match (state.job.is_some(), state.current) {
        (true, _) => t("common.loading"),
        (false, Some(true)) => t("settings.default_fm_active"),
        (false, Some(false)) => t("settings.default_fm_inactive"),
        _ => t("settings.default_fm_unknown"),
    };
    let line = |key: &'static str, child: El| {
        rune_settings::field()
            .key(key)
            .py(4.)
            .child(child.min_w(0.).grow(1.))
    };
    let actions = |key: &'static str, child: El| {
        rune_settings::field()
            .key(key)
            .py(4.)
            .justify_end()
            .child(child)
    };
    let mut status_row = line(
        "default-fm/status-row",
        txt(status, TYPE_BODY, look.text)
            .key("default-fm/status")
            .wrap(),
    );
    if state.job.is_none()
        && !state.confirming
        && let Some(current) = state.current
    {
        status_row = status_row.child(
            look.small(
                &t(if current {
                    "settings.default_fm_restore"
                } else {
                    "settings.default_file_manager"
                }),
                rune_settings::Tone::Soft,
            )
            .key("default-fm/action")
            .on_press(|s: &mut AppState| s.default_file_manager.confirming = true),
        );
    }
    group = group.child(status_row);
    if let Some((_, message)) = &state.message {
        group = group.child(line(
            "default-fm/message-row",
            txt(message.clone(), TYPE_SMALL, look.muted)
                .key("default-fm/message")
                .wrap(),
        ));
    }
    #[cfg(target_os = "linux")]
    if std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|v| v.to_ascii_lowercase().contains("kde")) {
        group = group.child(line(
            "default-fm/kde-row",
            txt(t("settings.default_fm_kde"), TYPE_SMALL, look.muted)
                .key("default-fm/kde")
                .wrap(),
        ));
    }
    if state.job.is_none() {
        if let Some(current) = state.current {
            if state.confirming {
                let question = if current {
                    "settings.default_fm_restore_confirm"
                } else {
                    "settings.default_file_manager_confirm"
                };
                group = group.child(line(
                    "default-fm/confirm-row",
                    txt(t(question), TYPE_BODY, look.text)
                        .key("default-fm/confirm")
                        .wrap(),
                ));
                if !current && state.show.is_some() {
                    group = group.child(line(
                        "default-fm/confirm-show-row",
                        txt(t("settings.show_in_folder_confirm"), TYPE_BODY, look.text)
                            .key("default-fm/confirm-show")
                            .wrap(),
                    ));
                }
                group = group.child(actions(
                    "default-fm/confirm-actions",
                    row()
                        .gap(8.0)
                        .child(
                            look.small(&t("common.cancel"), rune_settings::Tone::Quiet)
                                .key("default-fm/cancel")
                                .on_press(|s: &mut AppState| {
                                    s.default_file_manager.confirming = false
                                }),
                        )
                        .child(
                            look.small(&t("common.ok"), rune_settings::Tone::Soft)
                                .key("default-fm/accept")
                                .on_press(move |s: &mut AppState| {
                                    start_default_fm(
                                        s,
                                        if current {
                                            DefaultFmAction::Restore
                                        } else {
                                            DefaultFmAction::Set
                                        },
                                    )
                                }),
                        ),
                ));
            }
        } else {
            group = group.child(actions(
                "default-fm/retry-row",
                look.small(&t("settings.default_fm_retry"), rune_settings::Tone::Soft)
                    .key("default-fm/retry")
                    .on_press(|s: &mut AppState| start_default_fm(s, DefaultFmAction::Query)),
            ));
        }
    }
    // Also after choosing another default elsewhere, which leaves Cajonera answering.
    if let Some(show) = state.show
        && state.job.is_none()
        && !state.confirming
        && (state.current == Some(true) || show != ShowInFolder::Off)
    {
        let on = show != ShowInFolder::Off;
        let label = t("settings.show_in_folder_enable");
        group = group.child(rune_settings::divider(look.border)).child(
            line(
                "show-in-folder/row",
                txt(label.clone(), TYPE_BODY, look.text).wrap(),
            )
            .child(
                rune_settings::toggle(&label, on, look)
                    .key("show-in-folder/action")
                    .on_press(move |s: &mut AppState| {
                        start_default_fm(s, DefaultFmAction::ShowInFolder(!on))
                    }),
            ),
        );
        if show == ShowInFolder::Waiting {
            group = group.child(line(
                "show-in-folder/waiting-row",
                txt(t("settings.show_in_folder_waiting"), TYPE_SMALL, look.muted)
                    .key("show-in-folder/waiting")
                    .wrap(),
            ));
        }
    }
    if let Some(WinE { on, background }) = state.win_e
        && state.job.is_none()
        && !state.confirming
    {
        group = group.child(rune_settings::divider(look.border)).child(line(
            "win-e/status-row",
            txt(
                t(if on {
                    "settings.win_e_active"
                } else {
                    "settings.win_e_inactive"
                }),
                TYPE_BODY,
                look.text,
            )
            .key("win-e/status")
            .wrap(),
        ));
        if background {
            group = group.child(line(
                "win-e/background-row",
                txt(t("settings.win_e_background"), TYPE_SMALL, look.muted)
                    .key("win-e/background")
                    .wrap(),
            ));
        }
        group = group.child(actions(
            "win-e/action-row",
            look.button(
                &t(if on {
                    "settings.win_e_disable"
                } else {
                    "settings.win_e_enable"
                }),
                false,
            )
            .key("win-e/action")
            .on_press(move |s: &mut AppState| start_default_fm(s, DefaultFmAction::WinE(!on))),
        ));
    }
    if tfc.available {
        group = group.child(rune_settings::divider(look.border));
        let tfc_status = match (tfc.job.is_some(), tfc.current) {
            (true, _) => t("common.loading"),
            (false, Some(true)) => t("settings.portal_picker_active"),
            (false, Some(false)) => t("settings.portal_picker_inactive"),
            _ => t("settings.portal_picker_unknown"),
        };
        group = group.child(line(
            "portal-picker/status-row",
            txt(tfc_status, TYPE_BODY, look.text)
                .key("portal-picker/status")
                .wrap(),
        ));
        if let Some((_, message)) = &tfc.message {
            group = group.child(line(
                "portal-picker/message-row",
                txt(message.clone(), TYPE_SMALL, look.muted)
                    .key("portal-picker/message")
                    .wrap(),
            ));
        }
        if tfc.job.is_none() {
            if let Some(current) = tfc.current {
                let label = t(if current {
                    "settings.portal_picker_restore"
                } else {
                    "settings.portal_picker_enable"
                });
                if tfc.confirming {
                    let question = if current {
                        "settings.portal_picker_restore_confirm"
                    } else {
                        "settings.portal_picker_enable_confirm"
                    };
                    group = group.child(line(
                        "portal-picker/confirm-row",
                        txt(t(question), TYPE_BODY, look.text)
                            .key("portal-picker/confirm")
                            .wrap(),
                    ));
                    group = group.child(actions(
                        "portal-picker/confirm-actions",
                        row()
                            .gap(8.0)
                            .child(
                                look.small(&t("common.cancel"), rune_settings::Tone::Quiet)
                                    .key("portal-picker/cancel")
                                    .on_press(|s: &mut AppState| {
                                        s.termfilechooser.confirming = false
                                    }),
                            )
                            .child(
                                look.small(&t("common.ok"), rune_settings::Tone::Soft)
                                    .key("portal-picker/accept")
                                    .on_press(move |s: &mut AppState| {
                                        start_termfilechooser(
                                            s,
                                            if current {
                                                TermFileChooserAction::Restore
                                            } else {
                                                TermFileChooserAction::Enable
                                            },
                                        )
                                    }),
                            ),
                    ));
                } else {
                    group = group.child(actions(
                        "portal-picker/action-row",
                        look.small(&label, rune_settings::Tone::Soft)
                            .key("portal-picker/action")
                            .on_press(|s: &mut AppState| s.termfilechooser.confirming = true),
                    ));
                }
            } else {
                group = group.child(actions(
                    "portal-picker/retry-row",
                    look.small(&t("settings.default_fm_retry"), rune_settings::Tone::Soft)
                        .key("portal-picker/retry")
                        .on_press(|s: &mut AppState| {
                            start_termfilechooser(s, TermFileChooserAction::Query)
                        }),
                ));
            }
        }
    }
    group
}

/// Active tab inside the Settings window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsTab {
    #[default]
    General,
    Colors,
    Files,
    Tags,
    Actions,
    Shortcuts,
    Updates,
    Security,
}

#[derive(Clone, Debug)]
pub enum Panel {
    Settings {
        config: Box<Config>,
        tab: SettingsTab,
    },
    Shortcuts,
    Saving(Box<Config>),
}

impl Panel {
    pub fn preview_theme(&self) -> Option<theme::ThemeMode> {
        match self {
            Self::Settings { config, .. } | Self::Saving(config) => {
                Some(config.appearance.theme.into())
            }
            Self::Shortcuts => None,
        }
    }

    pub fn preview_appearance(&self) -> Option<&AppearanceConfig> {
        match self {
            Self::Settings { config, .. } | Self::Saving(config) => Some(&config.appearance),
            Self::Shortcuts => None,
        }
    }
}

fn color_wheel_pixels() -> &'static Pixels {
    static WHEEL: OnceLock<Pixels> = OnceLock::new();
    WHEEL.get_or_init(|| {
        const SIZE: u32 = 240;
        let center = (SIZE as f32 - 1.0) * 0.5;
        let radius = SIZE as f32 * 0.5 - 2.0;
        let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
        for y in 0..SIZE {
            for x in 0..SIZE {
                let dx = x as f32 - center;
                let dy = y as f32 - center;
                let dist = (dx * dx + dy * dy).sqrt();
                let alpha = ((radius + 1.0 - dist).clamp(0.0, 1.5) / 1.5 * 255.0).round() as u8;
                if alpha == 0 {
                    continue;
                }
                let sat = (dist / radius).clamp(0.0, 1.0);
                let hue = dy.atan2(dx).to_degrees().rem_euclid(360.0);
                let lightness = 0.94 - sat * 0.40;
                let c = theme::hsl_to_rgb(hue, sat, lightness);
                let idx = ((y * SIZE + x) * 4) as usize;
                rgba[idx] = c.r;
                rgba[idx + 1] = c.g;
                rgba[idx + 2] = c.b;
                rgba[idx + 3] = alpha;
            }
        }
        Pixels::from_rgba(SIZE, SIZE, rgba)
    })
}

/// Converts a local point `(x, y)` inside a wheel of diameter `size` into a `theme::Color`.
fn color_from_wheel_point(x: f32, y: f32, size: f32, dark_tint: bool) -> theme::Color {
    let center = size * 0.5;
    let radius = (size * 0.5 - 2.0).max(1.0);
    let dx = x - center;
    let dy = y - center;
    let dist = (dx * dx + dy * dy).sqrt();
    let sat = (dist / radius).clamp(0.0, 1.0);
    let hue = dy.atan2(dx).to_degrees().rem_euclid(360.0);
    let lightness = if dark_tint {
        0.55 - sat * 0.22
    } else {
        0.92 - sat * 0.38
    };
    theme::hsl_to_rgb(hue, sat, lightness)
}

/// Converts a `theme::Color` back to `(x, y)` inside a wheel of diameter `size`.
fn wheel_point_for_color(color: theme::Color, size: f32) -> (f32, f32) {
    let (h, s, _l) = theme::rgb_to_hsl(color);
    let center = size * 0.5;
    let radius = (size * 0.5 - 4.0).max(1.0);
    let rad = h.to_radians();
    let r = s.clamp(0.0, 1.0) * radius;
    (center + rad.cos() * r, center + rad.sin() * r)
}

pub fn open(s: &mut AppState, settings: bool) {
    open_at(s, settings, SettingsTab::General);
}

pub(super) fn open_at(s: &mut AppState, settings: bool, initial_tab: SettingsTab) {
    s.folder_views.confirm_clear = false;
    s.tags.settings.reset_transient();
    s.custom_actions.settings.reset_transient();
    s.shortcuts_filter = rune::TextEdit::default();
    s.shortcuts_recording = None;
    s.shortcuts_conflict = None;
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
        config.general.language = Language::from_name(i18n::current().tag()).unwrap_or_default();
        let initial_accent = config
            .appearance
            .active_accent()
            .unwrap_or_default()
            .to_owned();
        let initial_tint = config
            .appearance
            .background_tint
            .clone()
            .unwrap_or_default();
        s.accent_hex_edit = rune::TextEdit::new(initial_accent);
        s.tint_hex_edit = rune::TextEdit::new(initial_tint);
        let terminal = config.navigation.terminal_command().unwrap_or_default();
        s.terminal_edit = rune::TextEdit::new(terminal.to_owned());
        s.secret_idle_edit = rune::TextEdit::new(config.secret.idle_timeout_minutes.to_string());
        s.secret_absolute_edit =
            rune::TextEdit::new(config.secret.absolute_timeout_minutes.to_string());
        s.secret_setup_password = super::network_connect::secure_text_edit();
        s.secret_setup_confirm = super::network_connect::secure_text_edit();
        s.secret_setup_status = None;
        s.secret_setup_running = false;
        // Reopening Settings always starts from the introduction; a
        // half-finished setup is never resumed (and never generated).
        s.secret_setup_stage = super::secret::SecretSetupStage::Intro;
        s.secret_setup_show_password = false;
        s.secret_setup_show_confirm = false;
        s.terminal_detect_job = None;
        Panel::Settings {
            config: Box::new(config),
            tab: initial_tab,
        }
    };
    s.shell.overlays.preferences = Some(panel);
    if settings {
        start_default_fm(s, DefaultFmAction::Query);
        start_termfilechooser(s, TermFileChooserAction::Query);
    }
}

fn save(s: &mut AppState, tx: &mut Tx) {
    let Some(Panel::Settings { config: draft, .. }) = &s.shell.overlays.preferences else {
        return;
    };
    let Some(mut file) = s.config.clone() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return;
    };
    let mut next = (**draft).clone();
    // Secret Folder timeout drafts live in transient edits (clamped by
    // the config parser on the next load; invalid input keeps the draft).
    if let Ok(minutes) = s.secret_idle_edit.text.trim().parse::<u32>() {
        next.secret.idle_timeout_minutes = minutes.clamp(1, 1440);
    }
    if let Ok(minutes) = s.secret_absolute_edit.text.trim().parse::<u32>() {
        next.secret.absolute_timeout_minutes = minutes.clamp(1, 10080);
    }
    // The page itself changes these, also while this window is open.
    let home = &file.config().home;
    next.home.blocks.clone_from(&home.blocks);
    next.home.hidden.clone_from(&home.hidden);
    next.home.pins.clone_from(&home.pins);
    file.set(next);
    match rune::task::spawn_reply("save-settings", s.wake.clone(), move || {
        file.save().map_err(|e| e.to_string())?;
        Ok(file)
    }) {
        Ok(job) => {
            s.saving = Some(job);
            if s.shell.overlays.window.visible {
                tx.close_window()
            }
            if let Some(Panel::Settings { config, .. }) = s.shell.overlays.preferences.take() {
                s.shell.overlays.preferences = Some(Panel::Saving(config));
            }
        }
        Err(error) => s.push_toast(ToastLevel::Error, error.to_string()),
    }
}

#[cfg(test)]
pub(super) fn save_for_tests(s: &mut AppState, tx: &mut Tx) {
    save(s, tx);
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
        Err(error) => s.push_toast(ToastLevel::Error, error),
        Ok(file) => {
            apply_saved_config(s, file);
            s.push_toast(ToastLevel::Success, t("settings.saved"));
        }
    }
    true
}

pub(crate) fn apply_saved_config(s: &mut AppState, file: cajonera_core::config::ConfigFile) {
    crate::views::sizing::commit_preview(s);
    let config = file.config();
    i18n::init(Some(config.general.language.name()));
    // Saving an unrelated setting must preserve the session's zoom and spacing.
    let previous = s.config.as_ref().map(|old| &old.config().appearance);
    let density_changed = previous.is_none_or(|a| {
        a.file_density != config.appearance.file_density || a.sizes != config.appearance.sizes
    });
    let zoom_changed = previous.is_none_or(|a| a.icon_size != config.appearance.icon_size);
    let folders_first_changed =
        previous.is_some_and(|a| a.folders_first != config.appearance.folders_first);
    let hidden_changed = previous.is_none_or(|a| a.show_hidden != config.appearance.show_hidden);
    let default_mode_changed = s
        .config
        .as_ref()
        .is_some_and(|old| old.config().views.default_mode != config.views.default_mode);
    if density_changed {
        crate::views::sizing::load(s, &config.appearance);
    }
    if zoom_changed {
        s.set_icon_size(config.appearance.icon_size);
    }
    if s.config
        .as_ref()
        .is_none_or(|old| old.config().search.recursive_default != config.search.recursive_default)
    {
        s.recursive_search = config.search.recursive_default;
    }
    s.verify_after_copy = config.operations.verify_after_copy;
    let hidden = config.appearance.show_hidden;
    let folders_first = config.appearance.folders_first;
    s.config = Some(file);
    if default_mode_changed {
        let view = s.default_view();
        s.apply_default_view(view);
    }
    s.sync_keymap();
    crate::poll::apply_theme(s);
    let appearance = s.appearance();
    for files in s.files.values_mut() {
        files.set_appearance(appearance);
    }
    s.shell.localize_sidebar();
    super::tags::rebuild_sections(s);
    if folders_first_changed
        && let Some(pane) = s.active_pane_id()
        && let Some(current) = s.pane(pane).map(|p| p.dir.sort)
    {
        s.request_sort(
            pane,
            cajonera_core::SortSpec {
                dirs_first: folders_first,
                ..current
            },
        );
    }
    if hidden_changed && hidden != s.show_hidden {
        s.set_show_hidden(hidden);
    } else {
        s.sync_shell();
    }
}

fn pick_language(s: &mut AppState, index: usize) {
    if let Some(Panel::Settings { config: d, .. }) = &mut s.shell.overlays.preferences
        && let Some(language) = i18n::SUPPORTED_LOCALES
            .get(index)
            .and_then(|locale| Language::from_name(locale.tag()))
    {
        d.general.language = language;
    }
}

fn pick_theme_choice(s: &mut AppState, index: usize) {
    if let Some(Panel::Settings { config: d, .. }) = &mut s.shell.overlays.preferences {
        d.appearance.theme = match index {
            0 => Theme::System,
            1 => Theme::Dark,
            2 => Theme::Light,
            4 => Theme::DarkLegacy,
            5 => Theme::LightRose,
            _ => Theme::DarkGray,
        };
        s.accent_hex_edit =
            rune::TextEdit::new(d.appearance.active_accent().unwrap_or_default().to_owned());
    }
}

fn theme_index(theme: Theme) -> usize {
    match theme {
        Theme::System => 0,
        Theme::Dark => 1,
        Theme::Light => 2,
        Theme::DarkGray => 3,
        Theme::DarkLegacy => 4,
        Theme::LightRose => 5,
    }
}

/// Choose what a new tab opens. "Another folder" asks for one; without an answer the
/// setting stays as it was.
fn pick_new_tab(s: &mut AppState, index: usize) {
    match NewTab::ALL.get(index).copied() {
        Some(NewTab::Folder) => {
            pick(s, Wanted::Folder, t("settings.new_tab"), |config, path| {
                config.home.new_tab = NewTab::Folder;
                config.home.new_tab_folder = Some(path);
            });
        }
        Some(choice) => edit_draft(s, |config| config.home.new_tab = choice),
        None => {}
    }
}

/// Choose what a launch opens, with the same rules.
fn pick_startup(s: &mut AppState, index: usize) {
    match SessionRestore::ALL.get(index).copied() {
        Some(SessionRestore::Folder) => {
            pick(s, Wanted::Folder, t("settings.startup"), |config, path| {
                config.general.session_restore = SessionRestore::Folder;
                config.general.startup_folder = Some(path);
            });
        }
        Some(choice) => edit_draft(s, |config| config.general.session_restore = choice),
        None => {}
    }
}

/// Show the names of the tags next to the files, or only their colors, and keep it. The tag
/// panel changes this too, so an open Settings window has to follow.
pub(super) fn toggle_tag_names(s: &mut AppState) {
    let Some(file) = s.config.as_mut() else {
        s.push_toast(ToastLevel::Error, t("settings.unavailable"));
        return;
    };
    let appearance = &mut file.config_mut().appearance;
    appearance.tag_names = !appearance.tag_names;
    let on = appearance.tag_names;
    s.save_config();
    edit_draft(s, |config| config.appearance.tag_names = on);
}

fn edit_draft(s: &mut AppState, edit: impl FnOnce(&mut Config)) {
    if let Some(Panel::Settings { config, .. }) = &mut s.shell.overlays.preferences {
        edit(config);
    }
}

/// Choose a folder or an image for a setting, in a window above Settings.
fn pick(s: &AppState, wanted: Wanted, title: String, set: fn(&mut Config, PathBuf)) {
    let ask = Ask {
        wanted,
        start: s.home.clone(),
        title,
        button: t("picker.action.choose"),
        over_settings: true,
    };
    crate::windows::pick(s, ask, move |s, path, _| {
        edit_draft(s, |config| set(config, path));
    });
}

/// The "Another folder" option, with the name of the folder in use.
fn folder_option(chosen: bool, folder: Option<&PathBuf>) -> String {
    match folder {
        Some(path) if chosen => t_args(
            "settings.new_tab.folder_named",
            &[("name", folder_label(path))],
        ),
        _ => t("settings.new_tab.folder"),
    }
}

fn pick_backdrop_image(s: &mut AppState) {
    let title = t("settings.colors.background_image");
    pick(s, Wanted::IMAGE, title, |config, path| {
        config.appearance.background_image = Some(path.to_string_lossy().into_owned());
    });
}

pub fn switch_tab(s: &mut AppState, next: SettingsTab) {
    s.shell.overlays.window.choice.close();
    s.folder_views.confirm_clear = false;
    s.tags.settings.reset_transient();
    s.custom_actions.settings.reset_transient();
    s.shortcuts_recording = None;
    s.shortcuts_conflict = None;
    if let Some(Panel::Settings { tab, .. }) = &mut s.shell.overlays.preferences {
        *tab = next;
    }
    if next == SettingsTab::Actions {
        // The files may have been edited by hand.
        super::custom_actions::reload_async(s);
    }
}

pub fn launch(s: &mut AppState, tx: &mut Tx, settings: bool) {
    launch_at(s, tx, settings, SettingsTab::General);
}

/// Open the Settings window directly to a specific tab (or switch to it if already open).
pub fn launch_tab(s: &mut AppState, tx: &mut Tx, tab: SettingsTab) {
    launch_at(s, tx, true, tab);
}

fn launch_at(s: &mut AppState, tx: &mut Tx, settings: bool, initial_tab: SettingsTab) {
    // A picker never saves the configuration, so it does not offer to edit it.
    if settings && s.is_picker() {
        return;
    }
    if s.shell.overlays.window.visible {
        if settings {
            if matches!(s.shell.overlays.preferences, Some(Panel::Settings { .. })) {
                switch_tab(s, initial_tab);
            } else {
                open_at(s, true, initial_tab);
            }
        }
        tx.focus_window("settings");
        return;
    }
    open_at(s, settings, initial_tab);
    if s.shell.overlays.preferences.is_none() {
        return;
    }
    s.shell.overlays.window.visible = true;
    s.shell.overlays.window.choice.close();
    let title = t(if settings {
        "app.settings"
    } else {
        "app.shortcuts"
    });
    let spec = rune_settings::window(&title, window_view)
        .on_focus(|s: &mut AppState, focused, _| {
            if focused {
                crate::windows::focus_picker(s, true);
            }
        })
        .on_close(|s, _| {
            crate::windows::close_settings_picker(s);
            s.shell.overlays.window = Default::default();
            if s.saving.is_none() {
                s.shell.overlays.preferences = None;
                crate::views::sizing::finish_preview(s);
            }
        });
    s.settings_window = Some(tx.open_shared_window(spec));
}

/// Copy the terminal field to the draft. An empty field means automatic detection.
fn sync_terminal_draft(s: &mut AppState) {
    let command = s.terminal_edit.text.trim();
    let command = if command.is_empty() {
        cajonera_core::config::TERMINAL_AUTO
    } else {
        command
    }
    .to_owned();
    if let Some(Panel::Settings { config: d, .. }) = &mut s.shell.overlays.preferences {
        d.navigation.terminal = command;
    }
}

/// Look for the terminal that automatic detection would use, off the UI thread.
fn detect_terminal(s: &mut AppState) {
    if s.terminal_detect_job.is_some() {
        return;
    }
    match rune::task::spawn_reply("detect-terminal", s.wake.clone(), || {
        let terminal_env = std::env::var("TERMINAL").ok();
        if cfg!(target_os = "macos") && terminal_env.is_none() {
            return Some("open -b com.apple.Terminal %d".to_owned());
        }
        let path_env = std::env::var("PATH").unwrap_or_default();
        cajonera_core::terminal::detect(None, terminal_env.as_deref(), &path_env)
            .map(|terminal| terminal.program)
    }) {
        Ok(job) => s.terminal_detect_job = Some(job),
        Err(error) => s.push_toast(ToastLevel::Error, error.to_string()),
    }
}

/// Fill the terminal field in with what [`detect_terminal`] found.
pub(crate) fn settle_terminal_detection(s: &mut AppState) -> bool {
    let Some(result) = s.terminal_detect_job.as_mut().and_then(|job| job.take()) else {
        return false;
    };
    s.terminal_detect_job = None;
    match result {
        Ok(Some(command)) => {
            s.terminal_edit = rune::TextEdit::new(command);
            sync_terminal_draft(s);
        }
        Ok(None) => s.push_toast(ToastLevel::Warning, t("integration.terminal_missing")),
        Err(error) => s.push_toast(ToastLevel::Error, error.to_string()),
    }
    true
}

/// The command that opens a terminal, and the button that looks for an installed one.
fn terminal_row(s: &AppState, look: rune_settings::Look, p: &theme::Palette) -> El {
    let title = t("settings.terminal");
    let field = row()
        .w(210.0)
        .h(28.0)
        .px(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .fill(p.surface_inset.ink())
        .border(1.0, look.border)
        .child(
            rune::text_input(&s.terminal_edit, TYPE_MONO.rune())
                .key("settings.terminal")
                .label(title.clone())
                .help(t("settings.terminal.hint"))
                .single_line()
                .w_full()
                .h(18.0)
                .pt(1.0)
                .color(look.text)
                .placeholder(t("settings.terminal.auto"), look.muted)
                .on_edit(|s: &mut AppState| &mut s.terminal_edit)
                .on_input_change(|s: &mut AppState, _| sync_terminal_draft(s)),
        );
    let detect = look
        .small(&t("settings.terminal.detect"), rune_settings::Tone::Soft)
        .key("settings.terminal.detect")
        .on_press(|s: &mut AppState| detect_terminal(s));
    look.row(&title, row().gap(8.0).center_y().child(field).child(detect))
}

/// How many folders keep a view of their own, and the button that forgets them all. It acts
/// at once, so it asks for a second press instead of waiting for Save.
fn folder_views_row(s: &AppState, look: rune_settings::Look) -> El {
    let title = t("settings.folder_views");
    let count = s.folder_views.library.len();
    let count_label = i18n::plural("settings.folder_views.count", count as u64);
    let confirm = s.folder_views.confirm_clear;
    let label = t(if confirm {
        "settings.folder_views.confirm"
    } else {
        "settings.folder_views.clear"
    });
    let mut clear = look
        .small(&label, rune_settings::Tone::Soft)
        .key("settings.folder_views.clear")
        .label(format!("{title}: {label}"))
        .on_press(|s: &mut AppState| {
            if s.folder_views.confirm_clear {
                crate::folder_views::clear(s);
            } else {
                s.folder_views.confirm_clear = true;
            }
        });
    if count == 0 {
        clear = clear
            .disabled(true)
            .focusable(false)
            .opacity(theme::OPACITY_MUTED);
    }
    look.row(
        &title,
        row()
            .gap(10.0)
            .center_y()
            .child(txt(count_label, TYPE_SMALL, look.muted))
            .child(clear),
    )
}

/// Whether the search across the PC learns from what is opened, and the button that
/// forgets it. The button acts at once, like the one of the recent files.
fn learn_order_row(s: &AppState, config: &Config, look: rune_settings::Look) -> El {
    let title = t("settings.learn_order");
    let label = t("settings.learn_order.clear");
    let mut clear = look
        .button(&label, false)
        .key("settings.learn_order.clear")
        .h(26.0)
        .label(format!("{title}: {label}"));
    clear = if s.usage.log.is_empty() {
        clear
            .disabled(true)
            .focusable(false)
            .opacity(theme::OPACITY_MUTED)
    } else {
        clear.on_press(|s: &mut AppState| crate::usage::clear(s))
    };
    // Hiding the Recent block already decided it.
    let choice = if crate::usage::allowed(config) {
        rune_settings::toggle(&title, config.search.learn_order, look)
            .key("settings.learn_order")
            .on_press(|s: &mut AppState| {
                if let Some(Panel::Settings { config, .. }) = &mut s.shell.overlays.preferences {
                    config.search.learn_order = !config.search.learn_order;
                }
            })
    } else {
        let reason = t("settings.learn_order.recent_hidden");
        txt(reason, TYPE_SMALL, look.muted).key("settings.learn_order.recent_hidden")
    };
    look.row(
        &title,
        row().gap(10.0).center_y().child(clear).child(choice),
    )
}

fn capture_shortcut_key(s: &mut AppState, ev: &KeyEvent, _tx: &mut Tx) -> bool {
    use cajonera_core::config::ResolvedKeymap;
    let Some(action) = s.shortcuts_recording else {
        return false;
    };
    if matches!(ev.key, Key::Modifier { .. }) {
        return true;
    }
    if ev.key == Key::Escape {
        s.shortcuts_recording = None;
        s.shortcuts_conflict = None;
        return true;
    }
    let Some(chord) = super::keys::chord_from_event(ev) else {
        return true;
    };
    let Some(Panel::Settings { config, .. }) = &mut s.shell.overlays.preferences else {
        s.shortcuts_recording = None;
        return true;
    };
    let resolved = ResolvedKeymap::from_config(&config.keymap);
    if let Some(conflict) = resolved.conflict_for(action, chord) {
        s.shortcuts_conflict = Some(t_args(
            "shortcuts.conflict",
            &[("action", t(conflict.id()))],
        ));
        return true;
    }
    ResolvedKeymap::set_override(&mut config.keymap.overrides, action, chord);
    s.shortcuts_recording = None;
    s.shortcuts_conflict = None;
    true
}

fn shortcuts_toolbar(
    s: &AppState,
    look: rune_settings::Look,
    p: &theme::Palette,
    keymap: &cajonera_core::config::ResolvedKeymap,
    editable: bool,
) -> El {
    let has_filter = !s.shortcuts_filter.text.is_empty();
    let mut filter_box = row()
        .grow(1.0)
        .min_w(0.0)
        .h(30.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .fill(p.surface_inset.ink())
        .border(1.0, look.border)
        .child(super::glyph(&icons::SEARCH, 13.0, look.muted))
        .child(
            rune::text_input(&s.shortcuts_filter, TYPE_BODY.rune())
                .key("shortcuts/filter")
                .label(t("shortcuts.search_placeholder"))
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .h(20.0)
                .color(look.text)
                .placeholder(t("shortcuts.search_placeholder"), look.muted)
                .on_edit(|s: &mut AppState| &mut s.shortcuts_filter),
        );
    if has_filter {
        filter_box = filter_box.child(
            row()
                .key("shortcuts/filter-clear")
                .size(20.0, 20.0)
                .center()
                .radius(theme::RADIUS_XS)
                .cursor(rune::Cursor::Pointer)
                .hover_fill(p.surface_hover.ink())
                .role("button")
                .label(t("search.clear"))
                .on_press(|s: &mut AppState| {
                    s.shortcuts_filter = rune::TextEdit::default();
                })
                .child(super::glyph(&icons::CLOSE, 11.0, look.muted)),
        );
    }

    let action_btn = if editable {
        let has_overrides = keymap.has_any_override();
        let mut reset_all = look
            .button(&t("shortcuts.reset_all"), false)
            .key("shortcuts/reset-all")
            .h(30.0)
            .on_press(|s: &mut AppState| {
                s.shortcuts_recording = None;
                s.shortcuts_conflict = None;
                if let Some(Panel::Settings { config, .. }) = &mut s.shell.overlays.preferences {
                    config.keymap.overrides.clear();
                }
            });
        if !has_overrides {
            reset_all = reset_all
                .disabled(true)
                .focusable(false)
                .opacity(theme::OPACITY_MUTED);
        }
        reset_all
    } else {
        look.button(&t("shortcuts.customize"), false)
            .key("shortcuts/customize")
            .h(30.0)
            .on_press(|s: &mut AppState| {
                open_at(s, true, SettingsTab::Shortcuts);
            })
    };

    let mut header = col().w_full().gap(8.0).child(
        row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(filter_box)
            .child(action_btn),
    );

    if editable {
        if let Some(conflict) = &s.shortcuts_conflict {
            header = header.child(
                row()
                    .key("shortcuts/conflict")
                    .w_full()
                    .px(10.0)
                    .py(6.0)
                    .radius(theme::RADIUS_SM)
                    .fill(p.danger.ink().alpha(0.14))
                    .border(1.0, p.danger.ink().alpha(0.4))
                    .child(
                        txt(conflict.clone(), TYPE_SMALL, p.danger.ink())
                            .wrap()
                            .min_w(0.0)
                            .grow(1.0),
                    ),
            );
        } else {
            header = header.child(
                txt(t("shortcuts.hint"), TYPE_SMALL, look.muted)
                    .key("shortcuts/hint")
                    .wrap(),
            );
        }
    }

    header
}

fn shortcuts_groups(
    s: &AppState,
    look: rune_settings::Look,
    p: &theme::Palette,
    keymap: &cajonera_core::config::ResolvedKeymap,
    editable: bool,
) -> El {
    use cajonera_core::config::{ResolvedKeymap, SHORTCUTS, ShortcutGroup};

    let raw_query = s.shortcuts_filter.text.trim();
    let query = raw_query.to_ascii_lowercase();
    let mut list = col().key("preferences/shortcuts").w_full().gap(12.0);
    let mut any_match = false;

    for &group in ShortcutGroup::ALL {
        let group_title = t(group.label_key());
        let group_matches = !query.is_empty() && group_title.to_ascii_lowercase().contains(&query);
        let matching: Vec<_> = SHORTCUTS
            .iter()
            .filter(|def| def.group == group)
            .filter(|def| {
                if query.is_empty() || group_matches {
                    return true;
                }
                let label = t(def.id).to_ascii_lowercase();
                let chord = keymap.display(def.action).to_ascii_lowercase();
                label.contains(&query) || chord.contains(&query)
            })
            .collect();

        if matching.is_empty() {
            continue;
        }
        any_match = true;

        let mut card = look
            .group(&group_title)
            .key(format!("preferences/shortcuts/{}", group.label_key()))
            .py(4.0);

        for (idx, def) in matching.iter().enumerate() {
            if idx > 0 {
                card = card.child(rune_settings::divider(look.border));
            }
            let action = def.action;
            let label_text = t(def.id);
            let chord_text = keymap.display(action);
            let overridden = keymap.is_overridden(action);
            let recording = editable && s.shortcuts_recording == Some(action);

            let mut label_row = row()
                .grow(1.0)
                .min_w(0.0)
                .gap(6.0)
                .center_y()
                .child(txt(label_text.clone(), TYPE_BODY, look.text).truncate());
            if editable && overridden {
                label_row = label_row.child(
                    el().size(6.0, 6.0)
                        .radius(theme::RADIUS_PILL)
                        .fill(look.accent)
                        .a11y_hidden(),
                );
            }

            let mut controls = row().gap(6.0).center_y();
            if editable && overridden {
                controls = controls.child(
                    row()
                        .key(format!("shortcut-reset/{}", def.id))
                        .size(26.0, 26.0)
                        .center()
                        .radius(theme::RADIUS_SM)
                        .fill(p.surface_hover.ink())
                        .hover_fill(p.surface_active.ink())
                        .border(1.0, p.border_subtle.ink())
                        .cursor(rune::Cursor::Pointer)
                        .focusable(true)
                        .press_on_return()
                        .focus_ring(1.5, 1.0, look.accent)
                        .role("button")
                        .label(format!("{}: {}", t("shortcuts.reset"), label_text))
                        .help(t("shortcuts.reset"))
                        .on_press(move |s: &mut AppState| {
                            if s.shortcuts_recording == Some(action) {
                                s.shortcuts_recording = None;
                            }
                            s.shortcuts_conflict = None;
                            if let Some(Panel::Settings { config, .. }) =
                                &mut s.shell.overlays.preferences
                            {
                                ResolvedKeymap::reset_override(
                                    &mut config.keymap.overrides,
                                    action,
                                );
                            }
                        })
                        .child(super::glyph(&icons::RELOAD, 12.0, look.muted)),
                );
            }

            let cap = if editable {
                let cap_label = if recording {
                    t("shortcuts.press_keys")
                } else {
                    chord_text.clone()
                };
                let mut btn = row()
                    .key(format!("shortcut-edit/{}", def.id))
                    .min_w(86.0)
                    .h(26.0)
                    .px(10.0)
                    .center()
                    .radius(theme::RADIUS_SM)
                    .cursor(rune::Cursor::Pointer)
                    .focusable(true)
                    .press_on_return()
                    .focus_ring(1.5, 1.0, look.accent)
                    .role("button")
                    .label(format!("{label_text}: {cap_label}"))
                    .on_press(move |s: &mut AppState, tx: &mut Tx| {
                        s.shortcuts_conflict = None;
                        if s.shortcuts_recording == Some(action) {
                            s.shortcuts_recording = None;
                        } else {
                            s.shortcuts_recording = Some(action);
                            // Ensure typing goes to the key capture layer, not the filter input.
                            tx.blur();
                        }
                    });
                if recording {
                    btn = btn
                        .fill(look.accent.alpha(0.16))
                        .border(1.5, look.accent)
                        .child(txt(cap_label, TYPE_SMALL_MEDIUM, look.accent));
                } else {
                    btn = btn
                        .fill(p.surface_inset.ink())
                        .hover_fill(p.surface_hover.ink())
                        .border(
                            1.0,
                            if overridden {
                                look.accent.alpha(0.55)
                            } else {
                                look.border
                            },
                        )
                        .child(mono(
                            cap_label,
                            TYPE_MONO,
                            if overridden { look.accent } else { look.text },
                        ));
                }
                btn
            } else {
                row()
                    .min_w(72.0)
                    .h(24.0)
                    .px(9.0)
                    .center()
                    .radius(theme::RADIUS_SM)
                    .fill(p.surface_inset.ink())
                    .border(1.0, p.border_subtle.ink())
                    .child(mono(chord_text, TYPE_MONO, look.muted))
            };

            controls = controls.child(cap);
            card = card.child(
                rune_settings::field()
                    .key(format!("shortcut/{}", def.id))
                    .child(label_row)
                    .child(controls),
            );
        }

        list = list.child(card);
    }

    if !any_match {
        list = list.child(
            rune_settings::card(look.surface, look.border, 1.0)
                .key("shortcuts/empty")
                .padding(18.0)
                .child(
                    txt(
                        t_args("shortcuts.no_matches", &[("query", raw_query.to_owned())]),
                        TYPE_BODY,
                        look.muted,
                    )
                    .wrap(),
                ),
        );
    }

    list
}

/// Interactive color wheel card (wheel + live preview swatch + vertically-centered hex input + reset).
#[allow(clippy::too_many_arguments)]
/// Updater state and options. Unlike the rest of the window these act at once:
/// the updater keeps its own flags next to the executable, outside `config.toml`.
/// `status` is `None` when this copy does not update itself.
fn updates_group(
    look: rune_settings::Look,
    title: &str,
    status: Option<rune_updater::Status>,
    ready: Option<String>,
    idle: bool,
) -> El {
    use rune_updater::{Action, Phase as Update};

    let hint = |key: &str| {
        rune_settings::field().py(8.).child(
            txt(t(key), TYPE_SMALL, look.muted)
                .key("settings-updates/hint")
                .wrap()
                .min_w(0.)
                .grow(1.),
        )
    };
    let group = look.group(title).key("preferences/updates").py(4.);
    let Some(status) = status else {
        return group.child(hint("settings.updates.unmanaged"));
    };

    let message = match (&ready, status.phase) {
        (_, Update::Checking) => t("settings.updates.checking"),
        (_, Update::Error) => t("settings.updates.error"),
        (Some(version), _) => t_args("settings.updates.ready", &[("version", version.clone())]),
        (None, Update::Current) => t("settings.updates.current"),
        (None, _) => t("settings.updates.idle"),
    };
    let button = |key: &'static str, label: &str, enabled: bool| {
        let button = look.button(label, false).key(key);
        if enabled {
            button
        } else {
            button
                .disabled(true)
                .focusable(false)
                .opacity(theme::OPACITY_MUTED)
        }
    };
    let checking = status.phase == Update::Checking;
    let action = if ready.is_some() && !checking {
        button(
            "settings-updates/restart",
            &t("settings.updates.restart"),
            idle,
        )
        .on_press(|s: &mut AppState, tx: &mut Tx| {
            // Checked again here: an operation may have started since the last frame.
            if s.windows.can_restart() && rune_updater::restart() {
                tx.quit();
            }
        })
    } else {
        button(
            "settings-updates/check",
            &t("settings.updates.check"),
            !checking,
        )
        .on_press(move |_: &mut AppState| {
            if !checking {
                rune_updater::request(Action::Check);
            }
        })
    };
    let option = |key: &'static str, on: bool, change: Action| {
        let title = t(key);
        look.row(
            &title,
            rune_settings::toggle(&title, on, look)
                .key(key)
                .on_press(move |_: &mut AppState| rune_updater::request(change)),
        )
    };

    group
        .child(look.row(&message, action).py(6.))
        .child(rune_settings::divider(look.border))
        .child(option(
            "settings.updates.automatic",
            status.automatic,
            Action::Automatic(!status.automatic),
        ))
        .child(rune_settings::divider(look.border))
        .child(option(
            "settings.updates.on_quit",
            status.on_quit,
            Action::OnQuit(!status.on_quit),
        ))
        .child(rune_settings::divider(look.border))
        .child(hint("settings.updates.immediate"))
}

#[allow(clippy::too_many_arguments)]
fn color_wheel_card(
    key_prefix: &'static str,
    title: String,
    current: Option<theme::Color>,
    fallback: theme::Color,
    edit_value: &rune::TextEdit,
    placeholder: &'static str,
    dark_tint: bool,
    p: &theme::Palette,
    on_pick: impl Fn(&mut AppState, theme::Color) + Copy + 'static,
    on_reset: impl Fn(&mut AppState) + 'static,
    edit_accessor: fn(&mut AppState) -> &mut rune::TextEdit,
    on_submit_hex: fn(&mut AppState, &mut Tx),
) -> El {
    const WHEEL_PX: f32 = 128.0;
    let shown = current.unwrap_or(fallback);
    let (rx, ry) = wheel_point_for_color(shown, WHEEL_PX);

    let wheel = el()
        .key(format!("{key_prefix}/wheel"))
        .size(WHEEL_PX, WHEEL_PX)
        .radius(theme::RADIUS_PILL)
        .pixels_fit(color_wheel_pixels(), SurfaceFit::Fit)
        .on_drag(move |s: &mut AppState, d, _tx| {
            if matches!(d.phase, Phase::Down | Phase::Move) {
                let picked = color_from_wheel_point(d.x, d.y, WHEEL_PX, dark_tint);
                on_pick(s, picked);
            }
        })
        .child(
            el().key(format!("{key_prefix}/reticle"))
                .pin(Some(rx - 7.0), Some(ry - 7.0), None, None)
                .size(14.0, 14.0)
                .radius(theme::RADIUS_PILL)
                .fill(shown.ink())
                .border(2.0, rune::Color::WHITE)
                .a11y_hidden(),
        );

    let hex_field = row()
        .w(98.0)
        .h(28.0)
        .px(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .fill(p.surface_inset.ink())
        .border(1.0, p.border.ink())
        .child(
            rune::text_input(edit_value, TYPE_MONO.rune())
                .key(format!("{key_prefix}/hex"))
                .label(title.clone())
                .single_line()
                .w_full()
                .h(18.0)
                .pt(1.0)
                .color(p.text_primary.ink())
                .placeholder(placeholder, p.text_muted.ink())
                .on_edit(edit_accessor)
                .on_input_change(move |s: &mut AppState, _| {
                    let raw = edit_accessor(s).text.trim();
                    if raw.trim_start_matches('#').len() == 6
                        && let Some(parsed) = theme::Color::parse_hex(raw)
                    {
                        on_pick(s, parsed);
                    }
                })
                .on_submit(on_submit_hex),
        );

    let preview_dot = el()
        .size(22.0, 22.0)
        .radius(theme::RADIUS_PILL)
        .fill(shown.ink())
        .border(1.5, p.border_strong.ink())
        .a11y_hidden();

    let mut input_row = row()
        .gap(8.0)
        .center_y()
        .child(preview_dot)
        .child(hex_field);

    if current.is_some() {
        input_row = input_row.child(
            row()
                .key(format!("{key_prefix}/clear"))
                .size(28.0, 28.0)
                .center()
                .radius(theme::RADIUS_SM)
                .fill(p.surface_hover.ink())
                .hover_fill(p.surface_active.ink())
                .border(1.0, p.border_subtle.ink())
                .focusable(true)
                .role("button")
                .label(t("settings.colors.clear"))
                .help(t("settings.colors.clear"))
                .on_press(on_reset)
                .child(super::glyph(&icons::CLOSE, 12.0, p.text_secondary.ink())),
        );
    }

    let controls = col()
        .gap(8.0)
        .grow(1.0)
        .child(txt(title, TYPE_BODY_MEDIUM, p.text_primary.ink()))
        .child(input_row);

    row()
        .w_full()
        .padding(14.0)
        .gap(16.0)
        .center_y()
        .child(wheel)
        .child(controls)
}

/// Interactive HSV color wheel card for overlays whose `TextEdit` lives inside an `Option`.
#[allow(clippy::too_many_arguments)]
pub(super) fn color_wheel_card_opt(
    key_prefix: &'static str,
    title: String,
    current: Option<theme::Color>,
    fallback: theme::Color,
    edit_value: &rune::TextEdit,
    placeholder: &'static str,
    dark_tint: bool,
    p: &theme::Palette,
    on_pick: impl Fn(&mut AppState, theme::Color) + Copy + 'static,
    on_reset: impl Fn(&mut AppState) + 'static,
    edit_accessor: fn(&mut AppState) -> Option<&mut rune::TextEdit>,
    on_submit_hex: fn(&mut AppState, &mut Tx),
) -> El {
    const WHEEL_PX: f32 = 128.0;
    let shown = current.unwrap_or(fallback);
    let (rx, ry) = wheel_point_for_color(shown, WHEEL_PX);

    let wheel = el()
        .key(format!("{key_prefix}/wheel"))
        .size(WHEEL_PX, WHEEL_PX)
        .radius(theme::RADIUS_PILL)
        .pixels_fit(color_wheel_pixels(), SurfaceFit::Fit)
        .on_drag(move |s: &mut AppState, d, _tx| {
            if matches!(d.phase, Phase::Down | Phase::Move) {
                let picked = color_from_wheel_point(d.x, d.y, WHEEL_PX, dark_tint);
                on_pick(s, picked);
            }
        })
        .child(
            el().key(format!("{key_prefix}/reticle"))
                .pin(Some(rx - 7.0), Some(ry - 7.0), None, None)
                .size(14.0, 14.0)
                .radius(theme::RADIUS_PILL)
                .fill(shown.ink())
                .border(2.0, rune::Color::WHITE)
                .a11y_hidden(),
        );

    let hex_field = row()
        .w(98.0)
        .h(28.0)
        .px(8.0)
        .center_y()
        .radius(theme::RADIUS_SM)
        .fill(p.surface_inset.ink())
        .border(1.0, p.border.ink())
        .child(
            rune::text_input(edit_value, TYPE_MONO.rune())
                .key(format!("{key_prefix}/hex"))
                .label(title.clone())
                .single_line()
                .w_full()
                .h(18.0)
                .pt(1.0)
                .color(p.text_primary.ink())
                .placeholder(placeholder, p.text_muted.ink())
                .on_edit_opt(edit_accessor)
                .on_input_change(move |s: &mut AppState, _| {
                    let parsed = edit_accessor(s).and_then(|edit| {
                        let raw = edit.text.trim();
                        (raw.trim_start_matches('#').len() == 6)
                            .then(|| theme::Color::parse_hex(raw))
                            .flatten()
                    });
                    if let Some(color) = parsed {
                        on_pick(s, color);
                    }
                })
                .on_submit(on_submit_hex),
        );

    let preview_dot = el()
        .size(22.0, 22.0)
        .radius(theme::RADIUS_PILL)
        .fill(shown.ink())
        .border(1.5, p.border_strong.ink())
        .a11y_hidden();

    let mut input_row = row()
        .gap(8.0)
        .center_y()
        .child(preview_dot)
        .child(hex_field);

    if current.is_some() {
        input_row = input_row.child(
            row()
                .key(format!("{key_prefix}/clear"))
                .size(28.0, 28.0)
                .center()
                .radius(theme::RADIUS_SM)
                .fill(p.surface_hover.ink())
                .hover_fill(p.surface_active.ink())
                .border(1.0, p.border_subtle.ink())
                .focusable(true)
                .role("button")
                .label(t("settings.colors.clear"))
                .help(t("settings.colors.clear"))
                .on_press(on_reset)
                .child(super::glyph(&icons::CLOSE, 12.0, p.text_secondary.ink())),
        );
    }

    let controls = col()
        .gap(8.0)
        .grow(1.0)
        .child(txt(title, TYPE_BODY_MEDIUM, p.text_primary.ink()))
        .child(input_row);

    row()
        .w_full()
        .padding(14.0)
        .gap(16.0)
        .center_y()
        .child(wheel)
        .child(controls)
}

fn tag_color_wheel(
    key_prefix: &'static str,
    shown: theme::Color,
    wheel_px: f32,
    on_pick: impl Fn(&mut AppState, theme::Color) + Copy + 'static,
) -> El {
    let (rx, ry) = wheel_point_for_color(shown, wheel_px);
    el().key(format!("{key_prefix}/wheel"))
        .size(wheel_px, wheel_px)
        .radius(theme::RADIUS_PILL)
        .pixels_fit(color_wheel_pixels(), SurfaceFit::Fit)
        .cursor(rune::Cursor::Pointer)
        .on_drag(move |s: &mut AppState, d, _tx| {
            if matches!(d.phase, Phase::Down | Phase::Move) {
                let picked = color_from_wheel_point(d.x, d.y, wheel_px, false);
                on_pick(s, picked);
            }
        })
        .child(
            el().key(format!("{key_prefix}/reticle"))
                .pin(Some(rx - 7.0), Some(ry - 7.0), None, None)
                .size(14.0, 14.0)
                .radius(theme::RADIUS_PILL)
                .fill(shown.ink())
                .border(2.0, rune::Color::WHITE)
                .a11y_hidden(),
        )
}

fn tags_settings_body(
    s: &AppState,
    c: &Config,
    look: rune_settings::Look,
    p: &theme::Palette,
) -> El {
    use cajonera_core::config::sidebar::TAGS_SECTION_ID;
    use cajonera_core::tags::normalize_hex_color;

    let sidebar_visible = !c.sidebar.is_hidden(TAGS_SECTION_ID);
    let sidebar_label = t("settings.tags.show_in_sidebar");
    let visibility_group = look
        .group(&t("settings.tags.sidebar_group"))
        .key("preferences/tags/visibility")
        .py(4.)
        .child(
            look.row(
                &sidebar_label,
                rune_settings::toggle(&sidebar_label, sidebar_visible, look)
                    .key("settings.tags.show_in_sidebar")
                    .on_press(|s: &mut AppState| {
                        if let Some(Panel::Settings { config: d, .. }) =
                            &mut s.shell.overlays.preferences
                        {
                            let next_hidden = !d.sidebar.is_hidden(TAGS_SECTION_ID);
                            d.sidebar.set_hidden(TAGS_SECTION_ID, next_hidden);
                        }
                    }),
            ),
        );

    let names_label = t("tags.show_names");
    let files_group = look
        .group(&t("view.mode.menu"))
        .key("preferences/tags/files")
        .py(4.)
        .child(
            look.row(
                &names_label,
                rune_settings::toggle(&names_label, c.appearance.tag_names, look)
                    .key("settings.tags.show_names")
                    .on_press(|s: &mut AppState| {
                        edit_draft(s, |config| {
                            config.appearance.tag_names = !config.appearance.tag_names;
                        });
                    }),
            ),
        );

    // ---- Create new tag card ----
    let new_hex_resolved = normalize_hex_color(&s.tags.settings.new_hex.text)
        .or_else(|| normalize_hex_color(&s.tags.settings.new_color));
    let new_preview_color = new_hex_resolved
        .as_deref()
        .and_then(theme::Color::parse_hex)
        .unwrap_or(p.accent);
    let can_create = !s.tags.settings.new_name.text.trim().is_empty() && new_hex_resolved.is_some();

    let name_input = look
        .input(
            rune::text_input(&s.tags.settings.new_name, TYPE_BODY.rune())
                .key("tags-settings/new-name")
                .placeholder(t("settings.tags.name_placeholder"), look.muted)
                .label(t("settings.tags.name_placeholder"))
                .on_edit(|s: &mut AppState| &mut s.tags.settings.new_name)
                .on_submit(|s: &mut AppState, _| {
                    let name = s.tags.settings.new_name.text.trim().to_owned();
                    let color = normalize_hex_color(&s.tags.settings.new_hex.text)
                        .or_else(|| normalize_hex_color(&s.tags.settings.new_color));
                    if !name.is_empty()
                        && let Some(hex) = color
                        && super::tags::create_tag(s, &name, &hex).is_some()
                    {
                        s.tags.settings.new_name = rune::TextEdit::default();
                        s.tags.settings.reset_transient();
                    }
                }),
        )
        .grow(1.0);

    let mut create_btn = look
        .small(&t("settings.tags.create_button"), rune_settings::Tone::Soft)
        .key("tags-settings/create-btn")
        .on_press(|s: &mut AppState| {
            let name = s.tags.settings.new_name.text.trim().to_owned();
            let color = normalize_hex_color(&s.tags.settings.new_hex.text)
                .or_else(|| normalize_hex_color(&s.tags.settings.new_color));
            if !name.is_empty()
                && let Some(hex) = color
                && super::tags::create_tag(s, &name, &hex).is_some()
            {
                s.tags.settings.new_name = rune::TextEdit::default();
                s.tags.settings.reset_transient();
            }
        });
    if !can_create {
        create_btn = create_btn
            .disabled(true)
            .focusable(false)
            .opacity(theme::OPACITY_MUTED);
    }

    let new_hex_input = look
        .input(
            rune::text_input(&s.tags.settings.new_hex, TYPE_MONO.rune())
                .key("tags-settings/new-hex")
                .placeholder("#3B82F6", look.muted)
                .label(t("settings.tags.color_hex"))
                .on_edit(|s: &mut AppState| &mut s.tags.settings.new_hex)
                .on_input_change(|s: &mut AppState, _| {
                    if let Some(hex) = normalize_hex_color(&s.tags.settings.new_hex.text) {
                        s.tags.settings.new_color = hex;
                    }
                }),
        )
        .w(98.0);

    let preview_name = {
        let trimmed = s.tags.settings.new_name.text.trim();
        if trimmed.is_empty() {
            t("settings.tags.preview_placeholder")
        } else {
            trimmed.to_owned()
        }
    };
    let preview_chip = row()
        .px(8.0)
        .py(4.0)
        .gap(6.0)
        .center_y()
        .radius(6.0)
        .fill(new_preview_color.ink().alpha(0.14))
        .border(1.0, new_preview_color.ink().alpha(0.4))
        .child(
            el().size(9.0, 9.0)
                .radius(4.5)
                .fill(new_preview_color.ink()),
        )
        .child(
            txt(preview_name, TYPE_SMALL, p.text_primary.ink())
                .max_w(140.0)
                .truncate(),
        );

    let new_wheel = tag_color_wheel(
        "tags-settings/new-color",
        new_preview_color,
        116.0,
        |s, color| {
            let hex = color.to_hex_rgb();
            s.tags.settings.new_color = hex.clone();
            s.tags.settings.new_hex = rune::TextEdit::new(hex);
        },
    );

    let create_group = look
        .group(&t("settings.tags.create"))
        .key("preferences/tags/create")
        .py(4.)
        .child(
            row()
                .w_full()
                .px(14.0)
                .py(12.0)
                .gap(16.0)
                .center_y()
                .child(new_wheel)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(10.0)
                        .child(
                            row()
                                .w_full()
                                .gap(10.0)
                                .center_y()
                                .child(name_input)
                                .child(create_btn),
                        )
                        .child(
                            row()
                                .w_full()
                                .gap(10.0)
                                .center_y()
                                .child(
                                    el().size(22.0, 22.0)
                                        .radius(theme::RADIUS_PILL)
                                        .fill(new_preview_color.ink())
                                        .border(1.5, p.border_strong.ink())
                                        .a11y_hidden(),
                                )
                                .child(new_hex_input)
                                .child(preview_chip),
                        ),
                ),
        );

    // ---- Manage existing tags card ----
    let mut list_group = look
        .group(&t("settings.tags.list"))
        .key("preferences/tags/list")
        .py(4.);

    let tags = s.tags.library.tags();
    if tags.is_empty() {
        list_group = list_group.child(
            rune_settings::field()
                .key("tags-settings/empty")
                .py(8.)
                .child(txt(t("settings.tags.empty"), TYPE_SMALL, look.muted)),
        );
    } else {
        for (idx, tag) in tags.iter().enumerate() {
            if idx > 0 {
                list_group = list_group.child(rune_settings::divider(look.border));
            }
            let is_editing = s.tags.settings.editing_id.as_deref() == Some(tag.id.as_str());
            if is_editing {
                let edit_hex_resolved = normalize_hex_color(&s.tags.settings.edit_hex.text)
                    .or_else(|| normalize_hex_color(&s.tags.settings.edit_color));
                let can_save = !s.tags.settings.edit_name.text.trim().is_empty()
                    && edit_hex_resolved.is_some();
                let save_id = tag.id.clone();
                let submit_id = tag.id.clone();

                let edit_name_input = look
                    .input(
                        rune::text_input(&s.tags.settings.edit_name, TYPE_BODY.rune())
                            .key("tags-settings/edit-name")
                            .placeholder(t("settings.tags.name_placeholder"), look.muted)
                            .label(t("settings.tags.name_placeholder"))
                            .on_edit(|s: &mut AppState| &mut s.tags.settings.edit_name)
                            .on_submit(move |s: &mut AppState, _| {
                                let name = s.tags.settings.edit_name.text.trim().to_owned();
                                let color = normalize_hex_color(&s.tags.settings.edit_hex.text)
                                    .or_else(|| normalize_hex_color(&s.tags.settings.edit_color));
                                if !name.is_empty()
                                    && let Some(hex) = color
                                {
                                    super::tags::update_tag(s, &submit_id, &name, &hex);
                                    s.tags.settings.editing_id = None;
                                }
                            }),
                    )
                    .grow(1.0);

                let edit_hex_input = look
                    .input(
                        rune::text_input(&s.tags.settings.edit_hex, TYPE_MONO.rune())
                            .key("tags-settings/edit-hex")
                            .placeholder("#3B82F6", look.muted)
                            .label(t("settings.tags.color_hex"))
                            .on_edit(|s: &mut AppState| &mut s.tags.settings.edit_hex)
                            .on_input_change(|s: &mut AppState, _| {
                                if let Some(hex) =
                                    normalize_hex_color(&s.tags.settings.edit_hex.text)
                                {
                                    s.tags.settings.edit_color = hex;
                                }
                            }),
                    )
                    .w(98.0);

                let edit_preview_color = edit_hex_resolved
                    .as_deref()
                    .and_then(theme::Color::parse_hex)
                    .unwrap_or(p.accent);

                let edit_wheel = tag_color_wheel(
                    "tags-settings/edit-color",
                    edit_preview_color,
                    104.0,
                    |s, color| {
                        let hex = color.to_hex_rgb();
                        s.tags.settings.edit_color = hex.clone();
                        s.tags.settings.edit_hex = rune::TextEdit::new(hex);
                    },
                );

                let mut save_btn = look
                    .small(&t("common.ok"), rune_settings::Tone::Soft)
                    .key("tags-settings/edit-save")
                    .on_press(move |s: &mut AppState| {
                        let name = s.tags.settings.edit_name.text.trim().to_owned();
                        let color = normalize_hex_color(&s.tags.settings.edit_hex.text)
                            .or_else(|| normalize_hex_color(&s.tags.settings.edit_color));
                        if !name.is_empty()
                            && let Some(hex) = color
                        {
                            super::tags::update_tag(s, &save_id, &name, &hex);
                            s.tags.settings.editing_id = None;
                        }
                    });
                if !can_save {
                    save_btn = save_btn
                        .disabled(true)
                        .focusable(false)
                        .opacity(theme::OPACITY_MUTED);
                }

                let cancel_btn = look
                    .small(&t("common.cancel"), rune_settings::Tone::Quiet)
                    .key("tags-settings/edit-cancel")
                    .on_press(|s: &mut AppState| {
                        s.tags.settings.editing_id = None;
                    });

                list_group = list_group.child(
                    row()
                        .key(format!("tags-settings/editor/{}", tag.id))
                        .w_full()
                        .px(14.0)
                        .py(10.0)
                        .gap(16.0)
                        .center_y()
                        .child(edit_wheel)
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(10.0)
                                .child(
                                    row()
                                        .w_full()
                                        .gap(8.0)
                                        .center_y()
                                        .child(edit_name_input)
                                        .child(cancel_btn)
                                        .child(save_btn),
                                )
                                .child(
                                    row()
                                        .w_full()
                                        .gap(10.0)
                                        .center_y()
                                        .child(
                                            el().size(22.0, 22.0)
                                                .radius(theme::RADIUS_PILL)
                                                .fill(edit_preview_color.ink())
                                                .border(1.5, p.border_strong.ink())
                                                .a11y_hidden(),
                                        )
                                        .child(edit_hex_input),
                                ),
                        ),
                );
            } else {
                let dot_color = theme::Color::parse_hex(&tag.color).unwrap_or(p.accent);
                let count = s.tags.library.count_for_tag(&tag.id);
                let count_label = i18n::plural("tags.count", count as u64);
                let confirming_delete =
                    s.tags.settings.confirm_delete.as_deref() == Some(tag.id.as_str());

                let edit_id = tag.id.clone();
                let edit_name = tag.name.clone();
                let edit_color = tag.color.clone();
                let delete_id = tag.id.clone();

                let delete_label = t(if confirming_delete {
                    "settings.tags.delete_confirm"
                } else {
                    "tags.delete"
                });

                list_group = list_group.child(
                    rune_settings::field()
                        .key(format!("tags-settings/row/{}", tag.id))
                        .py(4.)
                        .child(
                            el().size(12.0, 12.0)
                                .radius(6.0)
                                .fill(dot_color.ink())
                                .border(1.0, p.border_subtle.ink()),
                        )
                        .child(
                            txt(tag.name.clone(), TYPE_BODY_MEDIUM, look.text)
                                .grow(1.0)
                                .min_w(0.0)
                                .truncate(),
                        )
                        .child(txt(count_label, TYPE_SMALL, look.muted))
                        .child(
                            look.row_action(&t("settings.tags.edit"), &crate::views::icons::RENAME)
                                .key(format!("tags-settings/edit/{}", tag.id))
                                .on_press(move |s: &mut AppState| {
                                    s.tags
                                        .settings
                                        .begin_edit(&edit_id, &edit_name, &edit_color);
                                }),
                        )
                        .child(
                            (if confirming_delete {
                                look.small(&delete_label, rune_settings::Tone::Destroy)
                            } else {
                                look.row_action(&delete_label, &crate::views::icons::TRASH)
                            })
                            .key(format!("tags-settings/delete/{}", tag.id))
                            .on_press(move |s: &mut AppState| {
                                if s.tags.settings.confirm_delete.as_deref()
                                    == Some(delete_id.as_str())
                                {
                                    super::tags::delete_tag(s, &delete_id);
                                } else {
                                    s.tags.settings.confirm_delete = Some(delete_id.clone());
                                    s.tags.settings.confirm_reset = false;
                                }
                            }),
                        ),
                );
            }
        }
    }

    let reset_label = t(if s.tags.settings.confirm_reset {
        "settings.tags.reset_confirm"
    } else {
        "settings.tags.reset"
    });
    list_group = list_group.child(rune_settings::divider(look.border)).child(
        look.row(
            &t("settings.tags.reset_hint"),
            look.small(
                &reset_label,
                if s.tags.settings.confirm_reset {
                    rune_settings::Tone::Destroy
                } else {
                    rune_settings::Tone::Soft
                },
            )
            .key("tags-settings/reset-defaults")
            .on_press(|s: &mut AppState| {
                if s.tags.settings.confirm_reset {
                    super::tags::reset_defaults(s);
                } else {
                    s.tags.settings.confirm_reset = true;
                    s.tags.settings.confirm_delete = None;
                }
            }),
        ),
    );

    col()
        .w_full()
        .gap(14.)
        .child(files_group)
        .child(visibility_group)
        .child(create_group)
        .child(list_group)
}

pub(super) fn window_view(s: &AppState, cx: &mut rune::Cx<AppState>) -> El {
    let a = s.appearance();
    let look = settings_look(a);
    cx.caption_color(look.text);
    let chrome = cx.chrome_insets();
    let title = match &s.shell.overlays.preferences {
        Some(Panel::Shortcuts) => t("app.shortcuts"),
        _ => t("app.settings"),
    };
    rune_settings::wrap_titlebar::<AppState>(
        look,
        chrome,
        rune_settings::show_controls(chrome, cx.is_full_screen()).then(|| cx.is_maximized()),
        &title,
        include_bytes!("../../../../../assets/icons/png/cajonera-64.png"),
        view(s, a),
    )
}

pub(super) fn view(s: &AppState, a: theme::Appearance) -> El {
    let p = a.palette();
    let look = settings_look(a);
    let mut form =
        rune_settings::Form::new(look, s.shell.overlays.window.choice, |s: &mut AppState| {
            &mut s.shell.overlays.window.choice
        });
    let Some(panel) = &s.shell.overlays.preferences else {
        return el();
    };
    let title = t("app.settings");
    let close = |s: &mut AppState, tx: &mut Tx| {
        s.shortcuts_recording = None;
        s.shortcuts_conflict = None;
        s.shell.overlays.preferences = None;
        crate::views::sizing::finish_preview(s);
        if s.shell.overlays.window.visible {
            tx.close_window()
        } else {
            super::keys::focus_file_view(s, tx)
        }
    };

    let footer = rune_settings::version_label(
        t_args(
            "app.version",
            &[("version", env!("CARGO_PKG_VERSION").to_owned())],
        ),
        look.muted,
        rune::Family::Sans,
    );

    match panel {
        Panel::Shortcuts => {
            let section = t("app.shortcuts");
            let toolbar = shortcuts_toolbar(s, look, &p, &s.keymap, false);
            let body = shortcuts_groups(s, look, &p, &s.keymap, false);
            let scroll = col()
                .min_h(0.)
                .grow(1.)
                .scroll(rune::ScrollSpec::default())
                .w_full()
                .gap(12.)
                .child(body);
            let content = col()
                .min_h(0.)
                .grow(1.)
                .w_full()
                .gap(10.)
                .child(toolbar)
                .child(scroll);
            let content = look.frame(
                content,
                look.bar("").child(
                    look.button(&t("common.close"), false)
                        .key("preferences/close")
                        .on_press(close),
                ),
            );
            form.finish(
                look.single(
                    &title,
                    rune_settings::Section::Shortcuts,
                    &section,
                    footer,
                    content,
                )
                .on_escape(close),
            )
        }
        Panel::Saving(_) => {
            let section = t("settings.tab.general");
            let body = look
                .group(&section)
                .key("preferences/saving")
                .py(4.)
                .child(txt(t("common.loading"), TYPE_BODY, p.text_primary.ink()));
            let content = col()
                .min_h(0.)
                .grow(1.)
                .scroll(rune::ScrollSpec::default())
                .w_full()
                .gap(14.)
                .child(body);
            let content = look.frame(
                content,
                look.bar("").child(
                    look.button(&t("common.close"), false)
                        .key("preferences/close")
                        .on_press(close),
                ),
            );
            form.finish(
                look.single(
                    &title,
                    rune_settings::Section::General,
                    &section,
                    footer,
                    content,
                )
                .on_escape(close),
            )
        }
        Panel::Settings { config: c, tab } => {
            let active_tab = *tab;
            let section_title = match active_tab {
                SettingsTab::General => t("settings.tab.general"),
                SettingsTab::Colors => t("settings.tab.appearance"),
                SettingsTab::Files => t("settings.tab.files"),
                SettingsTab::Tags => t("settings.tab.tags"),
                SettingsTab::Actions => t("settings.tab.actions"),
                SettingsTab::Shortcuts => t("app.shortcuts"),
                SettingsTab::Updates => t("settings.tab.updates"),
                SettingsTab::Security => t("settings.tab.security"),
            };

            let body = match active_tab {
                SettingsTab::General => {
                    // The label already reads in the language being picked.
                    let picked = i18n::Locale::from_tag(c.general.language.name())
                        .unwrap_or(i18n::DEFAULT_LOCALE);
                    let lang_label = i18n::t_in(picked, "settings.language");
                    let lang_select = form.select(
                        "settings-language",
                        &lang_label,
                        &i18n::SUPPORTED_LOCALES.map(i18n::Locale::endonym),
                        i18n::SUPPORTED_LOCALES
                            .iter()
                            .position(|locale| *locale == picked)
                            .unwrap_or_default(),
                        pick_language,
                    );
                    let theme_title = t("settings.theme");
                    let theme_select = form.select(
                        "settings-theme",
                        &theme_title,
                        &[
                            &t("settings.theme.system"),
                            &t("settings.theme.dark"),
                            &t("settings.theme.light"),
                            &t("settings.theme.dark_gray"),
                            &t("settings.theme.dark_legacy"),
                            &t("settings.theme.light_rose"),
                        ],
                        theme_index(c.appearance.theme),
                        pick_theme_choice,
                    );
                    let startup_title = t("settings.startup");
                    let startup_labels = SessionRestore::ALL
                        .iter()
                        .map(|choice| match choice {
                            SessionRestore::Last => t("settings.startup.last"),
                            SessionRestore::HomePage => t("home.title"),
                            SessionRestore::Home => t("nav.home"),
                            SessionRestore::Devices => t("nav.sidebar.devices"),
                            SessionRestore::Folder => folder_option(
                                c.general.session_restore == SessionRestore::Folder,
                                c.general.startup_folder.as_ref(),
                            ),
                        })
                        .collect::<Vec<_>>();
                    let startup_select = form.select(
                        "settings-startup",
                        &startup_title,
                        &startup_labels
                            .iter()
                            .map(String::as_str)
                            .collect::<Vec<_>>(),
                        SessionRestore::ALL
                            .iter()
                            .position(|choice| *choice == c.general.session_restore)
                            .unwrap_or_default(),
                        pick_startup,
                    );
                    let new_tab_title = t("settings.new_tab");
                    let folder = folder_option(
                        c.home.new_tab == NewTab::Folder,
                        c.home.new_tab_folder.as_ref(),
                    );
                    let new_tab_select = form.select(
                        "settings-new-tab",
                        &new_tab_title,
                        &[
                            &t("settings.new_tab.home"),
                            &t("settings.new_tab.current"),
                            &folder,
                        ],
                        NewTab::ALL
                            .iter()
                            .position(|choice| *choice == c.home.new_tab)
                            .unwrap_or_default(),
                        pick_new_tab,
                    );
                    let recent_title = t("settings.recent_files");
                    let mut clear_recent = look
                        .small(&t("settings.recent_files.clear"), rune_settings::Tone::Soft)
                        .key("settings.recent_files.clear");
                    clear_recent = if super::home::has_recent_files(s) {
                        clear_recent.on_press(|s: &mut AppState, _: &mut Tx| {
                            super::home::clear_recent_files(s);
                        })
                    } else {
                        clear_recent
                            .disabled(true)
                            .focusable(false)
                            .opacity(theme::OPACITY_MUTED)
                    };
                    let general = look
                        .group(&section_title)
                        .key("preferences/general")
                        .py(4.)
                        .child(look.row(&lang_label, lang_select))
                        .child(rune_settings::divider(look.border))
                        .child(look.row(&theme_title, theme_select))
                        .child(rune_settings::divider(look.border))
                        .child(look.row(&startup_title, startup_select))
                        .child(rune_settings::divider(look.border))
                        .child(look.row(&new_tab_title, new_tab_select))
                        .child(rune_settings::divider(look.border))
                        .child(look.row(&recent_title, clear_recent));
                    col()
                        .w_full()
                        .gap(14.)
                        .child(general)
                        .child(default_fm_group(
                            look,
                            &s.default_file_manager,
                            &s.termfilechooser,
                        ))
                }
                SettingsTab::Colors => {
                    let theme_title = t("settings.theme");
                    let theme_select = form.select(
                        "settings-theme",
                        &theme_title,
                        &[
                            &t("settings.theme.system"),
                            &t("settings.theme.dark"),
                            &t("settings.theme.light"),
                            &t("settings.theme.dark_gray"),
                            &t("settings.theme.dark_legacy"),
                            &t("settings.theme.light_rose"),
                        ],
                        theme_index(c.appearance.theme),
                        pick_theme_choice,
                    );
                    let renderer_title = t("settings.renderer");
                    let renderer_select = form.select(
                        "settings-renderer",
                        &renderer_title,
                        &[
                            &t("settings.renderer.auto"),
                            &t("settings.renderer.gpu"),
                            &t("settings.renderer.cpu"),
                        ],
                        c.appearance.renderer as usize,
                        |s, i| {
                            if let Some(Panel::Settings { config: d, .. }) =
                                &mut s.shell.overlays.preferences
                                && let Some(&mode) = cajonera_core::config::Renderer::ALL.get(i)
                            {
                                d.appearance.renderer = mode;
                            }
                        },
                    );

                    let current_accent = c
                        .appearance
                        .active_accent()
                        .and_then(theme::Color::parse_hex);
                    let accent_wheel = color_wheel_card(
                        "settings.accent",
                        t("settings.colors.accent"),
                        current_accent,
                        p.accent,
                        &s.accent_hex_edit,
                        match a {
                            theme::Appearance::LightRose => "#D70082",
                            theme::Appearance::Light => "#5542BA",
                            _ => "#B9A5FF",
                        },
                        false,
                        &p,
                        |s, color| {
                            let hex = color.to_hex_rgb();
                            s.accent_hex_edit = rune::TextEdit::new(hex.clone());
                            if let Some(Panel::Settings { config: d, .. }) =
                                &mut s.shell.overlays.preferences
                            {
                                d.appearance.set_active_accent(Some(hex));
                            }
                        },
                        |s| {
                            s.accent_hex_edit = rune::TextEdit::new(String::new());
                            if let Some(Panel::Settings { config: d, .. }) =
                                &mut s.shell.overlays.preferences
                            {
                                d.appearance.set_active_accent(None);
                            }
                        },
                        |s| &mut s.accent_hex_edit,
                        |s, _| {
                            let raw = s.accent_hex_edit.text.trim().to_owned();
                            if raw.is_empty() {
                                if let Some(Panel::Settings { config: d, .. }) =
                                    &mut s.shell.overlays.preferences
                                {
                                    d.appearance.set_active_accent(None);
                                }
                            } else if let Some(parsed) = theme::Color::parse_hex(&raw) {
                                let hex = parsed.to_hex_rgb();
                                s.accent_hex_edit = rune::TextEdit::new(hex.clone());
                                if let Some(Panel::Settings { config: d, .. }) =
                                    &mut s.shell.overlays.preferences
                                {
                                    d.appearance.set_active_accent(Some(hex));
                                }
                            }
                        },
                    );

                    let current_tint = c
                        .appearance
                        .background_tint
                        .as_deref()
                        .and_then(theme::Color::parse_hex);
                    let tint_wheel = color_wheel_card(
                        "settings.tint",
                        t("settings.colors.background_tint"),
                        current_tint,
                        p.bg,
                        &s.tint_hex_edit,
                        "#1E3A8A",
                        true,
                        &p,
                        |s, color| {
                            let hex = color.to_hex_rgb();
                            s.tint_hex_edit = rune::TextEdit::new(hex.clone());
                            if let Some(Panel::Settings { config: d, .. }) =
                                &mut s.shell.overlays.preferences
                            {
                                d.appearance.background_tint = Some(hex);
                            }
                        },
                        |s| {
                            s.tint_hex_edit = rune::TextEdit::new(String::new());
                            if let Some(Panel::Settings { config: d, .. }) =
                                &mut s.shell.overlays.preferences
                            {
                                d.appearance.background_tint = None;
                            }
                        },
                        |s| &mut s.tint_hex_edit,
                        |s, _| {
                            let raw = s.tint_hex_edit.text.trim().to_owned();
                            if raw.is_empty() {
                                if let Some(Panel::Settings { config: d, .. }) =
                                    &mut s.shell.overlays.preferences
                                {
                                    d.appearance.background_tint = None;
                                }
                            } else if let Some(parsed) = theme::Color::parse_hex(&raw) {
                                let hex = parsed.to_hex_rgb();
                                s.tint_hex_edit = rune::TextEdit::new(hex.clone());
                                if let Some(Panel::Settings { config: d, .. }) =
                                    &mut s.shell.overlays.preferences
                                {
                                    d.appearance.background_tint = Some(hex);
                                }
                            }
                        },
                    );

                    let backdrop_label = c
                        .appearance
                        .background_image
                        .as_deref()
                        .and_then(|raw| std::path::Path::new(raw).file_name())
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| t("settings.colors.none"));
                    let has_backdrop = c.appearance.background_image.is_some();
                    let mut backdrop_controls = row()
                        .gap(10.0)
                        .center_y()
                        .child(
                            txt(backdrop_label, TYPE_SMALL, p.text_secondary.ink())
                                .max_w(160.0)
                                .truncate(),
                        )
                        .child(
                            look.small(
                                &t("settings.colors.choose_image"),
                                rune_settings::Tone::Soft,
                            )
                            .h(28.0)
                            .key("settings.backdrop.choose")
                            .on_press(pick_backdrop_image),
                        );
                    if has_backdrop {
                        backdrop_controls = backdrop_controls.child(
                            look.small(&t("settings.colors.clear"), rune_settings::Tone::Soft)
                                .h(28.0)
                                .key("settings.backdrop.clear")
                                .on_press(|s: &mut AppState| {
                                    if let Some(Panel::Settings { config: d, .. }) =
                                        &mut s.shell.overlays.preferences
                                    {
                                        d.appearance.background_image = None;
                                    }
                                }),
                        );
                    }

                    let opacity = c.appearance.opacity;
                    let opacity_title = t("settings.colors.opacity");
                    let percent = format!("{opacity}%");
                    let kit = rune_kit::Kit::from_palette(rune_kit::PaletteSeed {
                        bg: p.surface_overlay.with_alpha(255).to_rune(),
                        fg: p.text_primary.to_rune(),
                        accent: p.accent.to_rune(),
                    });
                    let opacity_slider =
                        rune_kit::Slider::new("settings.opacity", f32::from(opacity))
                            .range(f32::from(OPACITY_MIN)..=f32::from(OPACITY_MAX))
                            .step(1.0)
                            .label(opacity_title.clone())
                            .hide_label()
                            .value_text(percent.clone())
                            .on_change_tx(|s: &mut AppState, value, done, tx| {
                                if let Some(Panel::Settings { config: d, .. }) =
                                    &mut s.shell.overlays.preferences
                                {
                                    d.appearance.opacity = value.round() as u8;
                                }
                                // Windows rebuilds the window to change its transparency,
                                // which would break a drag in progress.
                                s.opacity_dragging = !done;
                                s.sync_window_transparency();
                                tx.request_poll();
                            })
                            .build(&kit);
                    let opacity_controls = row()
                        .gap(10.0)
                        .center_y()
                        .child(opacity_slider)
                        .child(txt(percent, TYPE_SMALL, p.text_secondary.ink()).min_w(36.0));

                    col()
                        .key("preferences/colors")
                        .w_full()
                        .gap(12.0)
                        .child(
                            look.group(&t("settings.theme"))
                                .py(4.)
                                .child(look.row(&theme_title, theme_select))
                                .child(rune_settings::divider(look.border))
                                .child(look.row(&renderer_title, renderer_select))
                                .child(rune_settings::divider(look.border))
                                // Taller than a plain row: the buttons need air around them.
                                .child(
                                    look.row(
                                        &t("settings.colors.background_image"),
                                        backdrop_controls,
                                    )
                                    .py(8.0),
                                ),
                        )
                        .child(
                            look.group(&t("settings.colors.title"))
                                .py(4.)
                                .child(accent_wheel)
                                .child(rune_settings::divider(look.border))
                                .child(tint_wheel)
                                .child(rune_settings::divider(look.border))
                                .child(look.row(&opacity_title, opacity_controls)),
                        )
                        .child(crate::views::sizing::settings(s))
                }
                SettingsTab::Files => {
                    let default_view_title = t("settings.default_view");
                    let default_view = form.select(
                        "settings-default-view",
                        &default_view_title,
                        &[
                            &t("view.mode.details"),
                            &t("view.mode.list"),
                            &t("view.mode.icons"),
                            &t("view.mode.columns"),
                            &t("view.mode.photos"),
                        ],
                        DefaultView::ALL
                            .iter()
                            .position(|mode| *mode == c.views.default_mode)
                            .unwrap_or_default(),
                        |s, i| {
                            if let Some(Panel::Settings { config: d, .. }) =
                                &mut s.shell.overlays.preferences
                                && let Some(&mode) = DefaultView::ALL.get(i)
                            {
                                d.views.default_mode = mode;
                            }
                        },
                    );
                    let default_sort_title = t("settings.default_sort");
                    let sort_keys: &[SortKey] = &[
                        SortKey::Name,
                        SortKey::Size,
                        SortKey::Type,
                        SortKey::Modified,
                        SortKey::Extension,
                        SortKey::Created,
                        SortKey::Accessed,
                        #[cfg(unix)]
                        SortKey::Permissions,
                        #[cfg(unix)]
                        SortKey::Owner,
                        #[cfg(unix)]
                        SortKey::Group,
                    ];
                    let sort_labels: Vec<String> = sort_keys
                        .iter()
                        .map(|key| t(&format!("view.sort.{}", key.name())))
                        .collect();
                    let sort_label_refs: Vec<&str> =
                        sort_labels.iter().map(String::as_str).collect();
                    let default_sort = form.select(
                        "settings-default-sort",
                        &default_sort_title,
                        &sort_label_refs,
                        sort_keys
                            .iter()
                            .position(|key| *key == c.views.default_sort)
                            .unwrap_or_default(),
                        |s, i| {
                            const KEYS: &[SortKey] = &[
                                SortKey::Name,
                                SortKey::Size,
                                SortKey::Type,
                                SortKey::Modified,
                                SortKey::Extension,
                                SortKey::Created,
                                SortKey::Accessed,
                                #[cfg(unix)]
                                SortKey::Permissions,
                                #[cfg(unix)]
                                SortKey::Owner,
                                #[cfg(unix)]
                                SortKey::Group,
                            ];
                            if let Some(Panel::Settings { config: d, .. }) =
                                &mut s.shell.overlays.preferences
                                && let Some(&key) = KEYS.get(i)
                            {
                                d.views.default_sort = key;
                            }
                        },
                    );
                    let sort_dir_title = t("settings.default_sort_direction");
                    let sort_dir = form.select(
                        "settings-default-sort-direction",
                        &sort_dir_title,
                        &[&t("view.sort.ascending"), &t("view.sort.descending")],
                        SortDirection::ALL
                            .iter()
                            .position(|dir| *dir == c.views.default_sort_direction)
                            .unwrap_or_default(),
                        |s, i| {
                            if let Some(Panel::Settings { config: d, .. }) =
                                &mut s.shell.overlays.preferences
                                && let Some(&dir) = SortDirection::ALL.get(i)
                            {
                                d.views.default_sort_direction = dir;
                            }
                        },
                    );
                    let click_mode_title = t("settings.click_mode");
                    let click_mode = form.select(
                        "settings-click-mode",
                        &click_mode_title,
                        &[
                            &t("settings.click_mode.double"),
                            &t("settings.click_mode.single"),
                        ],
                        ClickMode::ALL
                            .iter()
                            .position(|mode| *mode == c.navigation.click_mode)
                            .unwrap_or_default(),
                        |s, i| {
                            if let Some(Panel::Settings { config: d, .. }) =
                                &mut s.shell.overlays.preferences
                                && let Some(&mode) = ClickMode::ALL.get(i)
                            {
                                d.navigation.click_mode = mode;
                            }
                        },
                    );
                    let click_area_title = t("settings.click_area");
                    let click_area = form.select(
                        "settings-click-area",
                        &click_area_title,
                        &[
                            &t("settings.click_area.row"),
                            &t("settings.click_area.name"),
                        ],
                        ClickArea::ALL
                            .iter()
                            .position(|area| *area == c.navigation.click_area)
                            .unwrap_or_default(),
                        |s, i| {
                            if let Some(Panel::Settings { config: d, .. }) =
                                &mut s.shell.overlays.preferences
                                && let Some(&area) = ClickArea::ALL.get(i)
                            {
                                d.navigation.click_area = area;
                            }
                        },
                    );
                    let bg_double_click_title = t("settings.background_double_click");
                    let bg_double_click = form.select(
                        "settings-background-double-click",
                        &bg_double_click_title,
                        &[
                            &t("settings.background_double_click.none"),
                            &t("settings.background_double_click.open_terminal"),
                        ],
                        BackgroundDoubleClick::ALL
                            .iter()
                            .position(|action| *action == c.navigation.background_double_click)
                            .unwrap_or_default(),
                        |s, i| {
                            if let Some(Panel::Settings { config: d, .. }) =
                                &mut s.shell.overlays.preferences
                                && let Some(&action) = BackgroundDoubleClick::ALL.get(i)
                            {
                                d.navigation.background_double_click = action;
                            }
                        },
                    );
                    let folder_sizes_title = t("settings.folder_sizes");
                    let sizes = form.select(
                        "settings-folder-sizes",
                        &folder_sizes_title,
                        &[&t("sizes.off"), &t("sizes.manual"), &t("sizes.smart")],
                        c.appearance.folder_sizes as usize,
                        |s, i| {
                            if let Some(Panel::Settings { config: d, .. }) =
                                &mut s.shell.overlays.preferences
                            {
                                d.appearance.folder_sizes =
                                    cajonera_core::config::FolderSizes::ALL[i];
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
                                    if let Some(Panel::Settings { config: d, .. }) =
                                        &mut s.shell.overlays.preferences
                                    {
                                        change(d)
                                    }
                                }),
                        )
                    };
                    let views_group = look
                        .group(&t("settings.group.views"))
                        .key("preferences/files/views")
                        .py(4.)
                        .child(look.row(&default_view_title, default_view))
                        .child(rune_settings::divider(look.border))
                        .child(look.row(&default_sort_title, default_sort))
                        .child(rune_settings::divider(look.border))
                        .child(look.row(&sort_dir_title, sort_dir))
                        .child(rune_settings::divider(look.border))
                        .child(option(
                            "settings.folders_first",
                            c.appearance.folders_first,
                            |c| c.appearance.folders_first = !c.appearance.folders_first,
                        ))
                        .child(rune_settings::divider(look.border))
                        .child(look.row(&folder_sizes_title, sizes))
                        .child(rune_settings::divider(look.border))
                        .child(option(
                            "settings.show_hidden",
                            c.appearance.show_hidden,
                            |c| c.appearance.show_hidden = !c.appearance.show_hidden,
                        ))
                        .child(rune_settings::divider(look.border))
                        .child(folder_views_row(s, look));

                    let behavior_group = look
                        .group(&t("settings.group.behavior"))
                        .key("preferences/files/behavior")
                        .py(4.)
                        .child(look.row(&click_mode_title, click_mode))
                        .child(rune_settings::divider(look.border))
                        .child(look.row(&click_area_title, click_area))
                        .child(rune_settings::divider(look.border))
                        .child(look.row(&bg_double_click_title, bg_double_click))
                        .child(rune_settings::divider(look.border))
                        .child(terminal_row(s, look, &p))
                        .child(rune_settings::divider(look.border))
                        .child(option(
                            "settings.confirm_trash",
                            c.operations.confirm_trash,
                            |c| c.operations.confirm_trash = !c.operations.confirm_trash,
                        ))
                        .child(rune_settings::divider(look.border))
                        .child(option(
                            "settings.verify_after_copy",
                            c.operations.verify_after_copy,
                            |c| {
                                c.operations.verify_after_copy = !c.operations.verify_after_copy;
                            },
                        ))
                        .child(rune_settings::divider(look.border))
                        .child(option(
                            "settings.search_recursive",
                            c.search.recursive_default,
                            |c| c.search.recursive_default = !c.search.recursive_default,
                        ))
                        .child(rune_settings::divider(look.border))
                        .child(learn_order_row(s, c, look));

                    col()
                        .key("preferences/files")
                        .w_full()
                        .gap(14.)
                        .child(views_group)
                        .child(behavior_group)
                }
                SettingsTab::Tags => tags_settings_body(s, c, look, &p),
                SettingsTab::Actions => super::custom_actions::settings_body(s, look, &p),
                SettingsTab::Shortcuts => {
                    let draft_keymap =
                        cajonera_core::config::ResolvedKeymap::from_config(&c.keymap);
                    shortcuts_groups(s, look, &p, &draft_keymap, true)
                }
                SettingsTab::Security => super::secret::settings_body(s, a),
                SettingsTab::Updates => updates_group(
                    look,
                    &section_title,
                    rune_updater::status(),
                    rune_updater::ready().map(|version| version.to_string()),
                    s.windows.can_restart(),
                ),
            };

            let scroll_body = col()
                .min_h(0.)
                .grow(1.)
                .scroll(rune::ScrollSpec::default())
                .w_full()
                .gap(14.)
                .child(body);
            let tab_body = if active_tab == SettingsTab::Shortcuts {
                let draft_keymap = cajonera_core::config::ResolvedKeymap::from_config(&c.keymap);
                col()
                    .min_h(0.)
                    .grow(1.)
                    .w_full()
                    .gap(10.)
                    .child(shortcuts_toolbar(s, look, &p, &draft_keymap, true))
                    .child(scroll_body)
            } else {
                scroll_body
            };
            let framed = look.confirm_labeled(
                tab_body,
                [&t("common.cancel"), &t("common.ok")],
                "preferences/close",
                "preferences/save",
                close,
                save,
            );

            let nav = col()
                .w_full()
                .px(8.)
                .gap(2.)
                .child(
                    look.nav_item(
                        rune_settings::Section::General,
                        &t("settings.tab.general"),
                        active_tab == SettingsTab::General,
                    )
                    .key("settings-tab/general")
                    .on_press(|s: &mut AppState| switch_tab(s, SettingsTab::General)),
                )
                .child(
                    look.nav_item(
                        rune_settings::Section::Appearance,
                        &t("settings.tab.appearance"),
                        active_tab == SettingsTab::Colors,
                    )
                    .key("settings-tab/colors")
                    .on_press(|s: &mut AppState| switch_tab(s, SettingsTab::Colors)),
                )
                .child(
                    look.nav_item(
                        rune_settings::Section::Files,
                        &t("settings.tab.files"),
                        active_tab == SettingsTab::Files,
                    )
                    .key("settings-tab/files")
                    .on_press(|s: &mut AppState| switch_tab(s, SettingsTab::Files)),
                )
                .child(
                    look.nav_item(
                        rune_settings::Section::Tags,
                        &t("settings.tab.tags"),
                        active_tab == SettingsTab::Tags,
                    )
                    .key("settings-tab/tags")
                    .on_press(|s: &mut AppState| switch_tab(s, SettingsTab::Tags)),
                )
                .child(
                    look.nav_item(
                        rune_settings::Section::Actions,
                        &t("settings.tab.actions"),
                        active_tab == SettingsTab::Actions,
                    )
                    .key("settings-tab/actions")
                    .on_press(|s: &mut AppState| switch_tab(s, SettingsTab::Actions)),
                )
                .child(
                    look.nav_item(
                        rune_settings::Section::Shortcuts,
                        &t("app.shortcuts"),
                        active_tab == SettingsTab::Shortcuts,
                    )
                    .key("settings-tab/shortcuts")
                    .on_press(|s: &mut AppState| switch_tab(s, SettingsTab::Shortcuts)),
                )
                .child(
                    look.nav_item(
                        rune_settings::Section::Updates,
                        &t("settings.tab.updates"),
                        active_tab == SettingsTab::Updates,
                    )
                    .key("settings-tab/updates")
                    .on_press(|s: &mut AppState| switch_tab(s, SettingsTab::Updates)),
                )
                .child(
                    look.nav_item(
                        rune_settings::Section::Security,
                        &t("settings.tab.security"),
                        active_tab == SettingsTab::Security,
                    )
                    .key("settings-tab/security")
                    .on_press(|s: &mut AppState| switch_tab(s, SettingsTab::Security)),
                );

            let side = look
                .side(&title)
                .child(nav)
                .child(el().grow(1.).min_h(0.))
                .child(footer);

            let main_col = rune_settings::content()
                .w(0.)
                .child(
                    rune::text(section_title)
                        .font(rune_settings::TITLE.family(look.family))
                        .color(look.text),
                )
                .child(framed);

            form.finish(
                rune_settings::layout(side, main_col, look.border)
                    .fill(look.background)
                    .key_layer(capture_shortcut_key)
                    .on_escape(close),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Env;

    type Shown = (Option<rune_updater::Status>, Option<&'static str>, bool);

    thread_local! {
        // Rune takes the view as a plain function, so the arguments travel here.
        static SHOWN: std::cell::Cell<Shown> = const { std::cell::Cell::new((None, None, true)) };
    }

    fn updates(
        phase: rune_updater::Phase,
        ready: Option<&'static str>,
        idle: bool,
    ) -> rune::Runtime<AppState> {
        let status = rune_updater::Status {
            automatic: true,
            on_quit: false,
            phase,
        };
        updates_runtime(Some(status), ready, idle)
    }

    fn updates_runtime(
        status: Option<rune_updater::Status>,
        ready: Option<&'static str>,
        idle: bool,
    ) -> rune::Runtime<AppState> {
        SHOWN.set((status, ready, idle));
        let size = (580., 420.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "Cajonera",
            size,
            AppState::default,
            |_, _| {
                let look = rune_settings::Look {
                    family: rune::Family::Sans,
                    background: rune::Color::BLACK,
                    surface: rune::Color::BLACK,
                    text: rune::Color::WHITE,
                    muted: rune::Color::WHITE,
                    accent: rune::Color::WHITE,
                    on_accent: rune::Color::BLACK,
                    danger: rune::Color::BLACK,
                    border: rune::Color::WHITE,
                };
                let (status, ready, idle) = SHOWN.get();
                updates_group(look, "Updates", status, ready.map(str::to_owned), idle)
            },
        ))
        .headless_runtime(size, Env::new(true, 1.));
        let _ = rt.frame(0.0);
        rt
    }

    #[test]
    fn a_copy_that_cannot_update_itself_explains_it_and_offers_no_actions() {
        let rt = updates_runtime(None, None, true);
        assert!(rt.find("settings-updates/hint").is_some());
        for key in [
            "settings-updates/check",
            "settings-updates/restart",
            "settings.updates.automatic",
            "settings.updates.on_quit",
        ] {
            assert!(rt.find(key).is_none(), "{key} must not show");
        }
    }

    #[test]
    fn a_managed_copy_can_check_and_change_both_options() {
        use rune_updater::Phase as Update;
        for phase in [
            Update::Idle,
            Update::Checking,
            Update::Current,
            Update::Error,
        ] {
            let rt = updates(phase, None, true);
            assert!(rt.find("settings-updates/check").is_some(), "{phase:?}");
            assert!(rt.find("settings-updates/restart").is_none(), "{phase:?}");
            assert!(rt.find("settings.updates.automatic").is_some());
            assert!(rt.find("settings.updates.on_quit").is_some());
        }
    }

    #[test]
    fn a_ready_version_offers_the_restart_instead_of_the_check() {
        use rune_updater::Phase as Update;
        // A failed attempt keeps the downloaded version available.
        for phase in [Update::Ready, Update::Error] {
            let rt = updates(phase, Some("9.9.9"), true);
            assert!(rt.find("settings-updates/restart").is_some(), "{phase:?}");
            assert!(rt.find("settings-updates/check").is_none(), "{phase:?}");
        }
    }

    #[test]
    fn running_operations_disable_the_restart() {
        let mut rt = updates(rune_updater::Phase::Ready, Some("9.9.9"), false);
        rt.update(|_, tx| tx.focus("settings-updates/restart", true));
        let _ = rt.frame(0.0);
        assert_ne!(rt.presented_focus_key(), Some("settings-updates/restart"));
        let mut rt = updates(rune_updater::Phase::Ready, Some("9.9.9"), true);
        rt.update(|_, tx| tx.focus("settings-updates/restart", true));
        let _ = rt.frame(0.0);
        assert_eq!(rt.presented_focus_key(), Some("settings-updates/restart"));
    }

    #[test]
    fn default_file_manager_requires_confirmation_before_showing_accept() {
        let size = (580., 420.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "Cajonera",
            size,
            || {
                let mut s = AppState::default();
                s.default_file_manager.current = Some(false);
                s
            },
            |s, _| {
                let look = rune_settings::Look {
                    family: rune::Family::Sans,
                    background: rune::Color::BLACK,
                    surface: rune::Color::BLACK,
                    text: rune::Color::WHITE,
                    muted: rune::Color::WHITE,
                    accent: rune::Color::WHITE,
                    on_accent: rune::Color::BLACK,
                    danger: rune::Color::BLACK,
                    border: rune::Color::WHITE,
                };
                default_fm_group(look, &s.default_file_manager, &s.termfilechooser)
            },
        ))
        .headless_runtime(size, Env::new(true, 1.));
        let _ = rt.frame(0.0);
        assert!(rt.find("default-fm/action").is_some());
        assert!(rt.find("default-fm/accept").is_none());
        rt.update(|s, _| s.default_file_manager.confirming = true);
        let _ = rt.frame(0.0);
        assert!(rt.find("default-fm/confirm").is_some());
        assert!(rt.find("default-fm/accept").is_some());
        rt.update(|s, _| {
            s.default_file_manager.current = Some(true);
            s.default_file_manager.confirming = false;
        });
        let _ = rt.frame(0.0);
        assert!(rt.find("default-fm/action").is_some());
        assert!(rt.find("default-fm/accept").is_none());

        // "Show in folder" exists only where the system has that service.
        assert!(rt.find("show-in-folder/action").is_none());
        for (current, show, offered) in [
            (true, ShowInFolder::Off, true),
            (true, ShowInFolder::Waiting, true),
            (false, ShowInFolder::On, true),
            (false, ShowInFolder::Off, false),
        ] {
            rt.update(|s, _| {
                s.default_file_manager.current = Some(current);
                s.default_file_manager.show = Some(show);
            });
            let _ = rt.frame(0.0);
            assert_eq!(
                rt.find("show-in-folder/action").is_some(),
                offered,
                "default {current}, {show:?}"
            );
        }
        rt.update(|s, _| s.default_file_manager.confirming = true);
        let _ = rt.frame(0.0);
        assert!(
            rt.find("default-fm/confirm-show").is_some(),
            "the question says what else changes"
        );

        // Only Windows has the Win+E shortcut, whoever is the default file manager.
        assert!(rt.find("win-e/action").is_none());
        for background in [false, true] {
            rt.update(|s, _| {
                s.default_file_manager.confirming = false;
                s.default_file_manager.win_e = Some(WinE {
                    on: false,
                    background,
                });
            });
            let _ = rt.frame(0.0);
            assert!(rt.find("win-e/action").is_some());
            assert_eq!(
                rt.find("win-e/background").is_some(),
                background,
                "the background process is announced before it is turned on"
            );
        }
    }

    fn shortcuts_settings_runtime() -> rune::Runtime<AppState> {
        let size = (800., 640.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "Cajonera",
            size,
            || {
                let mut s = AppState::default();
                open_at(&mut s, true, SettingsTab::Shortcuts);
                s
            },
            |s, _| view(s, theme::Appearance::Dark),
        ))
        .headless_runtime(size, Env::new(true, 1.));
        let _ = rt.frame(0.0);
        rt
    }

    #[test]
    fn shortcuts_tab_renders_categorized_groups_and_filters() {
        let mut rt = shortcuts_settings_runtime();
        for group in cajonera_core::config::ShortcutGroup::ALL {
            let key = format!("preferences/shortcuts/{}", group.label_key());
            assert!(rt.find(&key).is_some(), "missing group {key}");
        }
        assert!(rt.find("shortcuts/filter").is_some());
        assert!(rt.find("shortcuts/reset-all").is_some());

        // Filter to a specific shortcut by chord.
        rt.update(|s, _| s.shortcuts_filter = rune::TextEdit::new("F4".to_owned()));
        let _ = rt.frame(0.0);
        assert!(rt.find("shortcut/ops.open_terminal").is_some());
        assert!(rt.find("shortcut/tabs.new").is_none());

        // Non-matching filter shows the empty state.
        rt.update(|s, _| s.shortcuts_filter = rune::TextEdit::new("zzzz-no-match".to_owned()));
        let _ = rt.frame(0.0);
        assert!(rt.find("shortcuts/empty").is_some());
    }

    #[test]
    fn shortcuts_editor_records_detects_conflicts_and_resets() {
        use cajonera_core::config::{KeyChord, KeyCode, KeyMods, ShortcutAction};

        let mut rt = shortcuts_settings_runtime();

        // Start recording OpenTerminal and press Ctrl+Alt+T.
        rt.update(|s, _| s.shortcuts_recording = Some(ShortcutAction::OpenTerminal));
        let _ = rt.frame(0.0);
        rt.key(rune::KeyEvent {
            key: Key::Command('t'),
            mods: rune::Mods::CTRL.union(rune::Mods::ALT),
        });
        let _ = rt.frame(0.0);

        assert_eq!(rt.state.shortcuts_recording, None);
        assert_eq!(rt.state.shortcuts_conflict, None);
        let Panel::Settings { config, .. } = rt
            .state
            .shell
            .overlays
            .preferences
            .as_ref()
            .expect("settings still open")
        else {
            panic!("expected settings panel");
        };
        assert_eq!(
            config
                .keymap
                .overrides
                .get("ops.open_terminal")
                .map(String::as_str),
            Some("ctrl+alt+t")
        );
        assert!(rt.find("shortcut-reset/ops.open_terminal").is_some());

        // Conflict: trying to bind NewTab to ctrl+alt+t shows conflict banner and keeps recording.
        rt.update(|s, _| s.shortcuts_recording = Some(ShortcutAction::NewTab));
        let _ = rt.frame(0.0);
        rt.key(rune::KeyEvent {
            key: Key::Command('t'),
            mods: rune::Mods::CTRL.union(rune::Mods::ALT),
        });
        let _ = rt.frame(0.0);
        assert_eq!(rt.state.shortcuts_recording, Some(ShortcutAction::NewTab));
        assert!(rt.state.shortcuts_conflict.is_some());
        assert!(rt.find("shortcuts/conflict").is_some());

        // Escape cancels recording without closing the Settings panel.
        rt.key(rune::KeyEvent {
            key: Key::Escape,
            mods: rune::Mods::NONE,
        });
        let _ = rt.frame(0.0);
        assert_eq!(rt.state.shortcuts_recording, None);
        assert_eq!(rt.state.shortcuts_conflict, None);
        assert!(rt.state.shell.overlays.preferences.is_some());

        // Verify chord_from_event matches expected chord.
        assert_eq!(
            super::keys::chord_from_event(&rune::KeyEvent {
                key: Key::Function(4),
                mods: rune::Mods::NONE,
            }),
            Some(KeyChord::new(KeyMods::NONE, KeyCode::Function(4)))
        );
    }

    #[test]
    fn files_tab_exposes_views_sorting_click_mode_and_trash_confirmation() {
        let size = (800., 760.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "Cajonera",
            size,
            || {
                let mut s = AppState::default();
                open_at(&mut s, true, SettingsTab::Files);
                s
            },
            |s, _| view(s, theme::Appearance::Dark),
        ))
        .headless_runtime(size, Env::new(true, 1.));
        let _ = rt.frame(0.0);

        for key in [
            "preferences/files/views",
            "preferences/files/behavior",
            "settings-default-view-value",
            "settings-default-sort-value",
            "settings-default-sort-direction-value",
            "settings.folders_first",
            "settings-click-mode-value",
            "settings-click-area-value",
            "settings-background-double-click-value",
            "settings.terminal",
            "settings.terminal.detect",
            "settings.confirm_trash",
            "settings.show_hidden",
            "settings.search_recursive",
            "settings.learn_order",
            "settings.learn_order.clear",
        ] {
            assert!(rt.find(key).is_some(), "missing Files tab control {key}");
        }

        // Toggle confirm_trash via the settings control.
        rt.update(|_, tx| tx.focus("settings.confirm_trash", true));
        let _ = rt.frame(0.0);
        rt.key(rune::KeyEvent {
            key: Key::Enter,
            mods: rune::Mods::NONE,
        });
        let _ = rt.frame(0.0);

        let Panel::Settings { config, .. } = rt
            .state
            .shell
            .overlays
            .preferences
            .as_ref()
            .expect("settings open")
        else {
            panic!("expected settings panel");
        };
        assert!(config.operations.confirm_trash);
    }

    #[test]
    fn terminal_field_edits_the_draft_and_empty_means_automatic() {
        fn terminal(s: &AppState) -> &str {
            let Some(Panel::Settings { config, .. }) = &s.shell.overlays.preferences else {
                panic!("expected settings panel");
            };
            &config.navigation.terminal
        }
        let mut s = AppState::default();
        open_at(&mut s, true, SettingsTab::Files);
        assert_eq!(s.terminal_edit.text, "");
        assert_eq!(terminal(&s), "auto");

        s.terminal_edit = rune::TextEdit::new("  wt -d %d ".to_owned());
        sync_terminal_draft(&mut s);
        assert_eq!(terminal(&s), "wt -d %d");

        s.terminal_edit = rune::TextEdit::new("  ".to_owned());
        sync_terminal_draft(&mut s);
        assert_eq!(terminal(&s), "auto");
    }

    #[test]
    fn tags_tab_renders_create_list_and_inline_editor() {
        let size = (800., 640.);
        let mut rt = rune::App::new(rune::AppSpec::new(
            "Cajonera",
            size,
            || {
                let mut s = AppState::default();
                super::tags::install(
                    &mut s,
                    cajonera_core::tags::TagLibrary::with_defaults(),
                    cajonera_core::tags::RecentFolders::default(),
                );
                open_at(&mut s, true, SettingsTab::Tags);
                s
            },
            |s, _| view(s, theme::Appearance::Dark),
        ))
        .headless_runtime(size, Env::new(true, 1.));
        let _ = rt.frame(0.0);

        assert!(rt.find("settings-tab/tags").is_some());
        assert!(rt.find("preferences/tags/visibility").is_some());
        assert!(rt.find("preferences/tags/create").is_some());
        assert!(rt.find("preferences/tags/list").is_some());
        assert!(rt.find("tags-settings/new-name").is_some());
        assert!(rt.find("tags-settings/new-color/wheel").is_some());
        assert!(rt.find("tags-settings/row/red").is_some());
        assert!(rt.find("tags-settings/reset-defaults").is_some());

        // Opening the inline editor swaps the row for the editor controls.
        rt.update(|s, _| s.tags.settings.begin_edit("red", "Red", "#F43F5E"));
        let _ = rt.frame(0.0);
        assert!(rt.find("tags-settings/editor/red").is_some());
        assert!(rt.find("tags-settings/edit-name").is_some());
        assert!(rt.find("tags-settings/edit-color/wheel").is_some());
        assert!(rt.find("tags-settings/edit-save").is_some());
    }

    #[test]
    fn saving_default_view_updates_open_panes_and_preserves_saved_folder_views() {
        use cajonera_core::config::ConfigFile;
        use cajonera_core::folder_views::{FolderLook, ViewOrigin};
        use cajonera_core::{PaneFolderView, SortSpec, ViewMode};
        use std::path::PathBuf;

        let mut s = AppState::default();
        let initial = ConfigFile::from_source(
            PathBuf::from("config.toml"),
            "[views]\ndefault_mode = \"details\"\n",
        );
        s.config = Some(initial);

        s.workspace
            .open_tab(PathBuf::from("/tmp/normal"), ViewMode::Details);
        let normal_pane = s.active_pane_id().unwrap();
        s.workspace
            .open_tab(PathBuf::from("/tmp/saved"), ViewMode::List);
        let saved_pane = s.active_pane_id().unwrap();

        let mut normal_files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
        normal_files.set_mode(ViewMode::Details);
        s.files.insert(normal_pane, normal_files);

        let mut saved_files = crate::views::files::FilesPane::new(theme::Appearance::Dark);
        saved_files.set_mode(ViewMode::List);
        s.files.insert(saved_pane, saved_files);

        let saved_look = FolderLook {
            spacing: None,
            mode: ViewMode::List,
            sort: SortSpec::default(),
            icon_size: 48,
            group_by_kind: false,
        };
        let normal_look = FolderLook {
            spacing: None,
            mode: ViewMode::Details,
            ..saved_look
        };
        if let Some(pane) = s.pane_mut(saved_pane) {
            pane.folder_view = PaneFolderView {
                origin: ViewOrigin::Own,
                applied: Some(saved_look),
                normal: Some(normal_look),
            };
        }

        let updated = ConfigFile::from_source(
            PathBuf::from("config.toml"),
            "[views]\ndefault_mode = \"icons\"\n",
        );
        apply_saved_config(&mut s, updated);

        assert_eq!(s.pane(normal_pane).unwrap().view, ViewMode::Grid);
        assert_eq!(s.files.get(&normal_pane).unwrap().mode(), ViewMode::Grid);
        assert_eq!(s.pane(saved_pane).unwrap().view, ViewMode::List);
        assert_eq!(s.files.get(&saved_pane).unwrap().mode(), ViewMode::List);
        assert_eq!(
            s.pane(saved_pane).unwrap().folder_view.normal.unwrap().mode,
            ViewMode::Grid
        );

        // Changing an unrelated setting must not override a manual view switch.
        if let Some(pane) = s.pane_mut(normal_pane) {
            pane.view = ViewMode::Columns;
        }
        s.files
            .get_mut(&normal_pane)
            .unwrap()
            .set_mode(ViewMode::Columns);
        let unrelated = ConfigFile::from_source(
            PathBuf::from("config.toml"),
            "[views]\ndefault_mode = \"icons\"\n[operations]\nconfirm_trash = true\n",
        );
        apply_saved_config(&mut s, unrelated);
        assert_eq!(s.pane(normal_pane).unwrap().view, ViewMode::Columns);
        assert_eq!(s.files.get(&normal_pane).unwrap().mode(), ViewMode::Columns);
    }
}
