//! Full properties dialog data: one target or a whole selection.
//!
//! Both metadata and recursive sizes are loaded off the UI thread.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use super::settings_look;
use crate::i18n::{self, t, t_args};
use crate::state::AppState;
use crate::views::files::format_size;
use cajonera_core::ToastLevel;
use cajonera_core::{EntryKind, Volume, properties as core};
use rune::task::{Reply, spawn_reply};
use std::sync::atomic::{AtomicU64, Ordering};

mod panel;
pub(crate) use panel::view;
type Rows = Vec<(String, String)>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    General,
    Style,
    Permissions,
    Details,
    Integrity,
}

#[derive(Clone, Debug, Default)]
pub struct PropertiesView {
    pub title: String,
    pub paths: Arc<[PathBuf]>,
    rows: Rows,
    kind: Option<EntryKind>,
    volume: Option<Volume>,
    size_row: Option<usize>,
    bytes: u64,
    access: Option<core::Access>,
    mode: u32,
    permissions: Rows,
    tab: Tab,
    mime: String,
    details: Rows,
    inspected: bool,
    association: Option<String>,
    #[cfg(unix)]
    apps: Vec<(String, String)>,
    choosing: bool,
    expected: rune::TextEdit,
    pub(super) folder_hex: rune::TextEdit,
    digest: Option<String>,
    error: Option<String>,
    permission_denied: bool,
}

fn label(key: &str) -> String {
    t(&format!("dialog.properties.{key}"))
}

pub(crate) enum Job {
    Metadata(Reply<PropertiesView>),
    Size(Reply<Option<core::Totals>>, Progress),
}

#[derive(Default)]
pub(crate) struct Progress {
    lifetime: Arc<()>,
    done: Arc<AtomicU64>,
    shown: u64,
}
impl Progress {
    fn update(&mut self) -> bool {
        let n = self.done.load(Ordering::Relaxed);
        if self.shown == n {
            return false;
        }
        self.shown = n;
        true
    }
}

pub(crate) enum Task {
    Details(Reply<Rows>, Arc<()>),
    Hash(Reply<std::io::Result<String>>, Progress),
    Save(Reply<std::io::Result<()>>),
    SaveAdmin(
        Reply<
            Result<
                cajonera_core::fsops::admin::AdminResponse,
                cajonera_core::fsops::admin::AdminInvokeError,
            >,
        >,
    ),
}

fn close(s: &mut AppState) {
    if matches!(s.property_task, Some(Task::Save(_) | Task::SaveAdmin(_))) {
        return;
    }
    s.properties_job = None;
    s.property_task = None;
    s.shell.overlays.properties = None;
}

pub(crate) fn open_properties(s: &mut AppState, targets: Vec<PathBuf>) {
    open(s, targets, None, Tab::General)
}

pub(crate) fn open_folder_appearance(s: &mut AppState, path: PathBuf) {
    open(s, vec![path], None, Tab::Style)
}

pub(super) fn open_volume(s: &mut AppState, path: &Path) {
    let Some(volume) = s.volumes.iter().find(|v| v.mount_point == path).cloned() else {
        s.push_toast(ToastLevel::Error, label("unavailable"));
        return;
    };
    open(s, vec![path.to_owned()], Some(volume), Tab::General)
}

fn folder_hex_edit(s: &AppState, path: &Path) -> rune::TextEdit {
    let hex = super::icon_overrides::favorite_icon_key(path)
        .and_then(|key| {
            s.config
                .as_ref()
                .and_then(|f| f.config().icon_overrides.get(&format!("color:{key}")))
                .map(str::to_owned)
        })
        .unwrap_or_default();
    rune::TextEdit::new(hex)
}

