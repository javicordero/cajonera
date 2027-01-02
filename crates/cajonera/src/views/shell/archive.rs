//! Archive UI: the read-only banner, the "Compress to" menu, the extract commands and the custom
//! compression dialog.

use std::path::{Path, PathBuf};

use cajonera_core::archive::{CompressFormat, CompressionLevel, default_archive_stem};
use cajonera_core::{ConflictPolicy, EntryKind};
use rune::{El, TextEdit, Tx, col, el, row};

use super::folder_picker::Wanted;
use super::keys::{cursor_path, focus_file_view};
use super::layout::text_button;

use super::{Ink, MenuCmd, MenuItemView, MenuView, glyph, icons, settings_look, txt};
use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_SMALL, TYPE_SMALL_MEDIUM};
use crate::windows::Ask;

/// The custom compression dialog.
#[derive(Clone, Debug)]
pub struct CompressDialog {
    pub sources: Vec<PathBuf>,
    pub folder: PathBuf,
    pub name: TextEdit,
    pub format: CompressFormat,
    pub level: CompressionLevel,
    pub error: Option<String>,
}

impl CompressDialog {
    /// Name of the archive to create: what was typed, with the extension of the format.
    fn file_name(&self) -> String {
        let name = self.name.text.trim();
        let suffix = format!(".{}", self.format.extension());
        if name.to_lowercase().ends_with(&suffix) {
            name.to_owned()
        } else {
            format!("{name}{suffix}")
        }
    }
}

/// Folder and base name of a new archive with `sources`.
fn new_archive(s: &AppState, sources: &[PathBuf]) -> Option<(PathBuf, String)> {
    let first = sources.first()?;
    let is_dir = s.entry_kind(first) == Some(EntryKind::Dir);
    Some((
        first.parent()?.to_path_buf(),
        default_archive_stem(sources, is_dir),
    ))
}

/// Ask for the name, format and level. The last ones used come selected.
pub fn open_compress_dialog(s: &mut AppState, sources: Vec<PathBuf>, tx: &mut Tx) {
    let Some((folder, stem)) = new_archive(s, &sources) else {
        return;
    };
    let (format, level) = s.last_archive_prefs();
    let mut name = TextEdit::new(stem);
    name.set_selection(0, name.text.len());
    s.shell.overlays.compress_dialog = Some(CompressDialog {
        sources,
        folder,
        name,
        format,
        level,
        error: None,
    });
    tx.focus_when_shown("compress-dialog/name", true);
}

/// Compress `sources` beside them with the last level used. A taken name gets a number.
pub fn compress_quick(s: &mut AppState, sources: Vec<PathBuf>, format: CompressFormat) {
    let Some((folder, stem)) = new_archive(s, &sources) else {
        return;
    };
    let (_, level) = s.last_archive_prefs();
    let destination = folder.join(format!("{stem}.{}", format.extension()));
    s.start_compress_archive(sources, destination, format, level, ConflictPolicy::Rename);
}

/// Start what the dialog describes and remember its format and level.
pub fn commit_compress_dialog(s: &mut AppState, tx: &mut Tx) {
    let Some(dialog) = &mut s.shell.overlays.compress_dialog else {
        return;
    };
    let name = dialog.name.text.trim();
    if !crate::state::valid_entry_name(name) {
        dialog.error = Some(t_args("ops.invalid_name", &[("name", name.to_owned())]));
        return;
    }
    let destination = dialog.folder.join(dialog.file_name());
    let Some(dialog) = s.shell.overlays.compress_dialog.take() else {
        return;
    };
    s.save_archive_prefs(dialog.format, dialog.level);
    s.start_compress_archive(
        dialog.sources,
        destination,
        dialog.format,
        dialog.level,
        ConflictPolicy::Ask,
    );
    focus_file_view(s, tx);
}

/// The archive an extract command works on, and the entries it takes from it (`None` for
/// everything): the selection inside the archive shown, or `target`, or the selected archive.
pub(super) fn extraction_source(
    s: &AppState,
    target: Option<&Path>,
) -> Option<(PathBuf, Option<Vec<PathBuf>>)> {
    if target.is_none()
        && let Some((archive, _)) = s.active_archive()
    {
        let selected: Vec<PathBuf> = s
            .selection_in_order()
            .into_iter()
            .filter_map(|path| path.strip_prefix(archive).ok().map(Path::to_path_buf))
            .collect();
        return Some((
            archive.to_path_buf(),
            (!selected.is_empty()).then_some(selected),
        ));
    }
    target
        .map(Path::to_path_buf)
        .or_else(|| cursor_path(s))
        .filter(|path| cajonera_core::archive::can_browse(path))
        .map(|path| (path, None))
}

/// Extract into the folder that holds the archive.
pub fn extract_here(s: &mut AppState, archive: PathBuf, entries: Option<Vec<PathBuf>>) {
    if let Some(folder) = archive.parent().map(Path::to_path_buf) {
        s.start_extract_archive(archive, folder, entries);
    }
}

