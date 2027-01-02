//! "Connect to Server (SMB / WebDAV / SFTP)" modal dialog, background workers, and saved connections UI.
//!
//! All network I/O (connect, disconnect, credential lookup, native discovery) runs on
//! background worker threads polled from `crate::poll::poll`. Credentials are never
//! stored in plaintext files, logs, or session snapshots.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;

use cajonera_core::ToastLevel;
use cajonera_core::network::{
    ConnectionOutcome, Credentials, DiscoveredDevice, DiscoveryProvider, NativeDiscoveryProvider,
    NativeNetworkBackend, NetworkBackend, NetworkError, NetworkProtocol, NetworkTarget,
    RcloneTarget, SavedConnection, SavedConnectionsStore, SftpTarget, SmbServer, SmbShare,
};
use rune::{El, ScrollSpec, Tx, col, el, row};

use crate::i18n::{t, t_args};
use crate::state::AppState;
use crate::theme::{self, TYPE_BODY, TYPE_BODY_MEDIUM, TYPE_CAPTION, TYPE_HEADING, TYPE_SMALL};
use crate::views::{Ink, hairline, txt};

/// Connection status shown inside the Connect to Server modal.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ConnectStatus {
    #[default]
    Idle,
    Connecting,
    /// The server is new: this text shows its key for the user to accept or not.
    ConfirmHost(String),
    Error(String),
}

/// Modal state for Connect to Server (SMB / WebDAV / SFTP).
#[derive(Clone, Debug, Default)]
pub struct NetworkConnectDialog {
    pub protocol: NetworkProtocol,
    pub address: rune::TextEdit,
    pub label: rune::TextEdit,
    pub username: rune::TextEdit,
    pub password: rune::TextEdit,
    pub remember_credentials: bool,
    pub save_connection: bool,
    pub status: ConnectStatus,
    shares: Vec<SmbShare>,
    shares_for: String,
    pub discovering: bool,
    pub discovered: Vec<DiscoveredDevice>,
    pub discovery_ran: bool,
    pub discovery_error: Option<String>,
    pub saved: Vec<SavedConnection>,
    pub editing_id: Option<String>,
}

enum Reply {
    Mounted(ConnectionOutcome),
    Shares(Vec<SmbShare>),
}

type Response = Result<Reply, NetworkError>;

/// A connection attempt, kept to repeat it if the user accepts the server's key.
struct Attempt {
    target: NetworkTarget,
    creds: Credentials,
    save: Option<SavedConnection>,
    store: Option<(NetworkTarget, String, String)>,
}

struct DisconnectJob {
    label: String,
    mount_path: PathBuf,
    owned_id: Option<String>,
    task: rune::task::Reply<Result<(), String>>,
}

/// Background worker state and Cajonera-owned active SMB connections.
#[derive(Default)]
pub struct NetworkConnectRuntime {
    connect_rx: Option<mpsc::Receiver<Response>>,
    browsing: Option<String>,
    connect_cancel: Option<Arc<AtomicBool>>,
    pending_save: Option<SavedConnection>,
    pending_creds: Option<(NetworkTarget, String, String)>,
    attempt: Option<Attempt>,
    discover_rx: Option<mpsc::Receiver<Result<Vec<DiscoveredDevice>, NetworkError>>>,
    discover_cancel: Option<Arc<AtomicBool>>,
    disconnect_job: Option<DisconnectJob>,
    /// Connections created by Cajonera during this session (`target.key() -> mount_path`).
    /// Only these may be disconnected by Cajonera; pre-existing OS connections are respected.
    pub owned_connections: BTreeMap<String, PathBuf>,
    /// Cached saved connections for cheap label lookups in tabs, breadcrumbs, sidebar, and Recent.
    pub saved_connections: Vec<SavedConnection>,
}

/// Reload the cached saved connections from disk.
pub fn refresh_saved_connections(s: &mut AppState) {
    let saved = connections_store(s)
        .map(|store| store.load())
        .unwrap_or_default();
    set_saved_connections(s, saved);
}

/// Cache `saved` and rename the sidebar folders that show a connection's name.
fn set_saved_connections(s: &mut AppState, saved: Vec<SavedConnection>) {
    s.network_runtime.saved_connections = saved;
    super::sidebar_sections::refresh_folder_labels(s);
}

fn connections_store(s: &AppState) -> Option<SavedConnectionsStore> {
    s.paths
        .as_ref()
        .map(|p| SavedConnectionsStore::new(p.network_connections_file()))
}

pub(super) fn secure_text_edit() -> rune::TextEdit {
    let mut edit = rune::TextEdit::default();
    edit.set_secure(true);
    edit
}

/// Open the Connect to Server modal, loading saved connections from disk (no auto-connect).
pub fn open(s: &mut AppState, tx: &mut Tx) {
    refresh_saved_connections(s);
    let saved = s.network_runtime.saved_connections.clone();
    s.shell.overlays.network_connect = Some(NetworkConnectDialog {
        password: secure_text_edit(),
        save_connection: true,
        saved,
        ..Default::default()
    });
    tx.focus_when_shown("net-connect/address", true);
}

/// Close the Connect to Server modal, cancelling in-flight work and clearing password state.
pub fn close(s: &mut AppState) {
    cancel_connect(s);
    cancel_discovery(s);
    if let Some(ref mut dlg) = s.shell.overlays.network_connect {
        dlg.password = secure_text_edit();
    }
    s.shell.overlays.network_connect = None;
}

/// Cancel an in-flight connection attempt.
pub fn cancel_connect(s: &mut AppState) {
    if let Some(flag) = s.network_runtime.connect_cancel.take() {
        flag.store(true, Ordering::Relaxed);
    }
    s.network_runtime.browsing = None;
    s.network_runtime.connect_rx = None;
    s.network_runtime.pending_save = None;
    s.network_runtime.pending_creds = None;
    s.network_runtime.attempt = None;
    if let Some(ref mut dlg) = s.shell.overlays.network_connect {
        dlg.status = ConnectStatus::Idle;
    }
}

/// Cancel an in-flight discovery scan.
pub fn cancel_discovery(s: &mut AppState) {
    if let Some(flag) = s.network_runtime.discover_cancel.take() {
        flag.store(true, Ordering::Relaxed);
    }
    s.network_runtime.discover_rx = None;
    if let Some(ref mut dlg) = s.shell.overlays.network_connect {
        dlg.discovering = false;
    }
}

