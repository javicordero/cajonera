//! Cajonera Secret Folders: the facade over the vendored encryption
//! engine (`vendor/ciphernest-core`, see its `PATCHES.md`).
//!
//! All cryptography lives in that crate. This module owns only
//! Cajonera-facing policy: where the Cajonera key lives, setup,
//! per-pane unlocked sessions, virtual (original-name) listing of a
//! vault, the protected plaintext cache used to open files, locked
//! folder detection, and the encrypt/decrypt drivers.
//!
//! There is no separate vault password: the passphrase protects the
//! RSA private key itself. Nothing here ever saves a private key
//! without one.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, UNIX_EPOCH};

use ciphernest::crypto::hybrid::{decrypt_file_streaming, is_xyris_file};
use ciphernest::crypto::keys::{generate_rsa_keypair, save_private_key_pem, save_public_key_pem};
use ciphernest::crypto::vmk::{
    envelope_path_for_key, generate_db_salt, generate_vmk, wrap_vmk, write_envelope_atomic,
};
use ciphernest::db::metadata::{Database, EncryptedFileRecordV2, VaultRecord, compute_fingerprint};
use ciphernest::fs::{OperationResult, decrypt_folder_rust, encrypt_folder_rust, hash_name_stem};
use ciphernest::session::Session;
use sha2::{Digest, Sha256};

use crate::model::{EntryKind, FileEntry, MetaState, MimeInfo, MimeSource, SharedPath, SharedStr};

/// Extension given to files of vaults created by Cajonera. Decryption
/// is extension-agnostic in the engine, so legacy vaults keep working.
pub const SECRET_EXTENSION: &str = "cajonera";
const LEGACY_EXTENSIONS: [&str; 3] = [".cajonera", ".ciphernest", ".xyris"];
const RSA_BITS: usize = 4096;
const MAX_DETECT_CHILDREN: usize = 512;
const MAX_MAGIC_CHECKS: usize = 16;

/// Why a secret operation failed. Messages are safe to show: they
/// never contain passphrases or key material.
#[derive(Debug)]
pub struct SecretError(pub String);

impl SecretError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl std::fmt::Display for SecretError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SecretError {}

type SecretResult<T> = Result<T, SecretError>;

fn err<T>(message: impl Into<String>) -> SecretResult<T> {
    Err(SecretError::new(message))
}

/// Default Cajonera key location: `~/.ssh/cajonera/cajonera_rsa_key`.
/// The database (`<key>.db`) and VMK envelope (`<key>.vmk`) keep the
/// engine's derivations from this path.
pub fn default_key_path() -> Option<PathBuf> {
    crate::platform::home_dir()
        .map(|home| home.join(".ssh").join("cajonera").join("cajonera_rsa_key"))
}

/// Metadata database path for a key (engine derivation).
pub fn database_path(key: &Path) -> PathBuf {
    key.with_extension("db")
}

pub fn is_set_up(key: &Path) -> bool {
    key.is_file()
}

