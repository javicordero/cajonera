use crate::crypto::hybrid::is_xyris_file;
use crate::crypto::keys::generate_rsa_keypair;
use crate::db::metadata::Database;
use crate::error::XyrisError;
use crate::fs::operations::{decrypt_folder, decrypt_single, encrypt_folder, encrypt_single};
use crate::session::Session;
use libc::{c_char, c_int, c_uint, c_ulonglong, c_void};
use std::ffi::{CStr, CString};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

// Error codes for C API
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XyrisErrorCode {
    Success = 0,
    InvalidArgument = 1,
    IoError = 2,
    CryptoError = 3,
    InvalidPassphrase = 4,
    InvalidFormat = 5,
    NotInitialized = 6,
    Cancelled = 7,
    KeyParsingError = 8,
    DatabaseError = 9,
    NullPointer = 10,
    Utf8Error = 11,
}

impl From<XyrisError> for XyrisErrorCode {
    fn from(e: XyrisError) -> Self {
        match e {
            XyrisError::InvalidArgument(_) => XyrisErrorCode::InvalidArgument,
            XyrisError::Io(_) => XyrisErrorCode::IoError,
            XyrisError::Crypto(_) => XyrisErrorCode::CryptoError,
            XyrisError::InvalidPassphrase => XyrisErrorCode::InvalidPassphrase,
            XyrisError::InvalidFormat(_) => XyrisErrorCode::InvalidFormat,
            XyrisError::NotInitialized => XyrisErrorCode::NotInitialized,
            XyrisError::Cancelled => XyrisErrorCode::Cancelled,
            XyrisError::KeyParsing(_) => XyrisErrorCode::KeyParsingError,
            XyrisError::Database(_) => XyrisErrorCode::DatabaseError,
            XyrisError::Utf8(_) => XyrisErrorCode::Utf8Error,
            XyrisError::Base64(_) => XyrisErrorCode::InvalidFormat,
            XyrisError::Hex(_) => XyrisErrorCode::InvalidFormat,
        }
    }
}

// Opaque types
pub struct XyrisSession {
    inner: Arc<Mutex<Session>>,
    cancel: Arc<AtomicBool>,
}

pub struct XyrisDatabase {
    #[allow(dead_code)]
    inner: Database,
}

// Session management
#[no_mangle]
pub extern "C" fn xyris_session_create() -> *mut XyrisSession {
    let session = Box::new(XyrisSession {
        inner: Arc::new(Mutex::new(Session::new())),
        cancel: Arc::new(AtomicBool::new(false)),
    });
    Box::into_raw(session)
}

#[no_mangle]
pub extern "C" fn xyris_session_destroy(session: *mut XyrisSession) {
    if !session.is_null() {
        unsafe { drop(Box::from_raw(session)) };
    }
}

#[no_mangle]
pub extern "C" fn xyris_session_unlock(
    session: *mut XyrisSession,
    privkey_path: *const c_char,
    passphrase: *const c_char,
) -> XyrisErrorCode {
    if session.is_null() || privkey_path.is_null() {
        return XyrisErrorCode::NullPointer;
    }

    let session = unsafe { &*session };
    let path = unsafe { CStr::from_ptr(privkey_path) }.to_str();

    let pass_opt = if passphrase.is_null() {
        None
    } else {
        match unsafe { CStr::from_ptr(passphrase) }.to_str() {
            Ok(p) => Some(p),
            Err(_) => return XyrisErrorCode::Utf8Error,
        }
    };

    let path = match path {
        Ok(p) => p,
        Err(_) => return XyrisErrorCode::Utf8Error,
    };

    let inner = session.inner.lock().unwrap();
    match inner.unlock(Path::new(path), pass_opt) {
        Ok(_) => XyrisErrorCode::Success,
        Err(e) => e.into(),
    }
}

#[no_mangle]
pub extern "C" fn xyris_session_lock(session: *mut XyrisSession) {
    if !session.is_null() {
        let session = unsafe { &*session };
        let inner = session.inner.lock().unwrap();
        inner.lock();
    }
}

#[no_mangle]
pub extern "C" fn xyris_session_is_unlocked(session: *mut XyrisSession) -> c_int {
    if session.is_null() {
        return 0;
    }
    let session = unsafe { &*session };
    let inner = session.inner.lock().unwrap();
    if inner.is_unlocked() {
        1
    } else {
        0
    }
}

