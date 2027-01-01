use crate::error::{Result, XyrisError};
use pkcs8::der::pem::LineEnding;
use pkcs8::der::EncodePem;
use pkcs8::{DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey, PrivateKeyInfo};
use rand::RngCore;
use rsa::pkcs1::EncodeRsaPublicKey;
use rsa::{traits::PublicKeyParts, Oaep, RsaPrivateKey, RsaPublicKey};
use std::fs;
use std::path::Path;
use zeroize::ZeroizeOnDrop;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyFormat {
    Pem,
}

impl KeyFormat {
    pub fn detect(path: &Path) -> Result<Self> {
        let data = fs::read(path)?;
        if data.starts_with(b"-----BEGIN") {
            Ok(KeyFormat::Pem)
        } else {
            Err(XyrisError::InvalidFormat(
                "Only PEM format supported".into(),
            ))
        }
    }
}

#[derive(ZeroizeOnDrop, Clone)]
pub struct PrivateKey {
    #[zeroize(skip)]
    inner: RsaPrivateKey,
}

impl PrivateKey {
    pub fn from_pem(data: &[u8], passphrase: Option<&str>) -> Result<Self> {
        let pem_str = std::str::from_utf8(data)?;
        let key: RsaPrivateKey = if let Some(pass) = passphrase {
            RsaPrivateKey::from_pkcs8_encrypted_pem(pem_str, pass.as_bytes())
                .map_err(|e| XyrisError::KeyParsing(e.to_string()))?
        } else {
            RsaPrivateKey::from_pkcs8_pem(pem_str)
                .map_err(|e| XyrisError::KeyParsing(e.to_string()))?
        };
        Ok(Self { inner: key })
    }

    pub fn load(path: &Path, passphrase: Option<&str>) -> Result<Self> {
        let data = fs::read(path)?;
        let _format = KeyFormat::detect(path)?;
        Self::from_pem(&data, passphrase)
    }

    pub fn public_key(&self) -> PublicKey {
        PublicKey {
            inner: RsaPublicKey::from(&self.inner),
        }
    }

    pub fn decrypt_oaep(&self, ciphertext: &[u8]) -> Result<Vec<u8>> {
        let padding = Oaep::new::<sha2::Sha256>();
        self.inner
            .decrypt(padding, ciphertext)
            .map_err(|_| XyrisError::InvalidPassphrase)
    }

    /// OAEP decrypt with an associated label. The label is part of the
    /// OAEP encoding: decryption only succeeds if the exact same label
    /// was used at encryption time.
    pub fn decrypt_oaep_labeled(&self, ciphertext: &[u8], label: &str) -> Result<Vec<u8>> {
        let padding = Oaep::new_with_label::<sha2::Sha256, _>(label);
        self.inner
            .decrypt(padding, ciphertext)
            .map_err(|_| XyrisError::InvalidPassphrase)
    }

    pub fn size(&self) -> usize {
        PublicKeyParts::size(&self.inner)
    }

    pub(crate) fn inner(&self) -> &RsaPrivateKey {
        &self.inner
    }
}

#[derive(Clone)]
pub struct PublicKey {
    inner: RsaPublicKey,
}

impl PublicKey {
    pub fn from_pem(data: &[u8]) -> Result<Self> {
        let pem_str = std::str::from_utf8(data)?;
        let key = RsaPublicKey::from_public_key_pem(pem_str)
            .map_err(|e| XyrisError::KeyParsing(e.to_string()))?;
        Ok(Self { inner: key })
    }

    pub fn load(path: &Path) -> Result<Self> {
        let data = fs::read(path)?;
        let _format = KeyFormat::detect(path)?;
        Self::from_pem(&data)
    }

    pub fn encrypt_oaep(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let mut rng = rand::rngs::OsRng;
        let padding = Oaep::new::<sha2::Sha256>();
        self.inner
            .encrypt(&mut rng, padding, plaintext)
            .map_err(|e| XyrisError::Crypto(e.to_string()))
    }

    /// OAEP encrypt with an associated label (see `decrypt_oaep_labeled`).
    pub fn encrypt_oaep_labeled(&self, plaintext: &[u8], label: &str) -> Result<Vec<u8>> {
        let mut rng = rand::rngs::OsRng;
        let padding = Oaep::new_with_label::<sha2::Sha256, _>(label);
        self.inner
            .encrypt(&mut rng, padding, plaintext)
            .map_err(|e| XyrisError::Crypto(e.to_string()))
    }

