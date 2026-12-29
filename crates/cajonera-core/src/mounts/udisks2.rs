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

/// Eject the drive that hosts `device` (e.g. `/dev/sdb1` or `sdb1`).
///
/// The UI must have asked the user first; polkit may still prompt.
pub fn eject(device: &str) -> Result<(), MountError> {
    let block = block_object_path(device);
    let drive = drive_object_path(&block)?;
    call(&drive, DRIVE_IFACE, "Eject", &HashMap::new())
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

fn call(
    object_path: &str,
    interface: &str,
    method: &str,
    body: &HashMap<String, Variant<'static>>,
) -> Result<(), MountError> {
    zbus::block_on(async {
        let connection = zbus::Connection::system().await.map_err(dbus)?;
        connection
            .call_method(Some(UDISKS), object_path, Some(interface), method, body)
            .await
            .map(|_| ())
            .map_err(dbus)
    })
}

fn block_object_path(device: &str) -> String {
    let name = Path::new(device)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| device.to_owned());
    format!("{OBJECT_MANAGER_PATH}/block_devices/{name}")
}

fn drive_object_path(block_path: &str) -> Result<String, MountError> {
    zbus::block_on(async {
        let connection = zbus::Connection::system().await.map_err(dbus)?;
        let reply = connection
            .call_method(
                Some(UDISKS),
                block_path,
                Some(PROPERTIES),
                "Get",
                &(BLOCK_IFACE, "Drive"),
            )
            .await
            .map_err(dbus)?;
        let value: OwnedVariant = reply.body().deserialize().map_err(dbus)?;
        let path = OwnedObjectPath::try_from(value).map_err(dbus)?;
        Ok(path.to_string())
    })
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
}
