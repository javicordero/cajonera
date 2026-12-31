//! Devices sidebar menu and the blocking mount/open jobs behind the menus.
//!
//! Mount actions run on a worker via `rune::task::spawn_reply` (zbus calls
//! must never touch the UI thread) and ask for confirmation first, as the
//! core udisks2 boundary requires. On success the volume list refreshes.

use std::path::PathBuf;

use cajonera_core::Command;
use cajonera_core::ToastLevel;
use rune::Tx;

use super::{BlockingKind, ConfirmCmd, ConfirmDialog, MenuCmd, MenuItemView, MenuView};
use crate::i18n::t;
use crate::state::AppState;
use crate::views::shell::icon_overrides as icons;

/// Data a device row needs for its context menu, captured at press time.
#[derive(Clone, Debug)]
pub(crate) struct DeviceMenuData {
    /// Mount point (the row target).
    pub mount_point: PathBuf,
    /// Backing device path, when the snapshot carries one.
    pub source: Option<PathBuf>,
    /// Icon override key for this volume.
    pub icon_key: String,
    /// Whether the volume is removable (offers eject).
    pub removable: bool,
    /// Whether the device is currently mounted (unmounted offers mount).
    pub mounted: bool,
    /// Network locations have no block-device actions.
    pub network: bool,
}

/// Open the device row menu (Open, icon, mount actions, properties).
pub(crate) fn open_device_menu(
    s: &mut AppState,
    data: DeviceMenuData,
    point: (f32, f32),
    trigger: String,
    tx: &mut Tx,
) {
    let mount = data.mount_point.clone();
    let mut items = vec![
        MenuItemView::new("open", t("ops.open"))
            .action(MenuCmd::OpenTarget)
            .target(mount.clone()),
        MenuItemView::separator(),
        MenuItemView::new("change-icon", t("ops.change_icon"))
            .action(MenuCmd::ChangeIcon)
            .target(mount.clone())
            .arg(data.icon_key.clone()),
    ];
    if icons::has_override(s, &data.icon_key) {
        items.push(
            MenuItemView::new("reset-icon", t("ops.reset_icon"))
                .action(MenuCmd::ResetIcon)
                .target(mount.clone())
                .arg(data.icon_key.clone()),
        );
    }
    items.push(MenuItemView::separator());
    if data.network && data.mounted && data.removable {
        items.push(
            MenuItemView::new("disconnect", t("network.connect.disconnect"))
                .action(MenuCmd::DisconnectNetwork)
                .target(mount.clone()),
        );
    }
    if !data.network && !data.mounted {
        items.push(
            MenuItemView::new("mount", t("nav.device.mount"))
                .action(MenuCmd::MountDevice)
                .target(mount.clone()),
        );
    }
    if !data.network && mount != std::path::Path::new("/") {
        items.push(
            MenuItemView::new("unmount", t("nav.device.unmount"))
                .action(MenuCmd::UnmountDevice)
                .target(mount.clone()),
        );
    }
    if !data.network
        && data.removable
        && let Some(source) = &data.source
    {
        items.push(
            MenuItemView::new("eject", t("nav.device.eject"))
                .action(MenuCmd::EjectDevice)
                .target(mount.clone())
                .arg(source.display().to_string()),
        );
    }
    let is_hidden = s
        .config
        .as_ref()
        .is_some_and(|file| file.config().sidebar.is_device_hidden(&data.icon_key));
    if is_hidden {
        items.push(
            MenuItemView::new("unhide-device", t("sidebar.show_device"))
                .action(MenuCmd::UnhideDevice)
                .arg(data.icon_key.clone()),
        );
    } else {
        items.push(
            MenuItemView::new("hide-device", t("sidebar.hide_device"))
                .action(MenuCmd::HideDevice)
                .arg(data.icon_key.clone()),
        );
    }
    if !data.network {
        items.push(MenuItemView::separator());
        if data.mounted {
            items.push(
                MenuItemView::new("disk-usage-map", t("ops.disk_usage_map"))
                    .action(MenuCmd::DiskUsageMap)
                    .target(mount.clone()),
            );
        }
        items.push(
            MenuItemView::new("properties", t("ops.properties"))
                .action(MenuCmd::VolumeProperties)
                .target(mount),
        );
    }
    let menu = MenuView { title: None, items };
    tx.focus_when_shown("menu/open", true);
    s.shell.overlays.open_menu(menu, Some(point), Some(trigger));
}

