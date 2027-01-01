use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let include_dir = out_dir.join("include");
    fs::create_dir_all(&include_dir).unwrap();

    let header = r#"
#ifndef XYRIS_H
#define XYRIS_H

#ifdef __cplusplus
extern "C" {
#endif

#include <stddef.h>
#include <stdint.h>

// Opaque types
typedef struct XyrisSession XyrisSession;
typedef struct XyrisDatabase XyrisDatabase;

// Error codes
typedef enum {
    XYRIS_SUCCESS = 0,
    XYRIS_INVALID_ARGUMENT = 1,
    XYRIS_IO_ERROR = 2,
    XYRIS_CRYPTO_ERROR = 3,
    XYRIS_INVALID_PASSPHRASE = 4,
    XYRIS_INVALID_FORMAT = 5,
    XYRIS_NOT_INITIALIZED = 6,
    XYRIS_CANCELLED = 7,
    XYRIS_KEY_PARSING_ERROR = 8,
    XYRIS_DATABASE_ERROR = 9,
    XYRIS_NULL_POINTER = 10,
    XYRIS_UTF8_ERROR = 11,
} XyrisErrorCode;

// Progress callback
typedef void (*XyrisProgressCallback)(void* ctx, uint64_t current, uint64_t total, const char* path);

// Session management
XyrisSession* xyris_session_create(void);
void xyris_session_destroy(XyrisSession* session);
XyrisErrorCode xyris_session_unlock(XyrisSession* session, const char* privkey_path, const char* passphrase);
void xyris_session_lock(XyrisSession* session);
int xyris_session_is_unlocked(XyrisSession* session);

// File operations (with progress callback)
XyrisErrorCode xyris_encrypt_file(XyrisSession* session, const char* src, const char* dst, int use_progress, XyrisProgressCallback cb, void* cb_ctx);
XyrisErrorCode xyris_decrypt_file(XyrisSession* session, const char* src, const char* dst, int use_progress, XyrisProgressCallback cb, void* cb_ctx);

// Folder operations (with progress callback)
XyrisErrorCode xyris_encrypt_folder(XyrisSession* session, const char* src, const char* dst, int use_progress, XyrisProgressCallback cb, void* cb_ctx);
XyrisErrorCode xyris_decrypt_folder(XyrisSession* session, const char* src, const char* dst, int use_progress, XyrisProgressCallback cb, void* cb_ctx);

// Operation control
void xyris_cancel_operation(XyrisSession* session);
void xyris_reset_cancel(XyrisSession* session);

// Key generation
XyrisErrorCode xyris_keygen_rsa(uint32_t bits, const char* format, const char* out_priv, const char* out_pub, const char* passphrase);

// Utilities
int xyris_is_encrypted_file(const char* path);

// Database (no open export: DB access goes through an unlocked Session only)
void xyris_db_close(XyrisDatabase* db);

// Memory management
void xyris_string_free(char* str);

#ifdef __cplusplus
}
#endif

#endif // XYRIS_H
"#;

    fs::write(include_dir.join("xyris.h"), header).unwrap();

    // Tell cargo to link the library
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:include={}", include_dir.display());
}