fn open(s: &mut AppState, targets: Vec<PathBuf>, volume: Option<Volume>, tab: Tab) {
    if targets.is_empty() || matches!(s.property_task, Some(Task::Save(_) | Task::SaveAdmin(_))) {
        return;
    }
    close(s);
    let paths: Arc<[PathBuf]> = targets.into();
    let folder_hex = if tab == Tab::Style && paths.len() == 1 {
        folder_hex_edit(s, &paths[0])
    } else {
        rune::TextEdit::default()
    };
    let mut view = PropertiesView {
        title: if let Some(v) = &volume {
            v.label.clone()
        } else if paths.len() == 1 {
            paths[0]
                .file_name()
                .unwrap_or(paths[0].as_os_str())
                .to_string_lossy()
                .into_owned()
        } else {
            i18n::plural("dialog.properties.items", paths.len() as u64)
        },
        paths,
        volume,
        tab,
        folder_hex,
        ..Default::default()
    };
    let pending = view.clone();
    s.properties_job = spawn_reply("properties", s.wake.clone(), move || build(pending))
        .ok()
        .map(Job::Metadata);
    view.rows.push((
        label("type"),
        if s.properties_job.is_some() {
            t("common.loading")
        } else {
            label("unavailable")
        },
    ));
    s.shell.overlays.properties = Some(view);
}

pub(crate) fn poll(s: &mut AppState) -> bool {
    let Some(view) = &mut s.shell.overlays.properties else {
        return false;
    };
    let mut changed = false;
    match &mut s.properties_job {
        Some(Job::Metadata(reply)) => {
            if let Some(result) = reply.take() {
                changed = true;
                s.properties_job = None;
                let Ok(loaded) = result else {
                    view.error = Some(label("unavailable"));
                    view.rows.clear();
                    return true;
                };
                let tab = view.tab;
                let folder_hex = std::mem::take(&mut view.folder_hex);
                *view = loaded;
                if view.paths.len() > 1 {
                    view.tab = tab;
                } else if tab == Tab::Style
                    && view.kind == Some(EntryKind::Dir)
                    && super::icon_overrides::favorite_icon_key(&view.paths[0]).is_some()
                {
                    view.tab = Tab::Style;
                    view.folder_hex = folder_hex;
                }
                if view.size_row.is_some() {
                    let paths = view.paths.clone();
                    let progress = Progress::default();
                    let weak = Arc::downgrade(&progress.lifetime);
                    let done = progress.done.clone();
                    match spawn_reply("properties-size", s.wake.clone(), move || {
                        core::scan(&paths, &done, || weak.strong_count() == 0)
                    }) {
                        Ok(task) => s.properties_job = Some(Job::Size(task, progress)),
                        Err(_) => stop_scan(view),
                    }
                }
            }
        }
        Some(Job::Size(task, progress)) => {
            changed |= progress.update();
            if let Some(result) = task.take() {
                s.properties_job = None;
                if let Ok(Some(stats)) = result {
                    finish_scan(view, stats);
                } else {
                    stop_scan(view);
                }
                changed = true;
            }
        }
        None => {}
    }
    let finished = match &mut s.property_task {
        Some(Task::Details(reply, _lifetime)) => reply.take().map(|r| match r {
            Ok(rows) => {
                view.details.extend(rows);
                view.inspected = true;
            }
            Err(e) => view.error = Some(e.to_string()),
        }),
        Some(Task::Hash(reply, progress)) => {
            changed |= progress.update();
            reply.take().map(|r| match r {
                Ok(Ok(hash)) => view.digest = Some(hash),
                Ok(Err(e)) => view.error = Some(e.to_string()),
                Err(e) => view.error = Some(e.to_string()),
            })
        }
        Some(Task::Save(reply)) => reply.take().map(|r| match r {
            Ok(Ok(())) => {
                view.error = None;
                view.permission_denied = false;
                if let Some(a) = &mut view.access {
                    a.mode = view.mode;
                }
            }
            Ok(Err(e)) => {
                view.permission_denied = cajonera_core::fsops::admin::is_io_permission_error(&e);
                view.error = Some(e.to_string());
            }
            Err(e) => {
                view.permission_denied = false;
                view.error = Some(e.to_string());
            }
        }),
        Some(Task::SaveAdmin(reply)) => reply.take().map(|r| match r {
            Ok(Ok(response)) => {
                if let Some(first) = response.results.first()
                    && first.ok
                {
                    view.error = None;
                    view.permission_denied = false;
                    if let Some(a) = &mut view.access {
                        a.mode = view.mode;
                    }
                } else {
                    view.permission_denied = false;
                    view.error = response
                        .results
                        .first()
                        .and_then(|item| item.error_message.clone())
                        .or_else(|| Some(t("ops.error.unknown")));
                }
            }
            Ok(Err(cajonera_core::fsops::admin::AdminInvokeError::Cancelled)) => {
                view.error = Some(t("ops.admin.cancelled"));
            }
            Ok(Err(cajonera_core::fsops::admin::AdminInvokeError::NotAuthorized { .. })) => {
                view.error = Some(t("ops.admin.not_authorized"));
            }
            Ok(Err(e)) => {
                view.error = Some(t_args("ops.admin.failed", &[("error", e.to_string())]));
            }
            Err(e) => view.error = Some(e.to_string()),
        }),
        None => None,
    };
    if finished.is_some() {
        s.property_task = None;
        changed = true;
    }
    changed
}

