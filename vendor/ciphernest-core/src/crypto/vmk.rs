//! Virtual Master Key (VMK) envelope — P2 foundation module.
//!
//! A VMK is a random 256-bit master key, independent of any RSA key. It is
//! protected by *wrapping* it with RSA-OAEP-SHA256 (the same operation the
//! file layer uses for per-file DEKs) inside a strict, versioned binary
//! envelope. Envelope metadata (version, algorithm, key identifier, salt) is
//! bound by reconstructing it into the OAEP label:
//! `ciphernest/vmk/v1/<key-id-hex>/<salt-hex>`.
//!
//! Cryptographic boundary: RSA-OAEP is an IND-CCA2 key-encapsulation-style
//! padding scheme; its label is verified during decoding, so metadata
//! tampering makes unwrap fail. This is **metadata binding through OAEP
//! label verification**, not general-purpose AEAD over the file, and there is
//! no separate envelope HMAC by design (see `KEY_ARCHITECTURE.md` §E).
//!
//! The VMK → SQLCipher DB-key derivation primitive ([`derive_vmk_db_key`])
//! is implemented, but this module is *not* wired into database opening,
//! sessions, or migrations: existing databases still use the legacy v1
//! derivation, and no production code path calls the v2 derivation yet.
//!
//! The key identifier in the envelope is the public-key fingerprint from
//! [`PublicKey::fingerprint`] (SHA-256 of the public SPKI DER, truncated).
//! It is a **separate public-key identifier** and is deliberately *not* the
//! existing database fingerprint (`db::metadata::compute_fingerprint`, which
//! hashes the *private* key PKCS#8 DER) — do not conflate the two.
//!
//! Atomic installation: with `replace=false` the verified temp file is
//! installed with `hard_link()` so installation fails atomically if the
//! destination already exists (or hard links are unsupported) and never
//! overwrites it. With `replace=true` a verified `rename()` is the only
//! overwrite step. A parent-directory fsync failure is propagated as
//! [`VmkError::ParentFsyncFailed`]; in that case the envelope may already
//! be installed and callers must not assume the previous envelope remains.

use crate::crypto::keys::{PrivateKey, PublicKey};
use rand::RngCore;
use std::io::Write;
use std::path::{Path, PathBuf};
use thiserror::Error;
use zeroize::Zeroizing;

pub const VMK_MAGIC: &[u8; 6] = b"CNVMK1";
pub const VMK_VERSION: u8 = 1;
/// Algorithm identifier: RSA-OAEP-SHA256 wrap + HKDF-SHA256 DB derivation.
pub const VMK_ALG_RSA_OAEP_SHA256: u8 = 1;

pub const VMK_LEN: usize = 32;
pub const DB_SALT_LEN: usize = 32;
pub const KEY_ID_LEN: usize = 16;
/// 6 magic + 1 version + 1 alg + 16 key-id + 32 salt + 2 wrapped length.
pub const ENVELOPE_HEADER_LEN: usize = 6 + 1 + 1 + KEY_ID_LEN + DB_SALT_LEN + 2;
/// Sanity bound for parsed envelopes before any key-sized allocation:
/// RSA-8192 wrapped keys are 1024 bytes.
pub const MAX_WRAPPED_LEN: usize = 1024;
pub const MAX_ENVELOPE_LEN: usize = ENVELOPE_HEADER_LEN + MAX_WRAPPED_LEN;

#[derive(Debug, Error)]
pub enum VmkError {
    #[error("invalid VMK envelope magic")]
    InvalidMagic,
    #[error("unsupported VMK envelope version: {0}")]
    UnsupportedVersion(u8),
    #[error("unsupported VMK envelope algorithm: {0}")]
    UnsupportedAlgorithm(u8),
    #[error("invalid VMK envelope length")]
    InvalidEnvelopeLength,
    #[error("invalid VMK envelope key identifier")]
    InvalidKeyIdentifier,
    #[error("VMK unwrap failed (wrong key or tampered envelope)")]
    UnwrapFailed,
    #[error("VMK wrap failed")]
    WrapFailed,
    #[error("invalid VMK length: expected {VMK_LEN} bytes")]
    InvalidVmkLength,
    #[error("envelope already exists: {0}")]
    AlreadyExists(PathBuf),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("atomic envelope write failed: {0}")]
    AtomicWrite(String),
    #[error(
        "failed to fsync parent directory after installing envelope \
         (envelope may already be in place and previous envelope may have \
         been replaced; do not assume it remains): {0}"
    )]
    ParentFsyncFailed(String),
}

pub type Result<T> = std::result::Result<T, VmkError>;

/// A parsed/constructed VMK envelope. Contains only public data
/// (metadata + RSA-wrapped VMK ciphertext) — safe to `Debug`.
#[derive(Debug, Clone)]
pub struct VmkEnvelope {
    pub version: u8,
    pub algorithm: u8,
    pub key_id: [u8; KEY_ID_LEN],
    pub db_salt: [u8; DB_SALT_LEN],
    pub wrapped_vmk: Vec<u8>,
}

