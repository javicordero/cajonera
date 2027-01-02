pub const SCHEMA: &str = "
-- Schema version tracking
CREATE TABLE IF NOT EXISTS schema_meta (
    version INTEGER PRIMARY KEY DEFAULT 2,
    key_fingerprint TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    db_scheme TEXT
);

-- Key metadata (unchanged)
CREATE TABLE IF NOT EXISTS key_metadata (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    fingerprint TEXT NOT NULL UNIQUE,
    format TEXT NOT NULL,
    bits INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    label TEXT
);

-- Vaults: each encrypt/decrypt operation creates a vault record
CREATE TABLE IF NOT EXISTS vaults (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    key_fingerprint TEXT NOT NULL REFERENCES key_metadata(fingerprint),
    root_path TEXT NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('encrypting','complete','failed','decrypted')),
    created_at INTEGER NOT NULL,
    completed_at INTEGER
);

-- Nodes: directory tree structure (preserves full paths, no basename collisions)
CREATE TABLE IF NOT EXISTS nodes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    vault_id INTEGER NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
    parent_id INTEGER REFERENCES nodes(id),          -- NULL = vault root
    kind TEXT NOT NULL CHECK(kind IN ('dir','file')),
    original_name TEXT NOT NULL,
    UNIQUE(vault_id, parent_id, original_name)
);

-- Encrypted files: maps node to stored encrypted file
-- plain_sha256: hex SHA-256 of plaintext at encryption time (NULL on legacy
-- rows). Used to detect truncation/corruption on decrypt; it is corruption
-- detection only, not authentication (the DB itself is SQLCipher-encrypted).
CREATE TABLE IF NOT EXISTS encrypted_files (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    node_id INTEGER NOT NULL UNIQUE REFERENCES nodes(id) ON DELETE CASCADE,
    vault_id INTEGER NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
    stored_name TEXT NOT NULL,
    stored_rel_path TEXT NOT NULL,
    size_bytes INTEGER NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('pending','encrypted','decrypted','failed')),
    key_fingerprint TEXT NOT NULL,
    encrypted_at INTEGER NOT NULL,
    plain_sha256 TEXT,
    UNIQUE(vault_id, stored_rel_path)
);

CREATE TABLE IF NOT EXISTS encrypted_headers (
    node_id INTEGER PRIMARY KEY REFERENCES nodes(id) ON DELETE CASCADE,
    digest BLOB NOT NULL UNIQUE
);

-- Symlinks preserved across folder encrypt/decrypt: node_id of the
-- encrypted placeholder file (whose plaintext is the target bytes) ->
-- original link target (lossy UTF-8 copy; authoritative target bytes are
-- the verified decrypted placeholder content).
CREATE TABLE IF NOT EXISTS symlink_files (
    node_id INTEGER PRIMARY KEY REFERENCES nodes(id) ON DELETE CASCADE,
    vault_id INTEGER NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
    target TEXT NOT NULL
);

-- Operations history (unchanged, but add vault_id)
CREATE TABLE IF NOT EXISTS operations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    vault_id INTEGER REFERENCES vaults(id),
    operation_type TEXT NOT NULL,
    source_path TEXT NOT NULL,
    dest_path TEXT NOT NULL,
    file_count INTEGER NOT NULL,
    bytes_processed INTEGER NOT NULL,
    status TEXT NOT NULL,
    error_message TEXT,
    started_at INTEGER NOT NULL,
    completed_at INTEGER
);

-- Application settings (unchanged)
CREATE TABLE IF NOT EXISTS application_settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- Indexes
CREATE INDEX IF NOT EXISTS idx_vaults_key ON vaults(key_fingerprint);
CREATE INDEX IF NOT EXISTS idx_vaults_status ON vaults(status);
CREATE INDEX IF NOT EXISTS idx_nodes_parent ON nodes(parent_id);
CREATE INDEX IF NOT EXISTS idx_nodes_vault ON nodes(vault_id);
CREATE INDEX IF NOT EXISTS idx_encrypted_files_vault ON encrypted_files(vault_id);
CREATE INDEX IF NOT EXISTS idx_encrypted_files_state ON encrypted_files(state);
CREATE INDEX IF NOT EXISTS idx_operations_vault ON operations(vault_id);
CREATE INDEX IF NOT EXISTS idx_operations_type ON operations(operation_type);
CREATE INDEX IF NOT EXISTS idx_operations_started ON operations(started_at);
CREATE INDEX IF NOT EXISTS idx_key_metadata_fp ON key_metadata(fingerprint);
-- Lookup indexes for decrypt: per-file stored-name lookups otherwise scan
-- the whole encrypted_files table (hundreds of thousands of rows in
-- long-lived DBs), which dominated decrypt time at 23k-file scale.
CREATE INDEX IF NOT EXISTS idx_encrypted_files_lookup ON encrypted_files(key_fingerprint, stored_name, state, encrypted_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_vaults_root_lookup ON vaults(key_fingerprint, root_path, status);
";

pub const SCHEMA_VERSION: i64 = 2;
