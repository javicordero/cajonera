//! Full properties dialog data: one target or a whole selection.
//!
//! Everything is read synchronously except recursive folder sizes, which
//! run on a worker (`rune::task::spawn_reply`) and fill the size row when
//! they finish; a superseded job's result is dropped by token. Unreadable
//! metadata degrades to a dash, never a panic.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::{PropertiesView, layout::text_button};
use crate::i18n::{self, t};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_SMALL};
use crate::views::files::format_size;
use crate::views::{Ink, glyph, icons, txt};
use rune::{El, ScrollSpec, Tx, col, el, row};

/// Label of the size row whose value a dir-size job will fill.
const SIZE_PENDING: &str = "…";

/// Open the properties dialog for `targets` (empty selection opens nothing).
pub(crate) fn open_properties(s: &mut AppState, targets: Vec<PathBuf>) {
    if targets.is_empty() {
        return;
    }
    let (mut view, size_targets) = build(&targets);
    if let Some(dirs) = size_targets {
        s.next_dir_size = s.next_dir_size.wrapping_add(1);
        let token = s.next_dir_size;
        view.size_row = view.rows.iter().position(|(label, value)| {
            value == SIZE_PENDING && label == &t("dialog.properties.size")
        });
        match rune::task::spawn_reply("folder-size", s.wake.clone(), move || {
            dirs.iter().map(|dir| dir_size(dir)).sum::<u64>()
        }) {
            Ok(task) => s.dir_size_job = Some((token, task)),
            Err(_) => view.size_row = None,
        }
    }
    s.shell.overlays.properties = Some(view);
}

/// Poll the recursive-size worker; fill the pending size row when ready.
pub(crate) fn poll_dir_size(s: &mut AppState) -> bool {
    let Some((token, mut task)) = s.dir_size_job.take() else {
        return false;
    };
    let Some(result) = task.take() else {
        s.dir_size_job = Some((token, task));
        return false;
    };
    let bytes = result.unwrap_or_default();
    if let Some(view) = &mut s.shell.overlays.properties
        && let Some(index) = view.size_row
        && view
            .rows
            .get(index)
            .is_some_and(|(_, value)| value == SIZE_PENDING)
    {
        view.rows[index].1 = format_size(Some(bytes));
        view.size_row = None;
    }
    true
}

/// Recursive size of one folder in bytes (files only; symlinks not followed,
/// unreadable entries skipped). Worker-side only: never call on the UI thread.
pub(crate) fn dir_size(root: &Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.file_type().is_dir() => stack.push(path),
                Ok(meta) if meta.file_type().is_file() => total = total.saturating_add(meta.len()),
                _ => {}
            }
        }
    }
    total
}

/// Build the dialog rows for `targets`; the second return lists the folders
/// whose recursive size still has to be computed on a worker, when any.
fn build(targets: &[PathBuf]) -> (PropertiesView, Option<Vec<PathBuf>>) {
    if targets.len() == 1 {
        build_single(&targets[0])
    } else {
        build_multi(targets)
    }
}

fn build_single(path: &Path) -> (PropertiesView, Option<Vec<PathBuf>>) {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let mut rows: Vec<(String, String)> = vec![
        (t("dialog.properties.name"), name.clone()),
        (t("dialog.properties.type"), type_of(path)),
    ];
    let symlink = fs::symlink_metadata(path).ok();
    let metadata = fs::metadata(path).ok().or(symlink.clone());
    let is_dir = symlink
        .as_ref()
        .is_some_and(|meta| meta.file_type().is_dir());
    let needs_size = is_dir;
    let size_label = t("dialog.properties.size");
    match metadata.as_ref() {
        Some(_meta) if is_dir => rows.push((size_label, SIZE_PENDING.to_owned())),
        Some(meta) => rows.push((size_label, format_size(Some(meta.len())))),
        None => rows.push((size_label, format_size(None))),
    }
    let location = path
        .parent()
        .map(|parent| parent.display().to_string())
        .unwrap_or_else(|| "/".to_owned());
    rows.push((t("dialog.properties.location"), location));
    if let Some(meta) = &metadata {
        rows.push((
            t("dialog.properties.modified"),
            format_datetime(meta.modified().ok()),
        ));
        let created = meta.created().ok();
        if created.is_some() {
            rows.push((t("dialog.properties.created"), format_datetime(created)));
        }
        let accessed = meta.accessed().ok();
        if accessed.is_some() {
            rows.push((t("dialog.properties.accessed"), format_datetime(accessed)));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            rows.push((
                t("dialog.properties.permissions"),
                format_permissions(meta.mode()),
            ));
            rows.push((
                t("dialog.properties.owner"),
                user_name(meta.uid()).unwrap_or_else(|| meta.uid().to_string()),
            ));
            rows.push((
                t("dialog.properties.group"),
                group_name(meta.gid()).unwrap_or_else(|| meta.gid().to_string()),
            ));
        }
    }
    if symlink
        .as_ref()
        .is_some_and(|meta| meta.file_type().is_symlink())
        && let Ok(target) = fs::read_link(path)
    {
        rows.push((
            t("dialog.properties.link_target"),
            target.display().to_string(),
        ));
    }
    let view = PropertiesView {
        title: name,
        rows,
        size_row: None,
    };
    let job = needs_size.then(|| vec![path.to_path_buf()]);
    (view, job)
}

