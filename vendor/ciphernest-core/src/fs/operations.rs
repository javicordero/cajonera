use crate::crypto::hybrid::{
    decrypt_file_streaming, encrypt_bytes_streaming, encrypt_file_streaming,
};
use crate::crypto::keys::{PrivateKey, PublicKey};
use crate::db::metadata::Database;
use crate::error::Result;
use crate::fs::scanner::{filter_decryptable, filter_encryptable, scan_directory};
use crate::session::Session;
use std::collections::HashMap;
use std::os::raw::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

type CProgressCallback =
    extern "C" fn(ctx: *mut c_void, current: u64, total: u64, path: *const c_char);

#[derive(Default)]
pub struct OperationResult {
    pub total_files: usize,
    pub processed_files: usize,
    pub failed_files: Vec<(PathBuf, String)>,
    pub bytes_processed: u64,
}

const NEW_EXT: &str = ".ciphernest";
const OLD_EXT: &str = ".xyris";
const NEW_MAP: &str = ".ciphernest_map";
const OLD_MAP: &str = ".xyris_map";

/// Normalize a user-supplied extension to ".ext" form (leading dot).
/// Hex SHA-256 of a file's contents, streamed (constant memory).
fn hash_file_sha256(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn normalize_ext(ext: &str) -> String {
    let trimmed = ext.trim().trim_start_matches('.');
    format!(".{}", trimmed)
}

/// Deterministic hash stem for a file or directory name, without extension.
/// The algorithm is fixed here because names on disk depend on it: SipHash-1-3
/// with zero keys over the UTF-8 bytes and a closing 0xFF, which is what std's
/// `DefaultHasher` produced for `str` when the format was defined but does not
/// promise to keep. Used both by folder encryption/decryption and by the
/// TUI browser to resolve encrypted folder names.
pub fn hash_name_stem(filename: &str) -> String {
    use std::hash::Hasher;
    let mut hasher = siphasher::sip::SipHasher13::new();
    hasher.write(filename.as_bytes());
    hasher.write_u8(0xff);
    format!("{:x}", hasher.finish())
}

/// Unpredictable temp sibling path using 128 bits of OS entropy.
fn random_temp_sibling(dst: &Path, label: &str) -> PathBuf {
    use rand::RngCore;
    let mut suffix = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut suffix);
    dst.with_file_name(format!(".{}.tmp{}", label, hex::encode(suffix)))
}

fn hash_filename(filename: &str, ext: &str) -> String {
    format!("{}{}", hash_name_stem(filename), ext)
}

/// Hash every component of a relative path (directory names and filename),
/// preserving the directory structure. `ext` includes the leading dot.
fn hash_rel_path(rel_path: &Path, ext: &str) -> PathBuf {
    let mut hashed = PathBuf::new();
    for component in rel_path.components() {
        hashed.push(hash_filename(&component.as_os_str().to_string_lossy(), ext));
    }
    hashed
}

/// Original names of the hashed directories a previous, unfinished run left.
fn known_hashed_dirs(
    database: &Database,
    fingerprint: &str,
    ext: &str,
) -> Result<HashMap<String, String>> {
    Ok(database
        .get_all_dir_names(fingerprint)?
        .into_iter()
        .map(|name| (hash_filename(&name, ext), name))
        .collect())
}

/// `rel_path` with the directories that are already hashed under their
/// original names, so that hashing it again gives the same path.
fn original_rel_path(rel_path: &Path, hashed_dirs: &HashMap<String, String>) -> PathBuf {
    rel_path
        .components()
        .map(|component| {
            let name = component.as_os_str().to_string_lossy();
            match hashed_dirs.get(name.as_ref()) {
                Some(original) => std::ffi::OsString::from(original),
                None => component.as_os_str().to_os_string(),
            }
        })
        .collect()
}

/// Whether `dst` holds the only copy of another file's contents: it is
/// recorded as encrypted and its plaintext is not the one in `src`.
fn holds_other_contents(
    database: &Database,
    fingerprint: &str,
    vault_root: &str,
    stored_name: &str,
    src: &Path,
    dst: &Path,
) -> Result<bool> {
    if std::fs::symlink_metadata(dst).is_err() {
        return Ok(false);
    }
    let Some(record) = database.get_latest_encrypted_file_by_stored_name_for_vault_root(
        fingerprint,
        stored_name,
        vault_root,
    )?
    else {
        return Ok(false); // Ciphertext that never got its record: the plaintext is still here.
    };
    Ok(record.state == "encrypted"
        && (record.plain_sha256.is_none() || record.plain_sha256 != hash_file_sha256(src).ok()))
}

