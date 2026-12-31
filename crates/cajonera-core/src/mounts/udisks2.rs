//! udisks2 integration over the system bus.
//!
//! udisks2 is the only component allowed to mount, unmount or eject devices:
//! Cajonera never edits `/etc/fstab` or mounts by itself. All calls here are
//! request stubs - the UI must confirm before calling [`unmount`] or [`eject`].
//!
//! The signal listener runs on its own thread because zbus 6 is async-only: the
//! thread drives the future with [`zbus::block_on`] and forwards coalesced
//! "something changed" ticks through a channel. The consumer re-snapshots the
//! volumes; signals are hints, never state.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};

use crossbeam_channel::Sender;
use zbus::export::futures_core::Stream;
use zbus::wire::{OwnedObjectPath, OwnedVariant, Variant};

use super::MountError;
use super::smart::{DiskHealth, RawAtaSmart, RawNvmeSmart, build_health};

const UDISKS: &str = "org.freedesktop.UDisks2";
const OBJECT_MANAGER_PATH: &str = "/org/freedesktop/UDisks2";
const OBJECT_MANAGER: &str = "org.freedesktop.DBus.ObjectManager";
const BLOCK_IFACE: &str = "org.freedesktop.UDisks2.Block";
const FILESYSTEM_IFACE: &str = "org.freedesktop.UDisks2.Filesystem";
const ENCRYPTED_IFACE: &str = "org.freedesktop.UDisks2.Encrypted";
const DRIVE_IFACE: &str = "org.freedesktop.UDisks2.Drive";
const DRIVE_ATA_IFACE: &str = "org.freedesktop.UDisks2.Drive.Ata";
const NVME_CONTROLLER_IFACE: &str = "org.freedesktop.UDisks2.NVMe.Controller";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

fn dbus(error: impl std::fmt::Display) -> MountError {
    MountError::Dbus(error.to_string())
}

/// Whether `org.freedesktop.UDisks2` currently owns a name on the system bus.
///
/// Availability is always detected, never assumed (headless machines have no
/// udisks2).
pub fn available() -> bool {
    zbus::block_on(async {
        let connection = zbus::Connection::system().await.ok()?;
        let reply = connection
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "NameHasOwner",
                &(UDISKS,),
            )
            .await
            .ok()?;
        reply.body().deserialize::<bool>().ok()
    })
    .unwrap_or(false)
}

