//! Cajonera Secret Folders UI: the in-tab unlock screen, the unlocked
//! pane banner, the encrypt/decrypt passphrase dialog, and the
//! Settings → Security body. All cryptography lives in the core
//! (`cajonera_core::secret` over the vendored engine); this module
//! only collects passphrases into secure fields and routes commands.

use std::path::PathBuf;
use std::time::Instant;

use cajonera_core::Command;
use cajonera_core::SecretPassword;
use rune::{El, TextEdit, Tx, col, el, row};

use super::layout::text_button;
use super::network_connect::secure_text_edit;
use super::{Ink, glyph, icons, settings_look, txt};
use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_HEADING, TYPE_SMALL};

/// Per-pane unlock prompt state (one per locked Secret tab).
#[derive(Clone, Debug)]
pub struct SecretPrompt {
    pub root: PathBuf,
    pub password: TextEdit,
    pub error: Option<String>,
    pub busy: bool,
}

impl SecretPrompt {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            password: secure_text_edit(),
            error: None,
            busy: false,
        }
    }
}

/// Activity bookkeeping for one unlocked pane's session.
#[derive(Clone, Debug)]
pub struct SecretActivity {
    /// Vault root (diagnostics/future per-vault policy).
    #[allow(dead_code)]
    pub root: PathBuf,
    pub unlocked_at: Instant,
    pub last_activity: Instant,
}

/// First-time setup stage shown in Settings → Security while no
/// encryption key exists yet. Resets to `Intro` whenever Settings
/// opens, so reopening never resumes a half-finished setup.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SecretSetupStage {
    #[default]
    Intro,
    Confirm,
    Form,
}

/// Stage transitions for the setup flow. None of these touch key
/// material: generation happens only in [`submit_setup`] after the
/// user explicitly confirms and submits the form.
pub(crate) fn begin_setup(s: &mut AppState) {
    s.secret_setup_stage = SecretSetupStage::Confirm;
}

pub(crate) fn confirm_setup(s: &mut AppState) {
    s.secret_setup_stage = SecretSetupStage::Form;
    reset_setup_fields(s);
}

pub(crate) fn cancel_setup(s: &mut AppState) {
    s.secret_setup_stage = SecretSetupStage::Intro;
    s.secret_setup_running = false;
    reset_setup_fields(s);
}

fn reset_setup_fields(s: &mut AppState) {
    s.secret_setup_password = secure_text_edit();
    s.secret_setup_confirm = secure_text_edit();
    s.secret_setup_show_password = false;
    s.secret_setup_show_confirm = false;
    s.secret_setup_status = None;
}

pub(crate) fn toggle_setup_password(s: &mut AppState) {
    s.secret_setup_show_password = !s.secret_setup_show_password;
    let show = s.secret_setup_show_password;
    s.secret_setup_password.set_secure(!show);
}

