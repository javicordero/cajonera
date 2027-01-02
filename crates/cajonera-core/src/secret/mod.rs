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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
#[cfg(not(test))]
const RSA_BITS: usize = 4096;
#[cfg(test)]
const RSA_BITS: usize = 2048;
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

/// Default Cajonera key location: `<data_home>/cajonera/secret/cajonera_rsa_key`
/// on Unix (`~/.local/share/cajonera/secret/cajonera_rsa_key`) and
/// `%LOCALAPPDATA%\cajonera\secret\cajonera_rsa_key` on Windows.
/// The database (`<key>.db`) and VMK envelope (`<key>.vmk`) keep the
/// engine's derivations from this path.
pub fn default_key_path() -> Option<PathBuf> {
    #[cfg(windows)]
    let base = crate::platform::state_home().or_else(crate::platform::data_home);
    #[cfg(not(windows))]
    let base = crate::platform::data_home();
    base.map(|dir| dir.join("cajonera").join("secret").join("cajonera_rsa_key"))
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
    std::fs::create_dir_all(&dir).map_err(|e| SecretError::new(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| SecretError::new(e.to_string()))?;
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
        .get_recent_vaults(fingerprint, usize::MAX >> 1)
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

/// The live vault at `root`, following the folder when it was renamed or moved.
///
/// The database knows a vault by its path. When nothing live is recorded there
/// but the folder does hold encrypted files, those files say which vault it is,
/// and its records are pointed at the new path. A copy is not followed: the
/// records can only describe one folder, and the original still uses them.
pub fn locate_vault(
    db: &Database,
    fingerprint: &str,
    root: &Path,
) -> SecretResult<Option<VaultRecord>> {
    let here = find_vault(db, fingerprint, root)?;
    if here.as_ref().is_some_and(is_live_vault) || classify_dir(root) == SecretClass::Normal {
        return Ok(here.filter(is_live_vault));
    }
    let Some(old_root) = recorded_root(db, fingerprint, root)? else {
        return Ok(None);
    };
    let new_root = trim_root(&root.to_string_lossy());
    if old_root != new_root {
        if Path::new(&old_root)
            .try_exists()
            .map_err(|e| SecretError::new(e.to_string()))?
        {
            return err(format!(
                "This is a copy of the Secret Folder at {old_root}. Use that one, or move it away first."
            ));
        }
        db.relocate_vault_root(fingerprint, &old_root, &new_root)
            .map_err(|e| SecretError::new(e.to_string()))?;
    }
    Ok(db
        .get_recent_vaults(fingerprint, usize::MAX >> 1)
        .map_err(|e| SecretError::new(e.to_string()))?
        .into_iter()
        .find(|vault| trim_root(&vault.root_path) == new_root && is_live_vault(vault)))
}

/// Relocate only when every encrypted file resolves to the same recorded root.
/// Older databases without header identities remain usable at the original path.
fn recorded_root(db: &Database, fingerprint: &str, root: &Path) -> SecretResult<Option<String>> {
    let mut found = None;
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let io = |e: std::io::Error| SecretError::new(e.to_string());
        for entry in std::fs::read_dir(dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            if !looks_encrypted_name(&entry.file_name().to_string_lossy()) {
                continue;
            }
            let path = entry.path();
            let kind = entry.file_type().map_err(io)?;
            if kind.is_dir() {
                dirs.push(path);
                continue;
            }
            if !kind.is_file() {
                return err("Unexpected link in Secret Folder.");
            }
            let stored = path
                .strip_prefix(root)
                .map_err(|e| SecretError::new(e.to_string()))?;
            let Some(candidate) = db
                .root_for_header(fingerprint, &stored.to_string_lossy(), &path)
                .map_err(|e| SecretError::new(e.to_string()))?
            else {
                return err(
                    "Unknown encrypted file. Restore the Secret Folder to its original location.",
                );
            };
            if found.as_ref().is_some_and(|prior| prior != &candidate) {
                return err("Files from different Secret Folders cannot be relocated together.");
            }
            found = Some(candidate);
        }
    }
    Ok(found)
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
    /// Names this session's cache buckets, so that two tabs never share a copy.
    cache_id: String,
}

impl SecretInner {
    pub fn new(session: Session, root: PathBuf) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            session,
            root,
            cache_files: Vec::new(),
            cache_id: format!(
                "{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ),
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
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                perms.set_mode(perms.mode() | 0o200);
            }
            #[cfg(not(unix))]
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

/// What the files of a folder say about it, without the key. This is only a
/// heuristic (which menu items to offer, where not to write); every action
/// re-confirms against the metadata database after unlock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretClass {
    Normal,
    /// Encrypted files next to ordinary ones: an encryption or decryption that
    /// did not finish, or files added from another program.
    SecretPartial,
    SecretLocked,
}

pub fn classify_dir(path: &Path) -> SecretClass {
    classify(path)
}

/// Whether `dir` is a locked Secret Folder or a folder inside one. Anything
/// written there would stay in plain text among the encrypted files.
pub(crate) fn is_locked_dir(dir: &Path) -> bool {
    dir.file_name()
        .is_some_and(|name| looks_encrypted_name(&name.to_string_lossy()))
        || classify(dir) != SecretClass::Normal
}

/// Refuses to write into `dir`, which may not exist yet, when it is in a
/// locked Secret Folder. Gives the folder that is locked.
pub(crate) fn check_destination(dir: &Path) -> Result<(), PathBuf> {
    match dir.ancestors().find(|dir| dir.is_dir()) {
        Some(existing) if is_locked_dir(existing) => Err(existing.to_path_buf()),
        _ => Ok(()),
    }
}

/// Whether `path` is one of the encrypted entries of a Secret Folder, which
/// its records find by name.
pub(crate) fn is_vault_entry(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| looks_encrypted_name(&name.to_string_lossy()))
        && path.parent().is_some_and(|parent| {
            parent
                .file_name()
                .is_some_and(|name| looks_encrypted_name(&name.to_string_lossy()))
                || classify_dir(parent) != SecretClass::Normal
        })
}