fn stop_scan(view: &mut PropertiesView) {
    if let Some(i) = view.size_row.take() {
        view.rows[i].1 = label("unavailable");
    }
}
fn finish_scan(view: &mut PropertiesView, stats: core::Totals) {
    let Some(i) = view.size_row.take() else {
        return;
    };
    view.rows[i].1 = size_text(Some(stats.bytes));
    view.rows
        .insert(i + 1, (label("disk"), size_text(stats.disk)));
    view.rows.insert(
        i + 2,
        (
            label("contains"),
            format!(
                "{} · {}",
                i18n::plural("dialog.properties.files", stats.files),
                i18n::plural("dialog.properties.folders", stats.folders)
            ),
        ),
    );
    if stats.skipped > 0 {
        view.rows
            .insert(i + 3, (label("partial"), stats.skipped.to_string()));
    }
    if view.paths.len() > 1 {
        view.permissions.push((
            label("permissions"),
            stats
                .common_access
                .map(mode_label)
                .unwrap_or_else(|| label("mixed")),
        ));
    }
}

fn choose_tab(s: &mut AppState, tab: Tab) {
    let Some(v) = &mut s.shell.overlays.properties else {
        return;
    };
    if matches!(s.property_task, Some(Task::Save(_))) {
        return;
    }
    if matches!(s.property_task, Some(Task::Details(..))) {
        s.property_task = None;
    }
    if tab == Tab::Style
        && let Some(key) = super::icon_overrides::favorite_icon_key(&v.paths[0])
    {
        let hex = s
            .config
            .as_ref()
            .and_then(|f| f.config().icon_overrides.get(&format!("color:{key}")))
            .unwrap_or_default();
        v.folder_hex = rune::TextEdit::new(hex.to_owned());
    }
    v.tab = tab;
    v.choosing = false;
    v.error = None;
    if tab != Tab::Details || v.inspected || s.property_task.is_some() {
        return;
    }
    let path = v.paths[0].clone();
    let mime = v.mime.clone();
    let lifetime = Arc::new(());
    let weak = Arc::downgrade(&lifetime);
    let volume = v.volume.is_some();
    match spawn_reply("properties-details", s.wake.clone(), move || {
        let mut rows = vec![];
        if volume {
            if let Some((fs, ro)) = core::details::disk(&path) {
                rows.push((label("filesystem"), fs));
                rows.push((
                    label("access"),
                    label(if ro { "readonly" } else { "readwrite" }),
                ));
            }
        } else if !mime.is_empty() {
            match core::details::media(&path, &mime, || weak.strong_count() == 0) {
                Ok(fields) => rows.extend(fields.into_iter().map(|(key, value)| {
                    (
                        label(if key == "title" { "media_title" } else { key }),
                        value,
                    )
                })),
                Err(e) => {
                    let msg = if e.kind() == std::io::ErrorKind::NotFound {
                        label(if mime == "application/pdf" {
                            "need_pdf"
                        } else {
                            "need_media"
                        })
                    } else {
                        e.to_string()
                    };
                    rows.push((label("details"), msg));
                }
            }
        }
        rows
    }) {
        Ok(reply) => s.property_task = Some(Task::Details(reply, lifetime)),
        Err(e) => v.error = Some(e.to_string()),
    }
}

