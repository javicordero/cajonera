use crate::crypto::formats::{
    decrypt_file_content, encrypt_file_content, generate_aes_key, generate_nonce, EncryptedFile,
    FileHeader, HEADER_SIZE, MAGIC, NONCE_SIZE, VERSION,
};
use crate::crypto::keys::{PrivateKey, PublicKey};
use crate::error::{Result, XyrisError};
use aes_gcm::aead::Aead;
use aes_gcm::KeyInit;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;
use zeroize::{Zeroize, Zeroizing};

pub fn encrypt_file(src: &Path, dst: &Path, public_key: &PublicKey) -> Result<()> {
    let plaintext = std::fs::read(src)?;

    let aes_key = generate_aes_key();
    let nonce = generate_nonce();

    let ciphertext = encrypt_file_content(&plaintext, &aes_key, &nonce)?;
    let wrapped_key = public_key.encrypt_oaep(&aes_key)?;

    let header = FileHeader {
        version: VERSION,
        wrapped_key_len: wrapped_key.len() as u16,
    };

    let mut file = BufWriter::new(File::create(dst)?);
    header.write(&mut file)?;
    file.write_all(&wrapped_key)?;
    file.write_all(&nonce)?;
    file.write_all(&ciphertext)?;
    file.flush()?;
    file.get_ref().sync_all()?;

    Ok(())
}

pub fn decrypt_file(src: &Path, dst: &Path, private_key: &PrivateKey) -> Result<()> {
    let mut file = BufReader::new(File::open(src)?);
    let encrypted = EncryptedFile::read(&mut file)?;

    let aes_key = private_key.decrypt_oaep(&encrypted.wrapped_key)?;
    let plaintext = decrypt_file_content(&encrypted.ciphertext, &aes_key, &encrypted.nonce)?;

    {
        use std::io::Write as _;
        let mut out = File::create(dst)?;
        out.write_all(&plaintext)?;
        out.sync_all()?;
    }

    Ok(())
}