/// Generate a fresh random 256-bit VMK. Never derived from any key,
/// passphrase, username, or machine data.
pub fn generate_vmk() -> Zeroizing<[u8; VMK_LEN]> {
    let mut vmk = Zeroizing::new([0u8; VMK_LEN]);
    rand::rngs::OsRng.fill_bytes(&mut *vmk);
    vmk
}

/// Generate a random per-database salt (32 bytes). Not secret, but must be
/// unpredictable and unique per database.
pub fn generate_db_salt() -> [u8; DB_SALT_LEN] {
    let mut salt = [0u8; DB_SALT_LEN];
    rand::rngs::OsRng.fill_bytes(&mut salt);
    salt
}

/// HKDF info string for the v2 SQLCipher database-key derivation. Domain-
/// separates v2 output from the legacy v1 derivation
/// (`ciphernest/sqlcipher/v1`, IKM = RSA PKCS#8 DER, salt = None), which
/// remains unchanged in `db::metadata`.
pub const VMK_DB_KEY_INFO: &[u8] = b"ciphernest/sqlcipher/v2";

/// Derive the 32-byte SQLCipher database key from a VMK and its per-database
/// salt: `HKDF-SHA256(IKM = VMK, salt = db_salt, info = "ciphernest/sqlcipher/v2", L = 32)`.
///
/// The VMK itself is never used directly as the database key, and the salt
/// is never the output. The result is raw key material: it is never logged
/// or persisted, and callers must zeroize it after use (the existing v1 path
/// hex-encodes its OKM for `PRAGMA key = "x'…'"` and then zeroizes the
/// array — hex formatting is the future integration's concern, not this
/// function's). Infallible by construction: HKDF-SHA256 expansion of 32
/// bytes cannot fail.
pub fn derive_vmk_db_key(
    vmk: &[u8; VMK_LEN],
    db_salt: &[u8; DB_SALT_LEN],
) -> Zeroizing<[u8; VMK_LEN]> {
    use hkdf::Hkdf;
    use sha2::Sha256;
    let hk = Hkdf::<Sha256>::new(Some(db_salt), vmk);
    let mut okm = Zeroizing::new([0u8; VMK_LEN]);
    hk.expand(VMK_DB_KEY_INFO, &mut *okm)
        .expect("HKDF-SHA256 expansion of 32 bytes cannot fail");
    okm
}