// File encryption/decryption with progress callback
#[no_mangle]
pub extern "C" fn xyris_encrypt_file(
    session: *mut XyrisSession,
    src: *const c_char,
    dst: *const c_char,
    use_progress: c_int,
    cb: extern "C" fn(
        ctx: *mut c_void,
        current: c_ulonglong,
        total: c_ulonglong,
        path: *const c_char,
    ),
    cb_ctx: *mut c_void,
) -> XyrisErrorCode {
    if session.is_null() || src.is_null() || dst.is_null() {
        return XyrisErrorCode::NullPointer;
    }

    let session = unsafe { &*session };
    let src_str = unsafe { CStr::from_ptr(src) }.to_str();
    let dst_str = unsafe { CStr::from_ptr(dst) }.to_str();

    let (src_str, dst_str) = match (src_str, dst_str) {
        (Ok(s), Ok(d)) => (s, d),
        _ => return XyrisErrorCode::Utf8Error,
    };

    let inner = session.inner.lock().unwrap();

    let cb_opt = if use_progress != 0 && (cb as usize != 0) {
        Some(cb)
    } else {
        None
    };

    match encrypt_single(
        &inner,
        Path::new(src_str),
        Path::new(dst_str),
        cb_opt,
        cb_ctx,
    ) {
        Ok(_) => XyrisErrorCode::Success,
        Err(e) => e.into(),
    }
}

#[no_mangle]
pub extern "C" fn xyris_decrypt_file(
    session: *mut XyrisSession,
    src: *const c_char,
    dst: *const c_char,
    use_progress: c_int,
    cb: extern "C" fn(
        ctx: *mut c_void,
        current: c_ulonglong,
        total: c_ulonglong,
        path: *const c_char,
    ),
    cb_ctx: *mut c_void,
) -> XyrisErrorCode {
    if session.is_null() || src.is_null() || dst.is_null() {
        return XyrisErrorCode::NullPointer;
    }

    let session = unsafe { &*session };
    let src_str = unsafe { CStr::from_ptr(src) }.to_str();
    let dst_str = unsafe { CStr::from_ptr(dst) }.to_str();

    let (src_str, dst_str) = match (src_str, dst_str) {
        (Ok(s), Ok(d)) => (s, d),
        _ => return XyrisErrorCode::Utf8Error,
    };

    let inner = session.inner.lock().unwrap();

    let cb_opt = if use_progress != 0 && (cb as usize != 0) {
        Some(cb)
    } else {
        None
    };

    match decrypt_single(
        &inner,
        Path::new(src_str),
        Path::new(dst_str),
        cb_opt,
        cb_ctx,
    ) {
        Ok(_) => XyrisErrorCode::Success,
        Err(e) => e.into(),
    }
}

// Folder encryption/decryption (no progress callback for now)
#[no_mangle]
pub extern "C" fn xyris_encrypt_folder(
    session: *mut XyrisSession,
    src: *const c_char,
    dst: *const c_char,
    use_progress: c_int,
    cb: extern "C" fn(
        ctx: *mut c_void,
        current: c_ulonglong,
        total: c_ulonglong,
        path: *const c_char,
    ),
    cb_ctx: *mut c_void,
) -> XyrisErrorCode {
    if session.is_null() || src.is_null() || dst.is_null() {
        return XyrisErrorCode::NullPointer;
    }

    let session = unsafe { &*session };
    let src_str = unsafe { CStr::from_ptr(src) }.to_str();
    let dst_str = unsafe { CStr::from_ptr(dst) }.to_str();

    let (src_str, dst_str) = match (src_str, dst_str) {
        (Ok(s), Ok(d)) => (s, d),
        _ => return XyrisErrorCode::Utf8Error,
    };

    let inner = session.inner.lock().unwrap();
    let cancel = session.cancel.clone();

    let cb_opt = if use_progress != 0 && (cb as usize != 0) {
        Some(cb)
    } else {
        None
    };
    let cb_ctx_ptr = if cb as usize == 0 {
        std::ptr::null_mut()
    } else {
        cb_ctx
    };

    match encrypt_folder(
        &inner,
        Path::new(src_str),
        Path::new(dst_str),
        cb_opt,
        cb_ctx_ptr,
        cancel,
    ) {
        Ok(_) => XyrisErrorCode::Success,
        Err(e) => e.into(),
    }
}

