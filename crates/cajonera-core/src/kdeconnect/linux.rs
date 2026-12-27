//! Linux session D-Bus client for `org.kde.kdeconnect`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};

use zbus::export::futures_core::Stream;
use zbus::wire::OwnedVariant;

use super::{KdeConnectDevice, KdeConnectError, device_object_path};

const SERVICE: &str = "org.kde.kdeconnect";
const DAEMON_PATH: &str = "/modules/kdeconnect";
const DAEMON_IFACE: &str = "org.kde.kdeconnect.daemon";
const DEVICE_IFACE: &str = "org.kde.kdeconnect.device";
const SHARE_IFACE: &str = "org.kde.kdeconnect.device.share";
const SFTP_IFACE: &str = "org.kde.kdeconnect.device.sftp";
const PROPERTIES_IFACE: &str = "org.freedesktop.DBus.Properties";
const SHARE_PLUGIN: &str = "kdeconnect_share";
const SFTP_PLUGIN: &str = "kdeconnect_sftp";

fn dbus(error: impl std::fmt::Display) -> KdeConnectError {
    KdeConnectError::Dbus(error.to_string())
}

async fn has_owner(connection: &zbus::Connection) -> bool {
    let Ok(reply) = connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &(SERVICE,),
        )
        .await
    else {
        return false;
    };
    reply.body().deserialize::<bool>().unwrap_or(false)
}

pub(super) fn available() -> bool {
    zbus::block_on(async {
        let connection = zbus::Connection::session().await.ok()?;
        Some(has_owner(&connection).await)
    })
    .unwrap_or(false)
}

async fn get_string_property(
    connection: &zbus::Connection,
    path: &str,
    interface: &str,
    property: &str,
) -> Option<String> {
    let reply = connection
        .call_method(
            Some(SERVICE),
            path,
            Some(PROPERTIES_IFACE),
            "Get",
            &(interface, property),
        )
        .await
        .ok()?;
    let value: OwnedVariant = reply.body().deserialize().ok()?;
    String::try_from(value).ok()
}

async fn has_plugin(connection: &zbus::Connection, device_path: &str, plugin: &str) -> bool {
    connection
        .call_method(
            Some(SERVICE),
            device_path,
            Some(DEVICE_IFACE),
            "hasPlugin",
            &(plugin,),
        )
        .await
        .ok()
        .and_then(|reply| reply.body().deserialize::<bool>().ok())
        .unwrap_or(false)
}

async fn query_sftp_mount_point(
    connection: &zbus::Connection,
    device_path: &str,
) -> Option<PathBuf> {
    let sftp_path = format!("{device_path}/sftp");
    let mounted = connection
        .call_method(
            Some(SERVICE),
            sftp_path.as_str(),
            Some(SFTP_IFACE),
            "isMounted",
            &(),
        )
        .await
        .ok()
        .and_then(|reply| reply.body().deserialize::<bool>().ok())
        .unwrap_or(false);
    if !mounted {
        return None;
    }
    resolve_sftp_path(connection, &sftp_path).await
}

async fn resolve_sftp_path(connection: &zbus::Connection, sftp_path: &str) -> Option<PathBuf> {
    if let Ok(reply) = connection
        .call_method(
            Some(SERVICE),
            sftp_path,
            Some(SFTP_IFACE),
            "mountPoint",
            &(),
        )
        .await
        && let Ok(point) = reply.body().deserialize::<String>()
        && !point.trim().is_empty()
    {
        return Some(PathBuf::from(point));
    }
    if let Ok(reply) = connection
        .call_method(
            Some(SERVICE),
            sftp_path,
            Some(SFTP_IFACE),
            "getDirectories",
            &(),
        )
        .await
        && let Ok(dirs) = reply.body().deserialize::<HashMap<String, String>>()
    {
        let mut paths: Vec<String> = dirs.into_keys().filter(|p| !p.trim().is_empty()).collect();
        paths.sort();
        if let Some(first) = paths.into_iter().next() {
            return Some(PathBuf::from(first));
        }
    }
    None
}

pub(super) fn reachable_devices() -> Result<Vec<KdeConnectDevice>, KdeConnectError> {
    zbus::block_on(async {
        let connection = zbus::Connection::session()
            .await
            .map_err(|_| KdeConnectError::Unavailable)?;
        if !has_owner(&connection).await {
            return Err(KdeConnectError::Unavailable);
        }

        // `devices(onlyReachable = true, onlyPaired = true)`
        let reply = connection
            .call_method(
                Some(SERVICE),
                DAEMON_PATH,
                Some(DAEMON_IFACE),
                "devices",
                &(true, true),
            )
            .await
            .map_err(dbus)?;
        let ids: Vec<String> = reply.body().deserialize().map_err(dbus)?;

        let mut devices = Vec::with_capacity(ids.len());
        for id in ids {
            let Ok(path) = device_object_path(&id) else {
                continue;
            };
            let name = get_string_property(&connection, &path, DEVICE_IFACE, "name")
                .await
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| id.clone());
            let device_type = get_string_property(&connection, &path, DEVICE_IFACE, "type")
                .await
                .unwrap_or_default();
            let has_share = has_plugin(&connection, &path, SHARE_PLUGIN).await;
            let has_sftp = has_plugin(&connection, &path, SFTP_PLUGIN).await;
            let sftp_mount_point = if has_sftp {
                query_sftp_mount_point(&connection, &path).await
            } else {
                None
            };

            devices.push(KdeConnectDevice {
                id,
                name,
                device_type,
                has_share,
                has_sftp,
                sftp_mount_point,
            });
        }

        devices.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(devices)
    })
}