/// Ask before unmounting the device mounted at `mount_point`.
pub(crate) fn request_unmount(s: &mut AppState, mount_point: PathBuf) {
    s.shell.overlays.confirm = Some(ConfirmDialog {
        title: t("nav.device.unmount"),
        message: crate::i18n::t_args(
            "nav.device.unmount_confirm",
            &[("name", mount_point.display().to_string())],
        ),
        confirm: t("nav.device.unmount"),
        action: ConfirmCmd::UnmountDevices,
        targets: vec![mount_point],
        arg: None,
        admin_request: None,
    });
}

/// Ask before ejecting the drive behind `source` (mounted at `mount_point`).
pub(crate) fn request_eject(s: &mut AppState, mount_point: &std::path::Path, source: PathBuf) {
    s.shell.overlays.confirm = Some(ConfirmDialog {
        title: t("nav.device.eject"),
        message: mount_point.display().to_string(),
        confirm: t("nav.device.eject"),
        action: ConfirmCmd::EjectDevices,
        targets: vec![source],
        arg: None,
        admin_request: None,
    });
}

/// Start a blocking shell job on a worker, replacing any running one.
pub(crate) fn start_blocking_job(
    s: &mut AppState,
    kind: BlockingKind,
    job: impl FnOnce() -> Result<(), String> + Send + 'static,
) {
    match rune::task::spawn_reply("shell-job", s.wake.clone(), job) {
        Ok(task) => s.blocking_job = Some((kind, task)),
        Err(error) => {
            let message = error.to_string();
            s.push_toast(ToastLevel::Error, message);
        }
    }
}

/// Poll the blocking worker; errors toast, mount actions refresh volumes.
pub(crate) fn poll_blocking_job(s: &mut AppState) -> bool {
    let Some((kind, mut task)) = s.blocking_job.take() else {
        return false;
    };
    let Some(result) = task.take() else {
        s.blocking_job = Some((kind, task));
        return false;
    };
    match result.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(()) => {
            if kind == BlockingKind::MountAction {
                s.send(Command::RefreshVolumes);
            }
        }
        Err(error) => s.push_toast(ToastLevel::Error, error),
    }
    true
}

/// Unmount targets on a worker (first error wins). Confirm dispatch calls this.
pub(crate) fn run_unmounts(s: &mut AppState, targets: Vec<PathBuf>) {
    start_blocking_job(s, BlockingKind::MountAction, move || {
        for mount in &targets {
            cajonera_core::mounts::unmount(mount)
                .map_err(|error| super::in_use::disk_error(Some(mount), &error))?;
        }
        Ok(())
    });
}