/// Extract into a folder chosen in a window of our own.
pub fn extract_to(s: &mut AppState, archive: PathBuf, entries: Option<Vec<PathBuf>>) {
    let Some(folder) = archive.parent().map(Path::to_path_buf) else {
        return;
    };
    let name = archive.file_name().unwrap_or_default().to_string_lossy();
    let title = t_args("archive.extract.title", &[("name", name.into_owned())]);
    let ask = Ask {
        wanted: Wanted::Folder,
        start: Some(folder),
        title,
        button: t("ops.extract"),
        over_settings: false,
    };
    crate::windows::pick(s, ask, move |s, folder, _| {
        s.start_extract_archive(archive, folder, entries);
    });
}

/// The menu that "Compress to" opens in the place of the file menu, like "Open with".
pub fn compress_menu() -> MenuView {
    let mut items: Vec<_> = CompressFormat::ALL
        .iter()
        .map(|&format| {
            MenuItemView::new(&format!("compress-{}", format.name()), format_label(format))
                .action(MenuCmd::CompressFormat(format))
        })
        .collect();
    items.push(MenuItemView::separator());
    items.push(
        MenuItemView::new("compress-custom", t("archive.compress.custom"))
            .action(MenuCmd::CompressCustom),
    );
    MenuView { title: None, items }
}

fn format_label(format: CompressFormat) -> &'static str {
    match format {
        CompressFormat::Zip => "ZIP",
        CompressFormat::Rar => "RAR",
        _ => format.name(),
    }
}

fn level_label(level: CompressionLevel) -> String {
    t(match level {
        CompressionLevel::Fast => "archive.level.fast",
        CompressionLevel::Normal => "archive.level.normal",
        CompressionLevel::Maximum => "archive.level.maximum",
    })
}

/// Bar above the files of an archive: it is read-only, and a button takes everything out.
pub fn readonly_banner(archive: &Path, pane: u32, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let name = archive.file_name().map_or_else(
        || archive.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    );
    let text = t_args("archive.readonly_banner", &[("name", name)]);
    let archive = archive.to_path_buf();
    row()
        .key(format!("pane/{pane}/archive"))
        .w_full()
        .h(40.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .fill(p.surface.ink())
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border_subtle.ink())
        .child(glyph(&icons::STATUS_INFO, 16.0, p.accent.ink()))
        .child(
            txt(text.clone(), TYPE_BODY, p.text_secondary.ink())
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .help(text),
        )
        .child(
            text_button(
                t("archive.extract_to"),
                appearance,
                false,
                move |s: &mut AppState, _| {
                    super::activate_pane(s, pane);
                    extract_to(s, archive.clone(), None);
                },
            )
            .key(format!("pane/{pane}/archive/extract")),
        )
}

/// One row of exclusive choices.
fn choices<T: Copy + PartialEq + 'static>(
    key: &str,
    title: String,
    options: Vec<(T, &'static str, String)>,
    current: T,
    appearance: theme::Appearance,
    pick: fn(&mut CompressDialog, T),
) -> El {
    let p = appearance.palette();
    let chips = options.into_iter().map(|(value, id, label)| {
        let selected = value == current;
        row()
            .key(format!("compress-dialog/{key}/{id}"))
            .grow(1.0)
            .h(28.0)
            .center()
            .radius(theme::RADIUS_SM)
            .fill(if selected { p.accent_muted } else { p.surface }.ink())
            .border(1.0, if selected { p.accent } else { p.border }.ink())
            .hover_fill(
                if selected {
                    p.accent_muted
                } else {
                    p.surface_hover
                }
                .ink(),
            )
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .focusable(true)
            .role("radio")
            .a11y_selected(selected)
            .label(label.clone())
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut AppState, _: &mut Tx| {
                if let Some(dialog) = &mut s.shell.overlays.compress_dialog {
                    pick(dialog, value);
                }
            })
            .child(txt(label, TYPE_SMALL_MEDIUM, p.text_primary.ink()))
    });
    labelled(
        title.clone(),
        row()
            .w_full()
            .gap(6.0)
            .role("radiogroup")
            .label(title)
            .children(chips),
        appearance,
    )
}

fn labelled(title: String, control: El, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    col()
        .w_full()
        .gap(6.0)
        .child(txt(title, TYPE_SMALL_MEDIUM, p.text_secondary.ink()))
        .child(control)
}

/// The box of a one-line text field.
fn field(input: El, look: rune_settings::Look) -> El {
    row()
        .w_full()
        .h(34.0)
        .px(10.0)
        .center_y()
        .radius(6.0)
        .fill(look.background)
        .border(1.0, look.border)
        .child(
            input
                .single_line()
                .grow(1.0)
                .min_w(0.0)
                .h(23.0)
                .pt(3.5)
                .color(look.text)
                .autofocus()
                .focus_ring(1.0, 1.0, look.accent),
        )
}

