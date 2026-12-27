//! Optional KDE Connect UI flows: "Send via KDE Connect" and paired-device SFTP browsing.
//!
//! Device discovery, file sharing, and SFTP mount/unmount all run on background
//! workers via `rune::task::spawn_reply` so D-Bus calls never touch the UI thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use cajonera_core::ToastLevel;
use cajonera_core::kdeconnect::KdeConnectDevice;
use rune::Tx;

use super::{MenuCmd, MenuItemView, MenuView};
use crate::i18n::{t, t_args};
use crate::state::{AppState, KdeConnectPending};
use crate::views::sidebar::{SidebarGlyph, SidebarRowView};

/// Sidebar row id prefix for paired KDE Connect SFTP devices (`"kdeconnect:<device_id>"`).
pub(crate) const ROW_KDECONNECT_PREFIX: &str = "kdeconnect:";

/// Start the D-Bus signal listener and trigger an initial reachable-device scan.
pub(crate) fn start_listener_and_refresh(s: &mut AppState) {
    if !s.kdeconnect_available {
        return;
    }
    if s.kdeconnect_listener.is_none() {
        let dirty = Arc::clone(&s.kdeconnect_dirty);
        let wake = s.wake.clone();
        s.kdeconnect_listener = cajonera_core::kdeconnect::spawn_listener(move || {
            dirty.store(true, Ordering::Release);
            if let Some(waker) = &wake {
                waker();
            }
        });
    }
    refresh_devices(s);
}

/// Refresh the cached list of reachable KDE Connect devices off the UI thread.
pub(crate) fn refresh_devices(s: &mut AppState) {
    if !s.kdeconnect_available || s.kdeconnect_refresh_job.is_some() {
        return;
    }
    if let Ok(task) = rune::task::spawn_reply("kdeconnect-refresh", s.wake.clone(), || {
        cajonera_core::kdeconnect::reachable_devices().map_err(|e| e.to_string())
    }) {
        s.kdeconnect_refresh_job = Some(task);
    }
}

/// Build sidebar rows for reachable KDE Connect devices that expose the SFTP plugin.
pub(crate) fn sidebar_rows(s: &AppState) -> Vec<SidebarRowView> {
    s.kdeconnect_devices
        .iter()
        .filter(|device| device.has_sftp)
        .map(|device| {
            let mounted = device.sftp_mount_point.is_some();
            SidebarRowView {
                id: format!("{ROW_KDECONNECT_PREFIX}{}", device.id),
                label: device.name.clone(),
                glyph: SidebarGlyph::Drive,
                ejectable: mounted,
                detail: mounted.then(|| t("nav.kde_connect.mounted")),
                tooltip: Some(
                    device
                        .sftp_mount_point
                        .as_ref()
                        .map(|path| path.display().to_string())
                        .unwrap_or_else(|| "KDE Connect".to_owned()),
                ),
                ..SidebarRowView::default()
            }
        })
        .collect()
}

/// Navigate to a KDE Connect device's storage, mounting it via SFTP first if needed.
pub(crate) fn activate_sidebar_row(s: &mut AppState, device_id: &str) {
    if let Some(mount_point) = s
        .kdeconnect_devices
        .iter()
        .find(|device| device.id == device_id)
        .and_then(|device| device.sftp_mount_point.clone())
    {
        s.navigate(mount_point.display().to_string());
        return;
    }
    mount_device(s, device_id, true);
}

/// Mount a paired KDE Connect device's SFTP storage on a worker thread.
pub(crate) fn mount_device(s: &mut AppState, device_id: &str, navigate_after: bool) {
    let device_name = device_display_name(s, device_id);
    s.push_toast(
        ToastLevel::Info,
        t_args(
            "ops.kde_connect_mounting",
            &[("device", device_name.clone())],
        ),
    );
    let id = device_id.to_owned();
    match rune::task::spawn_reply("kdeconnect-mount", s.wake.clone(), move || {
        cajonera_core::kdeconnect::sftp_mount(&id).map_err(|e| e.to_string())
    }) {
        Ok(task) => s.kdeconnect_mount_job = Some((device_name, navigate_after, task)),
        Err(error) => s.push_toast(ToastLevel::Error, error.to_string()),
    }
}

/// Unmount a paired KDE Connect device's SFTP storage on a worker thread.
pub(crate) fn unmount_device(s: &mut AppState, device_id: &str) {
    let device_name = device_display_name(s, device_id);
    let id = device_id.to_owned();
    match rune::task::spawn_reply("kdeconnect-unmount", s.wake.clone(), move || {
        cajonera_core::kdeconnect::sftp_unmount(&id).map_err(|e| e.to_string())
    }) {
        Ok(task) => s.kdeconnect_unmount_job = Some((device_name, task)),
        Err(error) => s.push_toast(ToastLevel::Error, error.to_string()),
    }
}