/// Start user-initiated native SMB or rclone remote discovery on a background thread.
pub fn start_discovery(s: &mut AppState) {
    cancel_discovery(s);
    let protocol = s
        .shell
        .overlays
        .network_connect
        .as_ref()
        .map_or(NetworkProtocol::Smb, |d| d.protocol);
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let (tx_res, rx_res) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("cajonera-net-discover".into())
        .spawn(move || {
            let result = if protocol == NetworkProtocol::Rclone {
                cajonera_core::network::rclone::discover_remotes(&worker_cancel).map(|remotes| {
                    remotes
                        .into_iter()
                        .map(|r| DiscoveredDevice {
                            name: r.display_kind().to_owned(),
                            address: r.name,
                            port: None,
                        })
                        .collect()
                })
            } else {
                let provider = NativeDiscoveryProvider;
                provider.discover(&worker_cancel)
            };
            let _ = tx_res.send(result);
        });
    s.network_runtime.discover_cancel = Some(cancel);
    s.network_runtime.discover_rx = Some(rx_res);
    if let Some(ref mut dlg) = s.shell.overlays.network_connect {
        dlg.discovering = true;
        dlg.discovery_error = None;
        dlg.discovered.clear();
    }
}

/// Validate the form and start connecting on a background thread.
///
/// Does nothing while an attempt is running: the password has already left the form, so
/// submitting again would replace that attempt with one that has no password. The same
/// goes for an attempt that waits for the user to accept the server's key.
pub fn start_connect(s: &mut AppState) {
    let Some(dlg) = s.shell.overlays.network_connect.as_mut() else {
        return;
    };
    if matches!(
        dlg.status,
        ConnectStatus::Connecting | ConnectStatus::ConfirmHost(_)
    ) {
        return;
    }
    dlg.shares.clear();
    let server = (dlg.protocol == NetworkProtocol::Smb)
        .then(|| SmbServer::parse(&dlg.address.text))
        .flatten();
    let mut username = {
        let u = dlg.username.text.trim();
        (!u.is_empty()).then(|| u.to_owned())
    };
    let mut target = NetworkTarget::parse(&dlg.address.text);
    if target.is_none() && dlg.protocol == NetworkProtocol::Sftp {
        target = SftpTarget::parse_loose(&dlg.address.text).map(NetworkTarget::Sftp);
    } else if target.is_none() && dlg.protocol == NetworkProtocol::Rclone {
        target = RcloneTarget::parse_loose(&dlg.address.text).map(NetworkTarget::Rclone);
    }
    // The account is part of an SFTP address, so both places must agree from here on.
    if let Some(NetworkTarget::Sftp(sftp)) = target {
        let sftp = match &username {
            Some(user) => sftp.or_user(user),
            None => Some(sftp),
        };
        username = sftp.as_ref().and_then(|s| s.user().map(str::to_owned));
        dlg.protocol = NetworkProtocol::Sftp;
        target = sftp.map(NetworkTarget::Sftp);
    }
    if server.is_none() && target.is_none() {
        dlg.status = ConnectStatus::Error(t(match dlg.protocol {
            NetworkProtocol::Smb => "network.connect.invalid_smb",
            NetworkProtocol::WebDav => "network.connect.invalid_dav",
            NetworkProtocol::Sftp => "network.connect.invalid_sftp",
            NetworkProtocol::Rclone => "network.connect.invalid_rclone",
        }));
        return;
    };

    let password = {
        let p = dlg.password.text.as_str();
        (!p.is_empty()).then(|| p.to_owned())
    };
    if let Some(server) = server {
        dlg.protocol = NetworkProtocol::Smb;
        let address = dlg.address.text.clone();
        let credentials = Credentials {
            username,
            password,
            ..Default::default()
        };
        let (cancel, sender) = begin_connect(s, None, None);
        s.network_runtime.browsing = Some(address);
        let _ = std::thread::Builder::new()
            .name("cajonera-shares".into())
            .spawn(move || {
                let _ = sender.send(server.shares(&credentials, &cancel).map(Reply::Shares));
            });
        return;
    }
    let Some(target) = target else {
        return;
    };
    dlg.protocol = target.protocol();
    let remember = dlg.remember_credentials;
    let save_conn = dlg.save_connection;
    let label = {
        let l = dlg.label.text.trim();
        (!l.is_empty()).then(|| l.to_owned())
    };
    // Clear password from UI state as soon as we hand it to the worker.
    dlg.password = secure_text_edit();

    let saved_entry =
        save_conn.then(|| SavedConnection::from_target(&target, label, username.clone(), remember));
    let creds_to_store = if remember {
        match (&username, &password) {
            (Some(u), Some(p)) => Some((target.clone(), u.clone(), p.clone())),
            // SSH has a default user, so a password alone is enough.
            (None, Some(p)) if matches!(target, NetworkTarget::Sftp(_)) => {
                Some((target.clone(), String::new(), p.clone()))
            }
            _ => None,
        }
    } else {
        None
    };

    spawn_connect_worker(
        s,
        target,
        Credentials {
            username,
            password,
            remember,
            trusted_host: None,
        },
        saved_entry,
        creds_to_store,
    );
}

/// Connect using a saved connection entry (loading keyring credentials if remembered).
pub fn connect_saved(s: &mut AppState, id: &str) {
    let saved = s
        .shell
        .overlays
        .network_connect
        .as_ref()
        .and_then(|d| d.saved.iter().find(|c| c.id == id).cloned());
    let Some(conn) = saved else {
        return;
    };
    let Some(target) = conn.to_target() else {
        return;
    };
    let creds = Credentials {
        username: conn.username.clone(),
        password: None,
        remember: conn.remember_credentials,
        trusted_host: None,
    };
    spawn_connect_worker(s, target, creds, None, None);
}

/// Replace any running attempt with a new one and return the worker's ends of it.
fn begin_connect(
    s: &mut AppState,
    pending_save: Option<SavedConnection>,
    pending_creds: Option<(NetworkTarget, String, String)>,
) -> (Arc<AtomicBool>, mpsc::Sender<Response>) {
    // Resets the status to idle, so the new one is set after it.
    cancel_connect(s);
    let cancel = Arc::new(AtomicBool::new(false));
    let (tx_res, rx_res) = mpsc::channel();
    s.network_runtime.connect_cancel = Some(Arc::clone(&cancel));
    s.network_runtime.connect_rx = Some(rx_res);
    s.network_runtime.pending_save = pending_save;
    s.network_runtime.pending_creds = pending_creds;
    if let Some(ref mut dlg) = s.shell.overlays.network_connect {
        dlg.status = ConnectStatus::Connecting;
    }
    (cancel, tx_res)
}

fn spawn_connect_worker(
    s: &mut AppState,
    target: NetworkTarget,
    mut creds: Credentials,
    pending_save: Option<SavedConnection>,
    pending_creds: Option<(NetworkTarget, String, String)>,
) {
    let attempt = matches!(target, NetworkTarget::Sftp(_)).then(|| Attempt {
        target: target.clone(),
        creds: creds.clone(),
        save: pending_save.clone(),
        store: pending_creds.clone(),
    });
    let (cancel, tx_res) = begin_connect(s, pending_save, pending_creds);
    s.network_runtime.attempt = attempt;
    let _ = std::thread::Builder::new()
        .name("cajonera-net-connect".into())
        .spawn(move || {
            let backend = NativeNetworkBackend;
            if creds.password.is_none()
                && creds.remember
                && let Ok(Some((u, p))) = backend.load_credentials(&target)
            {
                if creds.username.is_none() && !u.is_empty() {
                    creds.username = Some(u);
                }
                creds.password = Some(p);
            }
            let has_creds = creds.username.is_some()
                || creds.password.is_some()
                || creds.trusted_host.is_some();
            let res = backend.connect(&target, has_creds.then_some(&creds), &cancel);
            let _ = tx_res.send(res.map(Reply::Mounted));
        });
}