fn oaep_label(key_id: &[u8; KEY_ID_LEN], db_salt: &[u8; DB_SALT_LEN]) -> String {
    format!(
        "ciphernest/vmk/v1/{}/{}",
        hex::encode(key_id),
        hex::encode(db_salt)
    )
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

/// Wrap `vmk` with `public_key` (RSA-OAEP-SHA256, metadata-bound label).
pub fn wrap_vmk(
    vmk: &[u8; VMK_LEN],
    public_key: &PublicKey,
    db_salt: &[u8; DB_SALT_LEN],
) -> Result<VmkEnvelope> {
    let key_id = public_key.fingerprint();
    let label = oaep_label(&key_id, db_salt);
    let wrapped_vmk = public_key
        .encrypt_oaep_labeled(&vmk[..], &label)
        .map_err(|_| VmkError::WrapFailed)?;
    Ok(VmkEnvelope {
        version: VMK_VERSION,
        algorithm: VMK_ALG_RSA_OAEP_SHA256,
        key_id,
        db_salt: *db_salt,
        wrapped_vmk,
    })
}

/// Validate + unwrap an envelope with `private_key`.
/// Fails closed: any metadata mismatch, wrong key, or tampering is an error.
pub fn unwrap_vmk(
    envelope: &VmkEnvelope,
    private_key: &PrivateKey,
) -> Result<Zeroizing<[u8; VMK_LEN]>> {
    if envelope.version != VMK_VERSION {
        return Err(VmkError::UnsupportedVersion(envelope.version));
    }
    if envelope.algorithm != VMK_ALG_RSA_OAEP_SHA256 {
        return Err(VmkError::UnsupportedAlgorithm(envelope.algorithm));
    }
    let expected_key_id = private_key.public_key().fingerprint();
    if !ct_eq(&envelope.key_id, &expected_key_id) {
        return Err(VmkError::InvalidKeyIdentifier);
    }
    if envelope.wrapped_vmk.len() != private_key.size() {
        return Err(VmkError::InvalidEnvelopeLength);
    }
    let label = oaep_label(&envelope.key_id, &envelope.db_salt);
    let unwrapped = private_key
        .decrypt_oaep_labeled(&envelope.wrapped_vmk, &label)
        .map_err(|_| VmkError::UnwrapFailed)?;
    if unwrapped.len() != VMK_LEN {
        return Err(VmkError::InvalidVmkLength);
    }
    let mut vmk = Zeroizing::new([0u8; VMK_LEN]);
    vmk.copy_from_slice(&unwrapped);
    Ok(vmk)
}

/// Serialize an envelope to its strict binary layout.
pub fn serialize_envelope(envelope: &VmkEnvelope) -> Result<Vec<u8>> {
    if envelope.version != VMK_VERSION {
        return Err(VmkError::UnsupportedVersion(envelope.version));
    }
    if envelope.algorithm != VMK_ALG_RSA_OAEP_SHA256 {
        return Err(VmkError::UnsupportedAlgorithm(envelope.algorithm));
    }
    if envelope.wrapped_vmk.is_empty() || envelope.wrapped_vmk.len() > MAX_WRAPPED_LEN {
        return Err(VmkError::InvalidEnvelopeLength);
    }
    let wrapped_len =
        u16::try_from(envelope.wrapped_vmk.len()).map_err(|_| VmkError::InvalidEnvelopeLength)?;
    let mut out = Vec::with_capacity(ENVELOPE_HEADER_LEN + envelope.wrapped_vmk.len());
    out.extend_from_slice(VMK_MAGIC);
    out.push(envelope.version);
    out.push(envelope.algorithm);
    out.extend_from_slice(&envelope.key_id);
    out.extend_from_slice(&envelope.db_salt);
    out.extend_from_slice(&wrapped_len.to_be_bytes());
    out.extend_from_slice(&envelope.wrapped_vmk);
    Ok(out)
}

/// Parse and strictly validate an envelope. Rejects oversized input before
/// allocating based on the wrapped-length field.
pub fn parse_envelope(bytes: &[u8]) -> Result<VmkEnvelope> {
    if bytes.len() > MAX_ENVELOPE_LEN {
        return Err(VmkError::InvalidEnvelopeLength);
    }
    if bytes.len() < ENVELOPE_HEADER_LEN {
        return Err(VmkError::InvalidEnvelopeLength);
    }
    if &bytes[0..6] != VMK_MAGIC {
        return Err(VmkError::InvalidMagic);
    }
    let version = bytes[6];
    if version != VMK_VERSION {
        return Err(VmkError::UnsupportedVersion(version));
    }
    let algorithm = bytes[7];
    if algorithm != VMK_ALG_RSA_OAEP_SHA256 {
        return Err(VmkError::UnsupportedAlgorithm(algorithm));
    }
    let mut key_id = [0u8; KEY_ID_LEN];
    key_id.copy_from_slice(&bytes[8..8 + KEY_ID_LEN]);
    let mut db_salt = [0u8; DB_SALT_LEN];
    let salt_offset = 8 + KEY_ID_LEN;
    db_salt.copy_from_slice(&bytes[salt_offset..salt_offset + DB_SALT_LEN]);
    let len_offset = salt_offset + DB_SALT_LEN;
    let wrapped_len = u16::from_be_bytes([bytes[len_offset], bytes[len_offset + 1]]) as usize;
    if wrapped_len == 0 || wrapped_len > MAX_WRAPPED_LEN {
        return Err(VmkError::InvalidEnvelopeLength);
    }
    let expected_total = ENVELOPE_HEADER_LEN
        .checked_add(wrapped_len)
        .ok_or(VmkError::InvalidEnvelopeLength)?;
    if bytes.len() != expected_total {
        // Covers both truncation and unexpected trailing bytes.
        return Err(VmkError::InvalidEnvelopeLength);
    }
    let wrapped_vmk = bytes[ENVELOPE_HEADER_LEN..].to_vec();
    Ok(VmkEnvelope {
        version,
        algorithm,
        key_id,
        db_salt,
        wrapped_vmk,
    })
}

/// Envelope sidecar path for a key file: `<key-file>.vmk` (the suffix is
/// appended to the full file name, e.g. `ciphernest_rsa_key` →
/// `ciphernest_rsa_key.vmk`, `key.pem` → `key.pem.vmk`).
pub fn envelope_path_for_key(key_path: &Path) -> PathBuf {
    let mut os = key_path.as_os_str().to_os_string();
    os.push(".vmk");
    PathBuf::from(os)
}

fn temp_sibling_path(final_path: &Path) -> PathBuf {
    // Random (OsRng) suffix; the O_EXCL create retries on collision.
    let mut suffix = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut suffix);
    let file_name = final_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "vmk".to_string());
    let tmp_name = format!(".{}.tmp{}", file_name, hex::encode(suffix));
    match final_path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    }
}

/// Read a file, refusing to allocate more than the maximum envelope size.
/// Oversized input is rejected here (before parsing) rather than after a
/// whole-file read.
fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut buf = Vec::new();
    std::io::Read::by_ref(&mut file)
        .take(MAX_ENVELOPE_LEN as u64 + 1)
        .read_to_end(&mut buf)?;
    if buf.len() > MAX_ENVELOPE_LEN {
        return Err(VmkError::InvalidEnvelopeLength);
    }
    Ok(buf)
}