/// True if every component is a normal path component. Restored paths from
/// the DB/legacy maps must never escape the destination directory.
fn is_safe_rel_path(path: &Path) -> bool {
    use std::path::Component;
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Strip the encrypted extension from every component of a hashed relative path.
/// Tries the chosen extension first, then the known defaults.
fn unhash_rel_path(rel_path: &Path, ext: &str) -> PathBuf {
    let mut plain = PathBuf::new();
    for component in rel_path.components() {
        let name = component.as_os_str().to_string_lossy();
        let stripped = name
            .strip_suffix(ext)
            .or_else(|| name.strip_suffix(NEW_EXT))
            .or_else(|| name.strip_suffix(OLD_EXT))
            .unwrap_or(&name);
        plain.push(stripped);
    }
    plain
}

/// Remove the given relative directories under `root`, deepest first.
/// `remove_dir` only succeeds when a directory is empty, so directories
/// that still hold files (e.g. hashed mirrors) are never deleted.
fn remove_dirs_deepest_first(root: &Path, rel_dirs: &[PathBuf]) {
    let mut sorted: Vec<&PathBuf> = rel_dirs.iter().collect();
    sorted.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for rel in sorted {
        std::fs::remove_dir(root.join(rel)).ok();
    }
}

fn read_rename_map(src: &Path) -> HashMap<String, String> {
    for name in [NEW_MAP, OLD_MAP] {
        let map_path = src.join(name);
        if map_path.exists() {
            let json = std::fs::read_to_string(&map_path).unwrap_or_default();
            return serde_json::from_str(&json).unwrap_or_default();
        }
    }
    HashMap::new()
}

fn remove_rename_maps(src: &Path) {
    for name in [NEW_MAP, OLD_MAP] {
        let map_path = src.join(name);
        if map_path.exists() {
            std::fs::remove_file(&map_path).ok();
        }
    }
}

fn encrypt_folder_impl(
    public_key: &PublicKey,
    fingerprint: &str,
    database: &Arc<Database>,
    src: &Path,
    dst: &Path,
    ext: &str,
    cb: Option<CProgressCallback>,
    cb_ctx: *mut c_void,
    cancel: Arc<AtomicBool>,
) -> Result<OperationResult> {
    let ext = normalize_ext(ext);
    // Create destination directory if it doesn't exist
    std::fs::create_dir_all(dst)?;

    let (entries, dirs) = scan_directory(src, false)?;
    let encryptable = filter_encryptable(&entries);
    let mut result = OperationResult {
        total_files: encryptable.len(),
        ..Default::default()
    };

    // Create vault record
    let vault_root = dst.to_string_lossy().to_string();
    let hashed_dirs = known_hashed_dirs(database, fingerprint, &ext)?;
    let vault_id = database.create_vault(fingerprint, &vault_root, "encrypting")?;

    // Create root node for the vault
    let root_node_id = database.create_node(
        vault_id,
        None,
        "dir",
        &dst.file_name().unwrap().to_string_lossy(),
    )?;

    // Mirror every directory (including empty ones) as a hashed directory,
    // so empty folders survive encryption instead of being dropped.
    // Those a previous run already hashed keep their names.
    let is_hashed = |dir: &PathBuf| {
        dir.file_name()
            .is_some_and(|name| hashed_dirs.contains_key(name.to_string_lossy().as_ref()))
    };
    for dir_rel in &dirs {
        let original = original_rel_path(dir_rel, &hashed_dirs);
        std::fs::create_dir_all(dst.join(hash_rel_path(&original, &ext)))?;
        database.get_or_create_node_path(vault_id, Some(root_node_id), &original, "dir")?;
    }
    let plain_dirs: Vec<PathBuf> = dirs.iter().filter(|dir| !is_hashed(dir)).cloned().collect();

    let mut cancelled = false;
    for entry in encryptable {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }

        let src_path = &entry.path;
        let rel_path = &original_rel_path(&entry.relative_path, &hashed_dirs);
        // Hash every component (directories + filename), preserving structure
        let hashed_rel_path = hash_rel_path(rel_path, &ext);
        let dst_path = dst.join(&hashed_rel_path);
        // Never replace the ciphertext of a different file with the same name.
        if holds_other_contents(
            database,
            fingerprint,
            &vault_root,
            &hashed_rel_path.to_string_lossy(),
            src_path,
            &dst_path,
        )? {
            result.failed_files.push((
                src_path.to_path_buf(),
                "an encrypted file with this name already exists".into(),
            ));
            continue;
        }
        if let Some(parent) = dst_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        // Symlinks are preserved as links: the encrypted placeholder's
        // plaintext is the raw target bytes, and symlink_files marks the
        // node so decryption recreates a link instead of a regular file.
        // The link itself is only removed after the DB record commits.
        if entry.is_symlink {
            let target = entry.link_target.clone().unwrap_or_default();
            #[cfg(unix)]
            let target_bytes: Vec<u8> = {
                use std::os::unix::ffi::OsStrExt;
                target.as_os_str().as_bytes().to_vec()
            };
            #[cfg(not(unix))]
            let target_bytes: Vec<u8> = target.to_string_lossy().as_bytes().to_vec();
            let plain_sha256 = {
                use sha2::{Digest, Sha256};
                hex::encode(Sha256::digest(&target_bytes))
            };
            let mut link_progress = |current: u64, total: u64| {
                if let Some(cb) = cb {
                    let c_path =
                        std::ffi::CString::new(src_path.to_string_lossy().as_bytes()).unwrap();
                    cb(cb_ctx, current, total, c_path.as_ptr());
                }
            };
            let enc_result =
                encrypt_bytes_streaming(&target_bytes, &dst_path, public_key, &mut link_progress);
            match enc_result {
                Ok(_) => {
                    let rel_path_str = rel_path.to_string_lossy().to_string();
                    let hashed_rel_str = hashed_rel_path.to_string_lossy().to_string();
                    let record_result = database
                        .get_or_create_node_path(vault_id, Some(root_node_id), rel_path, "file")
                        .and_then(|node_id| {
                            database.record_header(node_id, &dst_path)?;
                            database.record_encrypted_file_v2(
                                node_id,
                                vault_id,
                                &hashed_rel_str,
                                &rel_path_str,
                                target_bytes.len() as u64,
                                "encrypted",
                                fingerprint,
                                Some(&plain_sha256),
                            )?;
                            database.record_symlink_file(
                                node_id,
                                vault_id,
                                &target.to_string_lossy(),
                            )?;
                            Ok(())
                        });
                    match record_result {
                        Ok(()) => {
                            // A link to a directory counts as one on Windows.
                            if std::fs::remove_file(src_path).is_err() && cfg!(windows) {
                                std::fs::remove_dir(src_path).ok();
                            }
                            result.processed_files += 1;
                            result.bytes_processed += target_bytes.len() as u64;
                        }
                        Err(e) => {
                            std::fs::remove_file(&dst_path).ok();
                            result.failed_files.push((
                                src_path.to_path_buf(),
                                format!("database record failed: {}", e),
                            ));
                        }
                    }
                }
                Err(e) => {
                    std::fs::remove_file(&dst_path).ok();
                    result
                        .failed_files
                        .push((src_path.to_path_buf(), e.to_string()));
                }
            }
            continue;
        }

        let mut file_progress = |current: u64, total: u64| {
            if let Some(cb) = cb {
                let c_path = std::ffi::CString::new(src_path.to_string_lossy().as_bytes()).unwrap();
                cb(cb_ctx, current, total, c_path.as_ptr());
            }
        };

        match encrypt_file_streaming(src_path, &dst_path, public_key, &mut file_progress) {
            Ok(_) => {
                // Commit the DB record BEFORE deleting the original. If
                // recording fails, delete the orphan ciphertext and report
                // failure — never delete the only plaintext copy.
                let plain_sha256 = hash_file_sha256(src_path).ok();
                let rel_path_str = rel_path.to_string_lossy().to_string();
                let hashed_rel_str = hashed_rel_path.to_string_lossy().to_string();
                let record_result = database
                    .get_or_create_node_path(vault_id, Some(root_node_id), rel_path, "file")
                    .and_then(|node_id| {
                        database.record_header(node_id, &dst_path)?;
                        database.record_encrypted_file_v2(
                            node_id,
                            vault_id,
                            &hashed_rel_str,
                            &rel_path_str,
                            entry.size,
                            "encrypted",
                            fingerprint,
                            plain_sha256.as_deref(),
                        )
                    });
                match record_result {
                    Ok(()) => {
                        if let Err(e) = std::fs::remove_file(src_path) {
                            eprintln!(
                                "WARNING: Failed to delete original file {:?}: {}",
                                src_path, e
                            );
                        }
                        result.processed_files += 1;
                        result.bytes_processed += entry.size;
                    }
                    Err(e) => {
                        std::fs::remove_file(&dst_path).ok();
                        eprintln!("ERROR recording {:?} in DB: {}", src_path, e);
                        result.failed_files.push((
                            src_path.to_path_buf(),
                            format!("database record failed: {}", e),
                        ));
                    }
                }
            }
            Err(e) => {
                eprintln!("ERROR encrypting {:?}: {}", src_path, e);
                result
                    .failed_files
                    .push((src_path.to_path_buf(), e.to_string()));
            }
        }
    }

    // A cancelled or partially failed encryption must never be reported
    // as complete: the vault stays retryable (status "failed") and the
    // tree is restructured only when every file was processed.
    let success = !cancelled && result.failed_files.is_empty();
    if success {
        // Remove only the original directories (deepest first). Each now has a
        // hashed mirror on disk, so removing the empty original loses nothing;
        // hashed mirror dirs (different names) are never touched by this.
        remove_dirs_deepest_first(src, &plain_dirs);

        // No plaintext rename map file: original-name mappings live only in
        // the SQLCipher database. Remove any stale map left by older versions.
        remove_rename_maps(dst);
    }

    database.update_vault(
        vault_id,
        if success { "complete" } else { "failed" },
        Some(now()),
    )?;

    Ok(result)
}