#[no_mangle]
pub extern "C" fn xyris_decrypt_folder(
    session: *mut XyrisSession,
    src: *const c_char,
    dst: *const c_char,
    use_progress: c_int,
    cb: extern "C" fn(
        ctx: *mut c_void,
        current: c_ulonglong,
        total: c_ulonglong,
        path: *const c_char,
    ),
    cb_ctx: *mut c_void,
) -> XyrisErrorCode {
    if session.is_null() || src.is_null() || dst.is_null() {
        return XyrisErrorCode::NullPointer;
    }

    let session = unsafe { &*session };
    let src_str = unsafe { CStr::from_ptr(src) }.to_str();
    let dst_str = unsafe { CStr::from_ptr(dst) }.to_str();

    let (src_str, dst_str) = match (src_str, dst_str) {
        (Ok(s), Ok(d)) => (s, d),
        _ => return XyrisErrorCode::Utf8Error,
    };

    let inner = session.inner.lock().unwrap();
    let cancel = session.cancel.clone();

    let cb_opt = if use_progress != 0 && (cb as usize != 0) {
        Some(cb)
    } else {
        None
    };
    let cb_ctx_ptr = if cb as usize == 0 {
        std::ptr::null_mut()
    } else {
        cb_ctx
    };

    match decrypt_folder(
        &inner,
        Path::new(src_str),
        Path::new(dst_str),
        cb_opt,
        cb_ctx_ptr,
        cancel,
    ) {
        Ok(_) => XyrisErrorCode::Success,
        Err(e) => e.into(),
    }
}

#[no_mangle]
pub extern "C" fn xyris_cancel_operation(session: *mut XyrisSession) {
    if !session.is_null() {
        let session = unsafe { &*session };
        session.cancel.store(true, Ordering::Relaxed);
    }
}

#[no_mangle]
pub extern "C" fn xyris_reset_cancel(session: *mut XyrisSession) {
    if !session.is_null() {
        let session = unsafe { &*session };
        session.cancel.store(false, Ordering::Relaxed);
    }
}

// Key generation
#[no_mangle]
pub extern "C" fn xyris_keygen_rsa(
    bits: c_uint,
    format: *const c_char,
    out_priv: *const c_char,
    out_pub: *const c_char,
    passphrase: *const c_char,
) -> XyrisErrorCode {
    if format.is_null() || out_priv.is_null() || out_pub.is_null() {
        return XyrisErrorCode::NullPointer;
    }

    let fmt = unsafe { CStr::from_ptr(format) }.to_str();
    let priv_path = unsafe { CStr::from_ptr(out_priv) }.to_str();
    let pub_path = unsafe { CStr::from_ptr(out_pub) }.to_str();
    let pass = if passphrase.is_null() {
        None
    } else {
        match unsafe { CStr::from_ptr(passphrase) }.to_str() {
            Ok(p) => Some(p),
            Err(_) => return XyrisErrorCode::Utf8Error,
        }
    };

    let (fmt, priv_path, pub_path) = match (fmt, priv_path, pub_path) {
        (Ok(f), Ok(p), Ok(p2)) => (f, p, p2),
        _ => return XyrisErrorCode::Utf8Error,
    };

    if fmt != "pem" {
        return XyrisErrorCode::InvalidArgument;
    }

    let (priv_key, pub_key) = match generate_rsa_keypair(bits as usize) {
        Ok(k) => k,
        Err(e) => return e.into(),
    };

    let result = crate::crypto::keys::save_private_key_pem(&priv_key, Path::new(priv_path), pass)
        .and_then(|_| crate::crypto::keys::save_public_key_pem(&pub_key, Path::new(pub_path)));

    match result {
        Ok(_) => XyrisErrorCode::Success,
        Err(e) => e.into(),
    }
}

// Utility functions
#[no_mangle]
pub extern "C" fn xyris_is_encrypted_file(path: *const c_char) -> c_int {
    if path.is_null() {
        return 0;
    }
    let path_str = unsafe { CStr::from_ptr(path) }.to_str();
    match path_str {
        Ok(p) if is_xyris_file(Path::new(p)) => 1,
        _ => 0,
    }
}

// Database
// NOTE: there is deliberately no xyris_db_open export: Database::new opens a
// plaintext SQLite file. The only supported way to open the metadata DB is
// through an unlocked Session (SQLCipher, key derived from the private key).

#[no_mangle]
pub extern "C" fn xyris_db_close(db: *mut XyrisDatabase) {
    if !db.is_null() {
        unsafe { drop(Box::from_raw(db)) };
    }
}

// String free helper
#[no_mangle]
pub extern "C" fn xyris_string_free(s: *mut c_char) {
    if !s.is_null() {
        unsafe { drop(CString::from_raw(s)) };
    }
}