fn build_multi(targets: &[PathBuf]) -> (PropertiesView, Option<Vec<PathBuf>>) {
    let mut rows: Vec<(String, String)> = vec![(
        t("dialog.properties.title"),
        i18n::plural("dialog.properties.items", targets.len() as u64),
    )];
    let first_parent = targets.first().and_then(|path| path.parent());
    let same_parent = targets.iter().all(|path| path.parent() == first_parent);
    rows.push((
        t("dialog.properties.location"),
        if same_parent {
            first_parent
                .map(|parent| parent.display().to_string())
                .unwrap_or_else(|| "/".to_owned())
        } else {
            t("dialog.properties.multiple_locations")
        },
    ));
    let dirs: Vec<PathBuf> = targets
        .iter()
        .filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_dir()))
        .cloned()
        .collect();
    let files_size: u64 = targets
        .iter()
        .filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file()))
        .filter_map(|path| fs::metadata(path).ok())
        .map(|meta| meta.len())
        .sum();
    if dirs.is_empty() {
        rows.push((t("dialog.properties.size"), format_size(Some(files_size))));
        (
            PropertiesView {
                title: t("dialog.properties.title"),
                rows,
                size_row: None,
            },
            None,
        )
    } else {
        rows.push((t("dialog.properties.size"), SIZE_PENDING.to_owned()));
        (
            PropertiesView {
                title: t("dialog.properties.title"),
                rows,
                size_row: None,
            },
            Some(dirs),
        )
    }
}

/// Human type of `path` without following symlinks.
fn type_of(path: &Path) -> String {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => t("view.type.folder"),
        Ok(meta) if meta.file_type().is_symlink() => "inode/symlink".to_owned(),
        Ok(_) => mime_guess::from_path(path)
            .first()
            .map(|mime| mime.essence_str().to_owned())
            .unwrap_or_else(|| "application/octet-stream".to_owned()),
        Err(_) => "–".to_owned(),
    }
}

/// Full local date/time for properties rows (the compact form lives in the
/// file views); "–" when unavailable.
fn format_datetime(when: Option<SystemTime>) -> String {
    let Some(when) = when else {
        return "–".to_owned();
    };
    match jiff::Timestamp::try_from(when) {
        Ok(ts) => ts
            .to_zoned_datetime(jiff::tz::TimeZone::system())
            .strftime("%Y-%m-%d %H:%M")
            .to_string(),
        Err(_) => "–".to_owned(),
    }
}

/// Unix permission bits (low 9) as an `rwxr-xr-x` string.
#[cfg(unix)]
fn format_permissions(mode: u32) -> String {
    let mut out = String::with_capacity(9);
    for shift in [8, 7, 6, 5, 4, 3, 2, 1, 0] {
        let bit = 1 << shift;
        let ch = match shift % 3 {
            2 => 'r',
            1 => 'w',
            _ => 'x',
        };
        out.push(if mode & bit != 0 { ch } else { '-' });
    }
    out
}

/// Account name for a uid from `/etc/passwd`, when present.
#[cfg(unix)]
fn user_name(uid: u32) -> Option<String> {
    account_name("/etc/passwd", uid)
}

/// Group name for a gid from `/etc/group`, when present.
#[cfg(unix)]
fn group_name(gid: u32) -> Option<String> {
    account_name("/etc/group", gid)
}