pub(super) fn share_uris(device_id: &str, uris: &[String]) -> Result<(), KdeConnectError> {
    let base = device_object_path(device_id)?;
    let share_path = format!("{base}/share");

    zbus::block_on(async {
        let connection = zbus::Connection::session()
            .await
            .map_err(|_| KdeConnectError::Unavailable)?;
        if !has_owner(&connection).await {
            return Err(KdeConnectError::Unavailable);
        }

        // Prefer batch `shareUrls(as)` (KDE Connect >= 21.12); fall back to `shareUrl(s)`
        // for older daemons that do not expose the plural method.
        let batch = connection
            .call_method(
                Some(SERVICE),
                share_path.as_str(),
                Some(SHARE_IFACE),
                "shareUrls",
                &(uris,),
            )
            .await;

        match batch {
            Ok(_) => Ok(()),
            Err(zbus::Error::MethodError(name, _, _))
                if name.as_str() == "org.freedesktop.DBus.Error.UnknownMethod" =>
            {
                for uri in uris {
                    connection
                        .call_method(
                            Some(SERVICE),
                            share_path.as_str(),
                            Some(SHARE_IFACE),
                            "shareUrl",
                            &(uri.as_str(),),
                        )
                        .await
                        .map_err(dbus)?;
                }
                Ok(())
            }
            Err(error) => Err(dbus(error)),
        }
    })
}

pub(super) fn sftp_mount(device_id: &str) -> Result<PathBuf, KdeConnectError> {
    let base = device_object_path(device_id)?;
    let sftp_path = format!("{base}/sftp");

    zbus::block_on(async {
        let connection = zbus::Connection::session()
            .await
            .map_err(|_| KdeConnectError::Unavailable)?;
        if !has_owner(&connection).await {
            return Err(KdeConnectError::Unavailable);
        }

        let reply = connection
            .call_method(
                Some(SERVICE),
                sftp_path.as_str(),
                Some(SFTP_IFACE),
                "mountAndWait",
                &(),
            )
            .await
            .map_err(dbus)?;
        let ok: bool = reply.body().deserialize().map_err(dbus)?;
        if !ok {
            return Err(KdeConnectError::MountFailed);
        }
        resolve_sftp_path(&connection, &sftp_path)
            .await
            .ok_or(KdeConnectError::MountFailed)
    })
}

pub(super) fn sftp_unmount(device_id: &str) -> Result<(), KdeConnectError> {
    let base = device_object_path(device_id)?;
    let sftp_path = format!("{base}/sftp");

    zbus::block_on(async {
        let connection = zbus::Connection::session()
            .await
            .map_err(|_| KdeConnectError::Unavailable)?;
        if !has_owner(&connection).await {
            return Err(KdeConnectError::Unavailable);
        }

        connection
            .call_method(
                Some(SERVICE),
                sftp_path.as_str(),
                Some(SFTP_IFACE),
                "unmount",
                &(),
            )
            .await
            .map(|_| ())
            .map_err(dbus)
    })
}

#[derive(Default)]
struct StopState {
    stop: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl StopState {
    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
        let waker = self.waker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Handle to the KDE Connect D-Bus signal listener thread.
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

pub(super) fn spawn_listener(on_change: impl Fn() + Send + 'static) -> Option<Listener> {
    if !available() {
        return None;
    }
    let state = Arc::new(StopState::default());
    let thread_state = Arc::clone(&state);
    std::thread::Builder::new()
        .name("kdeconnect-signals".to_owned())
        .spawn(move || {
            let _ = zbus::block_on(async {
                let connection = zbus::Connection::session().await?;
                let rule = zbus::MatchRule::builder()
                    .msg_type(zbus::message::Type::Signal)
                    .sender(SERVICE)
                    .build()?;
                let mut signals =
                    zbus::MessageStream::for_match_rule(rule, &connection, None).await?;
                while let Some(_signal) = next_signal(&mut signals, &thread_state).await {
                    on_change();
                }
                Ok::<(), zbus::Error>(())
            });
        })
        .ok()?;
    Some(Listener { state })
}

async fn next_signal<S>(stream: &mut S, state: &StopState) -> Option<S::Item>
where
    S: Stream + Unpin,
{
    std::future::poll_fn(|cx| {
        if state.stopped() {
            return Poll::Ready(None);
        }
        *state.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(cx.waker().clone());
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
