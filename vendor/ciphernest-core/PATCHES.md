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

- `src/fs/operations.rs` — the only modified source file.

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

No format, schema, algorithm, or API changes. Per-file commit
ordering is unchanged.

## Tests added or updated

Added in `src/fs/operations.rs` (`#[cfg(test)]` module):

- `cancelled_encrypt_marks_vault_failed_and_preserves_plaintext`
- `cancelled_decrypt_marks_vault_failed_and_preserves_ciphertext`
  (also asserts a cancellation-free retry restores the plaintext)
- `partial_decrypt_marks_vault_failed` (corrupted ciphertext)

Upstream standalone suite after the patch: `cargo test --release`
in `ciphernest-core` — 97 passed; `ciphernest` binary builds.

## Cajonera-side manifest notes

`Cargo.toml` is byte-identical to upstream. As a path dependency
(not a workspace member) its `[profile.release]` settings are
ignored by Cargo; only the `rlib` flavor is built for Cajonera.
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
