use thiserror::Error;

#[derive(Debug, Error)]
pub enum XyrisError {
    #[error("Invalid argument: {0}")]
    InvalidArgument(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Cryptographic error: {0}")]
    Crypto(String),

    #[error("Invalid passphrase")]
    InvalidPassphrase,

    #[error("Invalid file format: {0}")]
    InvalidFormat(String),

    #[error("Session not initialized")]
    NotInitialized,

    #[error("Operation cancelled")]
    Cancelled,

    #[error("Key parsing error: {0}")]
    KeyParsing(String),

    #[error("Database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("UTF-8 error: {0}")]
    Utf8(#[from] std::str::Utf8Error),

    #[error("Base64 decode error: {0}")]
    Base64(#[from] base64::DecodeError),

    #[error("Hex decode error: {0}")]
    Hex(#[from] hex::FromHexError),
}

impl From<rsa::Error> for XyrisError {
    fn from(e: rsa::Error) -> Self {
        XyrisError::Crypto(e.to_string())
    }
}

impl From<aes_gcm::Error> for XyrisError {
    fn from(_: aes_gcm::Error) -> Self {
        XyrisError::Crypto("AES-GCM operation failed".into())
    }
}

impl From<pkcs8::Error> for XyrisError {
    fn from(e: pkcs8::Error) -> Self {
        XyrisError::KeyParsing(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, XyrisError>;
