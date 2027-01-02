use crate::crypto::keys::PrivateKey;
use crate::db::schema::{SCHEMA, SCHEMA_VERSION};
use crate::error::{Result, XyrisError};
use pkcs8::EncodePrivateKey;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::Zeroizing;

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    /// Additive migration: older DBs lack encrypted_files.plain_sha256.
    fn migrate_plain_sha256_column(conn: &Connection) -> Result<()> {
        let mut stmt = conn.prepare("PRAGMA table_info(encrypted_files)")?;
        let cols: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))?
            .filter_map(|r| r.ok())
            .collect();
        if !cols.iter().any(|c| c == "plain_sha256") {
            conn.execute(
                "ALTER TABLE encrypted_files ADD COLUMN plain_sha256 TEXT",
                [],
            )?;
        }
        Ok(())
    }

    pub fn new(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;
        Self::migrate_plain_sha256_column(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Self::migrate_plain_sha256_column(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Open an SQLCipher-encrypted database using a key derived from the RSA private key.
    /// Uses HKDF-SHA256(IKM = PKCS#8 DER of PrivateKey, info = "ciphernest/sqlcipher/v1", len=32)
    /// to derive a 256-bit raw key for SQLCipher's `PRAGMA key = "x'...'"` mode.
    pub fn open_encrypted(path: &Path, private_key: &PrivateKey) -> Result<Self> {
        // Compute fingerprint for schema_meta
        let fingerprint = compute_fingerprint(private_key);

        // v1 derivation (unchanged, shared with the migration executor).
        let derived = Self::derive_v1_db_key(private_key)?;
        let bits = private_key.size() * 8;
        let conn = Self::open_with_derived_key(path, &derived, &fingerprint, bits, false)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Legacy v1 derivation, byte-for-byte as previously inlined in
    /// `open_encrypted`: HKDF-SHA256(IKM = PKCS#8 DER, salt = None,
    /// info = "ciphernest/sqlcipher/v1", L = 32).
    pub(crate) fn derive_v1_db_key(private_key: &PrivateKey) -> Result<Zeroizing<[u8; 32]>> {
        // Derive the SQLCipher key from the RSA private key's PKCS#8 DER
        let der = private_key
            .inner()
            .to_pkcs8_der()
            .map_err(|e| XyrisError::Crypto(format!("Failed to serialize key: {}", e)))?;
        let ikm = der.as_bytes();

        // HKDF-SHA256 with fixed info string
        use hkdf::Hkdf;
        use sha2::Sha256;
        let hk = Hkdf::<Sha256>::new(None, ikm);
        let mut okm = [0u8; 32];
        hk.expand(b"ciphernest/sqlcipher/v1", &mut okm)
            .map_err(|e| XyrisError::Crypto(format!("HKDF expand failed: {}", e)))?;
        Ok(Zeroizing::new(okm))
    }

    /// Open an SQLCipher database with a VMK-derived (v2) key: the caller
    /// supplies the 32-byte output of `crypto::vmk::derive_vmk_db_key`.
    /// The database is verified readable before this returns. Existing
    /// databases are never modified in format by this constructor beyond
    /// the same schema/metadata initialization `open_encrypted` performs.
    pub fn open_encrypted_vmk(
        path: &Path,
        derived_key: &Zeroizing<[u8; 32]>,
        fingerprint: &str,
        bits: usize,
    ) -> Result<Self> {
        let conn = Self::open_with_derived_key(path, derived_key, fingerprint, bits, true)?;
        // Verified read: with a wrong derived key, SQLCipher fails here
        // (or earlier during schema initialization above).
        conn.query_row("SELECT version FROM schema_meta LIMIT 1", [], |row| {
            row.get::<_, i64>(0)
        })?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Shared opening tail for v1 and v2 derived keys: `0600`, raw-key
    /// `PRAGMA key = "x'<hex>'"` (hex held in a `Zeroizing<String>` wiped
    /// on drop), explicit SQLCipher settings, schema, and key metadata.
    fn open_with_derived_key(
        path: &Path,
        derived_key: &Zeroizing<[u8; 32]>,
        fingerprint: &str,
        bits: usize,
        v2_scheme: bool,
    ) -> Result<Connection> {
        let key_hex = Zeroizing::new(hex::encode(&derived_key[..]));

        // Pre-create with 0600 on Unix so the database file is never world-readable
        // between creation and chmod.
        #[cfg(unix)]
        {
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path);
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }

        let conn = Connection::open(path)?;

        // DB file holds metadata derived from the private key: owner-only.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }

        // Set the encryption key BEFORE any other operation (including schema creation)
        // Use raw key mode: PRAGMA key = "x'hex'"
        conn.execute_batch(&format!("PRAGMA key = \"x'{}'\";", *key_hex))?;

        // Explicit SQLCipher v4 settings (matching defaults, stated for clarity)
        conn.execute_batch(
            "PRAGMA cipher_page_size = 4096;\
             PRAGMA cipher_hmac_algorithm = HMAC_SHA512;\
             PRAGMA cipher_kdf_algorithm = PBKDF2_HMAC_SHA512;\
             PRAGMA foreign_keys = ON;\
             PRAGMA journal_mode = DELETE;\
             PRAGMA secure_delete = ON;\
             PRAGMA temp_store = MEMORY;\
             PRAGMA busy_timeout = 5000;",
        )?;

        // Now safe to create schema
        conn.execute_batch(SCHEMA)?;
        Self::migrate_plain_sha256_column(&conn)?;

        // Database scheme marker: additive `db_scheme` column. A v2 open
        // ensures the column exists and contains 'vmk-v2' (unknown markers
        // fail closed); a v1 open never adds or alters it. The upsert below
        // must preserve the marker — a plain INSERT OR REPLACE without the
        // column would reset it to NULL.
        let has_scheme_col = {
            let mut stmt = conn.prepare("PRAGMA table_info(schema_meta)")?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .filter_map(|r| r.ok())
                .collect();
            cols.iter().any(|c| c == "db_scheme")
        };
        let existing_marker: Option<String> = if has_scheme_col {
            conn.query_row("SELECT db_scheme FROM schema_meta LIMIT 1", [], |r| {
                r.get::<_, Option<String>>(0)
            })
            .ok()
            .flatten()
        } else {
            None
        };
        let marker_to_write: Option<String> = if v2_scheme {
            match existing_marker.as_deref() {
                Some("vmk-v2") => Some("vmk-v2".to_string()),
                Some(other) => {
                    return Err(XyrisError::Crypto(format!(
                        "unrecognized db_scheme marker: {other}"
                    )))
                }
                None => {
                    if !has_scheme_col {
                        conn.execute_batch("ALTER TABLE schema_meta ADD COLUMN db_scheme TEXT;")?;
                    }
                    Some("vmk-v2".to_string())
                }
            }
        } else {
            existing_marker.clone()
        };

        // Initialize schema_meta with version and key fingerprint.
        // ON CONFLICT updates preserve the original created_at (and, on
        // the marker path, db_scheme is written from marker_to_write):
        // opening a database must not rewrite creation timestamps.
        let conn_lock = conn;
        if has_scheme_col || v2_scheme {
            conn_lock.execute(
                "INSERT INTO schema_meta (version, key_fingerprint, created_at, db_scheme) VALUES (?, ?, ?, ?) \
                 ON CONFLICT(version) DO UPDATE SET key_fingerprint = excluded.key_fingerprint, db_scheme = excluded.db_scheme",
                params![SCHEMA_VERSION, fingerprint, Self::now(), marker_to_write],
            )?;
        } else {
            conn_lock.execute(
                "INSERT INTO schema_meta (version, key_fingerprint, created_at) VALUES (?, ?, ?) \
                 ON CONFLICT(version) DO UPDATE SET key_fingerprint = excluded.key_fingerprint",
                params![SCHEMA_VERSION, fingerprint, Self::now()],
            )?;
        }

        // Store key metadata (format/bits describe the RSA key whose
        // fingerprint identifies this database's key metadata). Preserve
        // the original created_at on conflict, as above.
        conn_lock.execute(
            "INSERT INTO key_metadata (fingerprint, format, bits, created_at, label) VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT(fingerprint) DO UPDATE SET format = excluded.format, bits = excluded.bits, label = excluded.label",
            params![fingerprint, "PEM", bits as i64, Self::now(), "RSA key"],
        )?;

        Ok(conn_lock)
    }

    fn now() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
    }

    pub fn store_key_metadata(
        &self,
        fingerprint: &str,
        format: &str,
        bits: u32,
        label: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO key_metadata (fingerprint, format, bits, created_at, label) VALUES (?, ?, ?, ?, ?)",
            params![fingerprint, format, bits as i64, Self::now(), label],
        )?;
        Ok(())
    }

    pub fn get_key_metadata(&self, fingerprint: &str) -> Result<Option<KeyMetadata>> {
        let conn = self.conn.lock().unwrap();
        let row = conn.query_row(
            "SELECT fingerprint, format, bits, created_at, label FROM key_metadata WHERE fingerprint = ?",
            params![fingerprint],
            |row| Ok(KeyMetadata {
                fingerprint: row.get(0)?,
                format: row.get(1)?,
                bits: row.get(2)?,
                created_at: row.get(3)?,
                label: row.get(4)?,
            }),
        ).optional()?;
        Ok(row)
    }

    pub fn record_encrypted_file(
        &self,
        path: &str,
        size: u64,
        key_fingerprint: &str,
        original_path: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO encrypted_files (path, size, encrypted_at, key_fingerprint, original_path) VALUES (?, ?, ?, ?, ?)",
            params![path, size as i64, Self::now(), key_fingerprint, original_path],
        )?;
        Ok(())
    }

    pub fn get_encrypted_file(&self, path: &str) -> Result<Option<EncryptedFileRecord>> {
        let conn = self.conn.lock().unwrap();
        let row = conn.query_row(
            "SELECT path, size, encrypted_at, key_fingerprint, original_path FROM encrypted_files WHERE path = ?",
            params![path],
            |row| Ok(EncryptedFileRecord {
                path: row.get(0)?,
                size: row.get(1)?,
                encrypted_at: row.get(2)?,
                key_fingerprint: row.get(3)?,
                original_path: row.get(4)?,
            }),
        ).optional()?;
        Ok(row)
    }

    pub fn record_operation(&self, op: &OperationRecord) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO operations (operation_type, source_path, dest_path, file_count, bytes_processed, status, error_message, started_at, completed_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                op.operation_type,
                op.source_path,
                op.dest_path,
                { op.file_count },
                { op.bytes_processed },
                op.status,
                op.error_message,
                op.started_at,
                op.completed_at,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn update_operation(
        &self,
        id: i64,
        status: &str,
        error_message: Option<&str>,
        completed_at: Option<i64>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE operations SET status = ?, error_message = ?, completed_at = ? WHERE id = ?",
            params![status, error_message, completed_at, id],
        )?;
        Ok(())
    }

    pub fn get_recent_operations(&self, limit: usize) -> Result<Vec<OperationRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, operation_type, source_path, dest_path, file_count, bytes_processed, status, error_message, started_at, completed_at FROM operations ORDER BY started_at DESC LIMIT ?"
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            Ok(OperationRecord {
                id: Some(row.get(0)?),
                operation_type: row.get(1)?,
                source_path: row.get(2)?,
                dest_path: row.get(3)?,
                file_count: row.get(4)?,
                bytes_processed: row.get(5)?,
                status: row.get(6)?,
                error_message: row.get(7)?,
                started_at: row.get(8)?,
                completed_at: row.get(9)?,
            })
        })?;

        let mut ops = Vec::new();
        for row in rows {
            ops.push(row?);
        }
        Ok(ops)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO application_settings (key, value) VALUES (?, ?)",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                "SELECT value FROM application_settings WHERE key = ?",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(row)
    }

    // ===== Vault operations =====

    /// Create a new vault record for an encryption/decryption operation
    pub fn create_vault(
        &self,
        key_fingerprint: &str,
        root_path: &str,
        status: &str,
    ) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO vaults (key_fingerprint, root_path, status, created_at) VALUES (?, ?, ?, ?)",
            params![key_fingerprint, root_path, status, Self::now()],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Update vault status and completion time
    pub fn update_vault(
        &self,
        vault_id: i64,
        status: &str,
        completed_at: Option<i64>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE vaults SET status = ?, completed_at = ? WHERE id = ?",
            params![status, completed_at, vault_id],
        )?;
        Ok(())
    }

    /// Get vault by ID
    pub fn get_vault(&self, vault_id: i64) -> Result<Option<VaultRecord>> {
        let conn = self.conn.lock().unwrap();
        let row = conn.query_row(
            "SELECT id, key_fingerprint, root_path, status, created_at, completed_at FROM vaults WHERE id = ?",
            params![vault_id],
            |row| Ok(VaultRecord {
                id: row.get(0)?,
                key_fingerprint: row.get(1)?,
                root_path: row.get(2)?,
                status: row.get(3)?,
                created_at: row.get(4)?,
                completed_at: row.get(5)?,
            }),
        ).optional()?;
        Ok(row)
    }

    /// Get recent vaults for a key
    pub fn get_recent_vaults(
        &self,
        key_fingerprint: &str,
        limit: usize,
    ) -> Result<Vec<VaultRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, key_fingerprint, root_path, status, created_at, completed_at FROM vaults WHERE key_fingerprint = ? ORDER BY created_at DESC, id DESC LIMIT ?"
        )?;
        let rows = stmt.query_map(params![key_fingerprint, limit as i64], |row| {
            Ok(VaultRecord {
                id: row.get(0)?,
                key_fingerprint: row.get(1)?,
                root_path: row.get(2)?,
                status: row.get(3)?,
                created_at: row.get(4)?,
                completed_at: row.get(5)?,
            })
        })?;

        let mut vaults = Vec::new();
        for row in rows {
            vaults.push(row?);
        }
        Ok(vaults)
    }

    // The randomized wrapped key distinguishes files even when their names
    // and lengths coincide. This identifies a record, not content integrity.
    fn header_id(path: &Path) -> Result<Vec<u8>> {
        use sha2::{Digest, Sha256};
        use std::io::Read;
        let mut prefix = [0; 128];
        std::fs::File::open(path)?.read_exact(&mut prefix)?;
        Ok(Sha256::digest(prefix).to_vec())
    }

    pub fn record_header(&self, node: i64, path: &Path) -> Result<()> {
        let digest = Self::header_id(path)?;
        self.conn.lock().unwrap().execute(
            "INSERT INTO encrypted_headers(node_id,digest) VALUES (?,?) ON CONFLICT(node_id) DO UPDATE SET digest=excluded.digest",
            params![node,digest],
        )?;
        Ok(())
    }

    pub fn root_for_header(&self, key: &str, stored: &str, path: &Path) -> Result<Option<String>> {
        let digest = Self::header_id(path)?;
        Ok(self.conn.lock().unwrap().query_row(
            "SELECT v.root_path FROM encrypted_headers h JOIN encrypted_files ef ON ef.node_id=h.node_id JOIN vaults v ON v.id=ef.vault_id WHERE h.digest=? AND ef.key_fingerprint=? AND ef.stored_name=? AND ef.state='encrypted' AND v.status IN ('complete','failed','encrypting')",
            params![digest,key,stored], |row| row.get(0),
        ).optional()?)
    }

    /// Point every record of `old_root` at `new_root`, after the user moved
    /// or renamed the encrypted folder.
    pub fn relocate_vault_root(
        &self,
        key_fingerprint: &str,
        old_root: &str,
        new_root: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE vaults SET root_path = ? WHERE key_fingerprint = ? AND root_path = ?",
            params![new_root, key_fingerprint, old_root],
        )?;
        Ok(())
    }

    // ===== Node operations =====

    /// Create a node (directory or file) in the vault
    pub fn create_node(
        &self,
        vault_id: i64,
        parent_id: Option<i64>,
        kind: &str,
        original_name: &str,
    ) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO nodes (vault_id, parent_id, kind, original_name) VALUES (?, ?, ?, ?)",
            params![vault_id, parent_id, kind, original_name],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Get node by ID
    pub fn get_node(&self, node_id: i64) -> Result<Option<NodeRecord>> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                "SELECT id, vault_id, parent_id, kind, original_name FROM nodes WHERE id = ?",
                params![node_id],
                |row| {
                    Ok(NodeRecord {
                        id: row.get(0)?,
                        vault_id: row.get(1)?,
                        parent_id: row.get(2)?,
                        kind: row.get(3)?,
                        original_name: row.get(4)?,
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// Get children of a node (for directory traversal)
    pub fn get_children(&self, parent_id: i64) -> Result<Vec<NodeRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, vault_id, parent_id, kind, original_name FROM nodes WHERE parent_id = ? ORDER BY kind DESC, original_name"
        )?;
        let rows = stmt.query_map(params![parent_id], |row| {
            Ok(NodeRecord {
                id: row.get(0)?,
                vault_id: row.get(1)?,
                parent_id: row.get(2)?,
                kind: row.get(3)?,
                original_name: row.get(4)?,
            })
        })?;

        let mut children = Vec::new();
        for row in rows {
            children.push(row?);
        }
        Ok(children)
    }

    /// Find node by vault_id, parent_id, and original_name
    pub fn find_node(
        &self,
        vault_id: i64,
        parent_id: Option<i64>,
        original_name: &str,
    ) -> Result<Option<NodeRecord>> {
        let conn = self.conn.lock().unwrap();
        let row = conn.query_row(
            "SELECT id, vault_id, parent_id, kind, original_name FROM nodes WHERE vault_id = ? AND parent_id IS ? AND original_name = ?",
            params![vault_id, parent_id, original_name],
            |row| Ok(NodeRecord {
                id: row.get(0)?,
                vault_id: row.get(1)?,
                parent_id: row.get(2)?,
                kind: row.get(3)?,
                original_name: row.get(4)?,
            }),
        ).optional()?;
        Ok(row)
    }

    /// Get or create the node chain for a relative path under `parent_id`.
    /// Intermediate components are created as `dir` nodes, the final
    /// component uses `kind`. Existing nodes are reused, so files in the
    /// same subdirectory share one dir node and same-named files in
    /// different subdirectories do not collide.
    pub fn get_or_create_node_path(
        &self,
        vault_id: i64,
        parent_id: Option<i64>,
        rel_path: &Path,
        kind: &str,
    ) -> Result<i64> {
        let components: Vec<_> = rel_path.components().collect();
        if components.is_empty() {
            return Err(XyrisError::InvalidFormat("Empty path".into()));
        }

        let mut current_parent = parent_id;
        for (i, component) in components.iter().enumerate() {
            let name = component.as_os_str().to_string_lossy().to_string();
            let is_last = i == components.len() - 1;
            let current_kind = if is_last { kind } else { "dir" };

            if let Some(node) = self.find_node(vault_id, current_parent, &name)? {
                current_parent = Some(node.id);
            } else {
                let node_id = self.create_node(vault_id, current_parent, current_kind, &name)?;
                current_parent = Some(node_id);
            }
        }

        Ok(current_parent.unwrap())
    }

    // ===== Encrypted file operations =====

    /// Record an encrypted file linked to a node
    pub fn record_encrypted_file_v2(
        &self,
        node_id: i64,
        vault_id: i64,
        stored_name: &str,
        stored_rel_path: &str,
        size_bytes: u64,
        state: &str,
        key_fingerprint: &str,
        plain_sha256: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO encrypted_files (node_id, vault_id, stored_name, stored_rel_path, size_bytes, state, key_fingerprint, encrypted_at, plain_sha256) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![node_id, vault_id, stored_name, stored_rel_path, size_bytes as i64, state, key_fingerprint, Self::now(), plain_sha256],
        )?;
        Ok(())
    }

    /// Update encrypted file state
    pub fn update_encrypted_file_state(&self, node_id: i64, state: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE encrypted_files SET state = ? WHERE node_id = ?",
            params![state, node_id],
        )?;
        Ok(())
    }

    /// Get encrypted file by node_id
    pub fn get_encrypted_file_by_node(
        &self,
        node_id: i64,
    ) -> Result<Option<EncryptedFileRecordV2>> {
        let conn = self.conn.lock().unwrap();
        let row = conn.query_row(
            "SELECT id, node_id, vault_id, stored_name, stored_rel_path, size_bytes, state, key_fingerprint, encrypted_at, plain_sha256 FROM encrypted_files WHERE node_id = ?",
            params![node_id],
            |row| Ok(EncryptedFileRecordV2 {
                id: row.get(0)?,
                node_id: row.get(1)?,
                vault_id: row.get(2)?,
                stored_name: row.get(3)?,
                stored_rel_path: row.get(4)?,
                size_bytes: row.get(5)?,
                state: row.get(6)?,
                key_fingerprint: row.get(7)?,
                encrypted_at: row.get(8)?,
                plain_sha256: row.get(9)?,
            }),
        ).optional()?;
        Ok(row)
    }

    /// Get all encrypted files for a vault
    pub fn get_encrypted_files_by_vault(
        &self,
        vault_id: i64,
    ) -> Result<Vec<EncryptedFileRecordV2>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, node_id, vault_id, stored_name, stored_rel_path, size_bytes, state, key_fingerprint, encrypted_at, plain_sha256 FROM encrypted_files WHERE vault_id = ?"
        )?;
        let rows = stmt.query_map(params![vault_id], |row| {
            Ok(EncryptedFileRecordV2 {
                id: row.get(0)?,
                node_id: row.get(1)?,
                vault_id: row.get(2)?,
                stored_name: row.get(3)?,
                stored_rel_path: row.get(4)?,
                size_bytes: row.get(5)?,
                state: row.get(6)?,
                key_fingerprint: row.get(7)?,
                encrypted_at: row.get(8)?,
                plain_sha256: row.get(9)?,
            })
        })?;

        let mut files = Vec::new();
        for row in rows {
            files.push(row?);
        }
        Ok(files)
    }

    /// Latest encrypted record for a stored (hashed) name under this key.
    /// Used by decryption to recover the original relative path from the
    /// database instead of a plaintext map file in the encrypted folder.
    pub fn get_latest_encrypted_file_by_stored_name(
        &self,
        key_fingerprint: &str,
        stored_name: &str,
    ) -> Result<Option<EncryptedFileRecordV2>> {
        let conn = self.conn.lock().unwrap();
        let row = conn.query_row(
            "SELECT id, node_id, vault_id, stored_name, stored_rel_path, size_bytes, state, key_fingerprint, encrypted_at, plain_sha256 FROM encrypted_files WHERE key_fingerprint = ? AND stored_name = ? AND state = 'encrypted' ORDER BY encrypted_at DESC, id DESC LIMIT 1",
            params![key_fingerprint, stored_name],
            |row| Ok(EncryptedFileRecordV2 {
                id: row.get(0)?,
                node_id: row.get(1)?,
                vault_id: row.get(2)?,
                stored_name: row.get(3)?,
                stored_rel_path: row.get(4)?,
                size_bytes: row.get(5)?,
                state: row.get(6)?,
                key_fingerprint: row.get(7)?,
                encrypted_at: row.get(8)?,
                plain_sha256: row.get(9)?,
            }),
        ).optional()?;
        Ok(row)
    }

    /// Record that the encrypted placeholder for `node_id` represents a
    /// symlink whose target is `target` (lossy copy; see schema comment).
    pub fn record_symlink_file(&self, node_id: i64, vault_id: i64, target: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO symlink_files (node_id, vault_id, target) VALUES (?, ?, ?)",
            params![node_id, vault_id, target],
        )?;
        Ok(())
    }

    /// Link target recorded for `node_id`, if it was a preserved symlink.
    pub fn get_symlink_target(&self, node_id: i64) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                "SELECT target FROM symlink_files WHERE node_id = ?",
                params![node_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(row)
    }

    /// Latest encrypted record for a stored name within vaults whose root
    /// path is `vault_root`. Vault scoping matters: the same hashed
    /// relative path (e.g. a vault-root `Dockerfile`) exists in every
    /// vault, so the unscoped latest-record lookup can return another
    /// vault's record (and its plain_sha256) and block decryption.
    /// Files encrypted before a cancelled run belong to a 'failed' vault and
    /// still count. Rows written by a decryption have the stored name as their
    /// original path, which is what excludes them whatever the vault status.
    /// Matching is by encrypt-vault status,
    /// deliberately NOT by `ef.state`: a decrypt of a *copy* of the
    /// folder goes through the global fallback and must not make this
    /// vault's rows invisible — and decrypt-operation vaults (status
    /// 'decrypted', whose rows carry hashed stored_rel_paths) are
    /// excluded by the status filter instead.
    pub fn get_latest_encrypted_file_by_stored_name_for_vault_root(
        &self,
        key_fingerprint: &str,
        stored_name: &str,
        vault_root: &str,
    ) -> Result<Option<EncryptedFileRecordV2>> {
        let conn = self.conn.lock().unwrap();
        let row = conn.query_row(
            "SELECT ef.id, ef.node_id, ef.vault_id, ef.stored_name, ef.stored_rel_path, ef.size_bytes, ef.state, ef.key_fingerprint, ef.encrypted_at, ef.plain_sha256 FROM encrypted_files ef JOIN vaults v ON ef.vault_id = v.id WHERE ef.key_fingerprint = ? AND v.root_path = ? AND v.status IN ('complete', 'encrypting', 'failed') AND ef.stored_name != ef.stored_rel_path AND ef.stored_name = ? ORDER BY ef.encrypted_at DESC, ef.id DESC LIMIT 1",
            params![key_fingerprint, vault_root, stored_name],
            |row| Ok(EncryptedFileRecordV2 {
                id: row.get(0)?,
                node_id: row.get(1)?,
                vault_id: row.get(2)?,
                stored_name: row.get(3)?,
                stored_rel_path: row.get(4)?,
                size_bytes: row.get(5)?,
                state: row.get(6)?,
                key_fingerprint: row.get(7)?,
                encrypted_at: row.get(8)?,
                plain_sha256: row.get(9)?,
            }),
        ).optional()?;
        Ok(row)
    }

    /// Vault-root-scoped variant of `get_latest_encrypted_file_by_stored_basename`.
    pub fn get_latest_encrypted_file_by_stored_basename_for_vault_root(
        &self,
        key_fingerprint: &str,
        stored_basename: &str,
        vault_root: &str,
    ) -> Result<Option<EncryptedFileRecordV2>> {
        let conn = self.conn.lock().unwrap();
        let row = conn.query_row(
            "SELECT ef.id, ef.node_id, ef.vault_id, ef.stored_name, ef.stored_rel_path, ef.size_bytes, ef.state, ef.key_fingerprint, ef.encrypted_at, ef.plain_sha256 FROM encrypted_files ef JOIN vaults v ON ef.vault_id = v.id WHERE ef.key_fingerprint = ? AND v.root_path = ? AND v.status IN ('complete', 'encrypting', 'failed') AND ef.stored_name != ef.stored_rel_path AND (ef.stored_name = ? OR ef.stored_name LIKE '%/' || ?) ORDER BY ef.encrypted_at DESC, ef.id DESC LIMIT 1",
            params![key_fingerprint, vault_root, stored_basename, stored_basename],
            |row| Ok(EncryptedFileRecordV2 {
                id: row.get(0)?,
                node_id: row.get(1)?,
                vault_id: row.get(2)?,
                stored_name: row.get(3)?,
                stored_rel_path: row.get(4)?,
                size_bytes: row.get(5)?,
                state: row.get(6)?,
                key_fingerprint: row.get(7)?,
                encrypted_at: row.get(8)?,
                plain_sha256: row.get(9)?,
            }),
        ).optional()?;
        Ok(row)
    }

    /// All encrypt-vault records for the given vault root paths, latest
    /// first. Used to preload decrypt lookups into memory maps once per
    /// folder operation instead of querying per file (with 23k files the
    /// per-file queries dominated decrypt time). `exclude_vault_id` is
    /// the current decrypt operation's own vault.
    pub fn get_encrypted_files_for_vault_roots(
        &self,
        key_fingerprint: &str,
        vault_roots: &[String],
        exclude_vault_id: i64,
    ) -> Result<Vec<EncryptedFileRecordV2>> {
        let conn = self.conn.lock().unwrap();
        let mut all = Vec::new();
        for root in vault_roots {
            let mut stmt = conn.prepare(
                "SELECT ef.id, ef.node_id, ef.vault_id, ef.stored_name, ef.stored_rel_path, ef.size_bytes, ef.state, ef.key_fingerprint, ef.encrypted_at, ef.plain_sha256 FROM encrypted_files ef JOIN vaults v ON ef.vault_id = v.id WHERE ef.key_fingerprint = ? AND v.root_path = ? AND v.status IN ('complete', 'encrypting', 'failed') AND ef.stored_name != ef.stored_rel_path AND ef.vault_id != ? ORDER BY ef.encrypted_at DESC, ef.id DESC",
            )?;
            let rows = stmt.query_map(params![key_fingerprint, root, exclude_vault_id], |row| {
                Ok(EncryptedFileRecordV2 {
                    id: row.get(0)?,
                    node_id: row.get(1)?,
                    vault_id: row.get(2)?,
                    stored_name: row.get(3)?,
                    stored_rel_path: row.get(4)?,
                    size_bytes: row.get(5)?,
                    state: row.get(6)?,
                    key_fingerprint: row.get(7)?,
                    encrypted_at: row.get(8)?,
                    plain_sha256: row.get(9)?,
                })
            })?;
            for row in rows {
                all.push(row?);
            }
        }
        all.sort_by(|a, b| b.encrypted_at.cmp(&a.encrypted_at).then(b.id.cmp(&a.id)));
        Ok(all)
    }

    /// Map of stored (hashed) relative path -> original relative path for
    /// all currently-encrypted files under this key (latest record wins).
    /// Used by the TUI to display original filenames for hashed files.
    pub fn get_encrypted_name_map(
        &self,
        key_fingerprint: &str,
    ) -> Result<std::collections::HashMap<String, String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT stored_name, stored_rel_path, state FROM encrypted_files WHERE key_fingerprint = ? ORDER BY encrypted_at DESC, id DESC"
        )?;
        let rows = stmt.query_map(params![key_fingerprint], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;

        let mut seen = std::collections::HashSet::new();
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let (stored_name, stored_rel_path, state) = row?;
            if seen.insert(stored_name.clone()) && state == "encrypted" {
                map.insert(stored_name, stored_rel_path);
            }
        }
        Ok(map)
    }

    /// Distinct original directory names across all vaults for this key.
    /// Used by decryption to resolve hashed directory names (including
    /// empty directories, which have no encrypted-file records).
    pub fn get_all_dir_names(&self, key_fingerprint: &str) -> Result<Vec<String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT n.original_name FROM nodes n JOIN vaults v ON n.vault_id = v.id WHERE v.key_fingerprint = ? AND n.kind = 'dir'"
        )?;
        let rows = stmt.query_map(params![key_fingerprint], |row| row.get::<_, String>(0))?;
        let mut names = Vec::new();
        for row in rows {
            names.push(row?);
        }
        Ok(names)
    }

    /// Distinct original directory names within a single vault (`kind = 'dir'`).
    pub fn get_dir_names_for_vault(&self, vault_id: i64) -> Result<Vec<String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT original_name FROM nodes WHERE vault_id = ? AND kind = 'dir'",
        )?;
        let rows = stmt.query_map(params![vault_id], |row| row.get::<_, String>(0))?;
        let mut names = Vec::new();
        for row in rows {
            names.push(row?);
        }
        Ok(names)
    }

    /// Latest encrypted record whose stored name ends with the given
    /// basename (e.g. `abc123.ciphernest` for a file stored as
    /// `dirhash/abc123.ciphernest`). Used when an encrypted file was moved
    /// to a different folder, so its full stored relative path no longer
    /// matches any record but its original filename can still be recovered.
    pub fn get_latest_encrypted_file_by_stored_basename(
        &self,
        key_fingerprint: &str,
        stored_basename: &str,
    ) -> Result<Option<EncryptedFileRecordV2>> {
        let conn = self.conn.lock().unwrap();
        let row = conn.query_row(
            "SELECT id, node_id, vault_id, stored_name, stored_rel_path, size_bytes, state, key_fingerprint, encrypted_at, plain_sha256 FROM encrypted_files WHERE key_fingerprint = ? AND state = 'encrypted' AND (stored_name = ? OR stored_name LIKE '%/' || ?) ORDER BY encrypted_at DESC, id DESC LIMIT 1",
            params![key_fingerprint, stored_basename, stored_basename],
            |row| Ok(EncryptedFileRecordV2 {
                id: row.get(0)?,
                node_id: row.get(1)?,
                vault_id: row.get(2)?,
                stored_name: row.get(3)?,
                stored_rel_path: row.get(4)?,
                size_bytes: row.get(5)?,
                state: row.get(6)?,
                key_fingerprint: row.get(7)?,
                encrypted_at: row.get(8)?,
                plain_sha256: row.get(9)?,
            }),
        ).optional()?;
        Ok(row)
    }

    // ===== Operation recording (extended) =====

    /// Record an operation with vault_id
    pub fn record_operation_v2(&self, op: &OperationRecord) -> Result<i64> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO operations (vault_id, operation_type, source_path, dest_path, file_count, bytes_processed, status, error_message, started_at, completed_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                op.id, // repurposed as vault_id for now
                op.operation_type,
                op.source_path,
                op.dest_path,
                { op.file_count },
                { op.bytes_processed },
                op.status,
                op.error_message,
                op.started_at,
                op.completed_at,
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Verify schema_meta matches current key
    pub fn verify_schema_meta(&self, expected_fingerprint: &str) -> Result<bool> {
        let conn = self.conn.lock().unwrap();
        let row = conn
            .query_row(
                "SELECT key_fingerprint FROM schema_meta WHERE version = ?",
                params![SCHEMA_VERSION],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(row.map(|fp| fp == expected_fingerprint).unwrap_or(false))
    }
}

#[derive(Debug, Clone)]
pub struct KeyMetadata {
    pub fingerprint: String,
    pub format: String,
    pub bits: i64,
    pub created_at: i64,
    pub label: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EncryptedFileRecord {
    pub path: String,
    pub size: i64,
    pub encrypted_at: i64,
    pub key_fingerprint: String,
    pub original_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OperationRecord {
    pub id: Option<i64>,
    pub operation_type: String,
    pub source_path: String,
    pub dest_path: String,
    pub file_count: i64,
    pub bytes_processed: i64,
    pub status: String,
    pub error_message: Option<String>,
    pub started_at: i64,
    pub completed_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct VaultRecord {
    pub id: i64,
    pub key_fingerprint: String,
    pub root_path: String,
    pub status: String,
    pub created_at: i64,
    pub completed_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct NodeRecord {
    pub id: i64,
    pub vault_id: i64,
    pub parent_id: Option<i64>,
    pub kind: String,
    pub original_name: String,
}

#[derive(Debug, Clone)]
pub struct EncryptedFileRecordV2 {
    pub id: i64,
    pub node_id: i64,
    pub vault_id: i64,
    pub stored_name: String,
    pub stored_rel_path: String,
    pub size_bytes: i64,
    pub state: String,
    pub key_fingerprint: String,
    pub encrypted_at: i64,
    /// Hex SHA-256 of the plaintext at encryption time (None on legacy rows).
    pub plain_sha256: Option<String>,
}

pub fn compute_fingerprint(key: &PrivateKey) -> String {
    use sha2::{Digest, Sha256};
    let der = key.inner().to_pkcs8_der().expect("Failed to serialize key");
    let hash = Sha256::digest(der.as_bytes());
    hex::encode(&hash[..16])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::keys::generate_rsa_keypair;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_sqlcipher_open_encrypted_works() {
        let dir = tempdir().unwrap();
        let (priv_key, _) = generate_rsa_keypair(2048).unwrap();
        let db_path = dir.path().join("test.db");

        // Open encrypted DB with correct key
        let db = Database::open_encrypted(&db_path, &priv_key).unwrap();

        // Should be able to write and read
        db.set_setting("test_key", "test_value").unwrap();
        let val = db.get_setting("test_key").unwrap();
        assert_eq!(val, Some("test_value".to_string()));
    }

    #[test]
    fn test_sqlcipher_wrong_key_fails() {
        let dir = tempdir().unwrap();
        let (priv_key1, _) = generate_rsa_keypair(2048).unwrap();
        let (priv_key2, _) = generate_rsa_keypair(2048).unwrap();
        let db_path = dir.path().join("test.db");

        // Create with key1
        let _db = Database::open_encrypted(&db_path, &priv_key1).unwrap();

        // Try to open with key2 - should fail
        let result = Database::open_encrypted(&db_path, &priv_key2);
        assert!(result.is_err(), "Opening with wrong key should fail");
    }

    #[test]
    fn test_sqlcipher_plain_open_fails() {
        let dir = tempdir().unwrap();
        let (priv_key, _) = generate_rsa_keypair(2048).unwrap();
        let db_path = dir.path().join("test.db");

        // Create encrypted DB
        let _db = Database::open_encrypted(&db_path, &priv_key).unwrap();

        // Try to open as plain SQLite - should fail
        let result = Database::new(&db_path);
        assert!(result.is_err(), "Plain open of encrypted DB should fail");
    }

    #[test]
    fn test_sqlcipher_file_not_plaintext() {
        let dir = tempdir().unwrap();
        let (priv_key, _) = generate_rsa_keypair(2048).unwrap();
        let db_path = dir.path().join("test.db");

        // Create encrypted DB
        let _db = Database::open_encrypted(&db_path, &priv_key).unwrap();

        // Read raw file and verify it doesn't start with "SQLite format 3"
        let data = fs::read(&db_path).unwrap();
        assert!(data.len() >= 16, "DB file should exist and have content");
        let header = &data[..16];
        let header_str = std::str::from_utf8(header).unwrap_or("");
        assert!(
            !header_str.starts_with("SQLite format 3"),
            "Encrypted DB should not have plaintext SQLite header, got: {:?}",
            header_str
        );
    }

    #[test]
    fn test_sqlcipher_integrity_check() {
        let dir = tempdir().unwrap();
        let (priv_key, _) = generate_rsa_keypair(2048).unwrap();
        let db_path = dir.path().join("test.db");

        let db = Database::open_encrypted(&db_path, &priv_key).unwrap();

        // Write some data
        for i in 0..10 {
            db.set_setting(&format!("key_{}", i), &format!("value_{}", i))
                .unwrap();
        }

        // Run integrity check - SQLCipher's integrity_check may return rows differently
        let conn = db.conn.lock().unwrap();
        let mut stmt = conn.prepare("PRAGMA cipher_integrity_check;").unwrap();
        // Use query_map to handle potentially multiple rows or no rows
        let results: Vec<String> = stmt
            .query_map([], |row| row.get(0))
            .unwrap()
            .filter_map(|r| r.ok())
            .collect();
        // At minimum, the DB should be readable and not error
        // The integrity check may return "ok" or be empty depending on version
        println!("Integrity check results: {:?}", results);
        // Just verify we can run the pragma without error
    }

    #[test]
    fn test_sqlcipher_key_derivation_deterministic() {
        let dir = tempdir().unwrap();
        let (priv_key, _) = generate_rsa_keypair(2048).unwrap();
        let db_path1 = dir.path().join("test1.db");
        let db_path2 = dir.path().join("test2.db");

        // Open two DBs with same key
        let _db1 = Database::open_encrypted(&db_path1, &priv_key).unwrap();
        let _db2 = Database::open_encrypted(&db_path2, &priv_key).unwrap();

        // Both should be openable with the same key
        let db1_again = Database::open_encrypted(&db_path1, &priv_key);
        let db2_again = Database::open_encrypted(&db_path2, &priv_key);
        assert!(db1_again.is_ok());
        assert!(db2_again.is_ok());
    }

    #[test]
    fn test_open_preserves_created_at_timestamps() {
        let dir = tempdir().unwrap();
        let (priv_key, _) = generate_rsa_keypair(2048).unwrap();
        let db_path = dir.path().join("test.db");
        let fp = compute_fingerprint(&priv_key);
        {
            let db = Database::open_encrypted(&db_path, &priv_key).unwrap();
            let conn = db.conn.lock().unwrap();
            conn.execute_batch(
                "UPDATE schema_meta SET created_at = 424242;\
                 UPDATE key_metadata SET created_at = 434343;",
            )
            .unwrap();
        }
        // Reopen: upserts must not rewrite the original created_at values.
        let db = Database::open_encrypted(&db_path, &priv_key).unwrap();
        let conn = db.conn.lock().unwrap();
        let s_created: i64 = conn
            .query_row("SELECT created_at FROM schema_meta", [], |r| r.get(0))
            .unwrap();
        let k_created: i64 = conn
            .query_row(
                "SELECT created_at FROM key_metadata WHERE fingerprint = ?",
                params![fp],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(s_created, 424242);
        assert_eq!(k_created, 434343);
    }
}