fn start_hash(s: &mut AppState) {
    let Some(v) = &mut s.shell.overlays.properties else {
        return;
    };
    if s.property_task.is_some() || v.kind != Some(EntryKind::File) {
        return;
    }
    let path = v.paths[0].clone();
    let progress = Progress::default();
    let weak = Arc::downgrade(&progress.lifetime);
    let done = progress.done.clone();
    v.digest = None;
    v.error = None;
    match spawn_reply("sha256", s.wake.clone(), move || {
        core::sha256(&path, &done, || weak.strong_count() == 0)
    }) {
        Ok(reply) => s.property_task = Some(Task::Hash(reply, progress)),
        Err(e) => v.error = Some(e.to_string()),
    }
}

fn save_mode(s: &mut AppState) {
    let Some(v) = &mut s.shell.overlays.properties else {
        return;
    };
    let Some(access) = v.access.clone() else {
        return;
    };
    if s.property_task.is_some() || access.mode == v.mode {
        return;
    }
    let path = v.paths[0].clone();
    let mode = v.mode;
    v.error = None;
    v.permission_denied = false;
    match spawn_reply("properties-permissions", s.wake.clone(), move || {
        access.apply(&path, mode)
    }) {
        Ok(reply) => s.property_task = Some(Task::Save(reply)),
        Err(e) => v.error = Some(e.to_string()),
    }
}

fn save_mode_as_admin(s: &mut AppState) {
    let Some(v) = &mut s.shell.overlays.properties else {
        return;
    };
    let Some(access) = v.access.clone() else {
        return;
    };
    if s.property_task.is_some() || access.mode == v.mode {
        return;
    }
    let path = v.paths[0].clone();
    let mode = (access.mode & 0o7000) | (v.mode & 0o777);
    let request = cajonera_core::fsops::admin::AdminRequest::new(vec![
        cajonera_core::fsops::admin::AdminOp::SetPermissions { path, mode },
    ]);
    v.error = None;
    match spawn_reply("properties-permissions-admin", s.wake.clone(), move || {
        cajonera_core::fsops::admin::invoke_pkexec(&request)
    }) {
        Ok(reply) => s.property_task = Some(Task::SaveAdmin(reply)),
        Err(e) => v.error = Some(e.to_string()),
    }
}

fn mode_label(mode: u32) -> String {
    #[cfg(unix)]
    {
        format!("{}   {:03o}", format_permissions(mode), mode)
    }
    #[cfg(windows)]
    {
        label(if mode != 0 { "readonly" } else { "readwrite" })
    }
}
fn size_text(bytes: Option<u64>) -> String {
    match bytes {
        Some(n) if n >= 1024 => {
            let digits = n.to_string();
            let mut exact = String::new();
            for (i, ch) in digits.chars().enumerate() {
                if i > 0 && (digits.len() - i).is_multiple_of(3) {
                    exact.push('\u{202f}');
                }
                exact.push(ch);
            }
            let mut size = format_size(bytes);
            if i18n::current().decimal_comma() {
                size = size.replace('.', ",");
            }
            t_args(
                "dialog.properties.bytes",
                &[("size", size), ("bytes", exact)],
            )
        }
        _ => format_size(bytes),
    }
}

