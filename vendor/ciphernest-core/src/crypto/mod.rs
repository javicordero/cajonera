pub mod formats;
pub mod hybrid;
pub mod keys;
pub mod symmetric;
pub mod vmk;

pub use formats::{EncryptedFile, FileHeader, MAGIC, NONCE_SIZE, VERSION};
pub use hybrid::{
    decrypt_file, decrypt_file_streaming, encrypt_file, encrypt_file_streaming, is_xyris_file,
};
pub use keys::{generate_rsa_keypair, KeyFormat, PrivateKey, PublicKey};
pub use symmetric::{
    decrypt_file as decrypt_symmetric, encrypt_file as encrypt_symmetric, generate_key,
    generate_nonce, load_key, save_key,
};
pub use vmk::{
    derive_vmk_db_key, envelope_path_for_key, generate_db_salt, generate_vmk, parse_envelope,
    read_envelope, serialize_envelope, unwrap_vmk, wrap_vmk, write_envelope_atomic, VmkEnvelope,
    VmkError, VMK_DB_KEY_INFO,
};