fn classify(path: &Path) -> SecretClass {
    let Ok(read_dir) = std::fs::read_dir(path) else {
        return SecretClass::Normal;
    };
    let mut magic_checks = 0usize;
    let (mut encrypted, mut ordinary) = (false, false);
    for entry in read_dir.flatten().take(MAX_DETECT_CHILDREN) {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == ".ciphernest_map" || name == ".xyris_map" {
            continue;
        }
        let is_encrypted = looks_encrypted_name(&name)
            && entry.file_type().is_ok_and(|ft| {
                ft.is_dir()
                    || ft.is_file() && {
                        magic_checks += 1;
                        magic_checks > MAX_MAGIC_CHECKS || is_xyris_file(&entry.path())
                    }
            });
        encrypted |= is_encrypted;
        ordinary |= !is_encrypted;
        if ordinary && encrypted {
            break;
        }
    }
    match (encrypted, ordinary) {
        (true, false) => SecretClass::SecretLocked,
        (true, true) => SecretClass::SecretPartial,
        (false, _) => SecretClass::Normal,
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
    for rec in scoped {
        by_stored_name.entry(rec.stored_name.clone()).or_insert(rec);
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

    fn record_for(&self, stored_rel: &str) -> Option<&EncryptedFileRecordV2> {
        self.by_stored_name.get(stored_rel)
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
    let disk_dir = disk_dir(&maps, root, inner)?;
    let listed = list_disk_dir(db, &maps, root, inner, &disk_dir, show_hidden, cancelled)?;
    Ok(listed.into_iter().map(|(entry, _)| entry).collect())
}

/// Every entry of a vault, folder by folder, for the recursive search. The
/// names are loaded once. `visit` gets each folder's original relative path
/// and its entries, and returns false to stop.
pub fn walk(
    db: &Database,
    fingerprint: &str,
    root: &Path,
    start: &Path,
    show_hidden: bool,
    cancelled: &dyn Fn() -> bool,
    visit: &mut dyn FnMut(&Path, Vec<FileEntry>) -> bool,
) -> SecretResult<u32> {
    let maps = load_maps(db, fingerprint, root)?;
    let mut errors = 0u32;
    let mut stack = vec![(start.to_path_buf(), disk_dir(&maps, root, start)?)];
    while let Some((inner, dir)) = stack.pop() {
        if cancelled() {
            return err("cancelled");
        }
        let Ok(listed) = list_disk_dir(db, &maps, root, &inner, &dir, show_hidden, cancelled)
        else {
            errors += 1;
            continue;
        };
        let mut entries = Vec::with_capacity(listed.len());
        for (entry, path) in listed {
            if entry.kind.is_dir() {
                stack.push((inner.join(&*entry.name), path));
            }
            entries.push(entry);
        }
        if !visit(&inner, entries) {
            break;
        }
    }
    Ok(errors)
}

/// The ciphertext folder on disk of the original relative folder `inner`.
fn disk_dir(maps: &VaultMaps, root: &Path, inner: &Path) -> SecretResult<PathBuf> {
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
    Ok(disk_dir)
}

fn list_disk_dir(
    db: &Database,
    maps: &VaultMaps,
    root: &Path,
    inner: &Path,
    disk_dir: &Path,
    show_hidden: bool,
    cancelled: &dyn Fn() -> bool,
) -> SecretResult<Vec<(FileEntry, PathBuf)>> {
    let shared_parent = SharedPath::new(if inner.as_os_str().is_empty() {
        root.to_path_buf()
    } else {
        root.join(inner)
    });
    let mut result = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut next_id: u32 = 1;

    let mut on_disk: Vec<_> = std::fs::read_dir(disk_dir)
        .map_err(|e| SecretError::new(e.to_string()))?
        .flatten()
        .collect();
    // In a half-encrypted folder the encrypted entry wins over its leftover.
    on_disk.sort_by_key(|entry| !looks_encrypted_name(&entry.file_name().to_string_lossy()));
    for entry in on_disk {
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
            let rec = maps.record_for(&stored_rel);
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
        let listed = FileEntry {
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
            extra: None,
        };
        result.push((listed, disk_path));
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
fn cache_bucket(
    cache_root: &Path,
    cache_id: &str,
    root: &Path,
    rec: &EncryptedFileRecordV2,
) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(cache_id.as_bytes());
    hasher.update(b"\0");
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
    let record = maps
        .by_stored_name
        .values()
        .filter(|rec| Path::new(&rec.stored_rel_path) == original_rel)
        .find(|rec| root.join(&rec.stored_name).is_file())
        .cloned();
    let Some(rec) = record else {
        if root.join(original_rel).is_file() {
            return err("this file is not encrypted yet; encrypt the folder again to finish");
        }
        return err("file not found in Secret Folder");
    };
    if db.get_symlink_target(rec.node_id).ok().flatten().is_some() {
        return err("Symbolic links inside a Secret Folder cannot be opened directly.");
    }

    let stored_path = root.join(&rec.stored_name);

    let bucket = cache_bucket(cache_root, &inner.cache_id, &root, &rec);
    let stored_stem = Path::new(&rec.stored_name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let cache_name = match original_rel.extension().and_then(|e| e.to_str()) {
        Some(ext) if !ext.is_empty() => format!("{stored_stem}.{ext}"),
        _ => stored_stem,
    };
    let dst = bucket.join(&cache_name);
    if let Ok(meta) = std::fs::symlink_metadata(&dst) {
        if !meta.is_file() || !inner.cache_files.contains(&dst) {
            return err("Unexpected entry in the Secret Folder cache.");
        }
        if rec.plain_sha256.is_some() && hash_file_hex(&dst) == rec.plain_sha256 {
            return Ok(dst);
        }
        make_writable(&dst);
        std::fs::remove_file(&dst).map_err(|e| SecretError::new(e.to_string()))?;
        inner.cache_files.retain(|file| file != &dst);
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
/// Refuses when the folder is already a completed vault. One that was left
/// half done, or that got ordinary files since, is completed instead.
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
        if let Some(vault) = locate_vault(&db, &fingerprint, path)?
            && vault.status == "complete"
            && classify_dir(path) == SecretClass::SecretLocked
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
        if locate_vault(&db, &fingerprint, path)?.is_none() {
            return err("This folder is not a Secret Folder.");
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

        make_writable(&opened);
        std::fs::write(&opened, b"edited").unwrap();
        let reopened = open_entry(&mut inner, &cache_root, Path::new("notes.txt")).unwrap();
        assert_eq!(std::fs::read(reopened).unwrap(), b"hello\n");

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

    fn run_encrypt(key: &Path, vault: &Path, stop_after: u64) -> OperationResult {
        let cancel = Arc::new(AtomicBool::new(false));
        let (token, mut files) = (Arc::clone(&cancel), 0);
        encrypt_folder_with_key(
            key,
            "pw",
            vault,
            move |_, _, _: &Path| {
                files += 1;
                token.store(files >= stop_after, Ordering::Relaxed);
            },
            cancel,
        )
        .unwrap()
    }

    fn run_decrypt(key: &Path, vault: &Path) -> SecretResult<OperationResult> {
        decrypt_folder_with_key(
            key,
            "pw",
            vault,
            |_, _, _: &Path| {},
            Arc::new(AtomicBool::new(false)),
        )
    }

    fn names(inner: &SecretInner, dir: &str) -> Vec<String> {
        let (db, fp) = (inner.database().unwrap(), inner.fingerprint().unwrap());
        let mut names: Vec<String> =
            list_dir(&db, &fp, &inner.root, Path::new(dir), true, &|| false)
                .unwrap()
                .iter()
                .map(|e| e.display_name().to_string())
                .collect();
        names.sort();
        names
    }

    #[test]
    fn a_cancelled_encryption_can_be_finished_and_every_file_opens() {
        let dir = tempfile::tempdir().unwrap();
        let (key, vault, cache) = (
            dir.path().join("key"),
            dir.path().join("vault"),
            dir.path().join("cache"),
        );
        set_up(&key, "pw").unwrap();
        std::fs::create_dir_all(vault.join("docs")).unwrap();
        let files = ["a.txt", "b.txt", "docs/c.txt", "docs/d.txt"].map(PathBuf::from);
        for file in &files {
            std::fs::write(vault.join(file), file.to_str().unwrap()).unwrap();
        }
        assert_eq!(run_encrypt(&key, &vault, 2).processed_files, 2);
        assert_eq!(classify_dir(&vault), SecretClass::SecretPartial);
        assert_eq!(run_encrypt(&key, &vault, u64::MAX).processed_files, 2);
        assert_eq!(classify_dir(&vault), SecretClass::SecretLocked);

        let mut inner = SecretInner::new(unlock_session(&key, "pw").unwrap(), vault.clone());
        assert_eq!(names(&inner, ""), ["a.txt", "b.txt", "docs"]);
        assert_eq!(names(&inner, "docs"), ["c.txt", "d.txt"]);
        for file in &files {
            let opened = open_entry(&mut inner, &cache, file).unwrap();
            assert_eq!(
                std::fs::read(opened).unwrap(),
                file.to_str().unwrap().as_bytes()
            );
        }
        inner.lock_and_clean();

        assert!(run_decrypt(&key, &vault).unwrap().failed_files.is_empty());
        for file in &files {
            assert!(vault.join(file).is_file());
        }
    }

    #[test]
    fn files_added_from_outside_are_encrypted_without_losing_any() {
        let (dir, key, vault) = encrypted_fixture();
        std::fs::write(vault.join("new.txt"), b"new").unwrap();
        // Same name as an encrypted file, other contents.
        std::fs::write(vault.join("notes.txt"), b"other").unwrap();
        assert_eq!(classify_dir(&vault), SecretClass::SecretPartial);
        let result = run_encrypt(&key, &vault, u64::MAX);
        assert_eq!(result.processed_files, 1);
        assert_eq!(result.failed_files.len(), 1, "{:?}", result.failed_files);
        assert_eq!(std::fs::read(vault.join("notes.txt")).unwrap(), b"other");
        let mut inner = SecretInner::new(unlock_session(&key, "pw").unwrap(), vault);
        let cache = dir.path().join("cache");
        for (name, contents) in [("new.txt", "new"), ("notes.txt", "hello\n")] {
            let opened = open_entry(&mut inner, &cache, Path::new(name)).unwrap();
            assert_eq!(std::fs::read_to_string(opened).unwrap(), contents);
        }
        inner.lock_and_clean();
    }

    #[test]
    fn relocation_distinguishes_equal_names_and_sizes_and_rejects_mixed_roots() {
        let (dir, key, vault) = encrypted_fixture();
        let other = dir.path().join("another");
        std::fs::create_dir(&other).unwrap();
        std::fs::write(other.join("notes.txt"), b"world\n").unwrap();
        assert!(run_encrypt(&key, &other, u64::MAX).failed_files.is_empty());
        let moved = dir.path().join("moved");
        std::fs::rename(&other, &moved).unwrap();
        let session = unlock_session(&key, "pw").unwrap();
        let db = session.database().unwrap();
        let fp = session.key_fingerprint().unwrap();
        let original = find_vault(&db, &fp, &other).unwrap().unwrap();
        let name = std::fs::read_dir(&moved)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .file_name();
        let extra = std::fs::read_dir(&vault)
            .unwrap()
            .flatten()
            .find(|e| e.path().is_file() && e.file_name() != name)
            .unwrap();
        let mixed = moved.join(extra.file_name());
        std::fs::copy(extra.path(), &mixed).unwrap();
        assert!(locate_vault(&db, &fp, &moved).is_err());
        assert!(find_vault(&db, &fp, &moved).unwrap().is_none());
        std::fs::remove_file(mixed).unwrap();
        let found = locate_vault(&db, &fp, &moved).unwrap().unwrap();
        assert_eq!(found.id, original.id);
    }

    #[test]
    fn a_renamed_vault_is_followed_and_a_copy_is_refused() {
        let (dir, key, vault) = encrypted_fixture();
        let moved = dir.path().join("moved");
        std::fs::rename(&vault, &moved).unwrap();
        let session = unlock_session(&key, "pw").unwrap();
        let (db, fp) = (
            session.database().unwrap(),
            session.key_fingerprint().unwrap(),
        );
        assert!(locate_vault(&db, &fp, &moved).unwrap().is_some());

        fn copy(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for entry in std::fs::read_dir(from).unwrap().flatten() {
                let target = to.join(entry.file_name());
                if entry.path().is_dir() {
                    copy(&entry.path(), &target);
                } else {
                    std::fs::copy(entry.path(), target).unwrap();
                }
            }
        }
        copy(&moved, &vault);
        assert!(locate_vault(&db, &fp, &vault).is_err());
        drop(db);
        session.lock();

        assert!(run_decrypt(&key, &moved).unwrap().failed_files.is_empty());
        assert_eq!(std::fs::read(moved.join("notes.txt")).unwrap(), b"hello\n");
    }

    #[test]
    fn two_sessions_do_not_share_cache_files() {
        let (dir, key, vault) = encrypted_fixture();
        let cache = dir.path().join("cache");
        let open = || {
            let mut inner = SecretInner::new(unlock_session(&key, "pw").unwrap(), vault.clone());
            let path = open_entry(&mut inner, &cache, Path::new("notes.txt")).unwrap();
            (inner, path)
        };
        let ((mut first, first_path), (mut second, second_path)) = (open(), open());
        first.lock_and_clean();
        assert!(!first_path.exists() && second_path.is_file());
        second.lock_and_clean();
    }

    #[test]
    fn file_operations_do_not_write_into_a_locked_vault() {
        use crate::events::{Destination, FsError, FsOpRequest, OpKind};
        let (dir, _key, vault) = encrypted_fixture();
        let plain = dir.path().join("plain.txt");
        std::fs::write(&plain, b"plain").unwrap();
        let refused = |kind, source: &Path, destination| {
            let request = FsOpRequest {
                sources: vec![source.to_path_buf()],
                destination,
                kind,
                options: Default::default(),
            };
            crate::fsops::validate::validate(&request)
                .is_err_and(|e| matches!(e.into_fs_error(), FsError::SecretFolder { .. }))
        };
        let into = |path: &Path| Destination::IntoDir(path.to_path_buf());
        let stored = std::fs::read_dir(&vault)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .find(|p| p.is_dir())
            .unwrap();
        assert!(refused(OpKind::Copy, &plain, into(&vault)));
        assert!(refused(OpKind::Move, &plain, into(&stored)));
        // The row of a folder in the unlocked view, which is not on disk.
        assert!(refused(OpKind::Move, &plain, into(&vault.join("movies"))));
        assert!(refused(OpKind::Delete, &stored, into(&vault)));
        assert!(refused(OpKind::Move, &stored, into(dir.path())));
        // The folder as a whole stays an ordinary one.
        assert!(!refused(OpKind::Delete, &vault, into(dir.path())));
        assert!(!refused(OpKind::Copy, &stored, into(dir.path())));
    }

    #[test]
    fn version_folders_are_not_a_vault() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["1.0", "2.3"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        assert_eq!(classify_dir(dir.path()), SecretClass::Normal);
        std::fs::write(dir.path().join("ab12.cajonera"), b"not encrypted").unwrap();
        assert_eq!(classify_dir(dir.path()), SecretClass::Normal);
    }

    #[test]
    fn stored_names_never_change() {
        // Names on disk depend on these values.
        assert_eq!(hash_name_stem("docs"), "217e96cd2f311f32");
        assert_eq!(hash_name_stem(""), "30406ea523c53def");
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

    #[test]
    fn default_key_lives_in_cajonera_data_dir_not_ssh() {
        let path = default_key_path().expect("default key path should be discoverable");
        assert!(
            !path.components().any(|c| c.as_os_str() == ".ssh"),
            "key must live in Cajonera's data directory, not ~/.ssh: {}",
            path.display()
        );
        assert!(
            path.ends_with(
                Path::new("cajonera")
                    .join("secret")
                    .join("cajonera_rsa_key")
            )
        );
    }
}