fn build(mut v: PropertiesView) -> PropertiesView {
    let path = &v.paths[0];
    if let Some(vol) = &v.volume {
        let used = vol
            .total_bytes
            .zip(vol.free_bytes)
            .map(|(a, b)| a.saturating_sub(b));
        v.rows = vec![
            (label("used"), size_text(used)),
            (label("free"), size_text(vol.free_bytes)),
            (label("capacity"), size_text(vol.total_bytes)),
            (label("mount"), path.display().to_string()),
        ];
        v.details.push((
            label("device"),
            vol.source.as_ref().unwrap_or(path).display().to_string(),
        ));
        if let Some(id) = &vol.uuid {
            v.details.push(("UUID".into(), id.clone()));
        }
        if let Some(health) = &vol.health {
            if let Some(model) = &health.model {
                v.details.push((label("disk_model"), model.clone()));
            }
            if let Some(status) = health.status {
                use cajonera_core::mounts::smart::SmartStatus;
                let status_key = match status {
                    SmartStatus::Ok => "smart_ok",
                    SmartStatus::Warning => "smart_warning",
                    SmartStatus::Failing => "smart_failing",
                };
                v.details.push((label("smart_status"), label(status_key)));
            }
            if let Some(temp) = health.temperature_c {
                v.details.push((label("temperature"), format!("{temp} °C")));
            }
            if let Some(hours) = health.power_on_hours {
                v.details
                    .push((label("power_on_hours"), format!("{hours} h")));
            }
        }
        if let Some(fs) = &vol.fs_type {
            v.rows.push((label("filesystem"), fs.clone()));
        }
        return v;
    }
    let parent = path.parent();
    let location = if v.paths.iter().all(|p| p.parent() == parent) {
        parent.unwrap_or(path).display().to_string()
    } else {
        label("multiple_locations")
    };
    if v.paths.len() > 1 {
        v.size_row = Some(1);
        v.rows = vec![
            (label("location"), location),
            (label("size"), t("common.loading")),
        ];
        return v;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        v.rows = vec![
            (label("location"), location),
            (label("size"), format_size(None)),
        ];
        v.error = Some(label("unavailable"));
        return v;
    };
    let kind = if core::is_link(&meta) {
        EntryKind::Symlink
    } else {
        cajonera_core::fs::kind_of(meta.file_type())
    };
    v.kind = Some(kind);
    let kind_text = match kind {
        EntryKind::File => {
            v.mime = cajonera_core::mime::MimeClassifier::with_shared_mime(None)
                .classify(path)
                .mime
                .as_str()
                .to_owned();
            v.bytes = meta.len();
            v.details.push(("MIME".into(), v.mime.clone()));
            if let Some(ext) = path.extension() {
                v.details
                    .push((label("extension"), ext.to_string_lossy().into_owned()));
            }
            #[cfg(unix)]
            {
                let db = cajonera_core::desktop::DesktopApps::load();
                v.association = db.default_for(&v.mime).map(|e| e.name.clone());
                v.apps = db
                    .open_with_candidates(&v.mime)
                    .into_iter()
                    .map(|e| (e.desktop_id().to_owned(), e.name.clone()))
                    .collect();
            }
            #[cfg(windows)]
            {
                v.association = core::windows_default(path);
            }
            crate::views::files::mime_label(&v.mime)
        }
        EntryKind::Dir => t("view.type.folder"),
        EntryKind::Symlink => label("link"),
        EntryKind::Other => label("special"),
    };
    v.rows.push((label("type"), kind_text));
    if kind == EntryKind::File
        && let Some(ext) = path.extension()
    {
        v.rows
            .push((label("format"), format!(".{}", ext.to_string_lossy())));
    }
    v.rows.push((label("location"), location));
    if kind == EntryKind::Dir {
        v.size_row = Some(v.rows.len());
        v.rows.push((label("size"), t("common.loading")));
    } else {
        v.rows.push((label("size"), size_text(Some(meta.len()))));
        if kind == EntryKind::File {
            v.rows
                .push((label("disk"), size_text(core::allocated(path, &meta))));
        }
    }
    if kind == EntryKind::Symlink {
        if let Ok(target) = fs::read_link(path) {
            v.rows
                .push((label("link_target"), target.display().to_string()));
        }
        v.details.push((
            label("link_target"),
            fs::canonicalize(path)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| label("unavailable")),
        ));
    }
    for (key, stamp) in [
        ("created", meta.created()),
        ("modified", meta.modified()),
        ("accessed", meta.accessed()),
    ] {
        if let Ok(time) = stamp {
            v.rows.push((label(key), format_datetime(Some(time))));
        }
    }
    v.access = core::Access::snapshot(path, &meta);
    v.mode = core::access(&meta);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        v.permissions.push((
            label("owner"),
            user_name(meta.uid()).unwrap_or_else(|| meta.uid().to_string()),
        ));
        v.permissions.push((
            label("group"),
            group_name(meta.gid()).unwrap_or_else(|| meta.gid().to_string()),
        ));
        if kind != EntryKind::Dir {
            v.details.push((label("inode"), meta.ino().to_string()));
            v.details.push((label("links"), meta.nlink().to_string()));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        v.details.push((
            label("attributes"),
            format!("0x{:X}", meta.file_attributes()),
        ));
    }
    v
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
            .strftime(i18n::current().date_time_format())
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
        assert_eq!(
            core::scan(std::slice::from_ref(&root), &AtomicU64::default(), || false)
                .unwrap()
                .bytes,
            12
        );
        let mixed = [root.join("a.txt"), root.join("sub")];
        assert!(core::scan(&mixed, &AtomicU64::default(), || true).is_none());

        let mut state = AppState::default();
        open_properties(&mut state, mixed.to_vec());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while state.properties_job.is_some() {
            assert!(
                std::time::Instant::now() < deadline,
                "selection size timeout"
            );
            poll(&mut state);
            std::thread::yield_now();
        }
        let view = state.shell.overlays.properties.as_ref().unwrap();
        assert!(view.size_row.is_none());
        assert!(
            view.rows
                .iter()
                .any(|(_, value)| *value == size_text(Some(12)))
        );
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
        let view = build(PropertiesView {
            paths: vec![file].into(),
            title: "a.txt".into(),
            ..Default::default()
        });
        assert!(view.size_row.is_none());
        let labels: Vec<&str> = view.rows.iter().map(|(label, _)| label.as_str()).collect();
        assert!(labels.contains(&t("dialog.properties.type").as_str()));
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
        let view = build(PropertiesView {
            paths: vec![root.clone()].into(),
            ..Default::default()
        });
        assert_eq!(view.rows[view.size_row.unwrap()].1, t("common.loading"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn open_folder_appearance_keeps_style_tab_and_color_hex_after_load() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Projects");
        fs::create_dir_all(&folder).unwrap();
        let key = super::super::icon_overrides::favorite_icon_key(&folder).unwrap();
        let mut config = cajonera_core::config::ConfigFile::load(dir.path().join("config.toml"));
        config
            .config_mut()
            .icon_overrides
            .set(&format!("color:{key}"), "#14B8A6");
        let mut state = AppState {
            config: Some(config),
            ..Default::default()
        };
        open_folder_appearance(&mut state, folder);
        assert_eq!(
            state.shell.overlays.properties.as_ref().unwrap().tab,
            Tab::Style
        );
        assert_eq!(
            state
                .shell
                .overlays
                .properties
                .as_ref()
                .unwrap()
                .folder_hex
                .text,
            "#14B8A6"
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while matches!(state.properties_job, Some(Job::Metadata(_))) {
            assert!(
                std::time::Instant::now() < deadline,
                "folder metadata timeout"
            );
            poll(&mut state);
            std::thread::yield_now();
        }
        let view = state.shell.overlays.properties.as_ref().unwrap();
        assert_eq!(view.tab, Tab::Style);
        assert_eq!(view.kind, Some(EntryKind::Dir));
        assert_eq!(view.folder_hex.text, "#14B8A6");
    }

    #[test]
    fn missing_target_yields_dashes_not_panic() {
        let view = build(PropertiesView {
            paths: vec![PathBuf::from("/no/such/path-cajonera-xyz")].into(),
            ..Default::default()
        });
        assert!(view.rows.iter().any(|(_, value)| value == "–"));
    }
}