/// Generate a Cajonera RSA keypair, wrap a fresh VMK in an envelope,
/// and verify the result unlocks. The passphrase must be non-empty;
/// an unencrypted private key is never written.
pub fn set_up(key: &Path, passphrase: &str) -> SecretResult<String> {
    if passphrase.is_empty() {
        return err("A non-empty passphrase is required.");
    }
    if key.exists() {
        return err("Cajonera encryption is already set up.");
    }
    let (priv_key, pub_key) =
        generate_rsa_keypair(RSA_BITS).map_err(|e| SecretError::new(e.to_string()))?;
    let dir = key.parent().map(Path::to_path_buf).unwrap_or_default();
    let dir_existed = dir.exists();
    std::fs::create_dir_all(&dir).map_err(|e| SecretError::new(e.to_string()))?;
    #[cfg(unix)]
    if !dir_existed {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    // Never None: the private key is always passphrase-encrypted.
    save_private_key_pem(&priv_key, key, Some(passphrase))
        .map_err(|e| SecretError::new(e.to_string()))?;
    let mut pub_os = key.as_os_str().to_os_string();
    pub_os.push(".pub");
    save_public_key_pem(&pub_key, PathBuf::from(pub_os).as_path())
        .map_err(|e| SecretError::new(e.to_string()))?;

    let vmk = generate_vmk();
    let salt = generate_db_salt();
    let envelope = wrap_vmk(&vmk, &pub_key, &salt).map_err(|e| SecretError::new(e.to_string()))?;
    write_envelope_atomic(
        &envelope_path_for_key(key),
        &envelope,
        &vmk,
        &priv_key,
        false,
    )
    .map_err(|e| SecretError::new(e.to_string()))?;

    // Verify: a fresh session must unlock with this passphrase.
    let session = Session::new();
    session
        .unlock(key, Some(passphrase))
        .map_err(|_| SecretError::new("Verification failed: the new key does not unlock."))?;
    let fingerprint = compute_fingerprint(&priv_key);
    session.lock();
    Ok(fingerprint)
}

/// Unlock a session for `key`. The caller owns the session.
pub fn unlock_session(key: &Path, passphrase: &str) -> SecretResult<Session> {
    if passphrase.is_empty() {
        return err("A non-empty passphrase is required.");
    }
    let session = Session::new();
    // Generous library-side timeouts: expiry policy (activity based)
    // is enforced by the Cajonera wrapper, not the engine clock.
    session.set_idle_timeout(Duration::from_secs(24 * 60 * 60));
    session.set_absolute_timeout(Duration::from_secs(24 * 60 * 60));
    session
        .unlock(key, Some(passphrase))
        .map_err(|_| SecretError::new("Incorrect private-key passphrase. Please try again."))?;
    Ok(session)
}

/// The vault record for `root` under this key, newest first match.
/// Root paths are stored as lossy strings; try the path as given and
/// its canonical form (the engine stores the destination as passed).
pub fn find_vault(
    db: &Database,
    fingerprint: &str,
    root: &Path,
) -> SecretResult<Option<VaultRecord>> {
    let mut candidates = vec![trim_root(&root.to_string_lossy())];
    if let Ok(canon) = std::fs::canonicalize(root) {
        let c = trim_root(&canon.to_string_lossy());
        if !candidates.contains(&c) {
            candidates.push(c);
        }
    }
    let vaults = db
        .get_recent_vaults(fingerprint, 500)
        .map_err(|e| SecretError::new(e.to_string()))?;
    Ok(vaults
        .into_iter()
        .find(|v| candidates.iter().any(|c| trim_root(&v.root_path) == *c)))
}

fn trim_root(s: &str) -> String {
    if s == "/" {
        s.to_string()
    } else {
        s.trim_end_matches(['/', '\\']).to_string()
    }
}

/// Whether `record` describes a live encrypted vault (as opposed to a
/// finished decryption, whose rows remain as history).
pub fn is_live_vault(record: &VaultRecord) -> bool {
    matches!(record.status.as_str(), "complete" | "encrypting" | "failed")
}

/// One unlocked pane's session. Owned by the core registry; locking
/// drops the engine session and deletes this pane's cache files.
pub struct SecretInner {
    pub session: Session,
    pub root: PathBuf,
    /// Plaintext cache files materialized for this pane.
    pub cache_files: Vec<PathBuf>,
}

impl SecretInner {
    pub fn new(session: Session, root: PathBuf) -> Self {
        Self {
            session,
            root,
            cache_files: Vec::new(),
        }
    }

    pub fn database(&self) -> SecretResult<Arc<Database>> {
        self.session
            .database()
            .ok_or_else(|| SecretError::new("The Secret Folder session is locked."))
    }

    pub fn fingerprint(&self) -> SecretResult<String> {
        self.session
            .key_fingerprint()
            .ok_or_else(|| SecretError::new("The Secret Folder session is locked."))
    }

    /// End the session and delete every plaintext cache file it made.
    pub fn lock_and_clean(&mut self) {
        self.session.lock();
        let files = std::mem::take(&mut self.cache_files);
        let mut buckets = HashSet::new();
        for file in &files {
            make_writable(file);
            let _ = std::fs::remove_file(file);
            if let Some(parent) = file.parent() {
                buckets.insert(parent.to_path_buf());
            }
        }
        for bucket in buckets {
            let _ = std::fs::remove_dir_all(&bucket);
        }
    }
}

#[allow(clippy::permissions_set_readonly_false)]
fn make_writable(path: &Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
}

/// Remove every abandoned secret cache bucket. Called at core start
/// so plaintext never survives an application restart or crash.
pub fn sweep_cache(cache_root: Option<&Path>) {
    let Some(root) = cache_root else { return };
    let secret_dir = root.join("secret");
    if let Ok(entries) = std::fs::read_dir(&secret_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                make_writable_tree(&path);
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }
}

fn make_writable_tree(dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                make_writable_tree(&path);
            } else {
                make_writable(&path);
            }
        }
    }
}

