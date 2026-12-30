//! The saved index: one immutable file per segment and a manifest that names them.
//!
//! ```text
//! global-index.v2/
//!   manifest.json    the current generation; replaced atomically
//!   seg-*.bin        segments; written once under a new name, then only read or deleted
//!   update.lock      held by the process that is updating the index
//! ```
//!
//! A mapped file is never replaced, which Windows would refuse and Unix would let happen
//! under a reader. An update writes new segments next to the old ones, points the manifest
//! at them and then deletes what nobody names any more. A file that another process still
//! maps may refuse to be deleted on Windows; a later update tries again.
//!
//! Several Cajonera processes can share the directory. Only the holder of the lock writes
//! or deletes; the others keep serving what they opened.

use std::collections::HashSet;
use std::fs::{File, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use cajonera_mmap::FileMap;
use serde::{Deserialize, Serialize};

use crate::config::atomic_write;
use crate::ids::CancelToken;

use super::segment::{Segment, invalid};

const MANIFEST: &str = "manifest.json";
const LOCK: &str = "update.lock";
/// The single-file index that 0.8 and earlier kept next to this directory.
const OLD_CACHES: [&str; 2] = ["global-index.v1.bin", "global-index.v1.bin.tmp"];

#[derive(Serialize, Deserialize)]
struct Manifest {
    version: u32,
    /// Tells this generation from any other.
    id: u64,
    times: IndexTimes,
    segments: Vec<SavedSegment>,
}

#[derive(Serialize, Deserialize)]
struct SavedSegment {
    file: String,
    len: u64,
    sum: u64,
}

const MANIFEST_VERSION: u32 = 2;

/// When the index last matched the disk, in seconds since the Unix epoch.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub(super) struct IndexTimes {
    /// Start of the last full scan.
    pub built: u64,
    /// Start of the last check of each [`super::Tier`].
    pub checked: [u64; 3],
}

pub(super) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |now| now.as_secs())
}

/// A saved generation, opened.
pub(super) struct Saved {
    pub id: u64,
    pub times: IndexTimes,
    pub segments: Vec<Arc<Segment>>,
}

/// The directory of a saved index.
pub struct IndexStore {
    dir: PathBuf,
}

impl IndexStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The generation on disk now, if there is a readable one.
    pub(super) fn current_id(&self) -> Option<u64> {
        self.manifest().ok().map(|manifest| manifest.id)
    }

    fn manifest(&self) -> io::Result<Manifest> {
        let manifest: Manifest = serde_json::from_slice(&std::fs::read(self.dir.join(MANIFEST))?)?;
        if manifest.version != MANIFEST_VERSION
            || !manifest.segments.iter().all(|s| is_segment_name(&s.file))
        {
            return Err(invalid("unknown manifest"));
        }
        Ok(manifest)
    }

    /// Open every segment of the current generation, or none of them.
    pub(super) fn load(&self) -> io::Result<Saved> {
        let mut attempts = 3;
        loop {
            attempts -= 1;
            let map_files = can_map(&self.dir);
            let manifest = self.manifest()?;
            let opened = crate::batch::filter_map(&manifest.segments, |_, saved| {
                Some(self.open_segment(saved, map_files))
            });
            match opened.into_iter().collect::<io::Result<_>>() {
                // Another process replaced the generation between the two reads.
                Err(error) if error.kind() == io::ErrorKind::NotFound && attempts > 0 => {}
                Err(error) => return Err(error),
                Ok(segments) => {
                    return Ok(Saved {
                        id: manifest.id,
                        times: manifest.times,
                        segments,
                    });
                }
            }
        }
    }

    fn open_segment(&self, saved: &SavedSegment, map_files: bool) -> io::Result<Arc<Segment>> {
        let path = self.dir.join(&saved.file);
        let mut segment = match map_files.then(|| FileMap::open(&path)) {
            Some(Ok(map)) => Segment::from_map(map)?,
            Some(Err(error)) if error.kind() == io::ErrorKind::NotFound => return Err(error),
            _ => Segment::from_memory(std::fs::read(&path)?)?,
        };
        if segment.len() as u64 != saved.len || segment.meta_sum() != saved.sum {
            return Err(invalid("not the one in the manifest"));
        }
        segment.file = Some(saved.file.clone());
        Ok(Arc::new(segment))
    }

    /// Compare the checksum of every saved segment. It reads the files instead of the maps,
    /// so the check does not count them all as memory of this process.
    pub(super) fn verify(&self, segments: &[Arc<Segment>], cancel: &CancelToken) -> bool {
        let mut buffer = Vec::new();
        segments
            .iter()
            .filter_map(|segment| segment.file.as_deref())
            .take_while(|_| !cancel.is_cancelled())
            .all(|file| {
                buffer.clear();
                match File::open(self.dir.join(file))
                    .and_then(|mut file| io::Read::read_to_end(&mut file, &mut buffer))
                {
                    Ok(_) => Segment::verify_data(&buffer),
                    // Deleted by a newer generation: its contents were not at fault.
                    Err(error) => error.kind() == io::ErrorKind::NotFound,
                }
            })
    }

    /// Become the only writer. `None` if another process is, or the directory cannot be
    /// written; an index built then stays in memory.
    pub fn begin_update(&self) -> Option<IndexUpdate> {
        let lock = std::fs::create_dir_all(&self.dir).and_then(|()| {
            let lock = File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(self.dir.join(LOCK))?;
            match lock.try_lock() {
                Ok(()) => Ok(Some(lock)),
                Err(TryLockError::WouldBlock) => Ok(None),
                Err(TryLockError::Error(error)) => Err(error),
            }
        });
        match lock {
            Ok(lock) => Some(IndexUpdate {
                map_files: can_map(&self.dir),
                dir: self.dir.clone(),
                started: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |t| t.as_nanos() as u64),
                written: AtomicU64::new(0),
                commits: AtomicU64::new(0),
                failed: AtomicBool::new(false),
                _lock: lock?,
            }),
            Err(error) => {
                tracing::warn!(%error, dir = %self.dir.display(), "cannot save the global index");
                None
            }
        }
    }
}

