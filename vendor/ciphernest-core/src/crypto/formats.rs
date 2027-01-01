use crate::error::{Result, XyrisError};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use rand::RngCore;
use std::io::{Read, Write};

pub const MAGIC: &[u8; 7] = b"XYRIS01";
pub const VERSION: u8 = 1;
pub const NONCE_SIZE: usize = 12;
pub const KEY_LENGTH_SIZE: usize = 2;
pub const HEADER_SIZE: usize = 7 + 1 + KEY_LENGTH_SIZE; // magic + version + key_len

#[derive(Debug, Clone)]
pub struct FileHeader {
    pub version: u8,
    pub wrapped_key_len: u16,
}

impl FileHeader {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < HEADER_SIZE {
            return Err(XyrisError::InvalidFormat(
                "File too small for header".into(),
            ));
        }

        if &data[0..7] != MAGIC {
            return Err(XyrisError::InvalidFormat("Invalid magic bytes".into()));
        }

        let version = data[7];
        if version != VERSION {
            return Err(XyrisError::InvalidFormat(format!(
                "Unsupported version: {} (expected {})",
                version, VERSION
            )));
        }

        let wrapped_key_len = u16::from_be_bytes([data[8], data[9]]);

        Ok(Self {
            version,
            wrapped_key_len,
        })
    }

    pub fn write<W: Write>(&self, writer: &mut W) -> Result<()> {
        writer.write_all(MAGIC)?;
        writer.write_all(&[self.version])?;
        writer.write_all(&self.wrapped_key_len.to_be_bytes())?;
        Ok(())
    }

    pub fn total_header_size(&self) -> usize {
        HEADER_SIZE + self.wrapped_key_len as usize + NONCE_SIZE
    }
}

pub struct EncryptedFile {
    pub header: FileHeader,
    pub wrapped_key: Vec<u8>,
    pub nonce: [u8; NONCE_SIZE],
    pub ciphertext: Vec<u8>,
}

impl EncryptedFile {
    pub fn read<R: Read>(reader: &mut R) -> Result<Self> {
        let mut header_buf = [0u8; HEADER_SIZE];
        reader.read_exact(&mut header_buf)?;
        let header = FileHeader::parse(&header_buf)?;

        let mut wrapped_key = vec![0u8; header.wrapped_key_len as usize];
        reader.read_exact(&mut wrapped_key)?;

        let mut nonce = [0u8; NONCE_SIZE];
        reader.read_exact(&mut nonce)?;

        let mut ciphertext = Vec::new();
        reader.read_to_end(&mut ciphertext)?;

        Ok(Self {
            header,
            wrapped_key,
            nonce,
            ciphertext,
        })
    }

    pub fn write<W: Write>(&self, writer: &mut W) -> Result<()> {
        self.header.write(writer)?;
        writer.write_all(&self.wrapped_key)?;
        writer.write_all(&self.nonce)?;
        writer.write_all(&self.ciphertext)?;
        Ok(())
    }
}

pub fn encrypt_file_content(
    plaintext: &[u8],
    wrapped_key: &[u8],
    nonce: &[u8; NONCE_SIZE],
) -> Result<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(wrapped_key)
        .map_err(|_| XyrisError::Crypto("Invalid key size".into()))?;
    let nonce = Nonce::from_slice(nonce);
    cipher
        .encrypt(nonce, plaintext)
        .map_err(|_| XyrisError::Crypto("Encryption failed".into()))
}

pub fn decrypt_file_content(
    ciphertext: &[u8],
    key: &[u8],
    nonce: &[u8; NONCE_SIZE],
) -> Result<Vec<u8>> {
    let cipher = Aes256Gcm::new_from_slice(key)
        .map_err(|_| XyrisError::Crypto("Invalid key size".into()))?;
    let nonce = Nonce::from_slice(nonce);
    cipher
        .decrypt(nonce, ciphertext)
        .map_err(|_| XyrisError::Crypto("Decryption failed (auth tag mismatch)".into()))
}

pub fn generate_aes_key() -> [u8; 32] {
    let mut key = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut key);
    key
}

pub fn generate_nonce() -> [u8; NONCE_SIZE] {
    let mut nonce = [0u8; NONCE_SIZE];
    rand::rngs::OsRng.fill_bytes(&mut nonce);
    nonce
}