pub fn encrypt_folder(
    session: &Session,
    src: &Path,
    dst: &Path,
    cb: Option<CProgressCallback>,
    cb_ctx: *mut c_void,
    cancel: Arc<AtomicBool>,
) -> Result<OperationResult> {
    let public_key = session.public_key()?;
    let fingerprint = session
        .key_fingerprint()
        .ok_or(crate::error::XyrisError::NotInitialized)?;
    let database = session
        .database()
        .ok_or(crate::error::XyrisError::NotInitialized)?;
    encrypt_folder_impl(
        &public_key,
        &fingerprint,
        &database,
        src,
        dst,
        NEW_EXT,
        cb,
        cb_ctx,
        cancel,
    )
}

fn decrypt_folder_impl(
    private_key: &PrivateKey,
    fingerprint: &str,
    database: &Arc<Database>,
    src: &Path,
    dst: &Path,
    ext: &str,
    cb: Option<CProgressCallback>,
    cb_ctx: *mut c_void,
    cancel: Arc<AtomicBool>,
) -> Result<OperationResult> {
    let ext = normalize_ext(ext);
    // Create destination directory if it doesn't exist
    std::fs::create_dir_all(dst)?;

    let rename_map = read_rename_map(src);

    let (entries, hashed_dirs) = scan_directory(src, false)?;
    let decryptable = filter_decryptable(&entries);

    let mut result = OperationResult {
        total_files: decryptable.len(),
        ..Default::default()
    };

    // Create vault record for decryption.
    // NOTE: vaults.status CHECK only allows ('encrypting','complete','failed','decrypted'),
    // so start as "encrypting" and update to "decrypted" on completion below.
    let vault_id = database.create_vault(fingerprint, &src.to_string_lossy(), "encrypting")?;
    let root_node_id = database.create_node(
        vault_id,
        None,
        "dir",
        &dst.file_name().unwrap().to_string_lossy(),
    )?;

    // Restore every directory (including empty ones) under its original
    // name. Resolution is extension-agnostic: components are mapped from
    // DB file records (stored <-> original paths zipped) and from DB dir
    // node names matched by hash stem, so decrypting with a different
    // --extension than encrypting cannot leave hashed folders behind.
    let mut dir_name_map: HashMap<String, String> = HashMap::new();
    let mut dir_stem_map: HashMap<String, String> = HashMap::new();
    for (stored_rel, original_rel) in database.get_encrypted_name_map(fingerprint)? {
        for (stored_comp, original_comp) in stored_rel.split('/').zip(original_rel.split('/')) {
            dir_name_map
                .entry(stored_comp.to_string())
                .or_insert_with(|| original_comp.to_string());
            let stem = stored_comp
                .rsplit_once('.')
                .map(|(s, _)| s)
                .unwrap_or(stored_comp);
            dir_stem_map
                .entry(stem.to_string())
                .or_insert_with(|| original_comp.to_string());
        }
    }
    for name in database.get_all_dir_names(fingerprint)? {
        for cand_ext in [&ext, NEW_EXT, OLD_EXT] {
            dir_name_map
                .entry(hash_filename(&name, cand_ext))
                .or_insert_with(|| name.clone());
        }
        dir_stem_map.entry(hash_name_stem(&name)).or_insert(name);
    }
    let resolve_component = |comp: &str| -> String {
        if let Some(orig) = dir_name_map.get(comp) {
            return orig.clone();
        }
        let stem = comp.rsplit_once('.').map(|(s, _)| s).unwrap_or(comp);
        if let Some(orig) = dir_stem_map.get(stem) {
            return orig.clone();
        }
        unhash_rel_path(Path::new(comp), &ext)
            .to_string_lossy()
            .to_string()
    };
    // Hashed dirs that resolved to a different original name get cleaned up
    // after decryption. Dirs added by the user after encryption resolve to
    // themselves and are never removed.
    let mut restored_hashed_dirs: Vec<PathBuf> = Vec::new();
    for hashed_dir in &hashed_dirs {
        let original_dir: PathBuf = hashed_dir
            .components()
            .map(|c| resolve_component(&c.as_os_str().to_string_lossy()))
            .collect();
        std::fs::create_dir_all(dst.join(&original_dir))?;
        database.get_or_create_node_path(vault_id, Some(root_node_id), &original_dir, "dir")?;
        if original_dir != *hashed_dir {
            restored_hashed_dirs.push(hashed_dir.clone());
        }
    }

    // Preload this folder's encrypt-vault records once (latest first):
    // per-file DB lookups over a large encrypted_files table dominated
    // decrypt time at 23k-file scale. The current decrypt vault itself
    // is excluded; its rows are inserted during the loop below.
    let mut vault_roots: Vec<String> =
        vec![src.to_string_lossy().trim_end_matches('/').to_string()];
    if let Ok(canon) = std::fs::canonicalize(src) {
        let c = canon.to_string_lossy().trim_end_matches('/').to_string();
        if !vault_roots.contains(&c) {
            vault_roots.push(c);
        }
    }
    let scoped_records = database
        .get_encrypted_files_for_vault_roots(fingerprint, &vault_roots, vault_id)
        .unwrap_or_default();
    let mut scoped_by_name_map: HashMap<String, crate::db::metadata::EncryptedFileRecordV2> =
        HashMap::new();
    let mut scoped_by_basename_map: HashMap<String, crate::db::metadata::EncryptedFileRecordV2> =
        HashMap::new();
    for rec in scoped_records {
        scoped_by_name_map
            .entry(rec.stored_name.clone())
            .or_insert_with(|| rec.clone());
        if let Some(base) = Path::new(&rec.stored_name).file_name() {
            scoped_by_basename_map
                .entry(base.to_string_lossy().to_string())
                .or_insert(rec);
        }
    }

    let mut cancelled = false;
    for entry in decryptable {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }

        let src_path = &entry.path;
        let rel_path = &entry.relative_path;
        let file_name = rel_path.file_name().unwrap().to_string_lossy().to_string();
        let rel_str = rel_path.to_string_lossy().to_string();

        // Recover the original relative path from the database first
        // (stored_name = full hashed relative path). Lookups are scoped
        // to this folder's encrypt vault first (preloaded maps above):
        // the same hashed relative path exists in every vault, so an
        // unscoped "latest" lookup can return another vault's record
        // (wrong plain_sha256) and block decryption. The unscoped
        // fallbacks cover folders renamed or files moved after
        // encryption. Legacy plaintext map files and
        // extension-stripping are only fallbacks for folders encrypted
        // by older versions.
        let scoped_by_name = scoped_by_name_map.get(&rel_str).cloned();
        let scoped_by_basename = if scoped_by_name.is_none() {
            scoped_by_basename_map.get(&file_name).cloned()
        } else {
            None
        };
        let (original_rel_path, expected_plain_sha256, record_node_id, record_is_scoped) =
            match scoped_by_name.or(scoped_by_basename) {
                Some(rec) => (
                    PathBuf::from(rec.stored_rel_path),
                    rec.plain_sha256.clone(),
                    Some(rec.node_id),
                    true,
                ),
                None => match database
                    .get_latest_encrypted_file_by_stored_name(fingerprint, &rel_str)?
                {
                    Some(rec) => (
                        PathBuf::from(rec.stored_rel_path),
                        rec.plain_sha256.clone(),
                        Some(rec.node_id),
                        false,
                    ),
                    None => match database
                        .get_latest_encrypted_file_by_stored_basename(fingerprint, &file_name)?
                    {
                        // File was moved to a different folder: keep it in its
                        // current (unhashed) parent, restore original basename.
                        Some(rec) => {
                            let expected = rec.plain_sha256.clone();
                            let node_id = rec.node_id;
                            let original_basename = Path::new(&rec.stored_rel_path)
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_else(|| file_name.clone());
                            let current_parent: PathBuf = rel_path
                                .parent()
                                .map(|p| {
                                    p.components()
                                        .map(|c| {
                                            resolve_component(&c.as_os_str().to_string_lossy())
                                        })
                                        .collect()
                                })
                                .unwrap_or_default();
                            (
                                current_parent.join(original_basename),
                                expected,
                                Some(node_id),
                                false,
                            )
                        }
                        None => (
                            rename_map
                                .get(&rel_str)
                                .or_else(|| rename_map.get(&file_name))
                                .map(PathBuf::from)
                                .unwrap_or_else(|| unhash_rel_path(rel_path, &ext)),
                            None,
                            None,
                            false,
                        ),
                    },
                },
            };

        if !is_safe_rel_path(&original_rel_path) {
            eprintln!(
                "ERROR: unsafe restored path {:?} for {:?}",
                original_rel_path, src_path
            );
            result.failed_files.push((
                src_path.to_path_buf(),
                format!("unsafe restored path: {}", original_rel_path.display()),
            ));
            continue;
        }

        let dst_path = dst.join(&original_rel_path);
        if let Some(parent) = dst_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        // Atomic decrypt: write to an unpredictable temp sibling, verify, then rename.
        // Failures never leave partial plaintext at the destination and
        // never clobber an existing destination file.
        let tmp_path = random_temp_sibling(&dst_path, &file_name);

        let mut file_progress = |current: u64, total: u64| {
            if let Some(cb) = cb {
                let c_path = std::ffi::CString::new(src_path.to_string_lossy().as_bytes()).unwrap();
                cb(cb_ctx, current, total, c_path.as_ptr());
            }
        };

        match decrypt_file_streaming(src_path, &tmp_path, private_key, &mut file_progress) {
            Ok(_) => {
                let computed_hash = hash_file_sha256(&tmp_path).ok();
                let hash_ok = match (&expected_plain_sha256, &computed_hash) {
                    (Some(expected), Some(computed)) => expected == computed,
                    (Some(_), None) => false, // fail closed if expected hash cannot be verified
                    (None, _) => true, // legacy record without hash: GCM tags already verified
                };
                if !hash_ok {
                    std::fs::remove_file(&tmp_path).ok();
                    result.failed_files.push((
                        src_path.to_path_buf(),
                        "plaintext SHA-256 mismatch (truncated or corrupt)".into(),
                    ));
                    continue;
                }
                // Never clobber an existing destination (incl. broken
                // symlinks): rename would silently replace it on Unix.
                if std::fs::symlink_metadata(&dst_path).is_ok() {
                    std::fs::remove_file(&tmp_path).ok();
                    result
                        .failed_files
                        .push((src_path.to_path_buf(), "destination already exists".into()));
                    continue;
                }
                // Preserved symlink: the verified plaintext is the raw
                // link target; recreate the link instead of a file.
                let is_symlink = record_node_id
                    .and_then(|nid| database.get_symlink_target(nid).ok().flatten())
                    .is_some();
                if is_symlink {
                    let target_bytes = match std::fs::read(&tmp_path) {
                        Ok(b) => b,
                        Err(e) => {
                            std::fs::remove_file(&tmp_path).ok();
                            result.failed_files.push((
                                src_path.to_path_buf(),
                                format!("reading decrypted link target failed: {}", e),
                            ));
                            continue;
                        }
                    };
                    std::fs::remove_file(&tmp_path).ok();
                    #[cfg(unix)]
                    let link_result = {
                        use std::os::unix::ffi::OsStrExt;
                        std::os::unix::fs::symlink(
                            std::ffi::OsStr::from_bytes(&target_bytes),
                            &dst_path,
                        )
                    };
                    // Windows needs developer mode or a privilege for this. Without it
                    // the ciphertext stays and the file is reported as failed.
                    #[cfg(windows)]
                    let link_result = {
                        let target = String::from_utf8_lossy(&target_bytes).into_owned();
                        let resolved = dst_path.parent().unwrap_or(dst).join(&target);
                        if resolved.is_dir() {
                            std::os::windows::fs::symlink_dir(&target, &dst_path)
                        } else {
                            std::os::windows::fs::symlink_file(&target, &dst_path)
                        }
                    };
                    if let Err(e) = link_result {
                        result.failed_files.push((
                            src_path.to_path_buf(),
                            format!("creating symlink failed: {}", e),
                        ));
                        continue;
                    }
                } else if let Err(e) = std::fs::rename(&tmp_path, &dst_path) {
                    std::fs::remove_file(&tmp_path).ok();
                    result.failed_files.push((
                        src_path.to_path_buf(),
                        format!("rename into place failed: {}", e),
                    ));
                    continue;
                }
                let _ = fsync_parent_dir(&dst_path);

                // Record in database - update state to decrypted BEFORE
                // deleting the encrypted source (mirrors encrypt ordering:
                // durable metadata precedes source deletion).
                let node_id = database.get_or_create_node_path(
                    vault_id,
                    Some(root_node_id),
                    &original_rel_path,
                    "file",
                )?;
                let rel_path_str = rel_path.to_string_lossy().to_string();
                database.record_encrypted_file_v2(
                    node_id,
                    vault_id,
                    &rel_path_str,
                    &rel_path_str,
                    entry.size,
                    "decrypted",
                    fingerprint,
                    computed_hash.as_deref(),
                )?;
                if is_symlink {
                    if let Some(nid) = record_node_id {
                        if let Ok(Some(target)) = database.get_symlink_target(nid) {
                            if let Err(e) = database.record_symlink_file(node_id, vault_id, &target)
                            {
                                eprintln!(
                                    "WARNING: failed to record symlink for {:?}: {}",
                                    dst_path, e
                                );
                            }
                        }
                    }
                }
                // Retire the encrypt-time row so it no longer matches
                // state='encrypted' lookups (which previously let a newer
                // same-stored-name vault shadow this file forever). Only
                // for scoped hits: a global-fallback hit (e.g. decrypting
                // a copy of the folder) belongs to another vault whose
                // rows must stay usable for the original folder.
                if record_is_scoped {
                    if let Some(old_node_id) = record_node_id {
                        if let Err(e) =
                            database.update_encrypted_file_state(old_node_id, "decrypted")
                        {
                            eprintln!(
                                "WARNING: failed to mark encrypt record decrypted for {:?}: {}",
                                src_path, e
                            );
                        }
                    }
                }
                if let Err(e) = std::fs::remove_file(src_path) {
                    eprintln!(
                        "WARNING: Failed to delete encrypted file {:?}: {}",
                        src_path, e
                    );
                }

                result.processed_files += 1;
                result.bytes_processed += entry.size;
            }
            Err(e) => {
                std::fs::remove_file(&tmp_path).ok();
                result
                    .failed_files
                    .push((src_path.to_path_buf(), e.to_string()));
            }
        }
    }

    let success = !cancelled && result.failed_files.is_empty();
    if success {
        remove_rename_maps(src);
        // Clean up only the hashed directories that were restored above
        // (deepest first); each has been restored under its original name, so
        // removing the now-empty hashed dir loses nothing. Directories added
        // after encryption resolve to themselves and are never touched.
        // Skipped when any file failed: the vault must stay intact and
        // retryable rather than restructured around the failures.
        remove_dirs_deepest_first(src, &restored_hashed_dirs);
    }

    // A cancelled or partially failed decryption is not a completed
    // decryption: mark the vault failed so it stays retryable.
    database.update_vault(
        vault_id,
        if success { "decrypted" } else { "failed" },
        Some(now()),
    )?;

    Ok(result)
}