/// A dialog named `key` with Cancel and `confirm` under its `body`.
fn dialog_card(
    key: &'static str,
    title: String,
    body: Vec<El>,
    confirm: (String, fn(&mut AppState, &mut Tx)),
    close: fn(&mut AppState),
    appearance: theme::Appearance,
) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let cancel = rune_settings::press(
        look.toned(&t("common.cancel"), rune_settings::Tone::Quiet)
            .key(format!("{key}/cancel")),
        move |s: &mut AppState, tx: &mut Tx| {
            close(s);
            focus_file_view(s, tx);
        },
    );
    let (label, commit) = confirm;
    let confirm = rune_settings::press(
        look.button(&label, true)
            .key(format!("{key}/ok"))
            .default_button(),
        commit,
    );
    el().key(format!("overlay/{key}"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key(format!("overlay/{key}/scrim"))
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            rune_settings::card(look.surface, look.border, 1.0)
                .key(key)
                .w(420.0)
                .padding(16.0)
                .gap(14.0)
                .shadow(8.0, 28.0, rune::Color::BLACK.alpha(0.32))
                .role("dialog")
                .label(title.clone())
                .modal(true, close)
                .child(
                    rune::text(title)
                        .font(rune_settings::TITLE.family(look.family))
                        .color(look.text)
                        .w_full()
                        .truncate(),
                )
                .children(body)
                .child(rune_settings::divider(look.border))
                .child(look.bar("").child(cancel).child(confirm)),
        )
}

/// The custom compression dialog.
pub fn compress_view(dialog: &CompressDialog, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let look = settings_look(appearance);
    let name = rune::text_input(&dialog.name, rune_settings::BODY.family(look.family))
        .key("compress-dialog/name")
        .label(t("archive.compress.name_label"))
        .on_edit_opt(|s: &mut AppState| {
            let dialog = s.shell.overlays.compress_dialog.as_mut()?;
            dialog.error = None;
            Some(&mut dialog.name)
        })
        .on_submit(commit_compress_dialog);
    let result = match &dialog.error {
        Some(error) => txt(error.clone(), TYPE_SMALL, p.danger.ink()),
        None => txt(dialog.file_name(), TYPE_SMALL, p.text_muted.ink()),
    };
    let formats = CompressFormat::ALL
        .iter()
        .map(|&format| (format, format.name(), format_label(format).to_owned()));
    let levels = CompressionLevel::ALL
        .iter()
        .map(|&level| (level, level.name(), level_label(level)));
    let body = vec![
        labelled(
            t("archive.compress.name_label"),
            col()
                .w_full()
                .gap(6.0)
                .child(field(name, look))
                .child(result.w_full().truncate()),
            appearance,
        ),
        choices(
            "format",
            t("archive.compress.format_label"),
            formats.collect(),
            dialog.format,
            appearance,
            |dialog, format| dialog.format = format,
        ),
        choices(
            "level",
            t("archive.compress.level_label"),
            levels.collect(),
            dialog.level,
            appearance,
            |dialog, level| dialog.level = level,
        ),
    ];
    dialog_card(
        "compress-dialog",
        t("archive.compress.dialog_title"),
        body,
        (t("archive.compress.confirm"), commit_compress_dialog),
        |s| s.shell.overlays.compress_dialog = None,
        appearance,
    )
}

/// Ask for the password of a protected archive. Closing it cancels the wait.
pub fn password_view(s: &AppState, appearance: theme::Appearance) -> El {
    let Some(prompt) = s.archive_passwords.front() else {
        return el();
    };
    let p = appearance.palette();
    let look = settings_look(appearance);
    let name = prompt
        .archive
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| prompt.archive.display().to_string());
    let title = t_args("archive.password.title", &[("name", name)]);
    let message = if prompt.wrong {
        t("archive.password.wrong")
    } else {
        t("archive.password.message")
    };
    let input = rune::text_input(&prompt.password, rune_settings::BODY.family(look.family))
        .key("archive-password/password")
        .label(t("archive.password.label"))
        .autofocus()
        .on_edit_opt(|s: &mut AppState| {
            s.archive_passwords
                .front_mut()
                .map(|prompt| &mut prompt.password)
        })
        .on_submit(|s: &mut AppState, tx: &mut Tx| {
            s.submit_archive_password();
            focus_file_view(s, tx);
        });
    let body = vec![
        txt(message, TYPE_BODY, p.text_secondary.ink())
            .w_full()
            .wrap(),
        labelled(t("archive.password.label"), field(input, look), appearance),
    ];
    dialog_card(
        "archive-password",
        title,
        body,
        (t("archive.password.unlock"), |s, tx| {
            s.submit_archive_password();
            focus_file_view(s, tx);
        }),
        |s| s.cancel_archive_password(),
        appearance,
    )
}

#[cfg(test)]
#[path = "archive_tests.rs"]
mod tests;