/// Locked-folder presentation classification. This is only a display
/// heuristic (which menu items to offer); every action re-confirms
/// against the metadata database after unlock. A folder classifies
/// as secret when every (sampled) child is a hashed-name directory
/// or an engine-encrypted file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretClass {
    Normal,
    SecretLocked,
}

pub fn classify_dir(path: &Path) -> SecretClass {
    let Ok(read_dir) = std::fs::read_dir(path) else {
        return SecretClass::Normal;
    };
    let mut seen = 0usize;
    let mut magic_checks = 0usize;
    let mut any = false;
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".ciphernest_map" || name == ".xyris_map" {
            continue;
        }
        any = true;
        seen += 1;
        if seen > MAX_DETECT_CHILDREN {
            break;
        }
        let Ok(ft) = entry.file_type() else {
            return SecretClass::Normal;
        };
        let ok = if ft.is_dir() {
            hashed_stem(&name).is_some()
        } else if ft.is_file() {
            looks_encrypted_name(&name)
                || (magic_checks < MAX_MAGIC_CHECKS && {
                    magic_checks += 1;
                    is_xyris_file(&entry.path())
                })
        } else {
            false
        };
        if !ok {
            return SecretClass::Normal;
        }
    }
    if any {
        SecretClass::SecretLocked
    } else {
        SecretClass::Normal
    }
}

fn hashed_stem(component: &str) -> Option<&str> {
    let (stem, _ext) = component.rsplit_once('.')?;
    if !stem.is_empty()
        && stem.len() <= 16
        && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        Some(stem)
    } else {
        None
    }
}

fn looks_encrypted_name(name: &str) -> bool {
    hashed_stem(name).is_some() && LEGACY_EXTENSIONS.iter().any(|ext| name.ends_with(ext))
}

/// Records and name mappings for one vault root, loaded once per
/// listing/open so a large DB is not queried per file.
struct VaultMaps {
    by_stored_name: HashMap<String, EncryptedFileRecordV2>,
    by_basename: HashMap<String, EncryptedFileRecordV2>,
    dir_name_map: HashMap<String, String>,
    dir_stem_map: HashMap<String, String>,
}