pub fn decrypt_folder(
    session: &Session,
    src: &Path,
    dst: &Path,
    cb: Option<CProgressCallback>,
    cb_ctx: *mut c_void,
    cancel: Arc<AtomicBool>,
) -> Result<OperationResult> {
    let private_key = session.private_key()?;
    let fingerprint = session
        .key_fingerprint()
        .ok_or(crate::error::XyrisError::NotInitialized)?;
    let database = session
        .database()
        .ok_or(crate::error::XyrisError::NotInitialized)?;
    decrypt_folder_impl(
        &private_key,
        &fingerprint,
        &database,
        src,
        dst,
        NEW_EXT,
        cb,
        cb_ctx,
        cancel,
    )
}

/// Record a single-file encrypt/decrypt in the session DB (if unlocked with
/// a database). Best-effort: failures are logged, never fail the operation.
fn record_single_operation(
    fingerprint: &str,
    database: &Database,
    vault_root: &Path,
    stored_name: &str,
    original_name: &str,
    size: u64,
    state: &str,
    plain_sha256: Option<&str>,
) {
    let result = (|| -> Result<()> {
        let vault_id =
            database.create_vault(fingerprint, &vault_root.to_string_lossy(), "encrypting")?;
        let root_name = vault_root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let root_node_id = database.create_node(vault_id, None, "dir", &root_name)?;
        let node_id = database.get_or_create_node_path(
            vault_id,
            Some(root_node_id),
            Path::new(original_name),
            "file",
        )?;
        database.record_encrypted_file_v2(
            node_id,
            vault_id,
            stored_name,
            original_name,
            size,
            state,
            fingerprint,
            plain_sha256,
        )?;
        let final_status = if state == "encrypted" {
            "complete"
        } else {
            "decrypted"
        };
        database.update_vault(vault_id, final_status, Some(now()))?;
        Ok(())
    })();
    if let Err(e) = result {
        eprintln!(
            "WARNING: failed to record single-file operation in DB: {}",
            e
        );
    }
}