/// Repeat the attempt that is waiting, now accepting the key shown to the user.
fn trust_host(s: &mut AppState) {
    let Some(ConnectStatus::ConfirmHost(question)) = s
        .shell
        .overlays
        .network_connect
        .as_ref()
        .map(|d| d.status.clone())
    else {
        return;
    };
    let Some(mut attempt) = s.network_runtime.attempt.take() else {
        return;
    };
    attempt.creds.trusted_host = Some(question);
    spawn_connect_worker(
        s,
        attempt.target,
        attempt.creds,
        attempt.save,
        attempt.store,
    );
}

/// Disconnect a Cajonera-owned network connection on a background worker.
pub fn disconnect_owned(s: &mut AppState, id: &str) {
    let Some(mount_path) = s.network_runtime.owned_connections.get(id).cloned() else {
        s.push_toast(ToastLevel::Warning, NetworkError::NotOwned.to_string());
        return;
    };
    let saved = s
        .shell
        .overlays
        .network_connect
        .as_ref()
        .and_then(|d| d.saved.iter().find(|c| c.id == id).cloned())
        .or_else(|| {
            s.network_runtime
                .saved_connections
                .iter()
                .find(|c| c.id == id)
                .cloned()
        });
    let target = saved
        .and_then(|c| c.to_target())
        .or_else(|| NetworkTarget::parse(&mount_path.to_string_lossy()));
    let display_label = target
        .as_ref()
        .map(NetworkTarget::display_address)
        .unwrap_or_else(|| mount_path.display().to_string());
    spawn_disconnect_worker(s, mount_path, target, Some(id.to_owned()), display_label);
}

/// Disconnect a mounted network location from the sidebar on a background worker.
pub fn disconnect_mount(s: &mut AppState, mount_path: PathBuf) {
    let owned_id = s
        .network_runtime
        .owned_connections
        .iter()
        .find(|(_, path)| **path == mount_path)
        .map(|(id, _)| id.clone());
    let saved = s.network_runtime.saved_connections.iter().find(|conn| {
        owned_id.as_deref().is_some_and(|id| conn.id == id) || conn.matches_mount_path(&mount_path)
    });
    let target = saved
        .and_then(SavedConnection::to_target)
        .or_else(|| NetworkTarget::parse(&mount_path.to_string_lossy()));
    let display_label = s
        .network_label_for(&mount_path)
        .or_else(|| {
            s.volumes
                .iter()
                .find(|v| v.mount_point == mount_path)
                .map(|v| v.label.clone())
                .filter(|l| !l.trim().is_empty())
        })
        .unwrap_or_else(|| mount_path.display().to_string());
    spawn_disconnect_worker(s, mount_path, target, owned_id, display_label);
}

fn spawn_disconnect_worker(
    s: &mut AppState,
    mount_path: PathBuf,
    target: Option<NetworkTarget>,
    owned_id: Option<String>,
    display_label: String,
) {
    let job_mount = mount_path.clone();
    match rune::task::spawn_reply("network-disconnect", s.wake.clone(), move || {
        cajonera_core::network::disconnect_mount(&job_mount, target.as_ref())
            .map_err(|err| err.to_string())
    }) {
        Ok(task) => {
            s.network_runtime.disconnect_job = Some(DisconnectJob {
                label: display_label,
                mount_path,
                owned_id,
                task,
            });
        }
        Err(err) => {
            s.push_toast(ToastLevel::Error, err.to_string());
        }
    }
}

/// Load a saved connection into the form for editing.
pub fn edit_saved(s: &mut AppState, id: &str) {
    let Some(ref mut dlg) = s.shell.overlays.network_connect else {
        return;
    };
    let Some(conn) = dlg.saved.iter().find(|c| c.id == id).cloned() else {
        return;
    };
    dlg.shares.clear();
    dlg.protocol = conn.protocol;
    dlg.address = rune::TextEdit::new(match conn.to_target() {
        // The user name has its own field, which would otherwise be ignored.
        Some(NetworkTarget::Sftp(sftp)) => sftp.url_without_user(),
        _ => conn.display_address(),
    });
    dlg.label = rune::TextEdit::new(conn.label);
    dlg.username = rune::TextEdit::new(conn.username.unwrap_or_default());
    dlg.password = secure_text_edit();
    dlg.remember_credentials = conn.remember_credentials;
    dlg.save_connection = true;
    dlg.editing_id = Some(conn.id);
}

/// Remove a saved connection and delete any stored OS keyring credentials for it.
pub fn forget_saved(s: &mut AppState, id: &str) {
    let Some(store) = connections_store(s) else {
        return;
    };
    if let Some(conn) = store.load().into_iter().find(|c| c.id == id)
        && let Some(target) = conn.to_target()
    {
        let _ = NativeNetworkBackend.delete_credentials(&target);
    }
    if let Ok(updated) = store.remove(id) {
        set_saved_connections(s, updated.clone());
        if let Some(ref mut dlg) = s.shell.overlays.network_connect {
            dlg.saved = updated;
        }
    }
}

fn connection_error(err: NetworkError, browsing: bool, sftp: bool) -> String {
    match err {
        NetworkError::HostKeyChanged => t("network.connect.host_changed"),
        NetworkError::Unreachable if sftp => t("network.connect.sftp_failed"),
        NetworkError::AuthRequired | NetworkError::AccessDenied => t("network.connect.denied"),
        NetworkError::BackendUnavailable(_) if browsing && cfg!(target_os = "linux") => {
            t("network.connect.need_client")
        }
        _ if browsing => t("network.connect.list_failed"),
        NetworkError::Unreachable => t("network.connect.unreachable"),
        _ => err.to_string(),
    }
}