fn load_maps(db: &Database, fingerprint: &str, root: &Path) -> SecretResult<VaultMaps> {
    let mut roots = vec![trim_root(&root.to_string_lossy())];
    if let Ok(canon) = std::fs::canonicalize(root) {
        let c = trim_root(&canon.to_string_lossy());
        if !roots.contains(&c) {
            roots.push(c);
        }
    }
    let scoped = db
        .get_encrypted_files_for_vault_roots(fingerprint, &roots, -1)
        .map_err(|e| SecretError::new(e.to_string()))?;
    let mut by_stored_name: HashMap<String, EncryptedFileRecordV2> = HashMap::new();
    let mut by_basename: HashMap<String, EncryptedFileRecordV2> = HashMap::new();
    for rec in scoped {
        by_stored_name
            .entry(rec.stored_name.clone())
            .or_insert_with(|| rec.clone());
        if let Some(base) = Path::new(&rec.stored_name).file_name() {
            by_basename
                .entry(base.to_string_lossy().to_string())
                .or_insert(rec);
        }
    }

    let mut dir_name_map: HashMap<String, String> = HashMap::new();
    let mut dir_stem_map: HashMap<String, String> = HashMap::new();
    let name_map = db
        .get_encrypted_name_map(fingerprint)
        .map_err(|e| SecretError::new(e.to_string()))?;
    for (stored_rel, original_rel) in &name_map {
        let stored_parts: Vec<String> = Path::new(stored_rel)
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                _ => None,
            })
            .collect();
        let original_parts: Vec<String> = Path::new(original_rel)
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().to_string()),
                _ => None,
            })
            .collect();
        if stored_parts.len() == original_parts.len() {
            for (stored_comp, original_comp) in stored_parts
                .iter()
                .zip(original_parts.iter())
                .take(stored_parts.len().saturating_sub(1))
            {
                dir_name_map
                    .entry(stored_comp.clone())
                    .or_insert_with(|| original_comp.clone());
                if let Some(stem) = hashed_stem(stored_comp) {
                    dir_stem_map
                        .entry(stem.to_string())
                        .or_insert_with(|| original_comp.clone());
                }
            }
        }
    }
    let dir_names = db
        .get_all_dir_names(fingerprint)
        .map_err(|e| SecretError::new(e.to_string()))?;
    for name in dir_names {
        for ext in LEGACY_EXTENSIONS {
            dir_name_map
                .entry(format!("{}{}", hash_name_stem(&name), ext))
                .or_insert_with(|| name.clone());
        }
        dir_stem_map.entry(hash_name_stem(&name)).or_insert(name);
    }

    Ok(VaultMaps {
        by_stored_name,
        by_basename,
        dir_name_map,
        dir_stem_map,
    })
}

impl VaultMaps {
    fn resolve_dir(&self, stored: &str) -> Option<String> {
        if let Some(orig) = self.dir_name_map.get(stored) {
            return Some(orig.clone());
        }
        hashed_stem(stored).and_then(|stem| self.dir_stem_map.get(stem).cloned())
    }

    fn record_for(
        &self,
        db: &Database,
        fingerprint: &str,
        stored_rel: &str,
        basename: &str,
    ) -> Option<EncryptedFileRecordV2> {
        if let Some(rec) = self.by_stored_name.get(stored_rel) {
            return Some(rec.clone());
        }
        if let Some(rec) = self.by_basename.get(basename) {
            return Some(rec.clone());
        }
        db.get_latest_encrypted_file_by_stored_basename(fingerprint, basename)
            .ok()
            .flatten()
    }
}

