use crate::crypto::keys::{PrivateKey, PublicKey};
use crate::crypto::vmk::{
    derive_vmk_db_key, envelope_path_for_key, read_envelope, unwrap_vmk, VMK_LEN,
};
use crate::db::metadata::Database;
use crate::error::{Result, XyrisError};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

struct SessionInner {
    private_key: Option<PrivateKey>,
    public_key: Option<PublicKey>,
    private_key_path: Option<String>,
    key_fingerprint: Option<String>,
    database: Option<Arc<Database>>,
    /// VMK for v2 (envelope) databases; `None` for legacy v1 sessions and
    /// whenever locked. Never exposed through a getter.
    vmk: Option<Zeroizing<[u8; VMK_LEN]>>,
    unlocked_at: Option<Instant>,
    idle_timeout: Duration,
    absolute_timeout: Duration,
}

impl Zeroize for SessionInner {
    fn zeroize(&mut self) {
        self.private_key = None;
        self.public_key = None;
        self.private_key_path = None;
        self.key_fingerprint = None;
        self.database = None;
        self.vmk = None;
        self.unlocked_at = None;
        // Duration and Instant don't need zeroizing
    }
}

impl Drop for SessionInner {
    fn drop(&mut self) {
        self.zeroize();
    }
}

pub struct Session {
    inner: Mutex<SessionInner>,
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(SessionInner {
                private_key: None,
                public_key: None,
                private_key_path: None,
                key_fingerprint: None,
                database: None,
                vmk: None,
                unlocked_at: None,
                idle_timeout: Duration::from_secs(15 * 60), // 15 minutes
                absolute_timeout: Duration::from_secs(8 * 60 * 60), // 8 hours
            }),
        }
    }

    pub fn unlock(&self, privkey_path: &Path, passphrase: Option<&str>) -> Result<()> {
        // Clear any prior (possibly VMK-bearing) state up front, preserving
        // only timeout configuration: a failed attempt must never leave a
        // previous VMK or partially initialized session usable.
        {
            let mut inner = self.inner.lock().unwrap();
            inner.private_key = None;
            inner.public_key = None;
            inner.private_key_path = None;
            inner.key_fingerprint = None;
            inner.database = None;
            inner.vmk = None;
            inner.unlocked_at = None;
        }

        let private_key = PrivateKey::load(privkey_path, passphrase)?;
        let public_key = private_key.public_key();
        let path_str = privkey_path.to_string_lossy().to_string();
        let fingerprint = crate::db::metadata::compute_fingerprint(&private_key);
        let db_path = privkey_path.with_extension("db");
        let bits = private_key.size() * 8;

        // Key selection: presence of ANY envelope entry (symlink_metadata,
        // so even a broken symlink or unreadable file counts) selects the
        // v2 path and fails closed on any problem. Only a genuinely absent
        // envelope (NotFound) selects the legacy v1 path — a malformed
        // envelope must never fall back to v1.
        let envelope_path = envelope_path_for_key(privkey_path);
        let (database, vmk): (Database, Option<Zeroizing<[u8; VMK_LEN]>>) =
            match std::fs::symlink_metadata(&envelope_path) {
                Ok(_) => {
                    let envelope = read_envelope(&envelope_path)
                        .map_err(|_| XyrisError::Crypto("invalid VMK envelope".into()))?;
                    let vmk = unwrap_vmk(&envelope, &private_key)
                        .map_err(|_| XyrisError::Crypto("VMK unwrap failed".into()))?;
                    let derived = derive_vmk_db_key(&vmk, &envelope.db_salt);
                    let database =
                        Database::open_encrypted_vmk(&db_path, &derived, &fingerprint, bits)?;
                    (database, Some(vmk))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    (Database::open_encrypted(&db_path, &private_key)?, None)
                }
                Err(_) => {
                    return Err(XyrisError::Crypto("invalid VMK envelope".into()));
                }
            };

        let mut inner = self.inner.lock().unwrap();
        inner.private_key = Some(private_key);
        inner.public_key = Some(public_key);
        inner.private_key_path = Some(path_str);
        inner.key_fingerprint = Some(fingerprint);
        inner.database = Some(Arc::new(database));
        inner.vmk = vmk;
        inner.unlocked_at = Some(Instant::now());

        Ok(())
    }

    pub fn lock(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.clear_sensitive();
    }

    pub fn is_unlocked(&self) -> bool {
        let mut inner = self.inner.lock().unwrap();
        if inner.is_expired() {
            inner.clear_sensitive();
            return false;
        }
        inner.private_key.is_some()
    }

    pub fn private_key(&self) -> Result<PrivateKey> {
        let mut inner = self.inner.lock().unwrap();
        if inner.is_expired() {
            inner.clear_sensitive();
            return Err(XyrisError::NotInitialized);
        }
        inner
            .private_key
            .as_ref()
            .cloned()
            .ok_or(XyrisError::NotInitialized)
    }

    pub fn public_key(&self) -> Result<PublicKey> {
        let mut inner = self.inner.lock().unwrap();
        if inner.is_expired() {
            inner.clear_sensitive();
            return Err(XyrisError::NotInitialized);
        }
        inner
            .public_key
            .as_ref()
            .cloned()
            .ok_or(XyrisError::NotInitialized)
    }

    pub fn private_key_path(&self) -> Option<String> {
        let mut inner = self.inner.lock().unwrap();
        if inner.is_expired() {
            inner.clear_sensitive();
            return None;
        }
        inner.private_key_path.clone()
    }

    pub fn key_fingerprint(&self) -> Option<String> {
        let mut inner = self.inner.lock().unwrap();
        if inner.is_expired() {
            inner.clear_sensitive();
            return None;
        }
        inner.key_fingerprint.clone()
    }

    pub fn database(&self) -> Option<Arc<Database>> {
        let mut inner = self.inner.lock().unwrap();
        if inner.is_expired() {
            inner.clear_sensitive();
            return None;
        }
        inner.database.clone()
    }

    pub fn set_idle_timeout(&self, timeout: Duration) {
        let mut inner = self.inner.lock().unwrap();
        inner.idle_timeout = timeout;
    }

    pub fn set_absolute_timeout(&self, timeout: Duration) {
        let mut inner = self.inner.lock().unwrap();
        inner.absolute_timeout = timeout;
    }

    pub fn remaining_idle_time(&self) -> Option<Duration> {
        let inner = self.inner.lock().unwrap();
        inner.unlocked_at.map(|unlocked_at| {
            let elapsed = unlocked_at.elapsed();
            if elapsed >= inner.idle_timeout {
                Duration::ZERO
            } else {
                inner.idle_timeout - elapsed
            }
        })
    }

    pub fn remaining_absolute_time(&self) -> Option<Duration> {
        let inner = self.inner.lock().unwrap();
        inner.unlocked_at.map(|unlocked_at| {
            let elapsed = unlocked_at.elapsed();
            if elapsed >= inner.absolute_timeout {
                Duration::ZERO
            } else {
                inner.absolute_timeout - elapsed
            }
        })
    }
}