/// Poll background connect and discovery workers. Called from `crate::poll::poll`.
pub fn poll(s: &mut AppState, _tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(d) = &mut s.shell.overlays.network_connect
        && !d.shares.is_empty()
        && d.shares_for != d.address.text
    {
        d.shares.clear();
        changed = true;
    }

    if let Some(address) = &s.network_runtime.browsing
        && !s
            .shell
            .overlays
            .network_connect
            .as_ref()
            .is_some_and(|d| d.address.text == *address && d.protocol == NetworkProtocol::Smb)
    {
        cancel_connect(s);
        changed = true;
    }
    if let Some(rx) = &s.network_runtime.connect_rx
        && let Some(res) = match rx.try_recv() {
            Ok(res) => Some(res),
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(NetworkError::Unreachable)),
            Err(mpsc::TryRecvError::Empty) => None,
        }
    {
        s.network_runtime.connect_rx = None;
        s.network_runtime.connect_cancel = None;
        let browsing = s.network_runtime.browsing.take().is_some();
        let pending_save = s.network_runtime.pending_save.take();
        let pending_creds = s.network_runtime.pending_creds.take();
        let attempt = s.network_runtime.attempt.take();
        changed = true;
        match res {
            Ok(Reply::Shares(shares)) => {
                if let Some(d) = &mut s.shell.overlays.network_connect {
                    d.status = if shares.is_empty() {
                        ConnectStatus::Error(t("network.connect.no_shares"))
                    } else {
                        ConnectStatus::Idle
                    };
                    d.shares_for = d.address.text.clone();
                    d.shares = shares;
                }
            }
            Ok(Reply::Mounted(outcome)) => {
                if outcome.owned {
                    s.network_runtime
                        .owned_connections
                        .insert(outcome.target.key(), outcome.mount_path.clone());
                }
                if let Some((target, user, pass)) = pending_creds
                    && let Err(err) = NativeNetworkBackend.store_credentials(&target, &user, &pass)
                {
                    s.push_toast(ToastLevel::Warning, err.to_string());
                }
                if let Some(conn) = pending_save
                    && let Some(store) = connections_store(s)
                    && let Ok(updated) = store.upsert(conn)
                {
                    set_saved_connections(s, updated);
                }
                let target_path = match &outcome.target {
                    NetworkTarget::Smb(share) => share.open_path(&outcome.mount_path),
                    NetworkTarget::WebDav(_)
                    | NetworkTarget::Sftp(_)
                    | NetworkTarget::Rclone(_) => outcome.mount_path,
                }
                .to_string_lossy()
                .into_owned();
                s.send(cajonera_core::Command::RefreshVolumes);
                s.navigate(target_path);
                s.push_toast(
                    ToastLevel::Info,
                    t_args(
                        "network.connect.connected",
                        &[("share", outcome.target.display_address())],
                    ),
                );
                close(s);
            }
            Err(NetworkError::UnknownHost(question)) if attempt.is_some() => {
                if let Some(ref mut dlg) = s.shell.overlays.network_connect {
                    dlg.status = ConnectStatus::ConfirmHost(question);
                    s.network_runtime.attempt = attempt;
                }
            }
            Err(err) => {
                if let Some(ref mut dlg) = s.shell.overlays.network_connect {
                    dlg.status =
                        ConnectStatus::Error(connection_error(err, browsing, attempt.is_some()));
                }
            }
        }
    }

    if let Some(rx) = &s.network_runtime.discover_rx
        && let Ok(res) = rx.try_recv()
    {
        s.network_runtime.discover_rx = None;
        s.network_runtime.discover_cancel = None;
        changed = true;
        if let Some(ref mut dlg) = s.shell.overlays.network_connect {
            dlg.discovering = false;
            dlg.discovery_ran = true;
            match res {
                Ok(devices) => {
                    dlg.discovered = devices;
                    dlg.discovery_error = None;
                }
                Err(NetworkError::Cancelled) => {}
                Err(err) => {
                    dlg.discovery_error = Some(err.to_string());
                }
            }
        }
    }

    if let Some(mut job) = s.network_runtime.disconnect_job.take() {
        if let Some(result) = job.task.take() {
            changed = true;
            match result.unwrap_or_else(|e| Err(e.to_string())) {
                Ok(()) => {
                    if let Some(id) = job.owned_id {
                        s.network_runtime.owned_connections.remove(&id);
                    }
                    s.network_runtime
                        .owned_connections
                        .retain(|_, path| path != &job.mount_path);
                    s.send(cajonera_core::Command::RefreshVolumes);
                    s.push_toast(
                        ToastLevel::Info,
                        t_args("network.connect.disconnected", &[("share", job.label)]),
                    );
                }
                Err(err) => {
                    s.push_toast(ToastLevel::Error, err);
                }
            }
        } else {
            s.network_runtime.disconnect_job = Some(job);
        }
    }

    changed
}

/// Sample for `--scene network-connect-sftp`.
pub fn sample_unknown_host(s: &mut AppState) {
    if let Some(ref mut dlg) = s.shell.overlays.network_connect {
        dlg.protocol = NetworkProtocol::Sftp;
        dlg.address = rune::TextEdit::new("sftp://nas.example/media");
        dlg.username = rune::TextEdit::new("alice");
        dlg.status = ConnectStatus::ConfirmHost(
            "nas.example\nSHA256:uNiVztksCsDhcc0u9e8BrJXVGwS4sSfVSPTFqTfVDGk (ED25519)".into(),
        );
    }
}