    /// Stable **public-key** identifier: first 16 bytes of SHA-256(SPKI DER),
    /// hex-ready raw bytes. This is used as the VMK envelope key-id because
    /// wrapping only has the public key. It is a separate identifier and is
    /// deliberately *not* the existing database fingerprint
    /// (`db::metadata::compute_fingerprint`), which hashes the *private* key
    /// PKCS#8 DER — do not conflate the two.
    pub fn fingerprint(&self) -> [u8; 16] {
        use sha2::{Digest, Sha256};
        let der = self
            .inner
            .to_public_key_der()
            .expect("SPKI serialization cannot fail");
        let hash = Sha256::digest(&der);
        let mut out = [0u8; 16];
        out.copy_from_slice(&hash[..16]);
        out
    }

    pub fn size(&self) -> usize {
        PublicKeyParts::size(&self.inner)
    }

    pub fn to_pem(&self) -> Result<String> {
        self.inner
            .to_pkcs1_pem(LineEnding::LF)
            .map_err(|e| XyrisError::Crypto(e.to_string()))
            .map(|p| p.to_string())
    }
}

/// PBKDF2 iteration count for new passphrase-encrypted private keys.
/// Matches current OWASP guidance for PBKDF2-HMAC-SHA256. Existing keys
/// embed their own iteration count in the PKCS#8 parameters and remain readable.
pub const PBKDF2_ITERATIONS: u32 = 600_000;
pub const MIN_RSA_BITS: usize = 2048;

pub fn generate_rsa_keypair(bits: usize) -> Result<(PrivateKey, PublicKey)> {
    if bits < MIN_RSA_BITS {
        return Err(XyrisError::InvalidArgument(format!(
            "RSA key size {} bits is below the minimum of {} bits",
            bits, MIN_RSA_BITS
        )));
    }
    let mut rng = rand::rngs::OsRng;
    let private_key = RsaPrivateKey::new(&mut rng, bits)?;
    let public_key = RsaPublicKey::from(&private_key);
    Ok((
        PrivateKey { inner: private_key },
        PublicKey { inner: public_key },
    ))
}

pub fn save_private_key_pem(key: &PrivateKey, path: &Path, passphrase: Option<&str>) -> Result<()> {
    let der = key
        .inner()
        .to_pkcs8_der()
        .map_err(|e| XyrisError::KeyParsing(e.to_string()))?;
    let pk_info = PrivateKeyInfo::try_from(der.as_bytes())
        .map_err(|e| XyrisError::KeyParsing(e.to_string()))?;

    if let Some(pass) = passphrase {
        if pass.is_empty() {
            return Err(XyrisError::InvalidArgument(
                "Passphrase must not be empty when encrypting the private key".into(),
            ));
        }
    }

    // Save encrypted or unencrypted PKCS#8 PEM
    let pem: String = if let Some(pass) = passphrase {
        // Encrypt with passphrase using PBKDF2 + AES-256-CBC (compatible with OpenSSL)
        let mut salt = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut salt);
        let mut iv = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut iv);

        let pbes2_params =
            pkcs5::pbes2::Parameters::pbkdf2_sha256_aes256cbc(PBKDF2_ITERATIONS, &salt, &iv)
                .map_err(|e| XyrisError::KeyParsing(e.to_string()))?;

        let encrypted = pk_info
            .encrypt_with_params(pbes2_params, pass.as_bytes())
            .map_err(|e| XyrisError::KeyParsing(e.to_string()))?;
        (*encrypted
            .to_pem("ENCRYPTED PRIVATE KEY", LineEnding::LF)
            .map_err(|e: pkcs8::der::Error| XyrisError::KeyParsing(e.to_string()))?)
        .to_string()
    } else {
        // Save unencrypted PKCS#8 PEM
        let pem_str = pk_info
            .to_pem(LineEnding::LF)
            .map_err(|e: pkcs8::der::Error| XyrisError::KeyParsing(e.to_string()))?;
        pem_str.to_string()
    };
    fs::write(path, pem)?;
    // Private key file: owner-only access on Unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn save_public_key_pem(key: &PublicKey, path: &Path) -> Result<()> {
    fs::write(path, key.to_pem()?)?;
    Ok(())
}