/// The exclusive right to write the saved index. Dropping it deletes every segment the
/// manifest does not name, so replace the old generation in memory first: Windows may
/// refuse to delete files that are still mapped.
pub struct IndexUpdate {
    dir: PathBuf,
    map_files: bool,
    /// Nanoseconds since the Unix epoch. Makes segment names and generation ids unique.
    started: u64,
    written: AtomicU64,
    commits: AtomicU64,
    failed: AtomicBool,
    _lock: File,
}

impl IndexUpdate {
    /// Save one segment and serve it from its file. If the disk refuses it, for example
    /// because it is full, this and later segments are served from memory.
    pub(super) fn write(&self, bytes: Vec<u8>) -> io::Result<Segment> {
        if self.failed.load(Ordering::Relaxed) {
            return Segment::from_memory(bytes);
        }
        let number = self.written.fetch_add(1, Ordering::Relaxed);
        let name = format!("seg-{:016x}-{number:04x}.bin", self.started);
        let path = self.dir.join(&name);
        if let Err(error) = write_segment(&path, &bytes) {
            tracing::warn!(%error, "keeping the global index in memory");
            self.failed.store(true, Ordering::Relaxed);
            let _ = std::fs::remove_file(&path);
            return Segment::from_memory(bytes);
        }
        let mut segment = match self.map_files.then(|| FileMap::open(&path)) {
            Some(Ok(map)) => Segment::from_map(map)?,
            _ => Segment::from_memory(bytes)?,
        };
        segment.file = Some(name);
        Ok(segment)
    }

    /// Make `segments` the saved index. Returns the id of the new generation.
    pub(super) fn commit(&self, segments: &[Arc<Segment>], times: IndexTimes) -> io::Result<u64> {
        let saved = segments
            .iter()
            .map(|segment| {
                Some(SavedSegment {
                    file: segment.file.clone()?,
                    len: segment.len() as u64,
                    sum: segment.meta_sum(),
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| io::Error::other("part of the global index is only in memory"));
        let id = self.started + self.commits.fetch_add(1, Ordering::Relaxed);
        let manifest = saved.map(|segments| Manifest {
            version: MANIFEST_VERSION,
            id,
            times,
            segments,
        });
        // Segments are not flushed one by one: after a power loss, their checksums tell
        // whether they reached the disk.
        atomic_write(&self.dir.join(MANIFEST), &serde_json::to_vec(&manifest?)?)?;
        Ok(id)
    }

    /// Delete the segments the manifest does not name, and the cache of old versions.
    fn collect_garbage(&self) {
        let store = IndexStore::new(&self.dir);
        let used: HashSet<String> = match store.manifest() {
            Ok(manifest) => manifest.segments.into_iter().map(|s| s.file).collect(),
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return,
            Err(_) => HashSet::new(),
        };
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if let Some(name) = entry.file_name().to_str()
                && is_segment_name(name)
                && !used.contains(name)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        if let Some(parent) = self.dir.parent() {
            for old in OLD_CACHES {
                let _ = std::fs::remove_file(parent.join(old));
            }
        }
    }
}

impl Drop for IndexUpdate {
    fn drop(&mut self) {
        self.collect_garbage();
    }
}

fn write_segment(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::options().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    cajonera_mmap::freeze(&file)
}

/// Names come from a file, so they must not lead out of the directory.
fn is_segment_name(name: &str) -> bool {
    name.strip_prefix("seg-")
        .and_then(|rest| rest.strip_suffix(".bin"))
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit()))
}

/// Whether files in `dir` can be mapped safely. A network or removable drive can vanish,
/// and touching a mapped page then kills the process; reading a file only fails.
fn can_map(dir: &Path) -> bool {
    #[cfg(windows)]
    {
        cajonera_winshare::volumes::is_fixed_drive(dir)
    }
    #[cfg(target_os = "linux")]
    {
        // NFS, SMB, CIFS, SMB2, FUSE, 9p, Ceph and AFS.
        const REMOTE: [u32; 8] = [
            0x6969,
            0x517b,
            0xff53_4d42,
            0xfe53_4d42,
            0x6573_5546,
            0x0102_1997,
            0x00c3_6400,
            0x5346_414f,
        ];
        rustix::fs::statfs(dir).is_ok_and(|fs| !REMOTE.contains(&(fs.f_type as u32)))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        const MNT_LOCAL: u32 = 0x1000;
        rustix::fs::statfs(dir).is_ok_and(|fs| fs.f_flags & MNT_LOCAL != 0)
    }
}
