//! Stable thumbnail cache keys.
//!
//! A key is a 64-bit hash of the file identity (dev+ino when the platform exposes it,
//! otherwise the path), the modification time, the size, the thumbnail class and the
//! codec version. It is deterministic across runs, so the on-disk cache survives restarts,
//! and it changes whenever the source changes in a way that invalidates the thumbnail.

use std::fs::Metadata;
use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::events::{ThumbClass, ThumbKey};

/// Bumped whenever the decode/resize pipeline changes its output, invalidating cached PNGs.
pub const CODEC_VERSION: u32 = 1;

const DOMAIN: &[u8] = b"cajonera/thumbnails/v1";

impl ThumbKey {
    /// Computes the cache key for \`path\` from an already-obtained \`metadata\`.
    ///
    /// Callers must pass the metadata of the same file they are about to decode; the
    /// worker recomputes it before decoding and rejects the request if it no longer matches.
    pub fn of(path: &Path, metadata: &Metadata, class: ThumbClass) -> Self {
        let mut hasher = Fnv1a::new();
        hasher.write(DOMAIN);
        hasher.write_u32(CODEC_VERSION);
        hasher.write_u32(class.long_edge());

        match file_identity(metadata) {
            Some((device, inode)) => {
                hasher.write_u8(1);
                hasher.write_u64(device);
                hasher.write_u64(inode);
            }
            None => {
                hasher.write_u8(0);
                hasher.write(path.as_os_str().as_encoded_bytes());
            }
        }

        hasher.write_u64(metadata.len());
        match mtime_nanos(metadata) {
            Some(nanos) => {
                hasher.write_u8(1);
                hasher.write_u128(nanos);
            }
            None => hasher.write_u8(0),
        }

        ThumbKey(hasher.finish())
    }
}

fn mtime_nanos(metadata: &Metadata) -> Option<u128> {
    let modified = metadata.modified().ok()?;
    Some(
        modified
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0),
    )
}

#[cfg(unix)]
fn file_identity(metadata: &Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
fn file_identity(_metadata: &Metadata) -> Option<(u64, u64)> {
    // v1 targets Linux; other platforms fall back to hashing the path.
    None
}

/// FNV-1a 64-bit. Small, dependency-free and stable across runs and Rust versions,
/// unlike \`std::collections::hash_map::DefaultHasher\` whose algorithm is unspecified.
struct Fnv1a(u64);

impl Fnv1a {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;

    fn new() -> Self {
        Self(Self::OFFSET_BASIS)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn write_u8(&mut self, value: u8) {
        self.write(&[value]);
    }

    fn write_u32(&mut self, value: u32) {
        self.write(&value.to_le_bytes());
    }

    fn write_u64(&mut self, value: u64) {
        self.write(&value.to_le_bytes());
    }

    fn write_u128(&mut self, value: u128) {
        self.write(&value.to_le_bytes());
    }

    fn finish(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{Duration, SystemTime};
    use tempfile::tempdir;

    fn key_for(path: &Path) -> ThumbKey {
        let metadata = fs::metadata(path).unwrap();
        ThumbKey::of(path, &metadata, ThumbClass::Px128)
    }

    #[test]
    fn key_is_stable_for_the_same_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.png");
        fs::write(&path, b"pixels").unwrap();
        assert_eq!(key_for(&path), key_for(&path));
    }

    #[test]
    fn touched_mtime_changes_the_key() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.png");
        fs::write(&path, b"pixels").unwrap();
        let before = key_for(&path);
        let file = fs::File::options().write(true).open(&path).unwrap();
        let mtime = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        file.set_times(fs::FileTimes::new().set_modified(mtime))
            .unwrap();
        drop(file);
        assert_ne!(before, key_for(&path));
    }

    #[test]
    fn size_change_changes_the_key() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.png");
        fs::write(&path, b"short").unwrap();
        let before = key_for(&path);
        fs::write(&path, b"a longer payload").unwrap();
        assert_ne!(before, key_for(&path));
    }

    #[test]
    fn class_changes_the_key() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("a.png");
        fs::write(&path, b"pixels").unwrap();
        let metadata = fs::metadata(&path).unwrap();
        assert_ne!(
            ThumbKey::of(&path, &metadata, ThumbClass::Px128),
            ThumbKey::of(&path, &metadata, ThumbClass::Px512),
        );
    }

    #[test]
    fn non_ascii_paths_are_stable() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("ñandú 日本語 🗂.png");
        fs::write(&path, b"pixels").unwrap();
        assert_eq!(key_for(&path), key_for(&path));
        let other = dir.path().join("ñandú 日本語 🗂-2.png");
        fs::write(&other, b"pixels").unwrap();
        assert_ne!(key_for(&path), key_for(&other));
    }
}