#[cfg(unix)]
fn account_name(file: &str, id: u32) -> Option<String> {
    // Lines are `name:x:id:...`; a miss simply shows the numeric id.
    for line in fs::read_to_string(file).ok()?.lines() {
        let mut fields = line.split(':');
        let (Some(name), Some(x), Some(found)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let _ = x;
        if found.parse::<u32>().ok() == Some(id) {
            return Some(name.to_owned());
        }
    }
    None
}

/// The properties dialog: centered modal over a scrim, rows in a scroll area.
pub(crate) fn view(view: &PropertiesView, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let mut rows = col().key("properties/rows").w_full().gap(2.0);
    for (label, value) in &view.rows {
        rows = rows.child(
            row()
                .w_full()
                .gap(8.0)
                .child(txt(label.clone(), TYPE_SMALL, p.text_muted.ink()).w(140.0))
                .child(txt(value.clone(), TYPE_BODY, p.text_primary.ink()).grow(1.0)),
        );
    }
    el().key("overlay/properties")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("properties/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(
            col()
                .key("properties-dialog")
                .w(480.0)
                .max_h(480.0)
                .padding(20.0)
                .gap(12.0)
                .radius(theme::RADIUS_XL)
                .fill(p.surface_overlay.ink())
                .border(1.0, p.border.ink())
                .role("dialog")
                .label(view.title.clone())
                .modal(true, |s: &mut AppState| s.shell.overlays.properties = None)
                .child(
                    row()
                        .w_full()
                        .center_y()
                        .gap(8.0)
                        .child(txt(view.title.clone(), TYPE_BODY, p.text_primary.ink()).grow(1.0))
                        .child(
                            row()
                                .size(24.0, 24.0)
                                .center()
                                .radius(theme::RADIUS_SM)
                                .focusable(true)
                                .role("button")
                                .label(t("preview.close"))
                                .hover_fill(p.surface_hover.ink())
                                .press_fill(p.surface_active.ink())
                                .on_press(|s: &mut AppState, _: &mut Tx| {
                                    s.shell.overlays.properties = None;
                                })
                                .child(glyph(&icons::CLOSE, 12.0, p.text_muted.ink())),
                        ),
                )
                .child(
                    rows.scroll(ScrollSpec {
                        stick_bottom: false,
                    })
                    .grow(1.0)
                    .min_h(0.0),
                )
                .child(row().w_full().justify_end().child(text_button(
                    t("common.ok"),
                    appearance,
                    true,
                    |s, _| {
                        s.shell.overlays.properties = None;
                    },
                ))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_size_sums_files_and_skips_symlinks() {
        let root = std::env::temp_dir().join(format!("cajonera-props-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("a.txt"), b"12345").unwrap();
        fs::write(root.join("sub/b.txt"), b"1234567").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("a.txt"), root.join("link")).unwrap();
        assert_eq!(dir_size(&root), 12);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn permissions_render_rwx_triplets() {
        assert_eq!(format_permissions(0o644), "rw-r--r--");
        assert_eq!(format_permissions(0o755), "rwxr-xr-x");
        assert_eq!(format_permissions(0o400), "r--------");
        assert_eq!(format_permissions(0o100_000 | 0o777), "rwxrwxrwx");
    }

    #[test]
    fn single_file_rows_carry_name_type_size_location() {
        let root = std::env::temp_dir().join(format!("cajonera-props1-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let file = root.join("a.txt");
        fs::write(&file, b"1234").unwrap();
        let (view, job) = build(std::slice::from_ref(&file));
        assert!(job.is_none());
        let labels: Vec<&str> = view.rows.iter().map(|(label, _)| label.as_str()).collect();
        assert!(labels.contains(&t("dialog.properties.name").as_str()));
        assert!(labels.contains(&t("dialog.properties.size").as_str()));
        assert!(labels.contains(&t("dialog.properties.location").as_str()));
        assert!(labels.contains(&t("dialog.properties.modified").as_str()));
        assert_eq!(view.title, "a.txt");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn folder_rows_mark_size_pending() {
        let root = std::env::temp_dir().join(format!("cajonera-props2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let (view, job) = build(std::slice::from_ref(&root));
        assert_eq!(job, Some(vec![root.clone()]));
        assert!(view.rows.iter().any(|(_, value)| value == SIZE_PENDING));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_target_yields_dashes_not_panic() {
        let (view, _) = build(&[PathBuf::from("/no/such/path-cajonera-xyz")]);
        assert!(view.rows.iter().any(|(_, value)| value == "–"));
    }
}