fn create_temp_sibling(dst: &Path) -> Result<(std::path::PathBuf, File)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let file_name = dst
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "ciphernest-out".to_string());
    for _ in 0..16 {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_name = format!(".{}.tmp{}.{}.{}", file_name, std::process::id(), nanos, n);
        let candidate = match dst.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
            _ => std::path::PathBuf::from(tmp_name),
        };
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(f) => return Ok((candidate, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(XyrisError::Crypto("could not create temp file".into()))
}

/// Directory entries cannot be synced through a file handle on Windows,
/// where NTFS journals the rename itself.
#[cfg(not(unix))]
fn fsync_parent_of(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn fsync_parent_of(path: &Path) -> Result<()> {
    let parent: &Path = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let dir = File::open(parent)?;
    dir.sync_all()?;
    Ok(())
}

/// Flush + sync a finished temp writer, close it, rename over `dst`, and
/// fsync the parent directory. On error the temp file is removed and any
/// pre-existing `dst` is left untouched.
fn finish_temp_writer(writer: BufWriter<File>, tmp_path: &Path, dst: &Path) -> Result<()> {
    let mut writer = writer;
    let outcome = (|| -> Result<()> {
        writer.flush()?;
        writer.get_ref().sync_all()?;
        drop(writer);
        std::fs::rename(tmp_path, dst)?;
        fsync_parent_of(dst)?;
        Ok(())
    })();
    if outcome.is_err() {
        std::fs::remove_file(tmp_path).ok();
    }
    outcome
}

pub fn encrypt_file_streaming<F>(
    src: &Path,
    dst: &Path,
    public_key: &PublicKey,
    progress: F,
) -> Result<()>
where
    F: FnMut(u64, u64),
{
    let file_size = std::fs::metadata(src)?.len();
    let src_file = BufReader::new(File::open(src)?);
    encrypt_reader_streaming(src_file, file_size, dst, public_key, progress)
}

/// Encrypt an in-memory byte slice directly to `dst` using the streaming
/// format, without ever writing plaintext to a temporary file.
pub fn encrypt_bytes_streaming<F>(
    plaintext: &[u8],
    dst: &Path,
    public_key: &PublicKey,
    progress: F,
) -> Result<()>
where
    F: FnMut(u64, u64),
{
    encrypt_reader_streaming(plaintext, plaintext.len() as u64, dst, public_key, progress)
}

fn encrypt_reader_streaming<R, F>(
    mut src_reader: R,
    total_size: u64,
    dst: &Path,
    public_key: &PublicKey,
    mut progress: F,
) -> Result<()>
where
    R: Read,
    F: FnMut(u64, u64),
{
    let (tmp_path, tmp_file) = create_temp_sibling(dst)?;
    let mut dst_file = BufWriter::new(tmp_file);
    let result = (|| -> Result<()> {
        let aes_key = Zeroizing::new(generate_aes_key());
        let base_nonce = generate_nonce();
        let wrapped_key = public_key.encrypt_oaep(&*aes_key)?;

        let header = FileHeader {
            version: VERSION,
            wrapped_key_len: wrapped_key.len() as u16,
        };
        header.write(&mut dst_file)?;
        dst_file.write_all(&wrapped_key)?;
        dst_file.write_all(&base_nonce)?;

        let cipher = aes_gcm::Aes256Gcm::new_from_slice(&*aes_key)
            .map_err(|_| XyrisError::Crypto("Invalid key size".into()))?;

        let mut buffer = Zeroizing::new([0u8; 64 * 1024]);
        let mut total_read = 0u64;
        let mut chunk_index = 0u32;
        loop {
            let n = src_reader.read(&mut *buffer)?;
            if n == 0 {
                break;
            }
            let mut chunk_nonce = base_nonce;
            chunk_nonce[8..12].copy_from_slice(&chunk_index.to_le_bytes());
            let nonce_ref = aes_gcm::Nonce::from_slice(&chunk_nonce);
            let ciphertext = cipher
                .encrypt(nonce_ref, &buffer[..n])
                .map_err(|_| XyrisError::Crypto("Encryption failed".into()))?;
            dst_file.write_all(&ciphertext)?;
            total_read += n as u64;
            progress(total_read, total_size);
            chunk_index = chunk_index
                .checked_add(1)
                .ok_or_else(|| XyrisError::Crypto("file too large".into()))?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        std::fs::remove_file(&tmp_path).ok();
        return Err(e);
    }
    finish_temp_writer(dst_file, &tmp_path, dst)
}

pub fn decrypt_file_streaming<F>(
    src: &Path,
    dst: &Path,
    private_key: &PrivateKey,
    mut progress: F,
) -> Result<()>
where
    F: FnMut(u64, u64),
{
    let file_size = std::fs::metadata(src)?.len();
    let mut src_file = BufReader::new(File::open(src)?);

    let mut header_buf = [0u8; HEADER_SIZE];
    src_file.read_exact(&mut header_buf)?;
    let header = FileHeader::parse(&header_buf)?;

    if header.wrapped_key_len as usize != private_key.size() {
        return Err(XyrisError::InvalidFormat(
            "Wrapped key length does not match RSA key size".into(),
        ));
    }

    let mut wrapped_key = vec![0u8; header.wrapped_key_len as usize];
    src_file.read_exact(&mut wrapped_key)?;

    let mut base_nonce = [0u8; NONCE_SIZE];
    src_file.read_exact(&mut base_nonce)?;

    let aes_key = Zeroizing::new(private_key.decrypt_oaep(&wrapped_key)?);
    let cipher = aes_gcm::Aes256Gcm::new_from_slice(&aes_key)
        .map_err(|_| XyrisError::Crypto("Invalid key size".into()))?;

    let (tmp_path, tmp_file) = create_temp_sibling(dst)?;
    let mut dst_file = BufWriter::new(tmp_file);
    let result = (|| -> Result<()> {
        let mut total_read = HEADER_SIZE as u64 + header.wrapped_key_len as u64 + NONCE_SIZE as u64;
        let mut chunk_index = 0u32;
        const CHUNK_CIPHERTEXT_SIZE: usize = 64 * 1024 + 16;
        loop {
            let mut chunk_buffer = [0u8; CHUNK_CIPHERTEXT_SIZE];
            let mut bytes_read = 0;
            while bytes_read < CHUNK_CIPHERTEXT_SIZE {
                let n = src_file.read(&mut chunk_buffer[bytes_read..])?;
                if n == 0 {
                    break;
                }
                bytes_read += n;
            }
            if bytes_read == 0 {
                break;
            }
            total_read += bytes_read as u64;
            let mut chunk_nonce = base_nonce;
            chunk_nonce[8..12].copy_from_slice(&chunk_index.to_le_bytes());
            let nonce_ref = aes_gcm::Nonce::from_slice(&chunk_nonce);
            let mut plaintext = cipher
                .decrypt(nonce_ref, &chunk_buffer[..bytes_read])
                .map_err(|_| XyrisError::Crypto("Decryption failed (auth tag mismatch)".into()))?;
            let write_res = dst_file.write_all(&plaintext);
            plaintext.zeroize();
            write_res?;
            progress(total_read, file_size);
            chunk_index = chunk_index
                .checked_add(1)
                .ok_or_else(|| XyrisError::Crypto("file too large".into()))?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        std::fs::remove_file(&tmp_path).ok();
        return Err(e);
    }
    finish_temp_writer(dst_file, &tmp_path, dst)
}

pub fn is_xyris_file(path: &Path) -> bool {
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut magic = [0u8; 7];
    file.read_exact(&mut magic).is_ok() && magic == *MAGIC
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::keys::generate_rsa_keypair;
    use tempfile::tempdir;

    #[test]
    fn decrypt_streaming_rejects_mismatched_wrapped_key_len() {
        let dir = tempdir().unwrap();
        let (priv_key, pub_key) = generate_rsa_keypair(2048).unwrap();
        let enc = dir.path().join("blob.cajonera");
        let dec = dir.path().join("out.bin");
        encrypt_bytes_streaming(b"hello secret", &enc, &pub_key, |_, _| {}).unwrap();
        let mut bytes = std::fs::read(&enc).unwrap();
        // Corrupt wrapped_key_len (bytes 8..10) so it does not match RSA-2048 (256 bytes).
        bytes[8..10].copy_from_slice(&128u16.to_be_bytes());
        std::fs::write(&enc, &bytes).unwrap();
        let err = decrypt_file_streaming(&enc, &dec, &priv_key, |_, _| {}).unwrap_err();
        assert!(matches!(err, XyrisError::InvalidFormat(_)));
        assert!(!dec.exists());
    }
}