#[derive(Default)]
struct StopState {
    stop: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl StopState {
    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        // Drop the lock before waking: a waker may poll the future synchronously.
        let waker = self.waker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Handle to the udisks2 signal thread.
///
/// Dropping it asks the thread to stop and wakes it immediately; it never blocks
/// the caller.
pub struct Listener {
    state: Arc<StopState>,
}

impl Listener {
    /// Ask the listener to stop.
    pub fn stop(&self) {
        self.state.stop();
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Spawn the udisks2 listener when udisks2 is available.
///
/// Every `InterfacesAdded`/`InterfacesRemoved`/`PropertiesChanged` signal from the
/// ObjectManager produces at most one pending tick on `tx` (coalesced with
/// `try_send`); the receiver should re-snapshot on each tick.
pub fn spawn_listener(tx: Sender<()>) -> Option<Listener> {
    if !available() {
        return None;
    }
    let state = Arc::new(StopState::default());
    let thread_state = Arc::clone(&state);
    std::thread::Builder::new()
        .name("udisks2-signals".to_owned())
        .spawn(move || {
            let _ = zbus::block_on(async {
                let connection = zbus::Connection::system().await?;
                let proxy =
                    zbus::Proxy::new(&connection, UDISKS, OBJECT_MANAGER_PATH, OBJECT_MANAGER)
                        .await?;
                let mut signals = proxy.receive_all_signals().await?;
                while let Some(_signal) = next_signal(&mut signals, &thread_state).await {
                    let _ = tx.try_send(());
                }
                Ok::<(), zbus::Error>(())
            });
        })
        .ok()?;
    Some(Listener { state })
}

/// Wait for the next signal, but wake up as soon as the listener is stopped.
async fn next_signal<S>(stream: &mut S, state: &StopState) -> Option<S::Item>
where
    S: Stream + Unpin,
{
    std::future::poll_fn(|cx| {
        if state.stopped() {
            return Poll::Ready(None);
        }
        *state.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(cx.waker().clone());
        // Re-check after publishing the waker so a concurrent stop() cannot be lost.
        if state.stopped() {
            state.waker.lock().unwrap_or_else(|e| e.into_inner()).take();
            return Poll::Ready(None);
        }
        let poll = std::pin::Pin::new(&mut *stream).poll_next(cx);
        if poll.is_ready() {
            state.waker.lock().unwrap_or_else(|e| e.into_inner()).take();
        }
        poll
    })
    .await
}

/// Unmount the filesystem mounted at `mount_point` through udisks2.
///
/// The UI must have asked the user first; polkit may still prompt.
pub fn unmount(mount_point: &Path) -> Result<(), MountError> {
    let object = block_object_for_mount(mount_point)?;
    call(&object, FILESYSTEM_IFACE, "Unmount", &HashMap::new())
}

/// Mount the filesystem on `device` (e.g. `/dev/sdb1` or `sdb1`) through udisks2.
///
/// The UI must have asked the user first; polkit may still prompt.
pub fn mount(device: &str) -> Result<(), MountError> {
    let block = block_object_path(device);
    call(&block, FILESYSTEM_IFACE, "Mount", &HashMap::new())
}

/// Safely eject or power off the drive that hosts `device` (e.g. `/dev/sdb1` or `sdb1`).
///
/// Unmounts all mounted filesystems belonging to the drive (and locks any
/// unlocked encrypted containers on it) before calling `Drive.Eject` (when
/// `Ejectable`) or `Drive.PowerOff` (when `CanPowerOff`). UDisks2 refuses
/// both `Drive.Eject` and `Drive.PowerOff` with `DeviceBusy` while any
/// partition on the drive remains mounted, and USB hard drives typically
/// advertise `CanPowerOff = true` with `Ejectable = false`.
///
/// The UI must have asked the user first; polkit may still prompt.
pub fn eject(device: &str) -> Result<(), MountError> {
    let canonical = std::fs::canonicalize(device)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| device.to_owned());
    let block = block_object_path(&canonical);

    zbus::block_on(async {
        let connection = zbus::Connection::system().await.map_err(dbus)?;
        let managed = get_managed_objects(&connection).await?;
        let (blocks, drives) = parse_managed_objects(managed);

        let drive_path = blocks
            .iter()
            .find(|b| b.path == block)
            .and_then(|b| b.drive.clone())
            .or(drive_object_path_on(&connection, &block).await)
            .unwrap_or_else(|| "/".to_owned());

        let drive_caps = drives.get(&drive_path).copied().unwrap_or_default();
        let steps = plan_eject(&block, &drive_path, &blocks, drive_caps);
        let empty: HashMap<String, Variant<'static>> = HashMap::new();

        for step in steps {
            match step {
                EjectStep::Unmount(path) => {
                    if let Err(err) =
                        call_on(&connection, &path, FILESYSTEM_IFACE, "Unmount", &empty).await
                        && !is_not_mounted_error(&err)
                    {
                        return Err(err);
                    }
                }
                EjectStep::Lock(path) => {
                    call_on(&connection, &path, ENCRYPTED_IFACE, "Lock", &empty).await?;
                }
                EjectStep::EjectDrive(path) => {
                    call_on(&connection, &path, DRIVE_IFACE, "Eject", &empty).await?;
                }
                EjectStep::PowerOffDrive(path) => {
                    call_on(&connection, &path, DRIVE_IFACE, "PowerOff", &empty).await?;
                }
            }
        }
        Ok(())
    })
}

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedVariant>>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ManagedBlock {
    path: String,
    drive: Option<String>,
    crypto_backing_device: Option<String>,
    cleartext_device: Option<String>,
    has_mounted_filesystem: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DriveCapabilities {
    ejectable: bool,
    can_power_off: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum EjectStep {
    Unmount(String),
    Lock(String),
    EjectDrive(String),
    PowerOffDrive(String),
}

async fn get_managed_objects(connection: &zbus::Connection) -> Result<ManagedObjects, MountError> {
    let reply = connection
        .call_method(
            Some(UDISKS),
            OBJECT_MANAGER_PATH,
            Some(OBJECT_MANAGER),
            "GetManagedObjects",
            &(),
        )
        .await
        .map_err(dbus)?;
    reply.body().deserialize::<ManagedObjects>().map_err(dbus)
}

fn non_root_object_path(value: OwnedVariant) -> Option<String> {
    OwnedObjectPath::try_from(value)
        .ok()
        .map(|p| p.to_string())
        .filter(|p| p != "/")
}

fn parse_managed_objects(
    managed: ManagedObjects,
) -> (Vec<ManagedBlock>, HashMap<String, DriveCapabilities>) {
    let mut blocks = Vec::new();
    let mut drives = HashMap::new();

    for (object_path, mut interfaces) in managed {
        let path = object_path.to_string();

        if let Some(mut drive_props) = interfaces.remove(DRIVE_IFACE) {
            let ejectable = drive_props
                .remove("Ejectable")
                .and_then(|v| bool::try_from(v).ok())
                .unwrap_or(false);
            let can_power_off = drive_props
                .remove("CanPowerOff")
                .and_then(|v| bool::try_from(v).ok())
                .unwrap_or(false);
            drives.insert(
                path.clone(),
                DriveCapabilities {
                    ejectable,
                    can_power_off,
                },
            );
        }

        if let Some(mut block_props) = interfaces.remove(BLOCK_IFACE) {
            let drive = block_props.remove("Drive").and_then(non_root_object_path);
            let crypto_backing_device = block_props
                .remove("CryptoBackingDevice")
                .and_then(non_root_object_path);
            let cleartext_device = interfaces
                .remove(ENCRYPTED_IFACE)
                .and_then(|mut props| props.remove("CleartextDevice"))
                .and_then(non_root_object_path);
            let has_mounted_filesystem = interfaces
                .remove(FILESYSTEM_IFACE)
                .and_then(|mut props| props.remove("MountPoints"))
                .and_then(|v| Vec::<Vec<u8>>::try_from(v).ok())
                .is_some_and(|mounts| !mounts.is_empty());

            blocks.push(ManagedBlock {
                path,
                drive,
                crypto_backing_device,
                cleartext_device,
                has_mounted_filesystem,
            });
        }
    }

    (blocks, drives)
}

fn plan_eject(
    target_block: &str,
    drive_path: &str,
    blocks: &[ManagedBlock],
    drive_caps: DriveCapabilities,
) -> Vec<EjectStep> {
    let mut drive_blocks: Vec<&ManagedBlock> = if drive_path != "/" {
        blocks
            .iter()
            .filter(|b| b.drive.as_deref() == Some(drive_path))
            .collect()
    } else {
        blocks.iter().filter(|b| b.path == target_block).collect()
    };
    drive_blocks.sort_by(|a, b| a.path.cmp(&b.path));

    let mut steps = Vec::new();
    let mut unmounted = std::collections::HashSet::new();

    // Unmount cleartext filesystems and lock their encrypted backing devices first.
    for block in &drive_blocks {
        let mut cleartext_paths: Vec<&str> = Vec::new();
        if let Some(ct) = block.cleartext_device.as_deref() {
            cleartext_paths.push(ct);
        }
        for other in blocks {
            if other.crypto_backing_device.as_deref() == Some(block.path.as_str())
                && !cleartext_paths.contains(&other.path.as_str())
            {
                cleartext_paths.push(other.path.as_str());
            }
        }
        if cleartext_paths.is_empty() {
            continue;
        }
        cleartext_paths.sort_unstable();
        for ct_path in cleartext_paths {
            if blocks
                .iter()
                .any(|b| b.path == ct_path && b.has_mounted_filesystem)
                && unmounted.insert(ct_path.to_owned())
            {
                steps.push(EjectStep::Unmount(ct_path.to_owned()));
            }
        }
        steps.push(EjectStep::Lock(block.path.clone()));
    }

    // Unmount all mounted filesystems on the drive itself.
    for block in &drive_blocks {
        if block.has_mounted_filesystem && unmounted.insert(block.path.clone()) {
            steps.push(EjectStep::Unmount(block.path.clone()));
        }
    }

    // Eject removable media (e.g. optical) or power off USB drives.
    if drive_path != "/" {
        if drive_caps.ejectable {
            steps.push(EjectStep::EjectDrive(drive_path.to_owned()));
        } else if drive_caps.can_power_off {
            steps.push(EjectStep::PowerOffDrive(drive_path.to_owned()));
        }
    }

    steps
}

fn is_not_mounted_error(err: &MountError) -> bool {
    matches!(err, MountError::Dbus(msg) if msg.contains("UDisks2.Error.NotMounted"))
}

/// Populate `volume.health` for local block-device volumes via udisks2.
///
/// Shares a single D-Bus system connection and deduplicates lookups by drive
/// object path so multiple partitions on the same disk are only queried once.
/// Silently skips volumes when udisks2 is unavailable or exposes no SMART data.
///
/// Returns `true` if any volume's `health` value changed.
pub fn enrich_volumes_health(volumes: &mut [crate::events::Volume]) -> bool {
    let sources: Vec<Option<String>> = volumes
        .iter()
        .map(|v| {
            v.source
                .as_deref()
                .map(|p| {
                    std::fs::canonicalize(p)
                        .unwrap_or_else(|_| p.to_path_buf())
                        .to_string_lossy()
                        .into_owned()
                })
                .filter(|s| s.starts_with("/dev/"))
        })
        .collect();
    if sources.iter().all(Option::is_none) {
        return false;
    }

    let results: Vec<Option<DiskHealth>> = zbus::block_on(async {
        let Ok(connection) = zbus::Connection::system().await else {
            return vec![None; sources.len()];
        };
        let mut drive_cache: HashMap<String, Option<DiskHealth>> = HashMap::new();
        let mut out = Vec::with_capacity(sources.len());
        for src in &sources {
            let Some(dev) = src else {
                out.push(None);
                continue;
            };
            let block_path = block_object_path(dev);
            let Some(drive_path) = drive_object_path_on(&connection, &block_path).await else {
                out.push(None);
                continue;
            };
            if drive_path == "/" {
                out.push(None);
                continue;
            }
            if let Some(cached) = drive_cache.get(&drive_path) {
                out.push(cached.clone());
                continue;
            }
            let health = read_drive_health(&connection, &drive_path).await;
            drive_cache.insert(drive_path, health.clone());
            out.push(health);
        }
        out
    });

    let mut changed = false;
    for (volume, next_health) in volumes.iter_mut().zip(results) {
        if volume.health != next_health {
            volume.health = next_health;
            changed = true;
        }
    }
    changed
}

async fn drive_object_path_on(connection: &zbus::Connection, block_path: &str) -> Option<String> {
    let reply = connection
        .call_method(
            Some(UDISKS),
            block_path,
            Some(PROPERTIES),
            "Get",
            &(BLOCK_IFACE, "Drive"),
        )
        .await
        .ok()?;
    let value: OwnedVariant = reply.body().deserialize().ok()?;
    OwnedObjectPath::try_from(value).ok().map(|p| p.to_string())
}

async fn get_all_props(
    connection: &zbus::Connection,
    object_path: &str,
    interface: &str,
) -> Option<HashMap<String, OwnedVariant>> {
    let reply = connection
        .call_method(
            Some(UDISKS),
            object_path,
            Some(PROPERTIES),
            "GetAll",
            &(interface,),
        )
        .await
        .ok()?;
    reply
        .body()
        .deserialize::<HashMap<String, OwnedVariant>>()
        .ok()
}

async fn read_drive_health(connection: &zbus::Connection, drive_path: &str) -> Option<DiskHealth> {
    let mut drive_props = get_all_props(connection, drive_path, DRIVE_IFACE)
        .await
        .unwrap_or_default();
    let model = drive_props
        .remove("Model")
        .and_then(|v| String::try_from(v).ok());

    let ata = get_all_props(connection, drive_path, DRIVE_ATA_IFACE)
        .await
        .map(parse_ata_props);
    let nvme = if ata.is_none() {
        get_all_props(connection, drive_path, NVME_CONTROLLER_IFACE)
            .await
            .map(parse_nvme_props)
    } else {
        None
    };

    build_health(model.as_deref(), ata.as_ref(), nvme.as_ref())
}

fn parse_ata_props(mut props: HashMap<String, OwnedVariant>) -> RawAtaSmart {
    RawAtaSmart {
        smart_enabled: props
            .remove("SmartEnabled")
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(false),
        smart_updated: props
            .remove("SmartUpdated")
            .and_then(|v| u64::try_from(v).ok())
            .unwrap_or(0),
        smart_failing: props
            .remove("SmartFailing")
            .and_then(|v| bool::try_from(v).ok())
            .unwrap_or(false),
        temperature_k: props
            .remove("SmartTemperature")
            .and_then(|v| f64::try_from(v).ok()),
        power_on_seconds: props
            .remove("SmartPowerOnSeconds")
            .and_then(|v| u64::try_from(v).ok()),
        num_attributes_failing: props
            .remove("SmartNumAttributesFailing")
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(0),
        num_bad_sectors: props
            .remove("SmartNumBadSectors")
            .and_then(|v| i64::try_from(v).ok())
            .unwrap_or(0),
    }
}

fn parse_nvme_props(mut props: HashMap<String, OwnedVariant>) -> RawNvmeSmart {
    RawNvmeSmart {
        smart_updated: props
            .remove("SmartUpdated")
            .and_then(|v| u64::try_from(v).ok())
            .unwrap_or(0),
        temperature_k: props
            .remove("SmartTemperature")
            .and_then(|v| u16::try_from(v).ok()),
        power_on_hours: props
            .remove("SmartPowerOnHours")
            .and_then(|v| u64::try_from(v).ok()),
        critical_warnings: props
            .remove("SmartCriticalWarning")
            .and_then(|v| Vec::<String>::try_from(v).ok())
            .unwrap_or_default(),
    }
}

async fn call_on(
    connection: &zbus::Connection,
    object_path: &str,
    interface: &str,
    method: &str,
    body: &HashMap<String, Variant<'static>>,
) -> Result<(), MountError> {
    connection
        .call_method(Some(UDISKS), object_path, Some(interface), method, body)
        .await
        .map(|_| ())
        .map_err(dbus)
}

fn call(
    object_path: &str,
    interface: &str,
    method: &str,
    body: &HashMap<String, Variant<'static>>,
) -> Result<(), MountError> {
    zbus::block_on(async {
        let connection = zbus::Connection::system().await.map_err(dbus)?;
        call_on(&connection, object_path, interface, method, body).await
    })
}

fn block_object_path(device: &str) -> String {
    let name = Path::new(device)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| device.to_owned());
    format!("{OBJECT_MANAGER_PATH}/block_devices/{name}")
}

fn block_object_for_mount(mount_point: &Path) -> Result<String, MountError> {
    let text = std::fs::read_to_string("/proc/self/mountinfo").map_err(MountError::Io)?;
    let records = super::mountinfo::parse(&text);
    // Exact match first; then compare canonical paths so a symlinked or
    // trailing-slash mount point still resolves (and automounts are not touched
    // unless needed).
    let record = records
        .iter()
        .find(|record| record.mount_point == mount_point)
        .or_else(|| {
            let wanted = std::fs::canonicalize(mount_point).ok()?;
            records.iter().find(|record| {
                std::fs::canonicalize(&record.mount_point).ok().as_deref() == Some(wanted.as_path())
            })
        })
        .ok_or_else(|| MountError::NotABlockDevice(mount_point.to_path_buf()))?;
    if !record.source.starts_with("/dev/") {
        return Err(MountError::NotABlockDevice(mount_point.to_path_buf()));
    }
    let device =
        std::fs::canonicalize(&record.source).unwrap_or_else(|_| record.source.clone().into());
    Ok(block_object_path(&device.to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_paths_use_the_device_name() {
        assert_eq!(
            block_object_path("/dev/sdb1"),
            "/org/freedesktop/UDisks2/block_devices/sdb1"
        );
        assert_eq!(
            block_object_path("nvme0n1p2"),
            "/org/freedesktop/UDisks2/block_devices/nvme0n1p2"
        );
    }

    #[test]
    fn availability_is_a_bool_without_panicking() {
        // In CI/WSL there is usually no system bus: false is a valid answer.
        let _ = available();
    }

    #[test]
    fn plan_eject_unmounts_all_partitions_before_powering_off_usb_hdd() {
        let drive = "/org/freedesktop/UDisks2/drives/WDC_WD10";
        let other_drive = "/org/freedesktop/UDisks2/drives/NVME_ROOT";
        let blocks = vec![
            ManagedBlock {
                path: "/org/freedesktop/UDisks2/block_devices/sda".into(),
                drive: Some(drive.into()),
                ..Default::default()
            },
            ManagedBlock {
                path: "/org/freedesktop/UDisks2/block_devices/sda2".into(),
                drive: Some(drive.into()),
                has_mounted_filesystem: true,
                ..Default::default()
            },
            ManagedBlock {
                path: "/org/freedesktop/UDisks2/block_devices/sda1".into(),
                drive: Some(drive.into()),
                has_mounted_filesystem: true,
                ..Default::default()
            },
            ManagedBlock {
                path: "/org/freedesktop/UDisks2/block_devices/nvme0n1p1".into(),
                drive: Some(other_drive.into()),
                has_mounted_filesystem: true,
                ..Default::default()
            },
        ];

        let steps = plan_eject(
            "/org/freedesktop/UDisks2/block_devices/sda1",
            drive,
            &blocks,
            DriveCapabilities {
                ejectable: false,
                can_power_off: true,
            },
        );

        assert_eq!(
            steps,
            vec![
                EjectStep::Unmount("/org/freedesktop/UDisks2/block_devices/sda1".into()),
                EjectStep::Unmount("/org/freedesktop/UDisks2/block_devices/sda2".into()),
                EjectStep::PowerOffDrive(drive.into()),
            ]
        );
    }

    #[test]
    fn plan_eject_uses_drive_eject_when_ejectable() {
        let drive = "/org/freedesktop/UDisks2/drives/BD_RE_HL_DT_ST";
        let blocks = vec![ManagedBlock {
            path: "/org/freedesktop/UDisks2/block_devices/sr0".into(),
            drive: Some(drive.into()),
            has_mounted_filesystem: true,
            ..Default::default()
        }];

        let steps = plan_eject(
            "/org/freedesktop/UDisks2/block_devices/sr0",
            drive,
            &blocks,
            DriveCapabilities {
                ejectable: true,
                can_power_off: false,
            },
        );

        assert_eq!(
            steps,
            vec![
                EjectStep::Unmount("/org/freedesktop/UDisks2/block_devices/sr0".into()),
                EjectStep::EjectDrive(drive.into()),
            ]
        );
    }

    #[test]
    fn plan_eject_unmounts_cleartext_and_locks_encrypted_partition_before_power_off() {
        let drive = "/org/freedesktop/UDisks2/drives/USB_LUKS";
        let blocks = vec![
            ManagedBlock {
                path: "/org/freedesktop/UDisks2/block_devices/sdb1".into(),
                drive: Some(drive.into()),
                cleartext_device: Some("/org/freedesktop/UDisks2/block_devices/dm_2d0".into()),
                ..Default::default()
            },
            ManagedBlock {
                path: "/org/freedesktop/UDisks2/block_devices/dm_2d0".into(),
                crypto_backing_device: Some("/org/freedesktop/UDisks2/block_devices/sdb1".into()),
                has_mounted_filesystem: true,
                ..Default::default()
            },
        ];

        let steps = plan_eject(
            "/org/freedesktop/UDisks2/block_devices/sdb1",
            drive,
            &blocks,
            DriveCapabilities {
                ejectable: false,
                can_power_off: true,
            },
        );

        assert_eq!(
            steps,
            vec![
                EjectStep::Unmount("/org/freedesktop/UDisks2/block_devices/dm_2d0".into()),
                EjectStep::Lock("/org/freedesktop/UDisks2/block_devices/sdb1".into()),
                EjectStep::PowerOffDrive(drive.into()),
            ]
        );
    }

    #[test]
    fn plan_eject_without_physical_drive_only_unmounts_target_block() {
        let blocks = vec![ManagedBlock {
            path: "/org/freedesktop/UDisks2/block_devices/loop0".into(),
            has_mounted_filesystem: true,
            ..Default::default()
        }];

        let steps = plan_eject(
            "/org/freedesktop/UDisks2/block_devices/loop0",
            "/",
            &blocks,
            DriveCapabilities::default(),
        );

        assert_eq!(
            steps,
            vec![EjectStep::Unmount(
                "/org/freedesktop/UDisks2/block_devices/loop0".into()
            )]
        );
    }

    #[test]
    fn plan_eject_succeeds_with_unmount_only_when_drive_neither_ejectable_nor_powerable_off() {
        let drive = "/org/freedesktop/UDisks2/drives/FIXED_DISK";
        let blocks = vec![ManagedBlock {
            path: "/org/freedesktop/UDisks2/block_devices/sdc1".into(),
            drive: Some(drive.into()),
            has_mounted_filesystem: true,
            ..Default::default()
        }];

        let steps = plan_eject(
            "/org/freedesktop/UDisks2/block_devices/sdc1",
            drive,
            &blocks,
            DriveCapabilities {
                ejectable: false,
                can_power_off: false,
            },
        );

        assert_eq!(
            steps,
            vec![EjectStep::Unmount(
                "/org/freedesktop/UDisks2/block_devices/sdc1".into()
            )]
        );
    }
}