/// fsync the parent directory so the installation (link/rename) is durable.
/// Failures are propagated: by the time this runs the envelope may already
/// be installed.
#[cfg(not(unix))]
fn fsync_parent(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn fsync_parent(path: &Path) -> Result<()> {
    let parent: &Path = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let dir = std::fs::File::open(parent)
        .map_err(|e| VmkError::ParentFsyncFailed(format!("open parent: {}", e)))?;
    dir.sync_all()
        .map_err(|e| VmkError::ParentFsyncFailed(format!("fsync parent: {}", e)))
}

/// Persist an envelope atomically with verification:
/// temp sibling (random name, O_EXCL, 0600) → write+fsync → read back →
/// parse → unwrap → constant-time compare against `vmk` → install →
/// fsync parent.
///
/// Installation never overwrites unless `replace` is true:
/// - `replace=false`: installed with `hard_link()`, which fails atomically
///   if `path` already exists. If hard links are unsupported or the link
///   fails, this returns an error and the existing file (if any) is left
///   untouched — there is intentionally no rename fallback, which would
///   reintroduce a check-then-rename overwrite race.
/// - `replace=true`: the verified temp file is `rename()`d over `path`;
///   rename is the only overwrite step.
///
/// On failure before installation completes, the temp file is removed and
/// an existing envelope is preserved. A [`VmkError::ParentFsyncFailed`]
/// error is different: installation may already have succeeded, and
/// callers must not assume the previous envelope remains.
pub fn write_envelope_atomic(
    path: &Path,
    envelope: &VmkEnvelope,
    vmk: &[u8; VMK_LEN],
    private_key: &PrivateKey,
    replace: bool,
) -> Result<()> {
    if path.exists() && !replace {
        return Err(VmkError::AlreadyExists(path.to_path_buf()));
    }
    let serialized = serialize_envelope(envelope)?;

    let mut tmp_path: Option<PathBuf> = None;
    let mut file: Option<std::fs::File> = None;
    for _ in 0..16 {
        let candidate = temp_sibling_path(path);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(f) => {
                tmp_path = Some(candidate);
                file = Some(f);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(VmkError::AtomicWrite(format!("create temp: {}", e))),
        }
    }
    let (tmp_path, mut file) = match (tmp_path, file) {
        (Some(p), Some(f)) => (p, f),
        _ => {
            return Err(VmkError::AtomicWrite(
                "could not create unique temp file".into(),
            ))
        }
    };

    let cleanup = |p: &Path| {
        std::fs::remove_file(p).ok();
    };

    let result = (|| -> Result<()> {
        file.write_all(&serialized)
            .map_err(|e| VmkError::AtomicWrite(format!("write temp: {}", e)))?;
        file.sync_all()
            .map_err(|e| VmkError::AtomicWrite(format!("fsync temp: {}", e)))?;
        drop(file);

        // Verify: read back (bounded), parse, unwrap, compare.
        let read_back = read_bounded(&tmp_path)?;
        let parsed = parse_envelope(&read_back)?;
        let recovered = unwrap_vmk(&parsed, private_key)?;
        if !ct_eq(&recovered[..], &vmk[..]) {
            return Err(VmkError::AtomicWrite("verification VMK mismatch".into()));
        }

        if replace {
            std::fs::rename(&tmp_path, path)
                .map_err(|e| VmkError::AtomicWrite(format!("rename into place: {}", e)))?;
        } else {
            // Atomic no-overwrite install: hard_link fails with EEXIST if
            // the destination appeared (e.g. a concurrent writer won), and
            // fails outright on filesystems without hard-link support.
            // Either way the existing destination is never overwritten.
            match std::fs::hard_link(&tmp_path, path) {
                Ok(()) => {
                    std::fs::remove_file(&tmp_path).ok();
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    return Err(VmkError::AlreadyExists(path.to_path_buf()));
                }
                Err(e) => {
                    return Err(VmkError::AtomicWrite(format!(
                        "hard-link into place failed; refusing to overwrite \
                         (no-overwrite install unsupported or failed): {}",
                        e
                    )));
                }
            }
        }

        // fsync parent directory so the installation itself is durable.
        // Propagated: on failure the envelope may already be in place.
        fsync_parent(path)?;
        Ok(())
    })();

    if result.is_err() {
        cleanup(&tmp_path);
    }
    result
}

/// Load + parse an envelope file. The read is bounded at
/// `MAX_ENVELOPE_LEN`; oversized files are rejected. Unwrapping is a
/// separate step.
pub fn read_envelope(path: &Path) -> Result<VmkEnvelope> {
    let bytes = read_bounded(path)?;
    parse_envelope(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::keys::generate_rsa_keypair;

    fn test_keypair() -> (PrivateKey, PublicKey) {
        generate_rsa_keypair(2048).unwrap()
    }

    #[test]
    fn generation_lengths_and_uniqueness() {
        let a = generate_vmk();
        let b = generate_vmk();
        assert_eq!(a.len(), VMK_LEN);
        assert!(!ct_eq(&a[..], &b[..]));
        let s1 = generate_db_salt();
        let s2 = generate_db_salt();
        assert_eq!(s1.len(), DB_SALT_LEN);
        assert!(!ct_eq(&s1, &s2));
    }

    #[test]
    fn round_trip() {
        let (priv_key, pub_key) = test_keypair();
        let vmk = generate_vmk();
        let salt = generate_db_salt();
        let env = wrap_vmk(&vmk, &pub_key, &salt).unwrap();
        let bytes = serialize_envelope(&env).unwrap();
        let parsed = parse_envelope(&bytes).unwrap();
        assert_eq!(parsed.version, VMK_VERSION);
        assert_eq!(parsed.algorithm, VMK_ALG_RSA_OAEP_SHA256);
        assert_eq!(parsed.key_id, pub_key.fingerprint());
        assert_eq!(parsed.db_salt, salt);
        let recovered = unwrap_vmk(&parsed, &priv_key).unwrap();
        assert!(ct_eq(&recovered[..], &vmk[..]));
    }

    #[test]
    fn tampering_each_field_fails() {
        let (priv_key, pub_key) = test_keypair();
        let vmk = generate_vmk();
        let salt = generate_db_salt();
        let env = wrap_vmk(&vmk, &pub_key, &salt).unwrap();
        let good = serialize_envelope(&env).unwrap();

        let mut mutations: Vec<Vec<u8>> = Vec::new();
        let mut m = good.clone();
        m[0] ^= 0xFF;
        mutations.push(m); // magic
        let mut m = good.clone();
        m[6] = 99;
        mutations.push(m); // version
        let mut m = good.clone();
        m[7] = 99;
        mutations.push(m); // algorithm
        let mut m = good.clone();
        m[10] ^= 0xFF;
        mutations.push(m); // key id
        let mut m = good.clone();
        m[30] ^= 0xFF;
        mutations.push(m); // salt
        let mut m = good.clone();
        let last = m.len() - 1;
        m[last] ^= 0xFF;
        mutations.push(m); // wrapped bytes
        let mut m = good.clone();
        m[57] ^= 0x01;
        mutations.push(m); // wrapped length low byte

        for (i, mutated) in mutations.iter().enumerate() {
            let parsed_or_recovered = parse_envelope(mutated)
                .and_then(|parsed| unwrap_vmk(&parsed, &priv_key).map(|_| ()));
            assert!(parsed_or_recovered.is_err(), "mutation {i} must fail");
        }
    }

    #[test]
    fn wrong_key_and_fingerprint_mismatch_fail() {
        let (priv_a, pub_a) = test_keypair();
        let (_priv_b, _pub_b) = test_keypair();
        let vmk = generate_vmk();
        let env = wrap_vmk(&vmk, &pub_a, &generate_db_salt()).unwrap();
        // Wrong private key (also fingerprint mismatch)
        assert!(matches!(
            unwrap_vmk(&env, &_priv_b),
            Err(VmkError::InvalidKeyIdentifier)
        ));
        assert_eq!(priv_a.public_key().fingerprint(), env.key_id);
    }

    #[test]
    fn malformed_inputs_fail() {
        assert!(matches!(
            parse_envelope(&[]),
            Err(VmkError::InvalidEnvelopeLength)
        ));
        assert!(matches!(
            parse_envelope(b"CNVMK1"),
            Err(VmkError::InvalidEnvelopeLength)
        ));
        assert!(matches!(
            parse_envelope(&vec![0u8; MAX_ENVELOPE_LEN + 1]),
            Err(VmkError::InvalidEnvelopeLength)
        ));
        // Trailing bytes
        let (priv_key, pub_key) = test_keypair();
        let env = wrap_vmk(&generate_vmk(), &pub_key, &generate_db_salt()).unwrap();
        let mut bytes = serialize_envelope(&env).unwrap();
        bytes.push(0x00);
        assert!(matches!(
            parse_envelope(&bytes),
            Err(VmkError::InvalidEnvelopeLength)
        ));
        let _ = priv_key;
    }

    #[test]
    fn atomic_write_and_preservation() {
        let dir = tempfile::tempdir().unwrap();
        let (priv_key, pub_key) = test_keypair();
        let vmk = generate_vmk();
        let salt = generate_db_salt();
        let env = wrap_vmk(&vmk, &pub_key, &salt).unwrap();
        let path = dir.path().join("ciphernest_rsa_key.vmk");

        write_envelope_atomic(&path, &env, &vmk, &priv_key, false).unwrap();
        assert!(path.exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let loaded = read_envelope(&path).unwrap();
        let recovered = unwrap_vmk(&loaded, &priv_key).unwrap();
        assert!(ct_eq(&recovered[..], &vmk[..]));

        // Existing envelope: refused without replace, preserved untouched
        let before = std::fs::read(&path).unwrap();
        let vmk2 = generate_vmk();
        let env2 = wrap_vmk(&vmk2, &pub_key, &generate_db_salt()).unwrap();
        assert!(matches!(
            write_envelope_atomic(&path, &env2, &vmk2, &priv_key, false),
            Err(VmkError::AlreadyExists(_))
        ));
        assert_eq!(std::fs::read(&path).unwrap(), before);

        // Failed verification (wrong private key) leaves original intact, no temp leftovers
        let (_other_priv, _other_pub) = test_keypair();
        let env_other = wrap_vmk(&vmk2, &_other_pub, &generate_db_salt()).unwrap();
        assert!(write_envelope_atomic(&path, &env_other, &vmk2, &_other_priv, true).is_ok()); // replaces successfully with its own key
        let after_replace = std::fs::read(&path).unwrap();
        assert!(write_envelope_atomic(&path, &env2, &vmk2, &_other_priv, true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), after_replace);
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {:?}",
            leftovers
        );
    }

    #[test]
    fn envelope_path_appends_vmk_suffix() {
        assert_eq!(
            envelope_path_for_key(Path::new("/keys/ciphernest_rsa_key")),
            Path::new("/keys/ciphernest_rsa_key.vmk")
        );
        assert_eq!(
            envelope_path_for_key(Path::new("key.pem")),
            Path::new("key.pem.vmk")
        );
    }

    #[test]
    fn every_truncation_prefix_fails() {
        let (_priv_key, pub_key) = test_keypair();
        let env = wrap_vmk(&generate_vmk(), &pub_key, &generate_db_salt()).unwrap();
        let good = serialize_envelope(&env).unwrap();
        for len in 0..good.len() {
            assert!(
                parse_envelope(&good[..len]).is_err(),
                "prefix of length {len} must be rejected"
            );
        }
        assert!(parse_envelope(&good).is_ok());
    }

    #[test]
    fn unsupported_version_and_algorithm_are_specific() {
        let (priv_key, pub_key) = test_keypair();
        let env = wrap_vmk(&generate_vmk(), &pub_key, &generate_db_salt()).unwrap();
        let good = serialize_envelope(&env).unwrap();

        let mut bad_version = good.clone();
        bad_version[6] = 99;
        assert!(matches!(
            parse_envelope(&bad_version),
            Err(VmkError::UnsupportedVersion(99))
        ));

        let mut bad_alg = good.clone();
        bad_alg[7] = 42;
        assert!(matches!(
            parse_envelope(&bad_alg),
            Err(VmkError::UnsupportedAlgorithm(42))
        ));

        // Struct-level validation in unwrap/serialize is equally specific.
        let mut e = env.clone();
        e.version = 0;
        assert!(matches!(
            unwrap_vmk(&e, &priv_key),
            Err(VmkError::UnsupportedVersion(0))
        ));
        assert!(matches!(
            serialize_envelope(&e),
            Err(VmkError::UnsupportedVersion(0))
        ));
        let mut e = env.clone();
        e.algorithm = 7;
        assert!(matches!(
            unwrap_vmk(&e, &priv_key),
            Err(VmkError::UnsupportedAlgorithm(7))
        ));
        assert!(matches!(
            serialize_envelope(&e),
            Err(VmkError::UnsupportedAlgorithm(7))
        ));
    }

    #[test]
    fn wrapped_length_field_validation() {
        let (priv_key, pub_key) = test_keypair();
        let env = wrap_vmk(&generate_vmk(), &pub_key, &generate_db_salt()).unwrap();
        let good = serialize_envelope(&env).unwrap();
        let len_offset = ENVELOPE_HEADER_LEN - 2;

        // Zero, oversized (> MAX_WRAPPED_LEN), and mismatched lengths.
        for declared in [0u16, 1, 1025, u16::MAX] {
            let mut bad = good.clone();
            bad[len_offset..len_offset + 2].copy_from_slice(&declared.to_be_bytes());
            assert!(
                matches!(parse_envelope(&bad), Err(VmkError::InvalidEnvelopeLength)),
                "declared wrapped length {declared} must be rejected"
            );
        }
        for declared in [255u16, 257] {
            // Lengths plausible for some RSA size but inconsistent with the
            // actual remaining bytes (truncation / trailing data).
            let mut bad = good.clone();
            bad[len_offset..len_offset + 2].copy_from_slice(&declared.to_be_bytes());
            assert!(matches!(
                parse_envelope(&bad),
                Err(VmkError::InvalidEnvelopeLength)
            ));
        }

        // A wrapped length that parses but does not match this RSA key's
        // modulus size must be rejected at unwrap, before OAEP.
        let mut wrong_size = env.clone();
        wrong_size.wrapped_vmk = vec![0u8; priv_key.size() + 256];
        assert!(matches!(
            unwrap_vmk(&wrong_size, &priv_key),
            Err(VmkError::InvalidEnvelopeLength)
        ));

        // Serialize rejects empty and oversized wrapped keys.
        let mut e = env.clone();
        e.wrapped_vmk = Vec::new();
        assert!(matches!(
            serialize_envelope(&e),
            Err(VmkError::InvalidEnvelopeLength)
        ));
        let mut e = env.clone();
        e.wrapped_vmk = vec![0u8; MAX_WRAPPED_LEN + 1];
        assert!(matches!(
            serialize_envelope(&e),
            Err(VmkError::InvalidEnvelopeLength)
        ));
    }

    fn dir_file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn failed_verification_cleans_up_and_preserves() {
        let dir = tempfile::tempdir().unwrap();
        let (priv_key, pub_key) = test_keypair();
        let vmk = generate_vmk();
        let env = wrap_vmk(&vmk, &pub_key, &generate_db_salt()).unwrap();
        let path = dir.path().join("ciphernest_rsa_key.vmk");
        write_envelope_atomic(&path, &env, &vmk, &priv_key, false).unwrap();
        let before = std::fs::read(&path).unwrap();

        // Envelope wraps vmk, but the caller claims a different VMK:
        // verification (unwrap + compare) must fail, the existing envelope
        // must be preserved byte-for-byte, and no temp file may remain.
        let wrong_vmk = generate_vmk();
        assert!(write_envelope_atomic(&path, &env, &wrong_vmk, &priv_key, true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert_eq!(dir_file_names(dir.path()), vec!["ciphernest_rsa_key.vmk"]);

        // Same failure against a non-existent destination creates nothing.
        let fresh = dir.path().join("fresh.vmk");
        assert!(write_envelope_atomic(&fresh, &env, &wrong_vmk, &priv_key, false).is_err());
        assert!(!fresh.exists());
        assert_eq!(dir_file_names(dir.path()), vec!["ciphernest_rsa_key.vmk"]);
    }

    #[test]
    fn concurrent_writers_replace_false_exactly_one_wins() {
        use std::sync::Arc;
        let dir = tempfile::tempdir().unwrap();
        let keys = Arc::new(test_keypair());
        let path = dir.path().join("ciphernest_rsa_key.vmk");

        let mut handles = Vec::new();
        for _ in 0..8 {
            let keys = Arc::clone(&keys);
            let path = path.clone();
            handles.push(std::thread::spawn(move || {
                let (priv_key, pub_key) = &*keys;
                let vmk = generate_vmk();
                let env = wrap_vmk(&vmk, pub_key, &generate_db_salt()).unwrap();
                let outcome = write_envelope_atomic(&path, &env, &vmk, priv_key, false);
                (*vmk, outcome)
            }));
        }
        let results: Vec<([u8; VMK_LEN], Result<()>)> =
            handles.into_iter().map(|h| h.join().unwrap()).collect();

        let successes: Vec<&[u8; VMK_LEN]> = results
            .iter()
            .filter(|(_, r)| r.is_ok())
            .map(|(v, _)| v)
            .collect();
        assert_eq!(
            successes.len(),
            1,
            "exactly one replace=false writer may win"
        );
        for (_, r) in &results {
            if r.is_err() {
                assert!(
                    matches!(r, Err(VmkError::AlreadyExists(_))),
                    "losers must fail with AlreadyExists, got {:?}",
                    r
                );
            }
        }

        // The installed envelope unwraps to the winner's VMK, with no
        // temp leftovers from any writer.
        let loaded = read_envelope(&path).unwrap();
        let recovered = unwrap_vmk(&loaded, &keys.0).unwrap();
        assert!(ct_eq(&recovered[..], &successes[0][..]));
        assert_eq!(dir_file_names(dir.path()), vec!["ciphernest_rsa_key.vmk"]);
    }

    #[test]
    fn concurrent_writers_replace_true_leave_valid_envelope() {
        use std::sync::Arc;
        let dir = tempfile::tempdir().unwrap();
        let keys = Arc::new(test_keypair());
        let path = dir.path().join("ciphernest_rsa_key.vmk");

        let mut handles = Vec::new();
        for _ in 0..8 {
            let keys = Arc::clone(&keys);
            let path = path.clone();
            handles.push(std::thread::spawn(move || {
                let (priv_key, pub_key) = &*keys;
                let vmk = generate_vmk();
                let env = wrap_vmk(&vmk, pub_key, &generate_db_salt()).unwrap();
                let outcome = write_envelope_atomic(&path, &env, &vmk, priv_key, true);
                (*vmk, outcome)
            }));
        }
        let results: Vec<([u8; VMK_LEN], Result<()>)> =
            handles.into_iter().map(|h| h.join().unwrap()).collect();

        for (_, r) in &results {
            assert!(r.is_ok(), "replace=true writers must succeed: {:?}", r);
        }

        // Whichever rename landed last, the file on disk is a complete,
        // valid envelope for one of the writers, with no temp leftovers.
        let loaded = read_envelope(&path).unwrap();
        let recovered = unwrap_vmk(&loaded, &keys.0).unwrap();
        assert!(
            results.iter().any(|(v, _)| ct_eq(&recovered[..], &v[..])),
            "final envelope must unwrap to one writer's VMK"
        );
        assert_eq!(dir_file_names(dir.path()), vec!["ciphernest_rsa_key.vmk"]);
    }

    #[test]
    fn oversized_file_rejected_by_bounded_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.vmk");
        std::fs::write(&path, vec![0u8; MAX_ENVELOPE_LEN + 4096]).unwrap();
        assert!(matches!(
            read_envelope(&path),
            Err(VmkError::InvalidEnvelopeLength)
        ));
    }

    // ---- Phase 3: VMK -> SQLCipher key derivation ----

    fn seq_vmk() -> [u8; VMK_LEN] {
        let mut v = [0u8; VMK_LEN];
        for (i, b) in v.iter_mut().enumerate() {
            *b = i as u8; // 0x00..=0x1f
        }
        v
    }

    fn seq_salt() -> [u8; DB_SALT_LEN] {
        let mut s = [0u8; DB_SALT_LEN];
        for (i, b) in s.iter_mut().enumerate() {
            *b = (32 + i) as u8; // 0x20..=0x3f
        }
        s
    }

    #[test]
    fn derive_vmk_db_key_length_determinism_and_sensitivity() {
        let vmk = seq_vmk();
        let salt = seq_salt();
        // Return type is Zeroizing<[u8; 32]> (compile-time assertion of the
        // zeroization contract; the wipe itself is not observable at runtime).
        let derived: Zeroizing<[u8; 32]> = derive_vmk_db_key(&vmk, &salt);
        assert_eq!(derived.len(), 32);

        // Deterministic for identical inputs.
        assert_eq!(*derive_vmk_db_key(&vmk, &salt), *derived);

        // Different VMK -> different key; different salt -> different key.
        let mut other_vmk = vmk;
        other_vmk[0] ^= 0xFF;
        assert_ne!(*derive_vmk_db_key(&other_vmk, &salt), *derived);
        let mut other_salt = salt;
        other_salt[0] ^= 0xFF;
        assert_ne!(*derive_vmk_db_key(&vmk, &other_salt), *derived);

        // Neither the VMK nor the salt is ever the derived key itself.
        assert_ne!(*derived, vmk);
        assert_ne!(*derived, salt);
    }

    #[test]
    fn derive_vmk_db_key_known_answer() {
        // Independently computed HKDF-SHA256(IKM=0x00..0x1f,
        // salt=0x20..0x3f, info="ciphernest/sqlcipher/v2", L=32), verified
        // with two independent implementations (manual HMAC construction
        // validated against RFC 5869 SHA-256 test case 1, and the Python
        // `cryptography` library's HKDF).
        let expected_bytes =
            hex::decode("e805476e3a418a469a4a1d11436f4a3ee9a1ce40e5ac74676ab8a6005a4dd722")
                .unwrap();
        let mut expected = [0u8; 32];
        expected.copy_from_slice(&expected_bytes);
        let derived = derive_vmk_db_key(&seq_vmk(), &seq_salt());
        assert_eq!(*derived, expected);
        assert_eq!(
            hex::encode(&derived[..]),
            "e805476e3a418a469a4a1d11436f4a3ee9a1ce40e5ac74676ab8a6005a4dd722"
        );
    }

    #[test]
    fn derive_vmk_db_key_differs_from_v1_replica() {
        use hkdf::Hkdf;
        use sha2::Sha256;
        // Test-only replica of the legacy v1 derivation (db::metadata):
        // HKDF-SHA256(IKM = input, salt = None, info = "ciphernest/sqlcipher/v1").
        // The production v1 code is not touched.
        let material = seq_vmk();
        let hk = Hkdf::<Sha256>::new(None, &material);
        let mut v1 = [0u8; 32];
        hk.expand(b"ciphernest/sqlcipher/v1", &mut v1).unwrap();

        let v2 = derive_vmk_db_key(&material, &seq_salt());
        assert_ne!(*v2, v1);
        // v1 replica itself matches the independently computed vector.
        assert_eq!(
            hex::encode(v1),
            "f4792323237893454c1c98f3aa90d40222886c8cb6425059c427d9c216c7131b"
        );
    }

    #[test]
    fn derive_vmk_db_key_raw_key_format_matches_existing_interface() {
        // Existing interface (db::metadata::open_encrypted): the 32-byte OKM
        // is hex-encoded (64 lowercase chars) and passed as
        // PRAGMA key = "x'<hex>'". A 32-byte array is never passed directly.
        let derived = derive_vmk_db_key(&seq_vmk(), &seq_salt());
        let key_hex = hex::encode(&derived[..]);
        assert_eq!(key_hex.len(), 64);
        assert!(key_hex
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_eq!(hex::decode(&key_hex).unwrap(), derived[..]);
        assert_eq!(
            format!("PRAGMA key = \"x'{}'\";", key_hex),
            "PRAGMA key = \"x'e805476e3a418a469a4a1d11436f4a3ee9a1ce40e5ac74676ab8a6005a4dd722'\";"
        );
        // NOTE: hex::decode above returns the raw bytes for comparison only;
        // no key material is logged or asserted on in production paths.
    }

    #[test]
    fn derive_vmk_db_key_opens_isolated_sqlcipher_db() {
        // End-to-end compatibility proof, isolated to a tempdir: open a raw
        // rusqlite/SQLCipher database with PRAGMA key = "x'<v2 hex>'" exactly
        // as the existing v1 path does. Production Database/Session code is
        // not used or modified.
        use rusqlite::Connection;
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("isolated.db");

        let derived = derive_vmk_db_key(&seq_vmk(), &seq_salt());
        let good_pragma = format!("PRAGMA key = \"x'{}'\";", hex::encode(&derived[..]));

        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(&good_pragma).unwrap();
            conn.execute_batch("CREATE TABLE t (v TEXT); INSERT INTO t (v) VALUES ('vmk-v2-ok');")
                .unwrap();
        }

        // Reopen with the same derived key: readable.
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(&good_pragma).unwrap();
            let v: String = conn.query_row("SELECT v FROM t", [], |r| r.get(0)).unwrap();
            assert_eq!(v, "vmk-v2-ok");
        }

        // A different salt derives a different key, which cannot read the DB.
        let mut other_salt = seq_salt();
        other_salt[31] ^= 0xFF;
        let wrong = derive_vmk_db_key(&seq_vmk(), &other_salt);
        let bad_pragma = format!("PRAGMA key = \"x'{}'\";", hex::encode(&wrong[..]));
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(&bad_pragma).unwrap();
            assert!(
                conn.query_row("SELECT v FROM t", [], |r| r.get::<_, String>(0))
                    .is_err(),
                "DB must not be readable with a key derived from a different salt"
            );
        }
    }
}