/// Poll the "Open with" candidate load; on ready, show the submenu at the
/// captured anchor (or toast when no application claims the type).
pub(crate) fn poll_open_with(s: &mut AppState, tx: &mut Tx) -> bool {
    let Some((path, mime, mut task)) = s.open_with_job.take() else {
        return false;
    };
    let Some(result) = task.take() else {
        s.open_with_job = Some((path, mime, task));
        return false;
    };
    let candidates = result.unwrap_or_default();
    let (point, trigger) = s
        .open_with_anchor
        .take()
        .unwrap_or((s.shell.overlays.menu_point, None));
    if candidates.is_empty() {
        s.push_toast(ToastLevel::Warning, t("ops.open_with_none"));
        return true;
    }
    let set_default = s.open_with_set_default;
    let action = if set_default {
        MenuCmd::SetDefaultAndOpen
    } else {
        MenuCmd::OpenWithApp
    };
    let mut items: Vec<MenuItemView> = candidates
        .iter()
        .map(|(id, name)| open_with_entry(id, name, &path, action))
        .collect();
    if !set_default {
        items.push(MenuItemView::separator());
        items.push(
            MenuItemView::new("openwith-set-default", t("ops.set_default_app"))
                .action(MenuCmd::SetDefaultApp)
                .target(path.clone())
                .arg(mime),
        );
    }
    let first = items.first().map(|item| format!("menu/{}", item.key));
    s.shell
        .overlays
        .open_menu(MenuView { title: None, items }, point, trigger);
    if candidates.len() > SEARCHABLE_APPS {
        super::menu_search::attach(s, false, tx);
    } else if let Some(first) = first {
        tx.focus_when_shown(first, true);
    }
    true
}

/// More applications than these and their menu gets a search field.
const SEARCHABLE_APPS: usize = 8;

/// The entry that opens `path` with the application `id`.
pub(super) fn open_with_entry(
    id: &str,
    name: &str,
    path: &std::path::Path,
    action: MenuCmd,
) -> MenuItemView {
    MenuItemView::new(&format!("openwith-{id}"), name)
        .action(action)
        .target(path.to_path_buf())
        .arg(id)
}

/// Eject targets on a worker. Confirm dispatch and the row button call this
/// through [`request_eject`] confirmation first.
pub(crate) fn run_ejects(s: &mut AppState, targets: Vec<PathBuf>) {
    let mounted: Vec<(PathBuf, PathBuf)> = s
        .volumes
        .iter()
        .filter_map(|volume| Some((volume.source.clone()?, volume.mount_point.clone())))
        .collect();
    start_blocking_job(s, BlockingKind::MountAction, move || {
        for source in &targets {
            cajonera_core::mounts::eject(&source.display().to_string()).map_err(|error| {
                let mount = mounted.iter().find(|(device, _)| device == source);
                super::in_use::disk_error(mount.map(|(_, mount)| mount.as_path()), &error)
            })?;
        }
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_menu_never_offers_block_actions_or_properties() {
        let mut state = AppState::default();
        let mut tx = Tx::default();
        open_device_menu(
            &mut state,
            DeviceMenuData {
                mount_point: "/mnt/offline".into(),
                source: Some("/dev/example".into()),
                icon_key: "mount:/mnt/offline".into(),
                removable: true,
                mounted: false,
                network: true,
            },
            (0.0, 0.0),
            "test".into(),
            &mut tx,
        );
        let menu = state.shell.overlays.menu.as_ref().unwrap();
        let keys: Vec<_> = menu.items.iter().map(|item| item.key.as_str()).collect();
        assert!(keys.contains(&"open"));
        assert!(keys.contains(&"change-icon"));
        for forbidden in ["mount", "unmount", "eject", "properties", "disconnect"] {
            assert!(!keys.contains(&forbidden));
        }

        open_device_menu(
            &mut state,
            DeviceMenuData {
                mount_point: "/run/user/1000/gvfs/smb-share:server=nas,share=media".into(),
                source: None,
                icon_key: "mount:/run/user/1000/gvfs/smb-share:server=nas,share=media".into(),
                removable: true,
                mounted: true,
                network: true,
            },
            (0.0, 0.0),
            "test".into(),
            &mut tx,
        );
        let menu = state.shell.overlays.menu.as_ref().unwrap();
        let keys: Vec<_> = menu.items.iter().map(|item| item.key.as_str()).collect();
        assert!(keys.contains(&"disconnect"));
        for forbidden in ["mount", "unmount", "eject", "properties"] {
            assert!(!keys.contains(&forbidden));
        }
    }
}