/// Render the Connect to Server modal overlay.
pub fn view(s: &AppState, dialog: &NetworkConnectDialog, appearance: theme::Appearance) -> El {
    let p = appearance.palette();
    let connecting = matches!(dialog.status, ConnectStatus::Connecting);
    let owned_keys = s.network_runtime.owned_connections.clone();

    let field = |key: &'static str,
                 label_key: &'static str,
                 placeholder: String,
                 value: &rune::TextEdit,
                 autofocus: bool,
                 accessor: fn(&mut NetworkConnectDialog) -> &mut rune::TextEdit| {
        let label = t(label_key);
        let mut input = rune::text_input(value, TYPE_BODY.rune())
            .key(key)
            .single_line()
            .grow(1.0)
            .min_w(0.0)
            .h(22.0)
            .pt(2.0)
            .color(p.text_primary.ink())
            .label(label.clone())
            .focus_ring(0.0, 0.0, p.focus_ring.ink())
            .on_edit_opt(move |st: &mut AppState| {
                st.shell.overlays.network_connect.as_mut().map(accessor)
            })
            .on_submit(|st: &mut AppState, _: &mut Tx| start_connect(st));
        if !placeholder.is_empty() {
            input = input.placeholder(placeholder, p.text_muted.ink());
        }
        if autofocus {
            input = input.autofocus();
        }
        col()
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .child(txt(label, TYPE_CAPTION, p.text_secondary.ink()))
            .child(
                row()
                    .key(format!("{key}/box"))
                    .w_full()
                    .h(30.0)
                    .px(10.0)
                    .center_y()
                    .radius(theme::RADIUS_SM)
                    .fill(p.surface.ink())
                    .border(1.0, p.border.ink())
                    .focus_within_ring(2.0, 0.0, p.focus_ring.ink())
                    .child(input),
            )
    };

    let protocol = dialog.protocol;
    let is_smb = protocol == NetworkProtocol::Smb;
    let is_sftp = protocol == NetworkProtocol::Sftp;
    let is_rclone = protocol == NetworkProtocol::Rclone;

    let protocol_chip = |key: &'static str, target: NetworkProtocol| {
        let selected = protocol == target;
        row()
            .key(key)
            .grow(1.0)
            .h(28.0)
            .center()
            .radius(theme::RADIUS_SM)
            .fill(if selected {
                p.accent_muted.ink()
            } else {
                p.surface.ink()
            })
            .border(
                1.0,
                if selected {
                    p.accent.ink()
                } else {
                    p.border.ink()
                },
            )
            .hover_fill(if selected {
                p.accent_muted.ink()
            } else {
                p.surface_hover.ink()
            })
            .focusable(true)
            .role("radio")
            .label(target.display_name())
            .a11y_selected(selected)
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .cursor(rune::Cursor::Pointer)
            .on_press(move |st: &mut AppState, tx: &mut Tx| {
                if let Some(ref d) = st.shell.overlays.network_connect
                    && matches!(d.status, ConnectStatus::ConfirmHost(_))
                {
                    cancel_connect(st);
                }
                let switched = st
                    .shell
                    .overlays
                    .network_connect
                    .as_ref()
                    .is_some_and(|d| d.protocol != target);
                if switched {
                    cancel_discovery(st);
                }
                if let Some(ref mut d) = st.shell.overlays.network_connect {
                    if switched {
                        d.discovered.clear();
                        d.discovery_ran = false;
                        d.discovery_error = None;
                    }
                    d.shares.clear();
                    d.protocol = target;
                    if matches!(d.status, ConnectStatus::Error(_)) {
                        d.status = ConnectStatus::Idle;
                    }
                }
                tx.focus("net-connect/address", false);
            })
            .child(txt(target.display_name(), TYPE_SMALL, p.text_primary.ink()))
    };

    let mut protocol_row = row()
        .key("net-connect/protocol")
        .w_full()
        .gap(8.0)
        .child(protocol_chip("net-connect/proto-smb", NetworkProtocol::Smb))
        .child(protocol_chip(
            "net-connect/proto-webdav",
            NetworkProtocol::WebDav,
        ));
    // macOS has no built-in way to mount SFTP folders.
    if cfg!(not(target_os = "macos")) {
        protocol_row = protocol_row.child(protocol_chip(
            "net-connect/proto-sftp",
            NetworkProtocol::Sftp,
        ));
    }
    protocol_row = protocol_row.child(protocol_chip(
        "net-connect/proto-rclone",
        NetworkProtocol::Rclone,
    ));

    let (address_label, address_placeholder) = match protocol {
        NetworkProtocol::Smb => (
            "network.connect.address",
            "network.connect.address_placeholder",
        ),
        NetworkProtocol::WebDav => (
            "network.connect.address_webdav",
            "network.connect.address_webdav_placeholder",
        ),
        NetworkProtocol::Sftp => (
            "network.connect.address_sftp",
            "network.connect.address_sftp_placeholder",
        ),
        NetworkProtocol::Rclone => (
            "network.connect.address_rclone",
            "network.connect.address_rclone_placeholder",
        ),
    };
    let address_field = field(
        "net-connect/address",
        address_label,
        t(address_placeholder),
        &dialog.address,
        true,
        |d| &mut d.address,
    );

    let user_field = field(
        "net-connect/username",
        "network.connect.username",
        String::new(),
        &dialog.username,
        false,
        |d| &mut d.username,
    );

    let pass_field = field(
        "net-connect/password",
        "network.connect.password",
        String::new(),
        &dialog.password,
        false,
        |d| &mut d.password,
    );

    let label_field = field(
        "net-connect/label",
        "network.connect.label",
        String::new(),
        &dialog.label,
        false,
        |d| &mut d.label,
    );

    let toggle = |key: &'static str,
                  label_key: &'static str,
                  checked: bool,
                  on_toggle: fn(&mut AppState)| {
        row()
            .key(key)
            .gap(8.0)
            .center_y()
            .radius(theme::RADIUS_SM)
            .focusable(true)
            .role("checkbox")
            .label(t(label_key))
            .checked(checked)
            .focus_ring(2.0, 1.0, p.focus_ring.ink())
            .cursor(rune::Cursor::Pointer)
            .on_press(move |st: &mut AppState| on_toggle(st))
            .child(
                el().size(14.0, 14.0)
                    .radius(3.0)
                    .fill(if checked {
                        p.accent.ink()
                    } else {
                        p.surface.ink()
                    })
                    .border(1.0, p.border.ink()),
            )
            .child(txt(t(label_key), TYPE_SMALL, p.text_primary.ink()))
    };

    let mut card = col()
        .key("network-connect-dialog")
        .w(520.0)
        .max_h(620.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .padding(20.0)
        .gap(12.0)
        .radius(theme::RADIUS_LG)
        .fill(p.surface_overlay.ink())
        .border(1.0, p.border.ink())
        .role("dialog")
        .label(t("network.connect.title"))
        .modal(true, |st: &mut AppState| close(st))
        .on_escape(|st: &mut AppState, _| close(st))
        .child(txt(
            t("network.connect.title"),
            TYPE_HEADING,
            p.text_primary.ink(),
        ))
        .child(protocol_row)
        .child(address_field);
    if !is_rclone {
        card = card.child(
            row()
                .w_full()
                .gap(10.0)
                .child(user_field.grow(1.0))
                .child(pass_field.grow(1.0)),
        );
    }
    let mut toggles_row = row().w_full().gap(16.0).child(toggle(
        "net-connect/save",
        "network.connect.save_conn",
        dialog.save_connection,
        |st| {
            if let Some(ref mut d) = st.shell.overlays.network_connect {
                d.save_connection = !d.save_connection;
            }
        },
    ));
    if !is_rclone {
        toggles_row = toggles_row.child(toggle(
            "net-connect/remember",
            "network.connect.remember_creds",
            dialog.remember_credentials,
            |st| {
                if let Some(ref mut d) = st.shell.overlays.network_connect {
                    d.remember_credentials = !d.remember_credentials;
                }
            },
        ));
    }
    card = card.child(label_field).child(toggles_row);

    if is_sftp {
        card = card.child(
            txt(
                t(if cfg!(windows) {
                    "network.connect.sftp_note_windows"
                } else {
                    "network.connect.sftp_note"
                }),
                TYPE_CAPTION,
                p.text_muted.ink(),
            )
            .w_full()
            .wrap()
            .key("net-connect/sftp-note"),
        );
    } else if is_rclone {
        card = card.child(
            txt(
                t("network.connect.rclone_note"),
                TYPE_CAPTION,
                p.text_muted.ink(),
            )
            .w_full()
            .wrap()
            .key("net-connect/rclone-note"),
        );
    }

    if !dialog.shares.is_empty() && dialog.address.text == dialog.shares_for && is_smb {
        card = card.child(
            txt(
                t("network.connect.choose_share"),
                TYPE_SMALL,
                p.text_secondary.ink(),
            )
            .key("net-connect/choose-share"),
        );
        let mut list = col()
            .key("net-connect/shares")
            .w_full()
            .max_h(112.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            });
        for (index, share) in dialog.shares.iter().enumerate() {
            let select = move |st: &mut AppState, tx: &mut Tx| {
                if let Some(d) = &mut st.shell.overlays.network_connect
                    && d.address.text == d.shares_for
                    && let Some(share) = d.shares.get(index)
                {
                    d.address =
                        rune::TextEdit::new(NetworkTarget::Smb(share.clone()).display_address());
                    d.shares.clear();
                    tx.focus("net-connect/submit", false);
                }
            };
            list = list.child(
                row()
                    .key(format!("net-connect/share/{index}"))
                    .w_full()
                    .h(28.0)
                    .px(8.0)
                    .focusable(true)
                    .role("button")
                    .label(share.share().to_owned())
                    .focus_ring(2.0, 0.0, p.focus_ring.ink())
                    .hover_fill(p.surface_hover.ink())
                    .on_press(select)
                    .on_key(move |st: &mut AppState, ev: &rune::KeyEvent, tx: &mut Tx| {
                        if ev.key == rune::Key::Enter {
                            select(st, tx);
                            true
                        } else {
                            false
                        }
                    })
                    .child(
                        txt(share.share().to_owned(), TYPE_SMALL, p.text_primary.ink()).truncate(),
                    ),
            );
        }
        card = card.child(list);
    }
    match &dialog.status {
        ConnectStatus::Idle => {}
        ConnectStatus::Connecting => {
            card = card.child(txt(
                t("network.connect.connecting"),
                TYPE_SMALL,
                p.accent.ink(),
            ));
        }
        ConnectStatus::ConfirmHost(question) => {
            card = card
                .child(
                    txt(
                        t("network.connect.unknown_host"),
                        TYPE_BODY_MEDIUM,
                        p.text_primary.ink(),
                    )
                    .w_full()
                    .wrap(),
                )
                .child(
                    txt(question.clone(), TYPE_SMALL, p.text_secondary.ink())
                        .w_full()
                        .wrap()
                        .key("net-connect/host-key"),
                );
        }
        ConnectStatus::Error(msg) => {
            card = card.child(txt(msg.clone(), TYPE_SMALL, p.danger.ink()).w_full().wrap());
        }
    }

    let look = super::tags::settings_look(appearance);
    let confirming = matches!(dialog.status, ConnectStatus::ConfirmHost(_));
    let submit = move |st: &mut AppState| {
        if confirming {
            trust_host(st);
        } else if connecting {
            cancel_connect(st);
        } else {
            start_connect(st);
        }
    };
    let primary_label = if connecting {
        t("network.connect.cancel")
    } else if confirming {
        t("network.connect.trust_host")
    } else if is_smb && SmbServer::parse(&dialog.address.text).is_some() {
        t("network.connect.browse")
    } else {
        t("network.connect.connect")
    };
    let primary_btn = look
        .button(&primary_label, !connecting)
        .key("net-connect/submit")
        .on_press(submit);

    let close_btn = look
        .toned(&t("network.connect.close"), rune_settings::Tone::Quiet)
        .key("net-connect/close")
        .on_press(|st: &mut AppState| close(st));

    let mut buttons = row()
        .w_full()
        .gap(8.0)
        .child(el().grow(1.0))
        .child(close_btn);
    if confirming {
        buttons = buttons.child(
            look.button(&t("network.connect.cancel"), false)
                .key("net-connect/distrust")
                .on_press(|st: &mut AppState| cancel_connect(st)),
        );
    }
    card = card.child(buttons.child(primary_btn));

    if is_smb || is_rclone {
        card = card.child(hairline(p.border.ink()).key("net-connect/discovery-sep"));

        let discovering = dialog.discovering;
        let discover_label = if discovering {
            t("network.connect.cancel")
        } else if is_rclone {
            t("network.connect.rclone_discover")
        } else {
            t("network.connect.discover")
        };
        let discover_btn = look
            .button(&discover_label, false)
            .key("net-connect/discover")
            .on_press(move |st: &mut AppState| {
                if discovering {
                    cancel_discovery(st);
                } else {
                    start_discovery(st);
                }
            });

        let disc_title = if is_rclone {
            t("network.connect.rclone_discovery_title")
        } else {
            t("network.connect.discovery_title")
        };
        let mut disc_col = col().key("net-connect/discovery").w_full().gap(6.0).child(
            row()
                .w_full()
                .center_y()
                .child(txt(disc_title, TYPE_BODY_MEDIUM, p.text_primary.ink()).grow(1.0))
                .child(discover_btn),
        );

        if dialog.discovering {
            disc_col = disc_col.child(txt(
                t("network.connect.discovering"),
                TYPE_CAPTION,
                p.text_muted.ink(),
            ));
        } else if let Some(ref err) = dialog.discovery_error {
            disc_col = disc_col.child(txt(err.clone(), TYPE_CAPTION, p.danger.ink()));
        } else if dialog.discovery_ran && dialog.discovered.is_empty() {
            disc_col = disc_col.child(txt(
                t(if is_rclone {
                    "network.connect.rclone_discover_empty"
                } else {
                    "network.connect.discover_empty"
                }),
                TYPE_CAPTION,
                p.text_muted.ink(),
            ));
        } else {
            for dev in &dialog.discovered {
                let addr = dev.address.clone();
                let kind = dev.name.clone();
                let label = if is_rclone && !kind.is_empty() {
                    format!("{addr}: ({kind})")
                } else {
                    format!("{} ({})", dev.name, dev.address)
                };
                disc_col = disc_col.child(
                    row()
                        .w_full()
                        .h(26.0)
                        .px(8.0)
                        .center_y()
                        .radius(theme::RADIUS_SM)
                        .hover_fill(p.surface_hover.ink())
                        .on_press(move |st: &mut AppState| {
                            if let Some(ref mut d) = st.shell.overlays.network_connect {
                                if matches!(
                                    d.status,
                                    ConnectStatus::Connecting | ConnectStatus::ConfirmHost(_)
                                ) {
                                    return;
                                }
                                d.shares.clear();
                                d.password = secure_text_edit();
                                d.status = ConnectStatus::Idle;
                                if is_rclone {
                                    d.protocol = NetworkProtocol::Rclone;
                                    d.address = rune::TextEdit::new(format!("{addr}:"));
                                    if d.label.text.trim().is_empty() && !kind.is_empty() {
                                        d.label = rune::TextEdit::new(kind.clone());
                                    }
                                } else {
                                    #[cfg(windows)]
                                    let prefill = format!("\\\\{addr}\\");
                                    #[cfg(not(windows))]
                                    let prefill = format!("smb://{addr}/");
                                    d.protocol = NetworkProtocol::Smb;
                                    d.address = rune::TextEdit::new(prefill);
                                }
                            }
                        })
                        .child(txt(label, TYPE_SMALL, p.text_primary.ink())),
                );
            }
        }
        card = card.child(disc_col);
    }

    card = card.child(hairline(p.border.ink()).key("net-connect/saved-sep"));

    let mut saved_col = col()
        .key("net-connect/saved")
        .w_full()
        .max_h(160.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .gap(4.0)
        .child(txt(
            t("network.connect.saved_title"),
            TYPE_BODY_MEDIUM,
            p.text_primary.ink(),
        ));

    if dialog.saved.is_empty() {
        saved_col = saved_col.child(txt(
            t("network.connect.saved_empty"),
            TYPE_CAPTION,
            p.text_muted.ink(),
        ));
    } else {
        for conn in &dialog.saved {
            let id_conn = conn.id.clone();
            let id_edit = conn.id.clone();
            let id_disc = conn.id.clone();
            let id_forget = conn.id.clone();
            let is_owned = owned_keys.contains_key(&conn.id);
            let mut actions = row().gap(6.0).center_y().child(
                row()
                    .h(22.0)
                    .px(8.0)
                    .center()
                    .radius(theme::RADIUS_SM)
                    .fill(p.accent.ink())
                    .on_press(move |st: &mut AppState| connect_saved(st, &id_conn))
                    .child(txt(
                        t("network.connect.connect"),
                        TYPE_CAPTION,
                        p.text_primary.ink(),
                    )),
            );
            if is_owned {
                actions = actions.child(
                    row()
                        .h(22.0)
                        .px(8.0)
                        .center()
                        .radius(theme::RADIUS_SM)
                        .fill(p.surface.ink())
                        .border(1.0, p.border.ink())
                        .on_press(move |st: &mut AppState| disconnect_owned(st, &id_disc))
                        .child(txt(
                            t("network.connect.disconnect"),
                            TYPE_CAPTION,
                            p.text_primary.ink(),
                        )),
                );
            }
            actions = actions
                .child(
                    row()
                        .h(22.0)
                        .px(8.0)
                        .center()
                        .radius(theme::RADIUS_SM)
                        .fill(p.surface.ink())
                        .border(1.0, p.border.ink())
                        .on_press(move |st: &mut AppState| edit_saved(st, &id_edit))
                        .child(txt(
                            t("network.connect.edit"),
                            TYPE_CAPTION,
                            p.text_primary.ink(),
                        )),
                )
                .child(
                    row()
                        .h(22.0)
                        .px(8.0)
                        .center()
                        .radius(theme::RADIUS_SM)
                        .fill(p.surface.ink())
                        .border(1.0, p.border.ink())
                        .on_press(move |st: &mut AppState| forget_saved(st, &id_forget))
                        .child(txt(
                            t("network.connect.forget"),
                            TYPE_CAPTION,
                            p.danger.ink(),
                        )),
                );

            saved_col = saved_col.child(
                row()
                    .w_full()
                    .h(28.0)
                    .px(6.0)
                    .gap(6.0)
                    .center_y()
                    .radius(theme::RADIUS_SM)
                    .hover_fill(p.surface_hover.ink())
                    .child(
                        row()
                            .h(18.0)
                            .px(6.0)
                            .center()
                            .radius(theme::RADIUS_XS)
                            .fill(p.surface.ink())
                            .border(1.0, p.border.ink())
                            .child(txt(
                                conn.protocol.display_name(),
                                TYPE_CAPTION,
                                p.text_secondary.ink(),
                            )),
                    )
                    .child(
                        txt(
                            format!("{} — {}", conn.label, conn.display_address()),
                            TYPE_SMALL,
                            p.text_primary.ink(),
                        )
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                    )
                    .child(actions),
            );
        }
    }
    card = card.child(saved_col);

    el().key("overlay/network-connect")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .child(
            el().key("overlay/network-connect/scrim")
                .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
                .fill(p.scrim.ink().alpha(theme::SCRIM_STRONG)),
        )
        .child(card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Key, KeyEvent, Mods, Runtime};

    fn open_dialog_runtime() -> Runtime<AppState> {
        let mut state = AppState::default();
        state.sync_shell();
        let view =
            |s: &AppState, _: &mut rune::Cx<AppState>| crate::views::shell::view(s, &s.shell);
        let mut rt = Runtime::new(state, view, (1180.0, 760.0), Env::new(true, 1.0));
        let _ = rt.frame(0.0);
        rt.update(open);
        let _ = rt.frame(0.016);
        rt
    }

    #[test]
    fn network_connect_inputs_accept_focus_and_paste() {
        let mut rt = open_dialog_runtime();

        rt.update(|_, tx| assert!(tx.focus_within("net-connect/address")));
        assert!(
            rt.state
                .shell
                .overlays
                .network_connect
                .as_ref()
                .expect("dialog open")
                .password
                .is_secure()
        );

        rt.paste(r"\\192.168.1.10\media");
        let _ = rt.frame(0.016);
        assert_eq!(
            rt.state
                .shell
                .overlays
                .network_connect
                .as_ref()
                .expect("dialog open")
                .address
                .text,
            r"\\192.168.1.10\media"
        );

        rt.update(|_, tx| tx.focus("net-connect/username", true));
        let _ = rt.frame(0.016);
        rt.update(|_, tx| assert!(tx.focus_within("net-connect/username")));
        rt.paste("alice");
        let _ = rt.frame(0.016);
        assert_eq!(
            rt.state
                .shell
                .overlays
                .network_connect
                .as_ref()
                .expect("dialog open")
                .username
                .text,
            "alice"
        );

        rt.update(|_, tx| tx.focus("net-connect/password", true));
        let _ = rt.frame(0.016);
        rt.update(|_, tx| assert!(tx.focus_within("net-connect/password")));
        rt.paste("s3cr3t");
        let _ = rt.frame(0.016);
        assert_eq!(
            rt.state
                .shell
                .overlays
                .network_connect
                .as_ref()
                .expect("dialog open")
                .password
                .text,
            "s3cr3t"
        );

        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::NONE,
        });
        let _ = rt.frame(0.016);
        assert!(rt.state.shell.overlays.network_connect.is_none());
    }

    #[test]
    fn network_connect_supports_webdav_protocol_switch_and_paste() {
        let mut rt = open_dialog_runtime();

        rt.update(|s, tx| {
            if let Some(ref mut d) = s.shell.overlays.network_connect {
                d.protocol = NetworkProtocol::WebDav;
            }
            tx.focus("net-connect/address", true);
        });
        let _ = rt.frame(0.016);

        rt.paste("https://cloud.example.com/remote.php/dav/files/alice");
        let _ = rt.frame(0.016);
        let dlg = rt
            .state
            .shell
            .overlays
            .network_connect
            .as_ref()
            .expect("dialog open");
        assert_eq!(dlg.protocol, NetworkProtocol::WebDav);
        assert_eq!(
            dlg.address.text,
            "https://cloud.example.com/remote.php/dav/files/alice"
        );
        assert!(matches!(
            NetworkTarget::parse(&dlg.address.text),
            Some(NetworkTarget::WebDav(_))
        ));
    }

    fn dialog(rt: &Runtime<AppState>) -> &NetworkConnectDialog {
        rt.state
            .shell
            .overlays
            .network_connect
            .as_ref()
            .expect("dialog open")
    }

    #[test]
    fn a_running_attempt_shows_as_connecting_and_ignores_a_second_submit() {
        let mut rt = open_dialog_runtime();
        let mut attempt = None;
        rt.update(|s, _| attempt = Some(begin_connect(s, None, None)));
        let (cancel, _worker) = attempt.expect("attempt started");
        assert_eq!(dialog(&rt).status, ConnectStatus::Connecting);

        rt.update(|s, _| {
            let dlg = s.shell.overlays.network_connect.as_mut().unwrap();
            dlg.address = rune::TextEdit::new(r"\\server\share");
            start_connect(s);
        });
        assert_eq!(dialog(&rt).status, ConnectStatus::Connecting);
        assert!(!cancel.load(Ordering::Relaxed));

        rt.update(|s, _| cancel_connect(s));
        assert_eq!(dialog(&rt).status, ConnectStatus::Idle);
        assert!(cancel.load(Ordering::Relaxed));
    }

    #[test]
    fn browse_selection_fills_a_mountable_address_without_connecting() {
        let mut rt = open_dialog_runtime();
        rt.paste("smb://nas/");
        let _ = rt.frame(0.016);
        assert_eq!(dialog(&rt).address.text, "smb://nas/");
        rt.update(|s, tx| {
            let (_, sender) = begin_connect(s, None, None);
            s.network_runtime.browsing = Some("smb://nas/".into());
            sender
                .send(Ok(Reply::Shares(vec![
                    SmbShare::from_parts("nas", "Family Photos").unwrap(),
                ])))
                .unwrap();
            assert!(poll(s, tx));
        });
        let _ = rt.frame(0.016);
        assert_eq!(dialog(&rt).shares.len(), 1);
        rt.update(|_, tx| tx.focus("net-connect/share/0", true));
        let _ = rt.frame(0.016);
        rt.update(|_, tx| assert!(tx.focus_within("net-connect/share/0")));
        rt.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::NONE,
        });
        let _ = rt.frame(0.016);
        assert_eq!(
            NetworkTarget::parse(&dialog(&rt).address.text),
            NetworkTarget::parse("smb://nas/Family%20Photos")
        );
        assert!(dialog(&rt).shares.is_empty());
        assert_eq!(dialog(&rt).status, ConnectStatus::Idle);
    }

    #[test]
    fn changing_server_discards_late_shares() {
        let mut rt = open_dialog_runtime();
        rt.update(|s, tx| {
            let (cancel, sender) = begin_connect(s, None, None);
            s.network_runtime.browsing = Some("smb://old".into());
            s.shell.overlays.network_connect.as_mut().unwrap().address =
                rune::TextEdit::new("smb://new");
            assert!(poll(s, tx));
            assert!(cancel.load(Ordering::Relaxed));
            assert!(sender.send(Ok(Reply::Shares(Vec::new()))).is_err());
        });
        assert_eq!(dialog(&rt).status, ConnectStatus::Idle);
    }

    #[test]
    fn an_unknown_sftp_server_waits_for_the_user() {
        let mut rt = open_dialog_runtime();
        let target = NetworkTarget::parse("sftp://alice@box.local").unwrap();
        let mut worker = None;
        rt.update(|s, _| {
            worker = Some(begin_connect(s, None, None).1);
            s.network_runtime.attempt = Some(Attempt {
                target: target.clone(),
                creds: Credentials::default(),
                save: None,
                store: None,
            });
        });
        worker
            .unwrap()
            .send(Err(NetworkError::UnknownHost("SHA256:abc".into())))
            .unwrap();
        rt.update(|s, tx| assert!(poll(s, tx)));
        let _ = rt.frame(0.016);
        let asked = ConnectStatus::ConfirmHost("SHA256:abc".into());
        assert_eq!(dialog(&rt).status, asked);

        // Enter in a field does not count as accepting the key.
        rt.update(|s, _| start_connect(s));
        assert_eq!(dialog(&rt).status, asked);
        assert!(rt.state.network_runtime.connect_rx.is_none());

        rt.update(|s, _| cancel_connect(s));
        assert_eq!(dialog(&rt).status, ConnectStatus::Idle);
        assert!(rt.state.network_runtime.attempt.is_none());
        rt.update(|s, _| trust_host(s));
        assert!(rt.state.network_runtime.connect_rx.is_none());
    }

    #[test]
    fn sftp_form_rejects_an_invalid_account_without_connecting() {
        let mut rt = open_dialog_runtime();
        rt.update(|s, _| {
            let dlg = s.shell.overlays.network_connect.as_mut().unwrap();
            dlg.protocol = NetworkProtocol::Sftp;
            dlg.address = rune::TextEdit::new("box.local");
            dlg.username = rune::TextEdit::new("alice:secret");
            start_connect(s);
        });
        assert_eq!(
            dialog(&rt).status,
            ConnectStatus::Error(t("network.connect.invalid_sftp"))
        );
        assert!(rt.state.network_runtime.connect_rx.is_none());
    }

    #[test]
    fn editing_a_saved_sftp_connection_keeps_the_user_in_its_field() {
        let mut rt = open_dialog_runtime();
        rt.update(|s, _| {
            let target = NetworkTarget::parse("sftp://alice@box.local:2222/srv").unwrap();
            let conn = SavedConnection::from_target(&target, None, None, false);
            let id = conn.id.clone();
            s.shell
                .overlays
                .network_connect
                .as_mut()
                .unwrap()
                .saved
                .push(conn);
            edit_saved(s, &id);
        });
        assert_eq!(dialog(&rt).address.text, "sftp://box.local:2222/srv");
        assert_eq!(dialog(&rt).username.text, "alice");
        assert_eq!(dialog(&rt).protocol, NetworkProtocol::Sftp);
    }

    #[test]
    fn closing_the_dialog_cancels_the_running_attempt() {
        let mut rt = open_dialog_runtime();
        let mut attempt = None;
        rt.update(|s, _| attempt = Some(begin_connect(s, None, None)));
        let (cancel, worker) = attempt.expect("attempt started");

        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::NONE,
        });
        let _ = rt.frame(0.016);

        assert!(rt.state.shell.overlays.network_connect.is_none());
        assert!(cancel.load(Ordering::Relaxed));
        // Nobody listens any more, so a late result can't navigate.
        assert!(worker.send(Err(NetworkError::Cancelled)).is_err());
    }
}
