//! Vendored copy: see `PATCHES.md` for the Cajonera-side changes.
//! The upstream internal APIs use wide plain-argument signatures;
//! keep the vendored crate's own lint posture focused on errors.
#![allow(clippy::too_many_arguments, clippy::type_complexity)]

pub mod crypto;
pub mod db;
pub mod error;
pub mod fs;
pub mod session;

mod ffi;

pub use error::{Result, XyrisError};

#[cfg(test)]
mod tests {

    use crate::crypto::hybrid::{decrypt_file, encrypt_file, is_xyris_file};
    use crate::crypto::keys::{generate_rsa_keypair, save_private_key_pem, PrivateKey};
    use crate::crypto::symmetric::{
        decrypt_file as dec_sym, encrypt_file as enc_sym, generate_key,
    };
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn test_rsa_keygen() {
        let (priv_key, pub_key) = generate_rsa_keypair(2048).unwrap();
        assert_eq!(priv_key.size(), 256);
        assert_eq!(pub_key.size(), 256);
    }

    #[test]
    fn test_hybrid_encrypt_decrypt() {
        let dir = tempdir().unwrap();
        let (priv_key, pub_key) = generate_rsa_keypair(2048).unwrap();

        let plaintext = b"Hello, Xyris! This is a test message.";
        let src = dir.path().join("test.txt");
        let encrypted = dir.path().join("test.xyris");
        let decrypted = dir.path().join("test_decrypted.txt");

        fs::write(&src, plaintext).unwrap();

        encrypt_file(&src, &encrypted, &pub_key).unwrap();
        assert!(is_xyris_file(&encrypted));

        decrypt_file(&encrypted, &decrypted, &priv_key).unwrap();

        let result = fs::read(&decrypted).unwrap();
        assert_eq!(result, plaintext);
    }

    #[test]
    fn test_symmetric_encrypt_decrypt() {
        let dir = tempdir().unwrap();
        let key = generate_key();

        let plaintext = b"Symmetric encryption test";
        let src = dir.path().join("sym.txt");
        let encrypted = dir.path().join("sym.enc");
        let decrypted = dir.path().join("sym_dec.txt");

        fs::write(&src, plaintext).unwrap();

        enc_sym(&src, &encrypted, &key).unwrap();
        dec_sym(&encrypted, &decrypted, &key).unwrap();

        let result = fs::read(&decrypted).unwrap();
        assert_eq!(result, plaintext);
    }

    #[test]
    fn test_wrong_passphrase() {
        let dir = tempdir().unwrap();
        let (priv_key, _) = generate_rsa_keypair(2048).unwrap();

        // Save with passphrase using the library function
        let key_path = dir.path().join("key.pem");
        save_private_key_pem(&priv_key, &key_path, Some("correct_passphrase")).unwrap();

        // Try to load with wrong passphrase
        let loaded = PrivateKey::load(&key_path, Some("wrong_passphrase"));
        assert!(loaded.is_err());
    }

    #[test]
    fn test_streaming_wrong_key_preserves_existing_destination() {
        let dir = tempdir().unwrap();
        let (priv_key, pub_key) = generate_rsa_keypair(2048).unwrap();
        let (wrong_priv, _) = generate_rsa_keypair(2048).unwrap();
        let src = dir.path().join("a.txt");
        let enc = dir.path().join("a.txt.ciphernest");
        std::fs::write(&src, b"data").unwrap();
        crate::crypto::hybrid::encrypt_file_streaming(&src, &enc, &pub_key, &mut |_, _| {})
            .unwrap();
        let dst = dir.path().join("out.txt");
        std::fs::write(&dst, b"existing").unwrap();
        let r =
            crate::crypto::hybrid::decrypt_file_streaming(&enc, &dst, &wrong_priv, &mut |_, _| {});
        assert!(r.is_err());
        assert_eq!(std::fs::read(&dst).unwrap(), b"existing");
        let _ = priv_key;
    }

    #[test]
    fn test_streaming_truncation_at_chunk_boundary_characterization() {
        // KNOWN LIMITATION (format has no total-length/final-chunk marker):
        // decryption truncated exactly at a chunk boundary succeeds with
        // partial plaintext at the streaming layer. The operations layer
        // mitigates via DB plain_sha256 verification. This test pins the
        // current behavior so a future format change must update it.
        let dir = tempdir().unwrap();
        let (priv_key, pub_key) = generate_rsa_keypair(2048).unwrap();
        let src = dir.path().join("big.bin");
        let enc = dir.path().join("big.bin.ciphernest");
        let dec = dir.path().join("big.out");
        std::fs::write(&src, vec![7u8; 200_000]).unwrap();
        crate::crypto::hybrid::encrypt_file_streaming(&src, &enc, &pub_key, &mut |_, _| {})
            .unwrap();
        let header = 10 + 256 + 12; // magic+ver+len + wrapped(2048-bit) + nonce
        let truncated = header + 2 * (64 * 1024 + 16);
        let data = std::fs::read(&enc).unwrap();
        std::fs::write(&enc, &data[..truncated]).unwrap();
        crate::crypto::hybrid::decrypt_file_streaming(&enc, &dec, &priv_key, &mut |_, _| {})
            .unwrap();
        assert_eq!(std::fs::read(&dec).unwrap().len(), 2 * 64 * 1024);
    }

    #[test]
    fn test_weak_rsa_bits_rejected() {
        assert!(generate_rsa_keypair(1024).is_err());
        assert!(generate_rsa_keypair(2048).is_ok());
    }

    #[test]
    fn test_empty_passphrase_rejected() {
        let dir = tempdir().unwrap();
        let (priv_key, _) = generate_rsa_keypair(2048).unwrap();
        let key_path = dir.path().join("key.pem");
        assert!(save_private_key_pem(&priv_key, &key_path, Some("")).is_err());
    }
}