pub(crate) fn toggle_setup_confirm(s: &mut AppState) {
    s.secret_setup_show_confirm = !s.secret_setup_show_confirm;
    let show = s.secret_setup_show_confirm;
    s.secret_setup_confirm.set_secure(!show);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretOpKind {
    Encrypt,
    Decrypt,
}

/// Modal passphrase dialog for permanent Encrypt/Decrypt actions.
#[derive(Clone, Debug)]
pub struct SecretOpDialog {
    pub kind: SecretOpKind,
    pub path: PathBuf,
    pub password: TextEdit,
    pub error: Option<String>,
    pub show_password: bool,
}

pub(crate) fn toggle_op_password(s: &mut AppState) {
    if let Some(dialog) = s.shell.overlays.secret_op.as_mut() {
        dialog.show_password = !dialog.show_password;
        let show = dialog.show_password;
        dialog.password.set_secure(!show);
    }
}

/// MIME essence of a vault entry path: the listing entry's detected
/// MIME (from its original name) when known, else by extension.
pub(crate) fn mime_for(s: &AppState, path: &std::path::Path) -> String {
    if let Some(files) = s.files_pane()
        && let Some(entry) = files.entries().iter().find(|entry| entry.path() == path)
        && let Some(mime) = &entry.mime
    {
        return mime.mime.to_string();
    }
    mime_guess::from_path(path)
        .first()
        .map(|mime| mime.essence_str().to_owned())
        .unwrap_or_else(|| "application/octet-stream".to_owned())
}

/// Route an Open With choice for a Secret Folder file through the
/// protected cache: the core decrypts + verifies the cache file and
/// launches `desktop_id` on it (recording it as default first when
/// `set_default`). Returns false when `path` is not in a Secret pane,
/// so normal files keep the existing launch path untouched.
pub(crate) fn try_secret_open_with(
    s: &mut AppState,
    path: &std::path::Path,
    desktop_id: String,
    set_default: bool,
) -> bool {
    let Some(pane) = s.active_pane_id() else {
        return false;
    };
    let Some((root, original)) = s.secret_of(pane, path) else {
        return false;
    };
    let mime = mime_for(s, path);
    let config_home = s
        .paths
        .as_ref()
        .and_then(|paths| paths.config_dir().parent().map(std::path::PathBuf::from));
    s.touch_secret(pane);
    s.send(cajonera_core::Command::SecretOpenEntry {
        pane,
        root,
        original,
        preview: false,
        app: Some(cajonera_core::SecretAppChoice {
            desktop_id,
            mime,
            set_default,
        }),
        config_home,
    });
    true
}

/// Whether first-time setup has happened (key file present).
pub fn is_set_up() -> bool {
    cajonera_core::secret::default_key_path().is_some_and(|key| key.is_file())
}

fn folder_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Submit the active pane's unlock prompt. Used by the Unlock button
/// and by Enter in the password field (`on_submit`).
pub(crate) fn submit_unlock(s: &mut AppState, tx: &mut Tx) {
    let _ = tx;
    let Some(pane) = s.active_pane_id() else {
        return;
    };
    let Some(prompt) = s.secret_prompts.get_mut(&pane) else {
        return;
    };
    if prompt.busy {
        return;
    }
    let password = prompt.password.text.clone();
    if password.is_empty() {
        prompt.error = Some(t("secret.password_empty"));
        return;
    }
    prompt.busy = true;
    prompt.error = None;
    prompt.password = secure_text_edit();
    let root = prompt.root.clone();
    s.send(Command::SecretUnlock {
        pane,
        root,
        password: SecretPassword(password),
    });
}

/// Cancel the active pane's unlock prompt by closing its tab.
pub(crate) fn cancel_unlock(s: &mut AppState) {
    let Some(pane) = s.active_pane_id() else {
        return;
    };
    s.secret_prompts.remove(&pane);
    let tab_id = s
        .workspace
        .groups()
        .iter()
        .flat_map(|group| group.tabs.iter())
        .find(|tab| tab.pane.id == pane)
        .map(|tab| tab.id.0.to_string());
    if let Some(id) = tab_id {
        s.close_tab(id);
    }
}

/// Lock the active pane's Secret Folder session (core deletes its
/// cache and answers `SecretLocked`, which navigates the pane).
pub(crate) fn lock_active(s: &mut AppState) {
    if let Some(pane) = s.active_pane_id() {
        s.send(Command::SecretLock { pane });
    }
}

/// The in-tab unlock screen for one locked Secret pane.
pub fn unlock_view(s: &AppState, pane_id: u32, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let pane = cajonera_core::PaneId(pane_id);
    let Some(prompt) = s.secret_prompts.get(&pane) else {
        return col().key(format!("secret-unlock/{pane_id}"));
    };
    let name = folder_name(&prompt.root);
    let field = rune::text_input(&prompt.password, rune_settings::BODY.family(look.family))
        .key(format!("secret-unlock/password-{pane_id}"))
        .single_line()
        .w_full()
        .h(34.0)
        .px(10.0)
        .color(look.text)
        .label(t("secret.unlock.password"))
        .focus_ring(1.0, 1.0, look.accent)
        .on_edit_opt(move |st: &mut AppState| {
            let pane = cajonera_core::PaneId(pane_id);
            Some(&mut st.secret_prompts.get_mut(&pane)?.password)
        })
        .on_submit(submit_unlock);

    let mut form = col()
        .key(format!("secret-unlock/{pane_id}/form"))
        .w(320.0)
        .max_w_full()
        .gap(10.0)
        .center()
        .child(glyph(&icons::LOCK, 34.0, p.text_secondary.ink()))
        .child(txt(
            t("secret.unlock.title"),
            TYPE_HEADING,
            p.text_primary.ink(),
        ))
        .child(txt(name.clone(), TYPE_BODY, p.text_secondary.ink()))
        .child(field);
    if let Some(error) = &prompt.error {
        form = form.child(txt(error.clone(), TYPE_SMALL, p.danger.ink()));
    }
    form = form.child(
        row()
            .key(format!("secret-unlock/{pane_id}/buttons"))
            .gap(8.0)
            .child(
                text_button(
                    t("common.cancel"),
                    appearance,
                    false,
                    |st: &mut AppState, _tx: &mut Tx| cancel_unlock(st),
                )
                .key(format!("secret-unlock/{pane_id}/cancel")),
            )
            .child(
                text_button(
                    if prompt.busy {
                        t("secret.unlock.working")
                    } else {
                        t("secret.unlock.button")
                    },
                    appearance,
                    true,
                    |st: &mut AppState, tx: &mut Tx| submit_unlock(st, tx),
                )
                .key(format!("secret-unlock/{pane_id}/submit"))
                .default_button(),
            ),
    );

    col()
        .key(format!("secret-unlock/{pane_id}"))
        .w_full()
        .h_full()
        .center()
        .padding(16.0)
        .child(form)
}

/// Bar above an unlocked Secret Folder's files: state + Lock action.
pub fn banner(s: &AppState, pane_id: u32, appearance: theme::Appearance) -> El {
    let _ = s;
    let p = appearance.palette();
    row()
        .key(format!("pane/{pane_id}/secret"))
        .w_full()
        .h(40.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(p.surface.ink())
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .child(glyph(&icons::LOCK, 16.0, p.accent.ink()))
        .child(
            txt(
                t("secret.unlocked_banner"),
                TYPE_BODY,
                p.text_secondary.ink(),
            )
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
        )
        .child(
            text_button(
                t("secret.lock"),
                appearance,
                false,
                |st: &mut AppState, _tx: &mut Tx| {
                    lock_active(st);
                },
            )
            .key(format!("pane/{pane_id}/secret/lock")),
        )
}

fn submit_op(s: &mut AppState, _tx: &mut Tx) {
    let Some(dialog) = s.shell.overlays.secret_op.as_mut() else {
        return;
    };
    let password = dialog.password.text.clone();
    if password.is_empty() {
        dialog.error = Some(t("secret.password_empty"));
        return;
    }
    let kind = dialog.kind;
    let path = dialog.path.clone();
    dialog.password = secure_text_edit();
    s.shell.overlays.secret_op = None;
    let op = s.allocate_operation();
    let command = match kind {
        SecretOpKind::Encrypt => Command::SecretEncrypt {
            op: cajonera_core::OpId(op),
            path,
            password: SecretPassword(password),
        },
        SecretOpKind::Decrypt => Command::SecretDecrypt {
            op: cajonera_core::OpId(op),
            path,
            password: SecretPassword(password),
        },
    };
    if s.send(command) {
        s.set_status(t(match kind {
            SecretOpKind::Encrypt => "secret.encrypting",
            SecretOpKind::Decrypt => "secret.decrypting",
        }));
    }
}

/// Modal passphrase overlay for permanent Encrypt/Decrypt.
pub fn op_dialog_overlay(s: &AppState, appearance: theme::Appearance) -> Option<El> {
    let dialog = s.shell.overlays.secret_op.as_ref()?;
    let look = settings_look(appearance);
    let p = appearance.palette();
    let (title, description, support, warning) = match dialog.kind {
        SecretOpKind::Encrypt => (
            t("secret.encrypt.title"),
            t("secret.op.encrypt_description"),
            t("secret.op.encrypt_support"),
            t_args(
                "secret.encrypt.warning",
                &[("name", folder_name(&dialog.path))],
            ),
        ),
        SecretOpKind::Decrypt => (
            t("secret.decrypt.title"),
            t("secret.op.decrypt_description"),
            t("secret.op.decrypt_support"),
            t_args(
                "secret.decrypt.warning",
                &[("name", folder_name(&dialog.path))],
            ),
        ),
    };
    let field = rune::text_input(&dialog.password, rune_settings::BODY.family(look.family))
        .key("secret-op/password")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .h(34.0)
        .px(10.0)
        .color(look.text)
        .label(t("secret.op.passphrase_label"))
        .focus_ring(1.0, 1.0, look.accent)
        .autofocus()
        .on_edit_opt(|st: &mut AppState| Some(&mut st.shell.overlays.secret_op.as_mut()?.password))
        .on_submit(submit_op);
    let eye = if dialog.show_password {
        &icons::EYE_OFF
    } else {
        &icons::EYE
    };
    let field_row = row().w_full().gap(8.0).center_y().child(field).child(
        row()
            .key("secret-op/toggle-password")
            .gap(4.0)
            .center_y()
            .focusable(true)
            .role("button")
            .label(t(if dialog.show_password {
                "secret.form.hide_password"
            } else {
                "secret.form.show_password"
            }))
            .focus_ring(2.0, 1.0, p.accent.ink())
            .cursor(rune::Cursor::Pointer)
            .on_press(|st: &mut AppState, _tx: &mut Tx| toggle_op_password(st))
            .child(glyph(eye, 18.0, p.text_secondary.ink())),
    );

    let (title_icon, title_color) = match dialog.kind {
        SecretOpKind::Encrypt => (&icons::LOCK, p.accent.ink()),
        SecretOpKind::Decrypt => (&icons::WARNING, p.danger.ink()),
    };

    let mut card = col()
        .key("overlay/secret-op/card")
        .w(380.0)
        .padding(20.0)
        .gap(12.0)
        .radius(theme::RADIUS_XL)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("dialog")
        .label(title.clone())
        .modal(true, |st: &mut AppState| {
            st.shell.overlays.secret_op = None;
        })
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(glyph(title_icon, 16.0, title_color))
                .child(txt(title, TYPE_HEADING, p.text_primary.ink())),
        )
        .child(txt(description, TYPE_BODY, p.text_primary.ink()).wrap())
        .child(
            row()
                .gap(8.0)
                .w_full()
                .child(glyph(&icons::STATUS_INFO, 14.0, p.accent.ink()))
                .child(
                    txt(support, TYPE_SMALL, p.text_secondary.ink())
                        .grow(1.0)
                        .min_w(0.0)
                        .wrap(),
                ),
        )
        .child(txt(warning, TYPE_BODY, p.text_secondary.ink()).wrap())
        .child(
            col()
                .w_full()
                .gap(4.0)
                .child(txt(
                    t("secret.op.passphrase_label"),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                ))
                .child(field_row),
        );
    if let Some(error) = &dialog.error {
        card = card.child(txt(error.clone(), TYPE_SMALL, p.danger.ink()));
    }
    card = card.child(
        row()
            .key("secret-op/buttons")
            .justify_end()
            .gap(8.0)
            .child(
                text_button(
                    t("common.cancel"),
                    appearance,
                    false,
                    |st: &mut AppState, _tx: &mut Tx| {
                        st.shell.overlays.secret_op = None;
                    },
                )
                .key("secret-op/cancel"),
            )
            .child(
                text_button(
                    t("common.ok"),
                    appearance,
                    true,
                    |st: &mut AppState, tx: &mut Tx| submit_op(st, tx),
                )
                .key("secret-op/ok")
                .default_button(),
            ),
    );

    Some(
        el().key("overlay/secret-op")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .child(
                el().key("overlay/secret-op/scrim")
                    .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                    .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
            )
            .child(card),
    )
}

fn submit_setup(s: &mut AppState, _tx: &mut Tx) {
    let password = s.secret_setup_password.text.clone();
    let confirm = s.secret_setup_confirm.text.clone();
    if password.is_empty() {
        s.secret_setup_status = Some((false, t("secret.setup.password_empty")));
        return;
    }
    if password != confirm {
        s.secret_setup_password = secure_text_edit();
        s.secret_setup_confirm = secure_text_edit();
        s.secret_setup_status = Some((false, t("secret.setup.mismatch")));
        return;
    }
    s.secret_setup_password = secure_text_edit();
    s.secret_setup_confirm = secure_text_edit();
    s.secret_setup_status = None;
    s.secret_setup_running = true;
    s.send(Command::SecretSetup {
        password: SecretPassword(password),
    });
}

fn bullet_row(text: String, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    row()
        .w_full()
        .gap(8.0)
        .child(txt("\u{2022}", TYPE_BODY, p.text_secondary.ink()))
        .child(
            txt(text, TYPE_BODY, p.text_secondary.ink())
                .grow(1.0)
                .min_w(0.0),
        )
}

fn numbered_row(step: u32, text: String, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    row()
        .w_full()
        .gap(8.0)
        .child(txt(format!("{step}."), TYPE_BODY, p.text_primary.ink()))
        .child(
            txt(text, TYPE_BODY, p.text_secondary.ink())
                .grow(1.0)
                .min_w(0.0),
        )
}

fn warning_box(text: String, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    row()
        .key("settings-secret/warning")
        .w_full()
        .gap(10.0)
        .center_y()
        .px(12.0)
        .pt(10.0)
        .pb(10.0)
        .radius(8.0)
        .fill(p.surface.ink())
        .border(1.0, p.danger.ink())
        .child(glyph(&icons::WARNING, 20.0, p.danger.ink()))
        .child(txt(text, TYPE_BODY, p.danger.ink()).grow(1.0).min_w(0.0))
}

fn primary_button(
    label: String,
    key: &str,
    enabled: bool,
    appearance: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let look = settings_look(appearance);
    let mut button = look.button(&label, true).key(key.to_string());
    if enabled {
        button = button.on_press(on_press);
    } else {
        button = button
            .disabled(true)
            .focusable(false)
            .opacity(crate::theme::OPACITY_MUTED);
    }
    button
}

fn quiet_action(
    label: String,
    key: &str,
    appearance: theme::Appearance,
    on_press: impl Fn(&mut AppState, &mut Tx) + 'static,
) -> El {
    let look = settings_look(appearance);
    look.button(&label, false)
        .key(key.to_string())
        .on_press(on_press)
}

fn password_field(
    key: &str,
    label_key: &str,
    show: bool,
    edit: &TextEdit,
    appearance: theme::Appearance,
    on_edit: fn(&mut AppState) -> &mut TextEdit,
    on_toggle: fn(&mut AppState),
) -> El {
    let look = settings_look(appearance);
    let p = appearance.palette();
    let field = rune::text_input(edit, rune_settings::BODY.family(look.family))
        .key(key.to_string())
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .h(34.0)
        .px(10.0)
        .color(look.text)
        .label(t(label_key))
        .focus_ring(1.0, 1.0, look.accent)
        .on_edit(on_edit)
        .on_submit(submit_setup);
    let eye = if show { &icons::EYE_OFF } else { &icons::EYE };
    let toggle = row()
        .key(format!("{key}/toggle"))
        .gap(4.0)
        .center_y()
        .focusable(true)
        .role("button")
        .label(t(if show {
            "secret.form.hide_password"
        } else {
            "secret.form.show_password"
        }))
        .focus_ring(2.0, 1.0, p.accent.ink())
        .cursor(rune::Cursor::Pointer)
        .on_press(move |st: &mut AppState, _tx: &mut Tx| on_toggle(st))
        .child(glyph(eye, 18.0, p.text_secondary.ink()));
    col()
        .w_full()
        .gap(4.0)
        .child(txt(t(label_key), TYPE_SMALL, p.text_secondary.ink()))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(field)
                .child(toggle),
        )
}

