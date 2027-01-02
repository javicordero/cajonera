# Vendored ciphernest-core — patch record

This directory is a vendored snapshot of `ciphernest-core` from the
CipherNest repository, consumed by Cajonera as a path dependency
(same pattern as `vendor/rune-settings`). Cajonera uses it
independently of the upstream repository state.

- Upstream repository: https://github.com/mkyeswanth12/CipherNest
- Upstream commit vendored: `fa096c02b7fb797f565bdc54da98eeda067c4e9a`
  ("security updates and fixes2", branch `v0.7.0-security`)
- Upstream contribution: PR #1
  https://github.com/mkyeswanth12/CipherNest/pull/1
  (branch `fix/vault-status-partial-operations`, commit `46a28b3`)

## Modified files (relative to upstream commit)

- `src/fs/operations.rs`
- `src/db/metadata.rs`, `src/db/schema.rs`
- `src/crypto/keys.rs`, `src/crypto/hybrid.rs`, `src/crypto/vmk.rs`
- `src/lib.rs`, `Cargo.toml`
- Removed: `src/ffi.rs` and `build.rs` (the C interface and its header), and
  `src/db/migration.rs` (the v1 database migration). Cajonera uses neither.
- Added: `LICENSE-MIT` and `LICENSE-APACHE`, from the upstream repository root.

## Behavioral changes

1. Folder encryption (`encrypt_folder_impl`):
   - Cancellation is tracked explicitly instead of silently breaking
     the loop.
   - Original-directory removal and legacy rename-map removal now run
     only on full success (`!cancelled && failed_files.is_empty()`).
   - The vault row is updated to `complete` only on full success;
     cancelled or partially failed operations record `failed`
     (an existing schema status), keeping the vault retryable.
2. Folder decryption (`decrypt_folder_impl`):
   - Cancellation is tracked explicitly.
   - The existing cleanup gating gains the cancellation condition.
   - The vault row is updated to `decrypted` only on full success;
     cancelled or partially failed operations record `failed`.

3. Retrying a folder encryption:
   - Directories a previous run hashed keep their name instead of being
     hashed again.
   - Files encrypted by a run that ended as `failed` still count as part of
     the vault. Rows written by a decryption are told apart because their
     original path is the stored name.
   - A plaintext file never replaces the ciphertext of another one with the
     same name; it is reported as failed.
4. `hash_name_stem` names its algorithm (SipHash-1-3 with zero keys) instead
   of relying on `DefaultHasher`, which may change between Rust versions.
   The names are the same.
5. Directories are only synced on Unix. Windows cannot open one as a file,
   which made every encryption fail there.
6. Symbolic links are restored on Windows too, where the system allows it.
7. The additive `encrypted_headers` table in `src/db/schema.rs` stores a
   SHA-256 digest of the first 128 encrypted bytes per node, including
   part of the randomized wrapped key. Relocation requires all encrypted
   files to match one recorded root by digest and stored path. Old records
   without a digest require their original location. This lookup identifies
   records only. File integrity is checked separately during decryption.
8. Security hardening:
   - Symlink targets are encrypted directly from memory (`encrypt_bytes_streaming`)
     instead of writing plaintext to a predictable path in `/tmp`.
   - `save_private_key_pem` writes atomically to a `0600` temp sibling
     (`O_EXCL`, random suffix) and zeroizes the PEM buffer in memory.
   - `open_with_derived_key` pre-creates new SQLCipher database files with
     `0600` on Unix before opening them, eliminating the create-then-chmod
     window.
   - `decrypt_folder_impl` and `decrypt_atomic` use random-suffixed temp
     siblings and fail closed if an expected plaintext SHA-256 cannot be
     computed.
   - `encrypt_file_streaming` / `decrypt_file_streaming` zeroize per-file
     AES keys and plaintext chunk buffers and validate `wrapped_key_len`
     against the RSA key modulus size before OAEP decryption.
   - Note on `RUSTSEC-2023-0071` (`rsa 0.9`): the advisory applies only to
     RSA PKCS#1 v1.5 decryption; this crate uses RSA-OAEP-SHA256
     exclusively (zero PKCS#1 v1.5 usage).

The encrypted file format is unchanged.

## Tests added or updated

Added in `src/fs/operations.rs` (`#[cfg(test)]` module):

- `cancelled_encrypt_marks_vault_failed_and_preserves_plaintext`
- `cancelled_decrypt_marks_vault_failed_and_preserves_ciphertext`
  (also asserts a cancellation-free retry restores the plaintext)
- `partial_decrypt_marks_vault_failed` (corrupted ciphertext)

Upstream standalone suite after the patch: `cargo test --release`
in `ciphernest-core` — 97 passed; `ciphernest` binary builds.

## Cajonera-side manifest notes

`Cargo.toml` builds only the `rlib`, drops the unused dependencies and the
ignored `[profile]` sections, and picks the SQLCipher backend per platform:
the Security framework on macOS and a static OpenSSL elsewhere, so that no
package depends on the `libcrypto` of the system.
The vendored sources were additionally passed through
`cargo fmt` so Cajonera's `cargo fmt --all --check` gate covers
them; that is formatting only, with no behavioral change beyond
the patches above. They also received the machine-applicable
`cargo clippy --fix` suggestions (unused imports and similar),
removal of the never-used `remove_empty_dirs` helper, and two
crate-level clippy allows in `src/lib.rs`
(`too_many_arguments`, `type_complexity` for the upstream
wide-argument internal APIs), so Cajonera's
`cargo clippy -- -D warnings` gate passes. None of these change
behavior; the upstream PR above intentionally contains only the
transactionality patch.