pub fn encrypt_single(
    session: &Session,
    src: &Path,
    dst: &Path,
    cb: Option<CProgressCallback>,
    cb_ctx: *mut c_void,
) -> Result<()> {
    let public_key = session.public_key()?;
    let size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    // Create parent directory if it doesn't exist
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let mut file_progress = |current: u64, total: u64| {
        if let Some(cb) = cb {
            let c_path = std::ffi::CString::new(src.to_string_lossy().as_bytes()).unwrap();
            cb(cb_ctx, current, total, c_path.as_ptr());
        }
    };
    let plain_sha256 = hash_file_sha256(src).ok();
    let result = encrypt_file_streaming(src, dst, &public_key, &mut file_progress);
    if result.is_ok() {
        if let (Some(fingerprint), Some(database)) = (session.key_fingerprint(), session.database())
        {
            let stored_name = dst
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let original_name = src
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let vault_root = dst.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            record_single_operation(
                &fingerprint,
                &database,
                &vault_root,
                &stored_name,
                &original_name,
                size,
                "encrypted",
                plain_sha256.as_deref(),
            );
        }
    }
    result
}

/// Rust-friendly single-file encryption with closure progress; records in DB.
pub fn encrypt_single_rust<F>(
    public_key: &PublicKey,
    fingerprint: &str,
    database: &Database,
    src: &Path,
    dst: &Path,
    mut progress: F,
) -> Result<()>
where
    F: FnMut(u64, u64, &Path),
{
    let size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let plain_sha256 = hash_file_sha256(src).ok();
    let src_owned = src.to_path_buf();
    let result = encrypt_file_streaming(src, dst, public_key, &mut |current: u64, total: u64| {
        progress(current, total, &src_owned);
    });
    if result.is_ok() {
        let stored_name = dst
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let original_name = src
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let vault_root = dst.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        record_single_operation(
            fingerprint,
            database,
            &vault_root,
            &stored_name,
            &original_name,
            size,
            "encrypted",
            plain_sha256.as_deref(),
        );
    }
    result
}