impl SessionInner {
    /// Drop all key/database material (VMK wiped via `Zeroizing` drop).
    /// Timeouts are configuration, not secrets, and are preserved.
    fn clear_sensitive(&mut self) {
        self.private_key = None;
        self.public_key = None;
        self.private_key_path = None;
        self.key_fingerprint = None;
        self.database = None;
        self.vmk = None;
        self.unlocked_at = None;
    }

    fn is_expired(&self) -> bool {
        if let Some(unlocked_at) = self.unlocked_at {
            let elapsed = unlocked_at.elapsed();
            elapsed >= self.idle_timeout || elapsed >= self.absolute_timeout
        } else {
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::keys::{generate_rsa_keypair, save_private_key_pem};
    use tempfile::tempdir;

    #[test]
    fn expired_session_hides_keys_and_database() {
        let dir = tempdir().unwrap();
        let (priv_key, _) = generate_rsa_keypair(2048).unwrap();
        let key_path = dir.path().join("key.pem");
        save_private_key_pem(&priv_key, &key_path, Some("correct_passphrase")).unwrap();

        let session = Session::new();
        session
            .unlock(&key_path, Some("correct_passphrase"))
            .unwrap();
        assert!(session.private_key().is_ok());
        assert!(session.database().is_some());

        // Expire immediately: getters must refuse to hand out key material.
        session.set_idle_timeout(Duration::ZERO);
        assert!(!session.is_unlocked());
        assert!(session.private_key().is_err());
        assert!(session.public_key().is_err());
        assert!(session.database().is_none());
    }

    // ---- Phase 4: VMK session integration ----

    const PASS: &str = "correct_passphrase";

    fn write_test_key(dir: &Path) -> (std::path::PathBuf, PrivateKey, PublicKey) {
        let (priv_key, pub_key) = generate_rsa_keypair(2048).unwrap();
        let key_path = dir.join("key.pem");
        save_private_key_pem(&priv_key, &key_path, Some(PASS)).unwrap();
        (key_path, priv_key, pub_key)
    }

    /// Write a valid VMK envelope beside the key; returns the VMK (test copy).
    fn write_test_envelope(
        key_path: &Path,
        priv_key: &PrivateKey,
        pub_key: &PublicKey,
        vmk: &[u8; VMK_LEN],
        salt: &[u8; crate::crypto::vmk::DB_SALT_LEN],
    ) {
        let env = crate::crypto::vmk::wrap_vmk(vmk, pub_key, salt).unwrap();
        crate::crypto::vmk::write_envelope_atomic(
            &envelope_path_for_key(key_path),
            &env,
            vmk,
            priv_key,
            false,
        )
        .unwrap();
    }

    fn session_vmk(session: &Session) -> Option<Zeroizing<[u8; VMK_LEN]>> {
        session.inner.lock().unwrap().vmk.clone()
    }

    fn assert_fully_locked(session: &Session) {
        assert!(!session.is_unlocked());
        assert!(session.private_key().is_err());
        assert!(session.public_key().is_err());
        assert!(session.database().is_none());
        assert!(session_vmk(session).is_none());
    }

    #[test]
    fn v1_unlock_without_envelope_unchanged_and_no_vmk() {
        let dir = tempdir().unwrap();
        let (key_path, _, _) = write_test_key(dir.path());
        assert!(!envelope_path_for_key(&key_path).exists());

        let session = Session::new();
        session.unlock(&key_path, Some(PASS)).unwrap();
        assert!(session.is_unlocked());
        assert!(session.database().is_some());
        assert!(session_vmk(&session).is_none());
    }

    #[test]
    fn v2_unlock_with_valid_envelope_retains_vmk() {
        let dir = tempdir().unwrap();
        let (key_path, priv_key, pub_key) = write_test_key(dir.path());
        let vmk = crate::crypto::vmk::generate_vmk();
        let salt = crate::crypto::vmk::generate_db_salt();
        write_test_envelope(&key_path, &priv_key, &pub_key, &vmk, &salt);

        let session = Session::new();
        session.unlock(&key_path, Some(PASS)).unwrap();
        assert!(session.is_unlocked());
        assert!(session.database().is_some());
        assert_eq!(&session_vmk(&session).unwrap()[..], &vmk[..]);

        // Second unlock against the now-existing v2 database also works.
        session.lock();
        session.unlock(&key_path, Some(PASS)).unwrap();
        assert_eq!(&session_vmk(&session).unwrap()[..], &vmk[..]);
    }

    #[test]
    fn wrong_passphrase_fails_and_leaves_no_vmk() {
        let dir = tempdir().unwrap();
        let (key_path, priv_key, pub_key) = write_test_key(dir.path());
        let vmk = crate::crypto::vmk::generate_vmk();
        write_test_envelope(
            &key_path,
            &priv_key,
            &pub_key,
            &vmk,
            &crate::crypto::vmk::generate_db_salt(),
        );

        let session = Session::new();
        assert!(session.unlock(&key_path, Some("wrong_passphrase")).is_err());
        assert_fully_locked(&session);
    }

    #[test]
    fn wrong_rsa_key_for_envelope_fails_closed() {
        let dir_a = tempdir().unwrap();
        let (key_a, priv_a, pub_a) = write_test_key(dir_a.path());
        let vmk = crate::crypto::vmk::generate_vmk();
        write_test_envelope(
            &key_a,
            &priv_a,
            &pub_a,
            &vmk,
            &crate::crypto::vmk::generate_db_salt(),
        );
        let envelope_bytes = std::fs::read(envelope_path_for_key(&key_a)).unwrap();

        // Key B in its own directory, with A's envelope beside it.
        let dir_b = tempdir().unwrap();
        let (key_b, _, _) = write_test_key(dir_b.path());
        std::fs::write(envelope_path_for_key(&key_b), &envelope_bytes).unwrap();

        let session = Session::new();
        assert!(session.unlock(&key_b, Some(PASS)).is_err());
        assert_fully_locked(&session);
    }

    #[test]
    fn corrupted_envelope_fails_without_v1_fallback() {
        let dir = tempdir().unwrap();
        let (key_path, priv_key, pub_key) = write_test_key(dir.path());

        // Create a genuine v1 database first (no envelope present).
        let session = Session::new();
        session.unlock(&key_path, Some(PASS)).unwrap();
        assert!(session.database().is_some());
        session.lock();

        // Now place a corrupted envelope beside the key (salt byte flipped
        // → OAEP label mismatch). Unlock must fail closed, NOT fall back
        // to the working v1 path.
        let vmk = crate::crypto::vmk::generate_vmk();
        let salt = crate::crypto::vmk::generate_db_salt();
        let env = crate::crypto::vmk::wrap_vmk(&vmk, &pub_key, &salt).unwrap();
        let mut bytes = crate::crypto::vmk::serialize_envelope(&env).unwrap();
        bytes[30] ^= 0xFF; // inside the DB salt field
        std::fs::write(envelope_path_for_key(&key_path), &bytes).unwrap();

        assert!(session.unlock(&key_path, Some(PASS)).is_err());
        assert_fully_locked(&session);

        // The v1 database was not migrated or damaged: removing the bad
        // envelope restores the exact legacy unlock.
        std::fs::remove_file(envelope_path_for_key(&key_path)).unwrap();
        session.unlock(&key_path, Some(PASS)).unwrap();
        assert!(session.is_unlocked());
        assert!(session_vmk(&session).is_none());
        let _ = priv_key;
    }

    #[cfg(unix)]
    #[test]
    fn broken_symlink_envelope_fails_closed() {
        let dir = tempdir().unwrap();
        let (key_path, _, _) = write_test_key(dir.path());
        // Dangling symlink at the envelope path: symlink_metadata sees it,
        // so this must fail closed rather than select v1.
        std::os::unix::fs::symlink(
            dir.path().join("does-not-exist.vmk"),
            envelope_path_for_key(&key_path),
        )
        .unwrap();

        let session = Session::new();
        assert!(session.unlock(&key_path, Some(PASS)).is_err());
        assert_fully_locked(&session);
    }

    #[test]
    fn wrong_vmk_derived_key_fails_and_preserves_database() {
        let dir = tempdir().unwrap();
        let (key_path, priv_key, pub_key) = write_test_key(dir.path());
        let vmk = crate::crypto::vmk::generate_vmk();
        let salt = crate::crypto::vmk::generate_db_salt();
        write_test_envelope(&key_path, &priv_key, &pub_key, &vmk, &salt);
        let env_path = envelope_path_for_key(&key_path);
        let original_bytes = std::fs::read(&env_path).unwrap();

        let session = Session::new();
        session.unlock(&key_path, Some(PASS)).unwrap(); // creates v2 DB
        session.lock();

        // Replace envelope with a different VMK (same key + salt): unwrap
        // succeeds but the derived DB key is wrong → open must fail.
        let other_vmk = crate::crypto::vmk::generate_vmk();
        let env2 = crate::crypto::vmk::wrap_vmk(&other_vmk, &pub_key, &salt).unwrap();
        crate::crypto::vmk::write_envelope_atomic(&env_path, &env2, &other_vmk, &priv_key, true)
            .unwrap();

        assert!(session.unlock(&key_path, Some(PASS)).is_err());
        assert_fully_locked(&session);

        // Restore the correct envelope: DB still opens (nothing migrated).
        std::fs::write(&env_path, &original_bytes).unwrap();
        session.unlock(&key_path, Some(PASS)).unwrap();
        assert_eq!(&session_vmk(&session).unwrap()[..], &vmk[..]);
    }

    #[test]
    fn expiry_and_lock_drop_vmk_access() {
        let dir = tempdir().unwrap();
        let (key_path, priv_key, pub_key) = write_test_key(dir.path());
        let vmk = crate::crypto::vmk::generate_vmk();
        write_test_envelope(
            &key_path,
            &priv_key,
            &pub_key,
            &vmk,
            &crate::crypto::vmk::generate_db_salt(),
        );

        let session = Session::new();
        session.unlock(&key_path, Some(PASS)).unwrap();
        assert!(session_vmk(&session).is_some());

        // Expiry: no usable accessors (and there is no VMK getter at all).
        session.set_idle_timeout(Duration::ZERO);
        assert!(!session.is_unlocked());
        assert!(session.private_key().is_err());
        assert!(session.database().is_none());

        // Lock drops the VMK and handles outright.
        session.lock();
        assert!(session_vmk(&session).is_none());
        assert_fully_locked(&session);
    }

    #[test]
    fn failed_reunlock_clears_previous_vmk() {
        let dir = tempdir().unwrap();
        let (key_path, priv_key, pub_key) = write_test_key(dir.path());
        let vmk = crate::crypto::vmk::generate_vmk();
        write_test_envelope(
            &key_path,
            &priv_key,
            &pub_key,
            &vmk,
            &crate::crypto::vmk::generate_db_salt(),
        );

        let session = Session::new();
        session.unlock(&key_path, Some(PASS)).unwrap();
        assert!(session_vmk(&session).is_some());

        // Failed re-unlock (wrong passphrase) must not retain anything.
        assert!(session.unlock(&key_path, Some("wrong_passphrase")).is_err());
        assert_fully_locked(&session);
    }

    #[test]
    fn repeated_unlock_replaces_vmk_and_v1_switch_clears_it() {
        let dir = tempdir().unwrap();
        let (key_path, priv_key, pub_key) = write_test_key(dir.path());
        let vmk = crate::crypto::vmk::generate_vmk();
        write_test_envelope(
            &key_path,
            &priv_key,
            &pub_key,
            &vmk,
            &crate::crypto::vmk::generate_db_salt(),
        );

        let session = Session::new();
        session.unlock(&key_path, Some(PASS)).unwrap();
        let first = session_vmk(&session).unwrap();
        // Repeated unlock: succeeds, VMK replaced with the same value.
        session.unlock(&key_path, Some(PASS)).unwrap();
        assert_eq!(&session_vmk(&session).unwrap()[..], &first[..]);

        // Switch to a v1-only key (separate dir, no envelope): VMK cleared.
        let dir2 = tempdir().unwrap();
        let (key2, _, _) = write_test_key(dir2.path());
        session.unlock(&key2, Some(PASS)).unwrap();
        assert!(session.is_unlocked());
        assert!(session.database().is_some());
        assert!(session_vmk(&session).is_none());
    }

    #[test]
    fn expiry_clears_material_and_lock_clears_path() {
        let dir = tempdir().unwrap();
        let (key_path, _, _) = write_test_key(dir.path());
        let session = Session::new();
        session.unlock(&key_path, Some(PASS)).unwrap();
        assert!(session.private_key_path().is_some());
        session.set_idle_timeout(Duration::ZERO);
        assert!(!session.is_unlocked());
        let inner = session.inner.lock().unwrap();
        assert!(inner.private_key.is_none());
        assert!(inner.public_key.is_none());
        assert!(inner.private_key_path.is_none());
        assert!(inner.key_fingerprint.is_none());
        assert!(inner.database.is_none());
        assert!(inner.vmk.is_none());
        drop(inner);
        assert!(session.private_key_path().is_none());
        assert!(session.key_fingerprint().is_none());

        let session = Session::new();
        session.unlock(&key_path, Some(PASS)).unwrap();
        session.lock();
        assert!(session.private_key_path().is_none());
        assert!(!session.is_unlocked());
    }
}