/// List one level of a vault under original names. `inner` is the
/// original relative directory (empty at the vault root). Disk is
/// the existence/kind source; the DB supplies original names and
/// plaintext sizes.
pub fn list_dir(
    db: &Database,
    fingerprint: &str,
    root: &Path,
    inner: &Path,
    show_hidden: bool,
    cancelled: &dyn Fn() -> bool,
) -> SecretResult<Vec<FileEntry>> {
    if cancelled() {
        return err("cancelled");
    }
    let maps = load_maps(db, fingerprint, root)?;

    // Walk the ciphertext tree to the stored counterpart of `inner`.
    let mut disk_dir = root.to_path_buf();
    for comp in inner.components() {
        let Component::Normal(orig) = comp else {
            return err("invalid Secret Folder path");
        };
        let wanted = orig.to_string_lossy().to_string();
        let mut found = None;
        for entry in std::fs::read_dir(&disk_dir).map_err(|e| SecretError::new(e.to_string()))? {
            let Ok(entry) = entry else { continue };
            let name = entry.file_name().to_string_lossy().to_string();
            if maps.resolve_dir(&name).as_deref() == Some(wanted.as_str()) {
                found = Some(entry.path());
                break;
            }
        }
        match found {
            Some(p) => disk_dir = p,
            None => return err("folder not found in Secret Folder"),
        }
    }

    let shared_parent = SharedPath::new(if inner.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(inner)
    });
    let mut result = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut next_id: u32 = 1;

    let read_dir = std::fs::read_dir(&disk_dir).map_err(|e| SecretError::new(e.to_string()))?;
    for entry in read_dir.flatten() {
        if cancelled() {
            return err("cancelled");
        }
        let stored_name = entry.file_name().to_string_lossy().to_string();
        if stored_name == ".ciphernest_map" || stored_name == ".xyris_map" {
            continue;
        }
        let disk_path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };

        let (name, kind, size, modified, mime, icon) = if ft.is_dir() {
            let display = maps
                .resolve_dir(&stored_name)
                .unwrap_or_else(|| stored_name.clone());
            (
                display,
                EntryKind::Dir,
                None,
                None,
                None,
                "folder".to_string(),
            )
        } else if ft.is_symlink() {
            (
                stored_name.clone(),
                EntryKind::Symlink,
                None,
                None,
                None,
                "folder".to_string(),
            )
        } else {
            let stored_rel = disk_path
                .strip_prefix(root)
                .unwrap_or(&disk_path)
                .to_string_lossy()
                .to_string();
            let rec = maps.record_for(db, fingerprint, &stored_rel, &stored_name);
            match rec {
                Some(rec) => {
                    let original_rel = PathBuf::from(&rec.stored_rel_path);
                    let display = original_rel
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| stored_name.clone());
                    let is_link = db.get_symlink_target(rec.node_id).ok().flatten().is_some();
                    let kind = if is_link {
                        EntryKind::Symlink
                    } else {
                        EntryKind::File
                    };
                    let mime_str = mime_guess::from_path(&original_rel)
                        .first_raw()
                        .unwrap_or("application/octet-stream")
                        .to_string();
                    let icon = icon_for_mime(&mime_str, kind);
                    let modified = (rec.encrypted_at > 0)
                        .then(|| UNIX_EPOCH + Duration::from_secs(rec.encrypted_at as u64));
                    let mime = Some(MimeInfo {
                        mime: SharedStr::new(&mime_str),
                        source: MimeSource::Extension,
                    });
                    (
                        display,
                        kind,
                        Some(rec.size_bytes.max(0) as u64),
                        modified,
                        mime,
                        icon,
                    )
                }
                None => {
                    let size = entry.metadata().ok().map(|m| m.len());
                    let mime_str = mime_guess::from_path(&disk_path)
                        .first_raw()
                        .unwrap_or("application/octet-stream")
                        .to_string();
                    let icon = icon_for_mime(&mime_str, EntryKind::File);
                    let mime = Some(MimeInfo {
                        mime: SharedStr::new(&mime_str),
                        source: MimeSource::Extension,
                    });
                    (stored_name.clone(), EntryKind::File, size, None, mime, icon)
                }
            }
        };

        let hidden = name.starts_with('.');
        if hidden && !show_hidden {
            continue;
        }
        if !seen_names.insert(name.clone()) {
            continue;
        }
        result.push(FileEntry {
            id: next_id,
            parent: Some(shared_parent.clone()),
            name: std::ffi::OsString::from(name).into_boxed_os_str(),
            kind,
            hidden,
            readonly: true,
            size,
            modified,
            mime,
            icon: SharedStr::from(icon),
            meta: MetaState::Ready,
        });
        next_id = next_id.saturating_add(1);
    }
    Ok(result)
}

fn icon_for_mime(mime: &str, kind: EntryKind) -> String {
    if kind.is_dir() {
        return "folder".to_string();
    }
    if mime.starts_with("image/") {
        "image-x-generic"
    } else if mime.starts_with("video/") {
        "video-x-generic"
    } else if mime.starts_with("audio/") {
        "audio-x-generic"
    } else if mime.starts_with("text/") {
        "text-x-generic"
    } else if mime == "application/pdf" {
        "application-pdf"
    } else if mime.contains("zip") || mime.contains("tar") || mime.contains("compressed") {
        "package-x-generic"
    } else {
        "application-octet-stream"
    }
    .to_string()
}