/// Open the context menu for a KDE Connect SFTP device row in the sidebar.
pub(crate) fn open_device_menu(
    s: &mut AppState,
    device_id: String,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    let mounted = s
        .kdeconnect_devices
        .iter()
        .find(|device| device.id == device_id)
        .is_some_and(|device| device.sftp_mount_point.is_some());
    let mut items = vec![
        MenuItemView::new("open", t("ops.open"))
            .action(MenuCmd::KdeConnectOpenDevice)
            .arg(device_id.clone()),
        MenuItemView::separator(),
    ];
    if mounted {
        items.push(
            MenuItemView::new("unmount", t("nav.device.unmount"))
                .action(MenuCmd::KdeConnectUnmountDevice)
                .arg(device_id),
        );
    } else {
        items.push(
            MenuItemView::new("mount", t("nav.device.mount"))
                .action(MenuCmd::KdeConnectMountDevice)
                .arg(device_id),
        );
    }
    let menu = MenuView { title: None, items };
    tx.focus_when_shown("menu/open", true);
    s.shell.overlays.open_menu(menu, Some(point), Some(trigger));
}

fn device_display_name(s: &AppState, device_id: &str) -> String {
    s.kdeconnect_devices
        .iter()
        .find(|device| device.id == device_id)
        .map(|device| device.name.clone())
        .unwrap_or_else(|| device_id.to_owned())
}

/// Collect the files from `target` or the active selection that KDE Connect can send.
///
/// Directories are skipped because the KDE Connect Share plugin only transfers files.
pub(crate) fn sendable_paths(s: &AppState, target: Option<&Path>) -> Vec<PathBuf> {
    let raw = match target {
        Some(path) => vec![path.to_path_buf()],
        None => s.selection_in_order(),
    };
    raw.into_iter()
        .filter(|path| {
            !s.entry_kind(path)
                .is_some_and(cajonera_core::EntryKind::is_dir)
        })
        .collect()
}

/// Start querying reachable KDE Connect devices on a worker thread.
pub(crate) fn start_picker(s: &mut AppState, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        s.push_toast(ToastLevel::Warning, t("ops.kde_connect_files_only"));
        return;
    }
    s.kdeconnect_anchor = Some((
        s.shell.overlays.menu_point,
        s.shell.overlays.menu_trigger.take(),
    ));
    match rune::task::spawn_reply("kdeconnect-devices", s.wake.clone(), move || {
        cajonera_core::kdeconnect::reachable_devices().map_err(|e| e.to_string())
    }) {
        Ok(task) => s.kdeconnect_job = Some((paths, task)),
        Err(error) => s.push_toast(ToastLevel::Error, error.to_string()),
    }
}

/// Send the pending selection to the chosen KDE Connect device on a worker thread.
pub(crate) fn send_to(s: &mut AppState, device_id: &str) {
    let Some(pending) = s.kdeconnect_pending.take() else {
        return;
    };
    if pending.paths.is_empty() {
        return;
    }
    let device_name = pending
        .devices
        .iter()
        .find(|(id, _)| id == device_id)
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| device_id.to_owned());
    let id = device_id.to_owned();
    let paths = pending.paths;
    match rune::task::spawn_reply("kdeconnect-send", s.wake.clone(), move || {
        cajonera_core::kdeconnect::share_files(&id, &paths).map_err(|e| e.to_string())
    }) {
        Ok(task) => s.kdeconnect_send_job = Some((device_name, task)),
        Err(error) => s.push_toast(ToastLevel::Error, error.to_string()),
    }
}

/// Poll device signals, refresh, picker, transfer, and SFTP mount/unmount workers.
pub(crate) fn poll(s: &mut AppState, tx: &mut Tx) -> bool {
    if s.kdeconnect_dirty.swap(false, Ordering::AcqRel) {
        refresh_devices(s);
    }
    let mut changed = false;
    changed |= poll_refresh(s);
    changed |= poll_picker(s, tx);
    changed |= poll_send(s);
    changed |= poll_mount(s);
    changed |= poll_unmount(s);
    changed
}

