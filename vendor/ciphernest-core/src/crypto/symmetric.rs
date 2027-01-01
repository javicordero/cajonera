use crate::error::{Result, XyrisError};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::RngCore;
use std::fs;
use std::path::Path;

pub const NONCE_SIZE: usize = 12;

pub fn encrypt_file(src: &Path, dst: &Path, key: &[u8; 32]) -> Result<()> {
    let plaintext = fs::read(src)?;
    let nonce = generate_nonce();
    let ciphertext = encrypt_content(&plaintext, key, &nonce)?;

    let mut output = Vec::with_capacity(NONCE_SIZE + ciphertext.len());
    output.extend_from_slice(&nonce);
    output.extend_from_slice(&ciphertext);

    fs::write(dst, output)?;
    Ok(())
}

pub fn decrypt_file(src: &Path, dst: &Path, key: &[u8; 32]) -> Result<()> {
    let data = fs::read(src)?;
    if data.len() < NONCE_SIZE {
        return Err(XyrisError::InvalidFormat("File too small".into()));
    }

    let (nonce_bytes, ciphertext) = data.split_at(NONCE_SIZE);
    let mut nonce = [0u8; NONCE_SIZE];
    nonce.copy_from_slice(nonce_bytes);

    let plaintext = decrypt_content(ciphertext, key, &nonce)?;
    fs::write(dst, plaintext)?;
    Ok(())
}

pub fn encrypt_content(
    plaintext: &[u8],
    key: &[u8; 32],
    nonce: &[u8; NONCE_SIZE],
) -> Result<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|_| XyrisError::Crypto("Invalid key size".into()))?;
    let nonce_ref = Nonce::from_slice(nonce);
    cipher
        .encrypt(nonce_ref, plaintext)
        .map_err(|_| XyrisError::Crypto("Encryption failed".into()))
}

pub fn decrypt_content(
    ciphertext: &[u8],
    key: &[u8; 32],
    nonce: &[u8; NONCE_SIZE],
) -> Result<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|_| XyrisError::Crypto("Invalid key size".into()))?;
    let nonce_ref = Nonce::from_slice(nonce);
    cipher
        .decrypt(nonce_ref, ciphertext)
        .map_err(|_| XyrisError::Crypto("Decryption failed".into()))
}

pub fn generate_key() -> [u8; 32] {
    let mut key = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut key);
    key
}

pub fn generate_nonce() -> [u8; NONCE_SIZE] {
    let mut nonce = [0u8; NONCE_SIZE];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    nonce
}

pub fn load_key(path: &Path) -> Result<[u8; 32]> {
    let data = fs::read(path)?;
    if data.len() != 32 {
        return Err(XyrisError::InvalidFormat(
            "Key file must be 32 bytes".into(),
        ));
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&data);
    Ok(key)
}

pub fn save_key(path: &Path, key: &[u8; 32]) -> Result<()> {
    fs::write(path, key)?;
    Ok(())
}