/// Cache bucket for one stored file, keyed by everything that changes
/// when the ciphertext changes. Contains no original filename.
fn cache_bucket(cache_root: &Path, root: &Path, rec: &EncryptedFileRecordV2) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(root.to_string_lossy().as_bytes());
    hasher.update(b"\0");
    hasher.update(rec.stored_name.as_bytes());
    hasher.update(rec.size_bytes.to_le_bytes());
    hasher.update(rec.encrypted_at.to_le_bytes());
    let digest = hasher.finalize();
    cache_root.join("secret").join(hex16(&digest))
}

fn hex16(digest: &[u8]) -> String {
    digest[..12].iter().map(|b| format!("{b:02x}")).collect()
}

fn hash_file_hex(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    )
}

/// Decrypt one vault file into this session's protected cache,
/// verifying the recorded plaintext hash when one exists. Returns
/// the cache path (hashed stem + original extension, never the
/// original filename). The cache file is read-only.
pub fn open_entry(
    inner: &mut SecretInner,
    cache_root: &Path,
    original_rel: &Path,
) -> SecretResult<PathBuf> {
    let db = inner.database()?;
    let fingerprint = inner.fingerprint()?;
    let root = inner.root.clone();
    let maps = load_maps(&db, &fingerprint, &root)?;
    let basename = original_rel
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let original_str = original_rel.to_string_lossy().to_string();

    let mut record: Option<EncryptedFileRecordV2> = None;
    for rec in maps.by_stored_name.values() {
        if rec.stored_rel_path == original_str && rec.state == "encrypted" {
            record = Some(rec.clone());
            break;
        }
    }
    if record.is_none() {
        record = maps
            .record_for(&db, &fingerprint, "", &basename)
            .filter(|rec| rec.stored_rel_path == original_str || rec.state == "encrypted");
    }
    let Some(rec) = record else {
        return err("file not found in Secret Folder");
    };
    if db.get_symlink_target(rec.node_id).ok().flatten().is_some() {
        return err("Symbolic links inside a Secret Folder cannot be opened directly.");
    }

    let stored_path = root.join(&rec.stored_name);
    if !stored_path.is_file() {
        return err("encrypted file is missing");
    }

    let bucket = cache_bucket(cache_root, &root, &rec);
    let stored_stem = Path::new(&rec.stored_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let cache_name = match original_rel.extension().and_then(|e| e.to_str()) {
        Some(ext) if !ext.is_empty() => format!("{stored_stem}.{ext}"),
        _ => stored_stem,
    };
    let dst = bucket.join(&cache_name);
    if dst.is_file() {
        if !inner.cache_files.contains(&dst) {
            inner.cache_files.push(dst.clone());
        }
        return Ok(dst);
    }

    std::fs::create_dir_all(&bucket).map_err(|e| SecretError::new(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&bucket, std::fs::Permissions::from_mode(0o700));
    }

    let private_key = inner
        .session
        .private_key()
        .map_err(|_| SecretError::new("The Secret Folder session is locked."))?;
    decrypt_file_streaming(&stored_path, &dst, &private_key, &mut |_, _| {})
        .map_err(|e| SecretError::new(e.to_string()))?;

    if let Some(expected) = rec.plain_sha256.as_deref() {
        let computed = hash_file_hex(&dst);
        if computed.as_deref() != Some(expected) {
            let _ = std::fs::remove_file(&dst);
            return err("Integrity verification failed for this file.");
        }
    }

    set_readonly_file(&dst);
    inner.cache_files.push(dst.clone());
    Ok(dst)
}

fn set_readonly_file(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o400));
    }
    #[cfg(not(unix))]
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        perms.set_readonly(true);
        let _ = std::fs::set_permissions(path, perms);
    }
}