fn poll_refresh(s: &mut AppState) -> bool {
    let Some(mut task) = s.kdeconnect_refresh_job.take() else {
        return false;
    };
    let Some(result) = task.take() else {
        s.kdeconnect_refresh_job = Some(task);
        return false;
    };
    let devices = match result {
        Ok(Ok(devices)) => devices,
        Ok(Err(_)) | Err(_) => Vec::new(),
    };
    if s.kdeconnect_devices != devices {
        s.kdeconnect_devices = devices;
        let volumes = s.volumes.clone();
        crate::poll::apply_volumes(s, &volumes);
        return true;
    }
    false
}

fn poll_picker(s: &mut AppState, tx: &mut Tx) -> bool {
    let Some((paths, mut task)) = s.kdeconnect_job.take() else {
        return false;
    };
    let Some(result) = task.take() else {
        s.kdeconnect_job = Some((paths, task));
        return false;
    };
    let (point, trigger) = s
        .kdeconnect_anchor
        .take()
        .unwrap_or((s.shell.overlays.menu_point, None));

    match result.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(devices) => open_device_menu_picker(s, paths, devices, point, trigger, tx),
        Err(error) => {
            s.push_toast(
                ToastLevel::Error,
                t_args("ops.kde_connect_failed", &[("error", error)]),
            );
        }
    }
    true
}

fn open_device_menu_picker(
    s: &mut AppState,
    paths: Vec<PathBuf>,
    devices: Vec<KdeConnectDevice>,
    point: Option<(f32, f32)>,
    trigger: Option<String>,
    tx: &mut Tx,
) {
    let shareable: Vec<KdeConnectDevice> = devices.into_iter().filter(|d| d.has_share).collect();
    if shareable.is_empty() {
        s.push_toast(ToastLevel::Warning, t("ops.kde_connect_no_devices"));
        return;
    }
    let items: Vec<MenuItemView> = shareable
        .iter()
        .map(|device| {
            MenuItemView::new(&format!("kdeconnect-{}", device.id), device.name.clone())
                .action(MenuCmd::SendViaKdeConnectTo)
                .arg(device.id.clone())
        })
        .collect();
    s.kdeconnect_pending = Some(KdeConnectPending {
        paths,
        devices: shareable
            .into_iter()
            .map(|device| (device.id, device.name))
            .collect(),
    });
    if let Some(first) = items.first() {
        tx.focus_when_shown(format!("menu/{}", first.key), true);
    }
    s.shell.overlays.open_menu(
        MenuView {
            title: Some(t("ops.kde_connect_choose")),
            items,
        },
        point,
        trigger,
    );
}

fn poll_send(s: &mut AppState) -> bool {
    let Some((device_name, mut task)) = s.kdeconnect_send_job.take() else {
        return false;
    };
    let Some(result) = task.take() else {
        s.kdeconnect_send_job = Some((device_name, task));
        return false;
    };
    match result.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(()) => {
            s.push_toast(
                ToastLevel::Success,
                t_args("ops.kde_connect_sent", &[("device", device_name)]),
            );
        }
        Err(error) => {
            s.push_toast(
                ToastLevel::Error,
                t_args("ops.kde_connect_failed", &[("error", error)]),
            );
        }
    }
    true
}

fn poll_mount(s: &mut AppState) -> bool {
    let Some((device_name, navigate_after, mut task)) = s.kdeconnect_mount_job.take() else {
        return false;
    };
    let Some(result) = task.take() else {
        s.kdeconnect_mount_job = Some((device_name, navigate_after, task));
        return false;
    };
    match result.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(path) => {
            s.push_toast(
                ToastLevel::Success,
                t_args("ops.kde_connect_mounted", &[("device", device_name)]),
            );
            refresh_devices(s);
            if navigate_after {
                s.navigate(path.display().to_string());
            }
        }
        Err(error) => {
            s.push_toast(
                ToastLevel::Error,
                t_args("ops.kde_connect_failed", &[("error", error)]),
            );
        }
    }
    true
}

