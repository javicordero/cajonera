//! Bounded on-disk thumbnail cache with an in-memory LRU manifest.
//!
//! Layout: \`<root>/<2-char shard>/<16-hex key>.png\`. Writes are atomic (temporary file in
//! the same shard directory, then rename). The manifest is kept in memory; it is rebuilt
//! by scanning the cache on demand (startup) and evicted to the byte cap after every write.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use parking_lot::Mutex;

use crate::events::ThumbKey;

/// Default disk budget: 512 MiB of encoded PNGs (architecture §9.2).
pub const DEFAULT_CACHE_BYTES: u64 = 512 * 1024 * 1024;

/// Default budget of decoded RGBA pixels: 1 GiB. A cached 512px thumbnail costs
/// 1 MiB decoded even when its PNG is a few KiB, so encoded size alone is misleading.
pub const DEFAULT_CACHE_DECODED_BYTES: u64 = 1024 * 1024 * 1024;

/// Default maximum number of cached thumbnails.
pub const DEFAULT_CACHE_ENTRIES: usize = 8192;

/// Name of the thumbnails directory under the app cache root.
pub const CACHE_DIR_NAME: &str = "thumbnails";

/// Sharded path of a cached thumbnail.
pub fn cache_path(root: &Path, key: ThumbKey) -> PathBuf {
    let hex = format!("{:016x}", key.0);
    root.join(&hex[..2]).join(format!("{hex}.png"))
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct CacheStats {
    pub entries: usize,
    pub bytes: u64,
    /// RGBA bytes the cached PNGs would occupy when decoded (`width * height * 4`).
    pub decoded_bytes: u64,
}

/// The three ways the cache is bounded. At least one entry is always allowed, so a
/// zero `entries` value is clamped to one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CacheLimits {
    /// Cap on encoded PNG bytes on disk.
    pub encoded_bytes: u64,
    /// Cap on decoded RGBA bytes (`width * height * 4` per PNG).
    pub decoded_bytes: u64,
    /// Cap on the number of cached thumbnails.
    pub entries: usize,
}

impl CacheLimits {
    /// Limits with only the encoded byte cap chosen; the other caps keep their defaults.
    pub fn new(encoded_bytes: u64) -> Self {
        Self {
            encoded_bytes,
            ..Self::default()
        }
    }
}