/// Decrypt to a temp sibling, verify plaintext SHA-256 (if an expected hash
/// is known), then atomically rename into place. On any failure the temp
/// file is removed and an existing destination is never clobbered.
/// Returns the computed plaintext SHA-256 (if readable).
fn decrypt_atomic<F>(
    src: &Path,
    dst: &Path,
    private_key: &PrivateKey,
    expected_plain_sha256: Option<&str>,
    progress: &mut F,
) -> Result<Option<String>>
where
    F: FnMut(u64, u64),
{
    let file_name = dst
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let tmp_path = random_temp_sibling(dst, &file_name);
    if let Err(e) = decrypt_file_streaming(src, &tmp_path, private_key, progress) {
        std::fs::remove_file(&tmp_path).ok();
        return Err(e);
    }
    let computed = hash_file_sha256(&tmp_path).ok();
    match (expected_plain_sha256, &computed) {
        (Some(expected), Some(actual)) if expected != actual => {
            std::fs::remove_file(&tmp_path).ok();
            return Err(crate::error::XyrisError::Crypto(
                "plaintext SHA-256 mismatch (truncated or corrupt)".into(),
            ));
        }
        (Some(_), None) => {
            std::fs::remove_file(&tmp_path).ok();
            return Err(crate::error::XyrisError::Crypto(
                "could not verify decrypted plaintext SHA-256".into(),
            ));
        }
        _ => {}
    }
    if std::fs::symlink_metadata(dst).is_ok() {
        std::fs::remove_file(&tmp_path).ok();
        return Err(crate::error::XyrisError::Crypto(
            "destination already exists".into(),
        ));
    }
    if let Err(e) = std::fs::rename(&tmp_path, dst) {
        std::fs::remove_file(&tmp_path).ok();
        return Err(e.into());
    }
    let _ = fsync_parent_dir(dst);
    Ok(computed)
}