/// Settings → Security body: staged first-time setup (intro →
/// confirm → form) while no key exists, then the configured screen.
/// The section title ("Security") is rendered by the preferences
/// frame; this body carries the Secret Folders heading and content.
pub fn settings_body(s: &AppState, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let mut group = col().key("settings-secret").w_full().gap(14.0).child(txt(
        t("secret.settings.title"),
        TYPE_HEADING,
        p.text_primary.ink(),
    ));

    if is_set_up() {
        let key_display = cajonera_core::secret::default_key_path()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        group = group
            .child(
                row()
                    .gap(8.0)
                    .center_y()
                    .child(glyph(&icons::LOCK, 18.0, p.accent.ink()))
                    .child(txt(
                        t("secret.setup.ready"),
                        TYPE_BODY,
                        p.text_primary.ink(),
                    )),
            )
            .child(txt(key_display, TYPE_SMALL, p.text_secondary.ink()))
            .child(warning_box(t("secret.setup.backup_warning"), appearance))
            .child(txt(
                t("secret.configured.title"),
                TYPE_BODY,
                p.text_primary.ink(),
            ))
            .child(bullet_row(t("secret.configured.how_encrypt"), appearance))
            .child(bullet_row(t("secret.configured.how_open"), appearance))
            .child(bullet_row(t("secret.configured.how_lock"), appearance));
    } else {
        match s.secret_setup_stage {
            SecretSetupStage::Intro => {
                group = group
                    .child(txt(
                        t("secret.intro.description"),
                        TYPE_BODY,
                        p.text_secondary.ink(),
                    ))
                    .child(bullet_row(t("secret.intro.point1"), appearance))
                    .child(bullet_row(t("secret.intro.point2"), appearance))
                    .child(bullet_row(t("secret.intro.point3"), appearance))
                    .child(bullet_row(t("secret.intro.point4"), appearance))
                    .child(bullet_row(t("secret.intro.point5"), appearance))
                    .child(warning_box(t("secret.intro.warning"), appearance))
                    .child(row().gap(8.0).child(primary_button(
                        t("secret.intro.set_up"),
                        "settings-secret/begin",
                        true,
                        appearance,
                        |st: &mut AppState, _tx: &mut Tx| begin_setup(st),
                    )));
            }
            SecretSetupStage::Confirm => {
                group = group
                    .child(txt(
                        t("secret.confirm.title"),
                        TYPE_HEADING,
                        p.text_primary.ink(),
                    ))
                    .child(numbered_row(1, t("secret.confirm.step1"), appearance))
                    .child(numbered_row(2, t("secret.confirm.step2"), appearance))
                    .child(numbered_row(3, t("secret.confirm.step3"), appearance))
                    .child(numbered_row(4, t("secret.confirm.step4"), appearance))
                    .child(txt(
                        t("secret.confirm.no_vault_password"),
                        TYPE_BODY,
                        p.text_secondary.ink(),
                    ))
                    .child(
                        row()
                            .gap(8.0)
                            .child(quiet_action(
                                t("common.cancel"),
                                "settings-secret/cancel-confirm",
                                appearance,
                                |st: &mut AppState, _tx: &mut Tx| cancel_setup(st),
                            ))
                            .child(primary_button(
                                t("secret.confirm.continue"),
                                "settings-secret/continue",
                                true,
                                appearance,
                                |st: &mut AppState, _tx: &mut Tx| confirm_setup(st),
                            )),
                    );
            }
            SecretSetupStage::Form => {
                let password = s.secret_setup_password.text.clone();
                let confirm = s.secret_setup_confirm.text.clone();
                let valid = !s.secret_setup_running && !password.is_empty() && password == confirm;
                group = group
                    .child(txt(
                        t("secret.form.title"),
                        TYPE_HEADING,
                        p.text_primary.ink(),
                    ))
                    .child(txt(
                        t("secret.form.explain"),
                        TYPE_BODY,
                        p.text_secondary.ink(),
                    ))
                    .child(password_field(
                        "settings-secret/password",
                        "secret.setup.password",
                        s.secret_setup_show_password,
                        &s.secret_setup_password,
                        appearance,
                        |st: &mut AppState| &mut st.secret_setup_password,
                        toggle_setup_password,
                    ))
                    .child(password_field(
                        "settings-secret/confirm",
                        "secret.setup.confirm",
                        s.secret_setup_show_confirm,
                        &s.secret_setup_confirm,
                        appearance,
                        |st: &mut AppState| &mut st.secret_setup_confirm,
                        toggle_setup_confirm,
                    ));
                if let Some((ok, message)) = &s.secret_setup_status {
                    group = group.child(txt(
                        message.clone(),
                        TYPE_SMALL,
                        if *ok { p.accent.ink() } else { p.danger.ink() },
                    ));
                }
                group = group.child(
                    row()
                        .gap(8.0)
                        .child(quiet_action(
                            t("common.cancel"),
                            "settings-secret/cancel-form",
                            appearance,
                            |st: &mut AppState, _tx: &mut Tx| cancel_setup(st),
                        ))
                        .child(primary_button(
                            if s.secret_setup_running {
                                t("secret.setup.working")
                            } else {
                                t("secret.setup.set_up")
                            },
                            "settings-secret/set-up",
                            valid,
                            appearance,
                            |st: &mut AppState, tx: &mut Tx| submit_setup(st, tx),
                        )),
                );
            }
        }
    }

    if !is_set_up() {
        return group;
    }
    let idle_field = rune::text_input(
        &s.secret_idle_edit,
        rune_settings::BODY.family(settings_look(appearance).family),
    )
    .key("settings-secret/idle")
    .single_line()
    .w(120.0)
    .h(34.0)
    .px(10.0)
    .color(settings_look(appearance).text)
    .label(t("secret.settings.idle"))
    .focus_ring(1.0, 1.0, settings_look(appearance).accent)
    .on_edit(|st: &mut AppState| &mut st.secret_idle_edit);
    let absolute_field = rune::text_input(
        &s.secret_absolute_edit,
        rune_settings::BODY.family(settings_look(appearance).family),
    )
    .key("settings-secret/absolute")
    .single_line()
    .w(120.0)
    .h(34.0)
    .px(10.0)
    .color(settings_look(appearance).text)
    .label(t("secret.settings.absolute"))
    .focus_ring(1.0, 1.0, settings_look(appearance).accent)
    .on_edit(|st: &mut AppState| &mut st.secret_absolute_edit);

    group
        .child(txt(
            t("secret.settings.timeouts"),
            TYPE_BODY,
            p.text_primary.ink(),
        ))
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(txt(
                    t("secret.settings.idle"),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                ))
                .child(idle_field)
                .child(txt(
                    t("secret.settings.minutes"),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                )),
        )
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(txt(
                    t("secret.settings.absolute"),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                ))
                .child(absolute_field)
                .child(txt(
                    t("secret.settings.minutes"),
                    TYPE_SMALL,
                    p.text_secondary.ink(),
                )),
        )
}