fn poll_unmount(s: &mut AppState) -> bool {
    let Some((device_name, mut task)) = s.kdeconnect_unmount_job.take() else {
        return false;
    };
    let Some(result) = task.take() else {
        s.kdeconnect_unmount_job = Some((device_name, task));
        return false;
    };
    match result.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(()) => {
            s.push_toast(
                ToastLevel::Success,
                t_args("ops.kde_connect_unmounted", &[("device", device_name)]),
            );
            refresh_devices(s);
        }
        Err(error) => {
            s.push_toast(
                ToastLevel::Error,
                t_args("ops.kde_connect_failed", &[("error", error)]),
            );
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::shell::keys::context_menu_model;

    fn sample_device(
        id: &str,
        name: &str,
        has_share: bool,
        has_sftp: bool,
        mount: Option<&str>,
    ) -> KdeConnectDevice {
        KdeConnectDevice {
            id: id.into(),
            name: name.into(),
            device_type: "phone".into(),
            has_share,
            has_sftp,
            sftp_mount_point: mount.map(PathBuf::from),
        }
    }

    #[test]
    fn device_menu_filters_devices_without_share_plugin() {
        let mut s = AppState::default();
        let mut tx = Tx::default();
        let devices = vec![
            sample_device("dev_no_share", "Tablet", false, true, None),
            sample_device("dev_phone", "Pixel", true, true, None),
        ];
        open_device_menu_picker(
            &mut s,
            vec![PathBuf::from("/tmp/a.txt")],
            devices,
            None,
            None,
            &mut tx,
        );
        let menu = s.shell.overlays.menu.as_ref().expect("device menu opened");
        assert_eq!(menu.items.len(), 1);
        assert_eq!(menu.items[0].label, "Pixel");
        assert_eq!(menu.items[0].action, MenuCmd::SendViaKdeConnectTo);
        assert_eq!(menu.items[0].arg.as_deref(), Some("dev_phone"));
        assert!(s.kdeconnect_pending.is_some());
    }

    #[test]
    fn empty_shareable_devices_shows_warning_toast() {
        let mut s = AppState::default();
        let mut tx = Tx::default();
        open_device_menu_picker(
            &mut s,
            vec![PathBuf::from("/tmp/a.txt")],
            vec![],
            None,
            None,
            &mut tx,
        );
        assert!(s.shell.overlays.menu.is_none());
        assert_eq!(s.shell.overlays.toasts.len(), 1);
        assert_eq!(s.shell.overlays.toasts[0].level, ToastLevel::Warning);
    }

    #[test]
    fn context_menu_hides_kde_connect_when_unavailable() {
        let s = AppState::default();
        let menu = context_menu_model(&s);
        assert!(!menu.items.iter().any(|item| item.key == "kde-connect"));
    }

    #[test]
    fn start_picker_warns_when_only_folders_selected() {
        let mut s = AppState::default();
        start_picker(&mut s, Vec::new());
        assert!(s.kdeconnect_job.is_none());
        assert_eq!(s.shell.overlays.toasts.len(), 1);
        assert_eq!(s.shell.overlays.toasts[0].level, ToastLevel::Warning);
    }

    #[test]
    fn sidebar_rows_include_only_sftp_devices_with_mount_state() {
        let s = AppState {
            kdeconnect_devices: vec![
                sample_device("no_sftp", "Watch", true, false, None),
                sample_device("unmounted", "Pixel", true, true, None),
                sample_device(
                    "mounted",
                    "Galaxy",
                    true,
                    true,
                    Some("/run/user/1000/mounted"),
                ),
            ],
            ..AppState::default()
        };
        let rows = sidebar_rows(&s);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "kdeconnect:unmounted");
        assert_eq!(rows[0].label, "Pixel");
        assert!(!rows[0].ejectable);
        assert!(rows[0].detail.is_none());

        assert_eq!(rows[1].id, "kdeconnect:mounted");
        assert_eq!(rows[1].label, "Galaxy");
        assert!(rows[1].ejectable);
        assert!(rows[1].detail.is_some());
    }

    #[test]
    fn sidebar_device_menu_offers_mount_or_unmount_by_state() {
        let mut s = AppState {
            kdeconnect_devices: vec![
                sample_device("u1", "Pixel", true, true, None),
                sample_device("m1", "Galaxy", true, true, Some("/run/user/1000/m1")),
            ],
            ..AppState::default()
        };
        let mut tx = Tx::default();

        open_device_menu(&mut s, "u1".into(), (10.0, 20.0), "row".into(), &mut tx);
        let menu = s.shell.overlays.menu.as_ref().unwrap();
        assert!(
            menu.items
                .iter()
                .any(|item| item.action == MenuCmd::KdeConnectMountDevice)
        );
        assert!(
            !menu
                .items
                .iter()
                .any(|item| item.action == MenuCmd::KdeConnectUnmountDevice)
        );

        open_device_menu(&mut s, "m1".into(), (10.0, 20.0), "row".into(), &mut tx);
        let menu = s.shell.overlays.menu.as_ref().unwrap();
        assert!(
            menu.items
                .iter()
                .any(|item| item.action == MenuCmd::KdeConnectUnmountDevice)
        );
        assert!(
            !menu
                .items
                .iter()
                .any(|item| item.action == MenuCmd::KdeConnectMountDevice)
        );
    }
}