impl Default for CacheLimits {
    fn default() -> Self {
        Self {
            encoded_bytes: DEFAULT_CACHE_BYTES,
            decoded_bytes: DEFAULT_CACHE_DECODED_BYTES,
            entries: DEFAULT_CACHE_ENTRIES,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    size: u64,
    decoded: u64,
    last_used: u64,
}

struct CacheState {
    entries: HashMap<ThumbKey, Entry>,
    total: u64,
    decoded: u64,
    tick: u64,
}

/// Thread-safe disk cache. Cheap to clone behind an \`Arc\`; all state is behind a mutex.
pub struct ThumbCache {
    root: PathBuf,
    limits: CacheLimits,
    state: Mutex<CacheState>,
    temp_counter: AtomicU64,
}

impl ThumbCache {
    /// Creates the cache handle. No IO happens until [\`ThumbCache::scan\`] or a get/put.
    pub fn new(root: impl Into<PathBuf>, cap_bytes: u64) -> Self {
        Self::with_limits(root, CacheLimits::new(cap_bytes))
    }

    /// Creates the cache handle with encoded, decoded and entry caps.
    pub fn with_limits(root: impl Into<PathBuf>, limits: CacheLimits) -> Self {
        Self {
            root: root.into(),
            limits: CacheLimits {
                entries: limits.entries.max(1),
                ..limits
            },
            state: Mutex::new(CacheState {
                entries: HashMap::new(),
                total: 0,
                decoded: 0,
                tick: 0,
            }),
            temp_counter: AtomicU64::new(0),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn limits(&self) -> CacheLimits {
        self.limits
    }

    pub fn cap_bytes(&self) -> u64 {
        self.limits.encoded_bytes
    }

    pub fn stats(&self) -> CacheStats {
        let state = self.state.lock();
        CacheStats {
            entries: state.entries.len(),
            bytes: state.total,
            decoded_bytes: state.decoded,
        }
    }

    pub fn contains(&self, key: ThumbKey) -> bool {
        self.state.lock().entries.contains_key(&key)
    }

    /// Reads a cached thumbnail, refreshing its LRU position.
    pub fn get(&self, key: ThumbKey) -> Option<Vec<u8>> {
        let path = cache_path(&self.root, key);
        // The largest class is 512 x 512 RGBA. A corrupt cache file must
        // never cause an unbounded allocation before header validation.
        const MAX_PNG: u64 = 2 * 1024 * 1024;
        match fs::File::open(&path).and_then(|file| {
            let mut bytes = Vec::new();
            file.take(MAX_PNG + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_PNG {
                return Err(io::Error::from(io::ErrorKind::InvalidData));
            }
            Ok(bytes)
        }) {
            Ok(bytes) => {
                let mut state = self.state.lock();
                state.tick += 1;
                let tick = state.tick;
                let size = bytes.len() as u64;
                let decoded = decoded_png_bytes(&bytes);
                match state.entries.get_mut(&key) {
                    Some(entry) => {
                        let previous_size = entry.size;
                        let previous_decoded = entry.decoded;
                        entry.size = size;
                        entry.decoded = decoded;
                        entry.last_used = tick;
                        state.total = state
                            .total
                            .saturating_sub(previous_size)
                            .saturating_add(size);
                        state.decoded = state
                            .decoded
                            .saturating_sub(previous_decoded)
                            .saturating_add(decoded);
                    }
                    None => {
                        state.entries.insert(
                            key,
                            Entry {
                                size,
                                decoded,
                                last_used: tick,
                            },
                        );
                        state.total += size;
                        state.decoded += decoded;
                        self.evict_locked(&mut state);
                    }
                }
                Some(bytes)
            }
            Err(_) => {
                let mut state = self.state.lock();
                if let Some(entry) = state.entries.remove(&key) {
                    state.total = state.total.saturating_sub(entry.size);
                    state.decoded = state.decoded.saturating_sub(entry.decoded);
                }
                None
            }
        }
    }

    /// Writes a thumbnail atomically and evicts until the byte cap is respected.
    pub fn put(&self, key: ThumbKey, bytes: &[u8]) -> io::Result<()> {
        let path = cache_path(&self.root, key);
        if let Some(shard) = path.parent() {
            fs::create_dir_all(shard)?;
            let temp = shard.join(format!(
                ".tmp-{}-{}",
                std::process::id(),
                self.temp_counter.fetch_add(1, Ordering::Relaxed)
            ));
            {
                let mut file = fs::File::create(&temp)?;
                file.write_all(bytes)?;
            }
            if let Err(error) = fs::rename(&temp, &path) {
                let _ = fs::remove_file(&temp);
                return Err(error);
            }
        }

        let mut state = self.state.lock();
        state.tick += 1;
        let tick = state.tick;
        let size = bytes.len() as u64;
        let decoded = decoded_png_bytes(bytes);
        if let Some(previous) = state.entries.insert(
            key,
            Entry {
                size,
                decoded,
                last_used: tick,
            },
        ) {
            state.total = state.total.saturating_sub(previous.size);
            state.decoded = state.decoded.saturating_sub(previous.decoded);
        }
        state.total += size;
        state.decoded += decoded;
        self.evict_locked(&mut state);
        Ok(())
    }

    pub fn remove(&self, key: ThumbKey) -> io::Result<()> {
        let path = cache_path(&self.root, key);
        let mut state = self.state.lock();
        if let Some(entry) = state.entries.remove(&key) {
            state.total = state.total.saturating_sub(entry.size);
            state.decoded = state.decoded.saturating_sub(entry.decoded);
        }
        drop(state);
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Rebuilds the manifest from the files on disk and evicts to the cap.
    ///
    /// Call once at startup. Missing cache directories are treated as an empty cache.
    pub fn scan(&self) -> io::Result<CacheStats> {
        let mut found: Vec<(ThumbKey, u64, u64, SystemTime)> = Vec::new();
        if self.root.is_dir() {
            for shard in fs::read_dir(&self.root)? {
                let Ok(shard) = shard else { continue };
                if !shard.file_type().is_ok_and(|kind| kind.is_dir()) {
                    continue;
                }
                let Ok(files) = fs::read_dir(shard.path()) else {
                    continue;
                };
                for file in files {
                    let Ok(file) = file else { continue };
                    let path = file.path();
                    let Some(key) = key_from_path(&path) else {
                        continue;
                    };
                    let Ok(metadata) = file.metadata() else {
                        continue;
                    };
                    if !metadata.is_file() || metadata.len() == 0 {
                        continue;
                    }
                    let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    let decoded = read_decoded_bytes(&path).unwrap_or(metadata.len());
                    found.push((key, metadata.len(), decoded, modified));
                }
            }
        }

        // Approximate LRU across restarts: oldest file first, then assign increasing ticks.
        found.sort_by_key(|(_, _, _, modified)| *modified);

        let mut state = self.state.lock();
        state.entries.clear();
        state.total = 0;
        state.decoded = 0;
        for (index, (key, size, decoded, _)) in found.iter().enumerate() {
            state.entries.insert(
                *key,
                Entry {
                    size: *size,
                    decoded: *decoded,
                    last_used: index as u64,
                },
            );
            state.total += *size;
            state.decoded += *decoded;
        }
        state.tick = found.len() as u64;
        self.evict_locked(&mut state);
        Ok(CacheStats {
            entries: state.entries.len(),
            bytes: state.total,
            decoded_bytes: state.decoded,
        })
    }

    /// Evicts least-recently-used entries until the byte cap is respected.
    pub fn evict(&self) -> CacheStats {
        let mut state = self.state.lock();
        self.evict_locked(&mut state);
        CacheStats {
            entries: state.entries.len(),
            bytes: state.total,
            decoded_bytes: state.decoded,
        }
    }

    fn over_limits(&self, state: &CacheState) -> bool {
        state.total > self.limits.encoded_bytes
            || state.decoded > self.limits.decoded_bytes
            || state.entries.len() > self.limits.entries
    }

    fn evict_locked(&self, state: &mut CacheState) {
        if !self.over_limits(state) {
            return;
        }
        let mut victims: Vec<(ThumbKey, Entry)> = state
            .entries
            .iter()
            .map(|(key, entry)| (*key, *entry))
            .collect();
        victims.sort_by_key(|(_, entry)| entry.last_used);
        for (key, entry) in victims {
            if !self.over_limits(state) {
                break;
            }
            match fs::remove_file(cache_path(&self.root, key)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                // Keep the entry (and its accounting) if the file is locked; retry later.
                Err(_) => continue,
            }
            state.entries.remove(&key);
            state.total = state.total.saturating_sub(entry.size);
            state.decoded = state.decoded.saturating_sub(entry.decoded);
        }
    }
}

const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Decoded RGBA size of a cached PNG from its IHDR; falls back to the encoded size
/// when the bytes are not a readable PNG.
fn decoded_png_bytes(bytes: &[u8]) -> u64 {
    decoded_from_ihdr(bytes).unwrap_or(bytes.len() as u64)
}

fn decoded_from_ihdr(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 24 || !bytes.starts_with(&PNG_MAGIC) || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    Some(u64::from(width) * u64::from(height) * 4)
}

fn read_decoded_bytes(path: &Path) -> Option<u64> {
    let mut head = [0u8; 24];
    let mut file = fs::File::open(path).ok()?;
    file.read_exact(&mut head).ok()?;
    decoded_from_ihdr(&head)
}

fn key_from_path(path: &Path) -> Option<ThumbKey> {
    if path.extension()? != "png" {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    if stem.len() != 16 {
        return None;
    }
    u64::from_str_radix(stem, 16).ok().map(ThumbKey)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;
    use tempfile::tempdir;

    /// A noisy PNG so encoded sizes are meaningful and distinct.
    fn png(seed: u8) -> Vec<u8> {
        let image = RgbaImage::from_fn(32, 32, |x, y| {
            Rgba([
                (x as u8).wrapping_mul(seed),
                (y as u8).wrapping_add(seed),
                (x as u8) ^ (y as u8),
                255,
            ])
        });
        let mut cursor = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut cursor, ImageFormat::Png)
            .unwrap();
        cursor.into_inner()
    }

    #[test]
    fn shard_layout_uses_two_hex_characters() {
        let key = ThumbKey(0xabcd_1234_5678_9f01);
        let path = cache_path(Path::new("/cache"), key);
        assert!(path.ends_with("ab/abcd123456789f01.png"));
    }

    #[test]
    fn put_then_get_roundtrip() {
        let dir = tempdir().unwrap();
        let cache = ThumbCache::new(dir.path(), 1024 * 1024);
        let key = ThumbKey(7);
        assert!(cache.get(key).is_none());
        let bytes = png(3);
        cache.put(key, &bytes).unwrap();
        assert_eq!(cache.get(key).unwrap(), bytes);
        assert_eq!(cache.stats().entries, 1);
        assert_eq!(cache.stats().bytes, bytes.len() as u64);
        assert_eq!(cache.stats().decoded_bytes, 32 * 32 * 4);
    }

    #[test]
    fn eviction_respects_the_byte_cap_and_keeps_the_newest() {
        let dir = tempdir().unwrap();
        let first = png(11);
        let second = png(29);
        let cap = (first.len() + second.len() - 1) as u64;
        let cache = ThumbCache::new(dir.path(), cap);
        cache.put(ThumbKey(1), &first).unwrap();
        cache.put(ThumbKey(2), &second).unwrap();
        assert!(cache.stats().bytes <= cap);
        assert!(!cache.contains(ThumbKey(1)));
        assert!(cache.contains(ThumbKey(2)));
        assert!(!cache_path(dir.path(), ThumbKey(1)).exists());
        assert!(cache_path(dir.path(), ThumbKey(2)).exists());
    }

    #[test]
    fn scan_rebuilds_the_manifest_from_disk() {
        let dir = tempdir().unwrap();
        let bytes = png(5);
        {
            let cache = ThumbCache::new(dir.path(), 1024 * 1024);
            cache.put(ThumbKey(0x10), &bytes).unwrap();
            cache.put(ThumbKey(0x20), &bytes).unwrap();
        }
        let fresh = ThumbCache::new(dir.path(), 1024 * 1024);
        assert_eq!(fresh.stats().entries, 0);
        let stats = fresh.scan().unwrap();
        assert_eq!(stats.entries, 2);
        assert_eq!(stats.bytes, 2 * bytes.len() as u64);
        assert_eq!(fresh.get(ThumbKey(0x10)).unwrap(), bytes);
    }

    #[test]
    fn scan_evicts_to_the_cap() {
        let dir = tempdir().unwrap();
        let bytes = png(7);
        {
            let cache = ThumbCache::new(dir.path(), 1024 * 1024);
            cache.put(ThumbKey(1), &bytes).unwrap();
            cache.put(ThumbKey(2), &bytes).unwrap();
        }
        let small = ThumbCache::new(dir.path(), bytes.len() as u64);
        let stats = small.scan().unwrap();
        assert!(stats.bytes <= bytes.len() as u64);
        assert_eq!(stats.entries, 1);
    }

    #[test]
    fn missing_root_scans_as_empty() {
        let dir = tempdir().unwrap();
        let cache = ThumbCache::new(dir.path().join("does-not-exist"), 1024);
        assert_eq!(cache.scan().unwrap(), CacheStats::default());
    }

    #[test]
    fn decoded_pixel_budget_evicts_even_when_encoded_bytes_fit() {
        let dir = tempdir().unwrap();
        let cache = ThumbCache::with_limits(
            dir.path(),
            CacheLimits {
                encoded_bytes: 1024 * 1024,
                decoded_bytes: 32 * 32 * 4,
                entries: 16,
            },
        );
        cache.put(ThumbKey(1), &png(11)).unwrap();
        cache.put(ThumbKey(2), &png(29)).unwrap();
        let stats = cache.stats();
        assert_eq!(stats.entries, 1);
        assert_eq!(stats.decoded_bytes, 32 * 32 * 4);
        assert!(!cache.contains(ThumbKey(1)));
        assert!(cache.contains(ThumbKey(2)));
    }

    #[test]
    fn entry_cap_evicts_the_least_recently_used() {
        let dir = tempdir().unwrap();
        let cache = ThumbCache::with_limits(
            dir.path(),
            CacheLimits {
                entries: 2,
                ..CacheLimits::default()
            },
        );
        cache.put(ThumbKey(1), &png(1)).unwrap();
        cache.put(ThumbKey(2), &png(2)).unwrap();
        assert!(cache.get(ThumbKey(1)).is_some());
        cache.put(ThumbKey(3), &png(3)).unwrap();
        assert!(cache.contains(ThumbKey(1)));
        assert!(!cache.contains(ThumbKey(2)));
        assert!(cache.contains(ThumbKey(3)));
    }

    #[test]
    fn scan_accounts_decoded_pixels_and_evicts_to_the_decoded_cap() {
        let dir = tempdir().unwrap();
        {
            let cache = ThumbCache::new(dir.path(), 1024 * 1024);
            cache.put(ThumbKey(1), &png(3)).unwrap();
            cache.put(ThumbKey(2), &png(5)).unwrap();
        }
        let small = ThumbCache::with_limits(
            dir.path(),
            CacheLimits {
                decoded_bytes: 32 * 32 * 4,
                ..CacheLimits::default()
            },
        );
        let stats = small.scan().unwrap();
        assert_eq!(stats.entries, 1);
        assert_eq!(stats.decoded_bytes, 32 * 32 * 4);
    }
}