/// Encrypt `path` in place under a freshly unlocked session.
/// Refuses when the folder is already a completed vault.
pub fn encrypt_folder_with_key<F: FnMut(u64, u64, &Path) + Send + 'static>(
    key: &Path,
    passphrase: &str,
    path: &Path,
    mut progress: F,
    cancel: Arc<AtomicBool>,
) -> SecretResult<OperationResult> {
    let session = unlock_session(key, passphrase)?;
    let result = (|| {
        let db = session
            .database()
            .ok_or_else(|| SecretError::new("metadata unavailable"))?;
        let fingerprint = session
            .key_fingerprint()
            .ok_or_else(|| SecretError::new("metadata unavailable"))?;
        if let Some(vault) = find_vault(&db, &fingerprint, path)?
            && vault.status == "complete"
        {
            return err("This folder is already a Secret Folder.");
        }
        let public_key = session
            .public_key()
            .map_err(|_| SecretError::new("The Secret Folder session is locked."))?;
        encrypt_folder_rust(
            &public_key,
            &fingerprint,
            &db,
            path,
            path,
            SECRET_EXTENSION,
            move |current, total, p| progress(current, total, p),
            Some(cancel),
        )
        .map_err(|e| SecretError::new(e.to_string()))
    })();
    session.lock();
    result
}