#[cfg(not(unix))]
fn fsync_parent_dir(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn fsync_parent_dir(path: &Path) -> std::io::Result<()> {
    let parent: &Path = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::File::open(parent)?.sync_all()
}

pub fn decrypt_single(
    session: &Session,
    src: &Path,
    dst: &Path,
    cb: Option<CProgressCallback>,
    cb_ctx: *mut c_void,
) -> Result<()> {
    let private_key = session.private_key()?;
    let size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    // Create parent directory if it doesn't exist
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file_progress = |current: u64, total: u64| {
        if let Some(cb) = cb {
            let c_path = std::ffi::CString::new(src.to_string_lossy().as_bytes()).unwrap();
            cb(cb_ctx, current, total, c_path.as_ptr());
        }
    };
    let (fingerprint, database) = (session.key_fingerprint(), session.database());
    let expected_hash = match (&fingerprint, &database) {
        (Some(fp), Some(db)) => {
            let stored = src
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            db.get_latest_encrypted_file_by_stored_basename(fp, &stored)
                .ok()
                .flatten()
                .and_then(|rec| rec.plain_sha256)
        }
        _ => None,
    };
    let result = decrypt_atomic(
        src,
        dst,
        &private_key,
        expected_hash.as_deref(),
        &mut file_progress,
    );
    if let Ok(computed_hash) = &result {
        if let (Some(fp), Some(db)) = (&fingerprint, &database) {
            let stored_name = src
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let original_name = dst
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            let vault_root = src.parent().map(|p| p.to_path_buf()).unwrap_or_default();
            record_single_operation(
                fp,
                db,
                &vault_root,
                &stored_name,
                &original_name,
                size,
                "decrypted",
                computed_hash.as_deref(),
            );
        }
    }
    result.map(|_| ())
}

/// Rust-friendly single-file decryption with closure progress; records in DB.
pub fn decrypt_single_rust<F>(
    private_key: &PrivateKey,
    fingerprint: &str,
    database: &Database,
    src: &Path,
    dst: &Path,
    mut progress: F,
) -> Result<()>
where
    F: FnMut(u64, u64, &Path),
{
    let size = std::fs::metadata(src).map(|m| m.len()).unwrap_or(0);
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let stored_basename = src
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let expected_hash = database
        .get_latest_encrypted_file_by_stored_basename(fingerprint, &stored_basename)
        .ok()
        .flatten()
        .and_then(|rec| rec.plain_sha256);
    let src_owned = src.to_path_buf();
    let result = decrypt_atomic(
        src,
        dst,
        private_key,
        expected_hash.as_deref(),
        &mut |current: u64, total: u64| {
            progress(current, total, &src_owned);
        },
    );
    if let Ok(computed_hash) = &result {
        let stored_name = stored_basename.clone();
        let original_name = dst
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let vault_root = src.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        record_single_operation(
            fingerprint,
            database,
            &vault_root,
            &stored_name,
            &original_name,
            size,
            "decrypted",
            computed_hash.as_deref(),
        );
    }
    result.map(|_| ())
}

struct ProgressCallback {
    f: Box<dyn FnMut(u64, u64, &Path) + Send + 'static>,
}

extern "C" fn c_progress_wrapper(ctx: *mut c_void, current: u64, total: u64, path: *const c_char) {
    let path = unsafe { std::ffi::CStr::from_ptr(path).to_str().unwrap_or("") };
    let data = unsafe { &mut *(ctx as *mut ProgressCallback) };
    (data.f)(current, total, Path::new(path));
}

/// Rust-friendly folder encryption with closure-based progress callback.
/// Records vault/node/encrypted-file metadata in the session database
/// (must be the SQLCipher DB opened by `Session::unlock`, whose
/// `key_metadata` row satisfies the vault foreign key).
pub fn encrypt_folder_rust<F>(
    public_key: &PublicKey,
    fingerprint: &str,
    database: &Arc<Database>,
    src: &Path,
    dst: &Path,
    ext: &str,
    progress: F,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<OperationResult>
where
    F: FnMut(u64, u64, &Path) + Send + 'static,
{
    let cancel = cancel.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
    let progress_box = Box::new(ProgressCallback {
        f: Box::new(progress),
    });
    let progress_ptr = Box::into_raw(progress_box) as *mut c_void;

    let c_progress: Option<CProgressCallback> = Some(c_progress_wrapper);

    let result = encrypt_folder_impl(
        public_key,
        fingerprint,
        database,
        src,
        dst,
        ext,
        c_progress,
        progress_ptr,
        cancel,
    );

    let _ = unsafe { Box::from_raw(progress_ptr as *mut ProgressCallback) };
    result
}

/// Rust-friendly folder decryption with closure-based progress callback.
/// Records metadata in the session database (see `encrypt_folder_rust`).
pub fn decrypt_folder_rust<F>(
    private_key: &PrivateKey,
    fingerprint: &str,
    database: &Arc<Database>,
    src: &Path,
    dst: &Path,
    ext: &str,
    progress: F,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<OperationResult>
where
    F: FnMut(u64, u64, &Path) + Send + 'static,
{
    let cancel = cancel.unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
    let progress_box = Box::new(ProgressCallback {
        f: Box::new(progress),
    });
    let progress_ptr = Box::into_raw(progress_box) as *mut c_void;

    let c_progress: Option<CProgressCallback> = Some(c_progress_wrapper);

    let result = decrypt_folder_impl(
        private_key,
        fingerprint,
        database,
        src,
        dst,
        ext,
        c_progress,
        progress_ptr,
        cancel,
    );

    let _ = unsafe { Box::from_raw(progress_ptr as *mut ProgressCallback) };
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_rel_path_rejects_traversal() {
        assert!(is_safe_rel_path(Path::new("file.txt")));
        assert!(is_safe_rel_path(Path::new("sub/dir/file.txt")));
        assert!(!is_safe_rel_path(Path::new("../evil.txt")));
        assert!(!is_safe_rel_path(Path::new("sub/../../evil.txt")));
        assert!(!is_safe_rel_path(Path::new("/etc/passwd")));
        assert!(!is_safe_rel_path(Path::new("")));
    }

    #[test]
    fn decrypt_atomic_never_clobbers_existing_destination() {
        let dir = tempfile::tempdir().unwrap();
        let (priv_key, pub_key) = crate::crypto::keys::generate_rsa_keypair(2048).unwrap();
        let plain = dir.path().join("plain.txt");
        let enc = dir.path().join("plain.txt.ciphernest");
        std::fs::write(&plain, b"payload").unwrap();
        crate::crypto::hybrid::encrypt_file_streaming(&plain, &enc, &pub_key, &mut |_, _| {})
            .unwrap();
        let dst = dir.path().join("out.txt");
        std::fs::write(&dst, b"keep me").unwrap();
        let mut progress = |_, _: u64| {};
        let r = decrypt_atomic(&enc, &dst, &priv_key, None, &mut progress);
        assert!(r.is_err());
        assert_eq!(std::fs::read(&dst).unwrap(), b"keep me");
        // No temp leftovers beside the destination.
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp leftovers: {leftovers:?}");
    }

    fn unlocked_session(dir: &Path) -> Session {
        let (priv_key, _pub) = crate::crypto::keys::generate_rsa_keypair(2048).unwrap();
        let key_path = dir.join("key.pem");
        crate::crypto::keys::save_private_key_pem(&priv_key, &key_path, Some("test-passphrase"))
            .unwrap();
        let session = Session::new();
        session.unlock(&key_path, Some("test-passphrase")).unwrap();
        session
    }

    fn folder_crypt(session: &Session, src: &Path, encrypt: bool) -> OperationResult {
        let db = session.database().unwrap();
        let fp = session.key_fingerprint().unwrap();
        if encrypt {
            encrypt_folder_rust(
                &session.public_key().unwrap(),
                &fp,
                &db,
                src,
                src,
                "ciphernest",
                |_, _, _| {},
                None,
            )
            .unwrap()
        } else {
            decrypt_folder_rust(
                &session.private_key().unwrap(),
                &fp,
                &db,
                src,
                src,
                "ciphernest",
                |_, _, _| {},
                None,
            )
            .unwrap()
        }
    }

    #[test]
    fn same_stored_name_in_two_vaults_both_decrypt() {
        // Regression: vault-root `Dockerfile` hashes to the same stored
        // name in every vault. Decrypting the older vault used to verify
        // against the newer vault's plain_sha256 and fail forever.
        let dir = tempfile::tempdir().unwrap();
        let session = unlocked_session(dir.path());
        let a = dir.path().join("folderA");
        let b = dir.path().join("folderB");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(a.join("Dockerfile"), b"FROM alpha\n").unwrap();
        std::fs::write(b.join("Dockerfile"), b"FROM beta-longer\n").unwrap();

        assert_eq!(folder_crypt(&session, &a, true).failed_files.len(), 0);
        assert_eq!(folder_crypt(&session, &b, true).failed_files.len(), 0);
        // Decrypt the OLDER vault first — the order that used to fail.
        let ra = folder_crypt(&session, &a, false);
        assert_eq!(ra.failed_files.len(), 0, "{:?}", ra.failed_files);
        assert_eq!(
            std::fs::read(a.join("Dockerfile")).unwrap(),
            b"FROM alpha\n"
        );
        let rb = folder_crypt(&session, &b, false);
        assert_eq!(rb.failed_files.len(), 0, "{:?}", rb.failed_files);
        assert_eq!(
            std::fs::read(b.join("Dockerfile")).unwrap(),
            b"FROM beta-longer\n"
        );
    }

    #[test]
    fn decrypting_a_copy_does_not_poison_the_original_vault() {
        // Regression: decrypting a COPY of an encrypted folder goes
        // through the global fallback lookup. It must not retire the
        // original vault's encrypt rows, or the in-place decrypt of the
        // original can no longer find them (state='encrypted' misses)
        // and falls through to wrong records / sha mismatches.
        fn copy_tree(src: &Path, dst: &Path) {
            std::fs::create_dir_all(dst).unwrap();
            for entry in std::fs::read_dir(src).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                let target = dst.join(entry.file_name());
                if path.is_dir() {
                    copy_tree(&path, &target);
                } else {
                    std::fs::copy(&path, &target).unwrap();
                }
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let session = unlocked_session(dir.path());
        let a = dir.path().join("folderA");
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::write(a.join("Dockerfile"), b"FROM alpha\n").unwrap();
        std::fs::write(a.join("sub/data.txt"), b"data\n").unwrap();
        assert_eq!(folder_crypt(&session, &a, true).failed_files.len(), 0);

        let copy = dir.path().join("folderA-copy");
        copy_tree(&a, &copy);
        let rc = folder_crypt(&session, &copy, false);
        assert_eq!(
            rc.failed_files.len(),
            0,
            "copy decrypt: {:?}",
            rc.failed_files
        );
        assert_eq!(
            std::fs::read(copy.join("Dockerfile")).unwrap(),
            b"FROM alpha\n"
        );

        let ra = folder_crypt(&session, &a, false);
        assert_eq!(
            ra.failed_files.len(),
            0,
            "original decrypt after copy: {:?}",
            ra.failed_files
        );
        assert_eq!(
            std::fs::read(a.join("Dockerfile")).unwrap(),
            b"FROM alpha\n"
        );
        assert_eq!(std::fs::read(a.join("sub/data.txt")).unwrap(), b"data\n");
    }

    #[cfg(unix)]
    #[test]
    fn hidden_files_and_symlinks_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let session = unlocked_session(dir.path());
        let root = dir.path().join("vault");
        std::fs::create_dir_all(root.join(".hidden_dir")).unwrap();
        std::fs::create_dir_all(root.join("empty_dir")).unwrap();
        std::fs::write(root.join(".dotfile"), b"dot\n").unwrap();
        std::fs::write(root.join(".hidden_dir/inner.txt"), b"inner\n").unwrap();
        std::fs::write(root.join("regular.txt"), b"regular\n").unwrap();
        std::os::unix::fs::symlink("regular.txt", root.join("good_link")).unwrap();
        std::os::unix::fs::symlink("/nonexistent-xyz", root.join("broken_link")).unwrap();

        let enc = folder_crypt(&session, &root, true);
        assert_eq!(enc.failed_files.len(), 0, "{:?}", enc.failed_files);
        assert_eq!(enc.processed_files, 5);
        // Nothing plaintext (regular files or symlinks) may remain.
        fn assert_all_encrypted(dir: &Path) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                let ft = entry.file_type().unwrap();
                assert!(!ft.is_symlink(), "symlink left behind: {:?}", path);
                if ft.is_dir() {
                    assert_all_encrypted(&path);
                } else {
                    assert!(
                        path.to_string_lossy().ends_with(".ciphernest"),
                        "plaintext left behind: {:?}",
                        path
                    );
                }
            }
        }
        assert_all_encrypted(&root);

        let dec = folder_crypt(&session, &root, false);
        assert_eq!(dec.failed_files.len(), 0, "{:?}", dec.failed_files);
        assert_eq!(dec.processed_files, 5);
        assert_eq!(std::fs::read(root.join(".dotfile")).unwrap(), b"dot\n");
        assert_eq!(
            std::fs::read(root.join(".hidden_dir/inner.txt")).unwrap(),
            b"inner\n"
        );
        assert_eq!(
            std::fs::read(root.join("regular.txt")).unwrap(),
            b"regular\n"
        );
        assert!(root.join("empty_dir").is_dir());
        assert_eq!(
            std::fs::read_link(root.join("good_link")).unwrap(),
            Path::new("regular.txt")
        );
        assert_eq!(
            std::fs::read_link(root.join("broken_link")).unwrap(),
            Path::new("/nonexistent-xyz")
        );
    }

    fn latest_vault_status(session: &Session, root: &Path) -> Option<String> {
        let db = session.database()?;
        let fp = session.key_fingerprint()?;
        db.get_recent_vaults(&fp, 20)
            .ok()?
            .into_iter()
            .find(|v| v.root_path == root.to_string_lossy())
            .map(|v| v.status)
    }

    #[test]
    fn cancelled_encrypt_marks_vault_failed_and_preserves_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let session = unlocked_session(dir.path());
        let root = dir.path().join("vault");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("data.txt"), b"data\n").unwrap();

        let db = session.database().unwrap();
        let fp = session.key_fingerprint().unwrap();
        let cancel = Arc::new(AtomicBool::new(true));
        let result = encrypt_folder_rust(
            &session.public_key().unwrap(),
            &fp,
            &db,
            &root,
            &root,
            "ciphernest",
            |_, _, _| {},
            Some(cancel),
        )
        .unwrap();

        assert_eq!(result.processed_files, 0);
        // The plaintext original must survive a cancelled encryption.
        assert_eq!(std::fs::read(root.join("data.txt")).unwrap(), b"data\n");
        // A cancelled encryption is not a completed vault.
        assert_eq!(
            latest_vault_status(&session, &root).as_deref(),
            Some("failed")
        );
    }

    #[test]
    fn cancelled_decrypt_marks_vault_failed_and_preserves_ciphertext() {
        let dir = tempfile::tempdir().unwrap();
        let session = unlocked_session(dir.path());
        let root = dir.path().join("vault");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("data.txt"), b"data\n").unwrap();
        assert_eq!(folder_crypt(&session, &root, true).failed_files.len(), 0);

        let db = session.database().unwrap();
        let fp = session.key_fingerprint().unwrap();
        let cancel = Arc::new(AtomicBool::new(true));
        let result = decrypt_folder_rust(
            &session.private_key().unwrap(),
            &fp,
            &db,
            &root,
            &root,
            "ciphernest",
            |_, _, _| {},
            Some(cancel),
        )
        .unwrap();

        assert_eq!(result.processed_files, 0);
        // The encrypted vault is untouched by a cancelled decryption.
        assert_eq!(
            latest_vault_status(&session, &root).as_deref(),
            Some("failed")
        );
        // A retry without cancellation still restores the plaintext.
        let retry = folder_crypt(&session, &root, false);
        assert_eq!(retry.failed_files.len(), 0, "{:?}", retry.failed_files);
        assert_eq!(std::fs::read(root.join("data.txt")).unwrap(), b"data\n");
    }

    #[test]
    fn partial_decrypt_marks_vault_failed() {
        let dir = tempfile::tempdir().unwrap();
        let session = unlocked_session(dir.path());
        let root = dir.path().join("vault");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("good.txt"), b"good\n").unwrap();
        std::fs::write(root.join("bad.txt"), b"bad-data\n").unwrap();
        assert_eq!(folder_crypt(&session, &root, true).failed_files.len(), 0);

        // Corrupt one ciphertext: its GCM tag must fail on decrypt.
        fn corrupt_first_ciphertext(dir: &Path) -> bool {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if corrupt_first_ciphertext(&path) {
                        return true;
                    }
                } else if path.to_string_lossy().ends_with(".ciphernest") {
                    let mut data = std::fs::read(&path).unwrap();
                    let last = data.len() - 1;
                    data[last] ^= 0xFF;
                    std::fs::write(&path, &data).unwrap();
                    return true;
                }
            }
            false
        }
        assert!(corrupt_first_ciphertext(&root));

        let result = folder_crypt(&session, &root, false);
        assert_eq!(result.failed_files.len(), 1, "{:?}", result.failed_files);
        assert_eq!(result.processed_files, 1);
        assert_eq!(
            latest_vault_status(&session, &root).as_deref(),
            Some("failed")
        );
    }

    #[test]
    fn normalize_ext_adds_dot() {
        assert_eq!(normalize_ext("vault"), ".vault");
        assert_eq!(normalize_ext(".vault"), ".vault");
        assert_eq!(normalize_ext("..vault"), ".vault");
    }
}