/// Permanently decrypt `path` under a freshly unlocked session.
pub fn decrypt_folder_with_key<F: FnMut(u64, u64, &Path) + Send + 'static>(
    key: &Path,
    passphrase: &str,
    path: &Path,
    mut progress: F,
    cancel: Arc<AtomicBool>,
) -> SecretResult<OperationResult> {
    let session = unlock_session(key, passphrase)?;
    let result = (|| {
        let db = session
            .database()
            .ok_or_else(|| SecretError::new("metadata unavailable"))?;
        let fingerprint = session
            .key_fingerprint()
            .ok_or_else(|| SecretError::new("metadata unavailable"))?;
        match find_vault(&db, &fingerprint, path)? {
            Some(vault) if is_live_vault(&vault) => {}
            _ => return err("This folder is not a Secret Folder."),
        }
        let private_key = session
            .private_key()
            .map_err(|_| SecretError::new("The Secret Folder session is locked."))?;
        decrypt_folder_rust(
            &private_key,
            &fingerprint,
            &db,
            path,
            path,
            SECRET_EXTENSION,
            move |current, total, p| progress(current, total, p),
            Some(cancel),
        )
        .map_err(|e| SecretError::new(e.to_string()))
    })();
    session.lock();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_key(tag: &str) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join(format!("{tag}/cajonera_rsa_key"));
        (dir, key)
    }

    #[test]
    fn setup_creates_v2_identity_and_unlocks() {
        let (_dir, key) = temp_key("setup");
        let fp = set_up(&key, "correct horse").unwrap();
        assert!(!fp.is_empty());
        assert!(key.is_file());
        assert!(database_path(&key).is_file());
        assert!(envelope_path_for_key(&key).is_file());
        let session = unlock_session(&key, "correct horse").unwrap();
        assert!(session.is_unlocked());
        session.lock();
        assert!(unlock_session(&key, "wrong").is_err());
        assert!(set_up(&key, "another").is_err());
    }

    #[test]
    fn wrong_passphrase_message_names_the_private_key() {
        let (_dir, key) = temp_key("wrongmsg");
        set_up(&key, "correct horse").unwrap();
        let error = match unlock_session(&key, "wrong") {
            Ok(_) => panic!("wrong passphrase must fail"),
            Err(error) => error,
        };
        assert_eq!(
            error.to_string(),
            "Incorrect private-key passphrase. Please try again."
        );
    }

    #[test]
    fn setup_rejects_empty_passphrase() {
        let (_dir, key) = temp_key("empty");
        assert!(set_up(&key, "").is_err());
        assert!(!key.exists());
    }

    fn encrypted_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("cajonera_rsa_key");
        set_up(&key, "pw").unwrap();
        let vault = dir.path().join("vault");
        std::fs::create_dir_all(vault.join("movies")).unwrap();
        std::fs::create_dir_all(vault.join("empty_dir")).unwrap();
        std::fs::write(vault.join(".dotfile"), b"dot\n").unwrap();
        std::fs::write(vault.join("movies/clip.mp4"), b"video-bytes").unwrap();
        std::fs::write(vault.join("notes.txt"), b"hello\n").unwrap();
        let result = encrypt_folder_with_key(
            &key,
            "pw",
            &vault,
            |_, _: u64, _: &Path| {},
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        assert_eq!(result.failed_files.len(), 0, "{:?}", result.failed_files);
        (dir, key, vault)
    }

    #[test]
    fn classify_detects_locked_vault_and_normal_folder() {
        let (_dir, _key, vault) = encrypted_fixture();
        assert_eq!(classify_dir(&vault), SecretClass::SecretLocked);
        let plain = _dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::write(plain.join("readme.txt"), b"x").unwrap();
        assert_eq!(classify_dir(&plain), SecretClass::Normal);
    }

    #[test]
    fn list_open_and_lock_round_trip() {
        let (dir, key, vault) = encrypted_fixture();
        let session = unlock_session(&key, "pw").unwrap();
        let mut inner = SecretInner::new(session, vault.clone());
        let db = inner.database().unwrap();
        let fp = inner.fingerprint().unwrap();

        // DB confirms the vault; listing shows original names.
        let found = find_vault(&db, &fp, &vault).unwrap().unwrap();
        assert!(is_live_vault(&found));
        let entries = list_dir(&db, &fp, &vault, Path::new(""), false, &|| false).unwrap();
        let names: Vec<String> = entries
            .iter()
            .map(|e| e.display_name().to_string())
            .collect();
        assert!(names.contains(&"movies".to_string()), "{names:?}");
        assert!(names.contains(&"notes.txt".to_string()), "{names:?}");
        assert!(names.contains(&"empty_dir".to_string()), "{names:?}");
        assert!(!names.iter().any(|n| n.starts_with('.')), "{names:?}");

        let sub = list_dir(&db, &fp, &vault, Path::new("movies"), false, &|| false).unwrap();
        assert_eq!(sub.len(), 1);
        assert_eq!(sub[0].display_name(), "clip.mp4");
        assert_eq!(sub[0].size, Some(11));

        // Opening materializes verified plaintext under a hashed name.
        let cache_root = dir.path().join("cache");
        let opened = open_entry(&mut inner, &cache_root, Path::new("notes.txt")).unwrap();
        assert_eq!(std::fs::read(&opened).unwrap(), b"hello\n");
        let opened_name = opened.file_name().unwrap().to_string_lossy().to_string();
        assert!(!opened_name.starts_with("notes"), "{opened_name}");
        assert!(opened_name.ends_with(".txt"), "{opened_name}");

        // Locking removes the session's cache files.
        inner.lock_and_clean();
        assert!(!opened.exists());
        assert!(!inner.session.is_unlocked());
    }

    #[test]
    fn open_entry_rejects_corrupted_ciphertext_without_cache() {
        let (dir, key, vault) = encrypted_fixture();
        // Corrupt every ciphertext payload byte-wise at the tail.
        fn corrupt(dir: &Path) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    corrupt(&path);
                } else if path.to_string_lossy().ends_with(".cajonera") {
                    let mut data = std::fs::read(&path).unwrap();
                    let last = data.len() - 1;
                    data[last] ^= 0xFF;
                    std::fs::write(&path, &data).unwrap();
                }
            }
        }
        corrupt(&vault);

        let session = unlock_session(&key, "pw").unwrap();
        let mut inner = SecretInner::new(session, vault.clone());
        let cache_root = dir.path().join("cache");
        let result = open_entry(&mut inner, &cache_root, Path::new("notes.txt"));
        assert!(result.is_err(), "corrupted ciphertext must not open");
        // No plaintext cache file may remain behind (an empty bucket
        // directory from the failed attempt is fine; it is swept on
        // lock/startup and contains nothing).
        fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for entry in rd.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        files_under(&path, out);
                    } else {
                        out.push(path);
                    }
                }
            }
        }
        let mut leftovers = Vec::new();
        files_under(&cache_root.join("secret"), &mut leftovers);
        assert!(leftovers.is_empty(), "cache leftovers: {leftovers:?}");
    }

    #[test]
    fn encrypt_refuses_completed_vault() {
        let (_dir, key, vault) = encrypted_fixture();
        let again = encrypt_folder_with_key(
            &key,
            "pw",
            &vault,
            |_, _: u64, _: &Path| {},
            Arc::new(AtomicBool::new(false)),
        );
        assert!(again.is_err());
    }
}
