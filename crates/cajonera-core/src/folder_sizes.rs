//! Logical directory totals. Background workers share only the bounded cache.
//!
//! The cache answers two questions. A complete total younger than [`TTL`] is
//! served without touching the disk. After that, a directory whose own stamp
//! (`mtime` and identity) is unchanged is replayed: its direct byte count and
//! subfolder names are reused, and only the subfolders are visited. Replay runs
//! through the ordinary traversal, so links, mounts, depth, budgets and
//! cancellation follow the same rules as a listing.
use crate::CancelToken;
use parking_lot::Mutex;
#[cfg(target_os = "linux")]
use rustix::fs::{Dir as ReadDir, Mode, OFlags, ResolveFlags, openat2};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::Metadata;
#[cfg(not(target_os = "linux"))]
use std::fs::ReadDir;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

const CACHE_BYTES: usize = 16 * 1024 * 1024;
const CACHE_ENTRIES: usize = 32 * 1024;
/// How long a complete total is served without checking the disk.
pub const TTL: Duration = Duration::from_secs(60);
/// How long an unchanged directory may skip a listing. A file that grows in
/// place leaves its directory's `mtime` alone, so reuse has to end.
pub const MAX_AGE: Duration = Duration::from_secs(10 * 60);
/// A directory modified this recently can change again within the resolution
/// of its timestamp, so its stamp proves nothing yet.
const SETTLE: Duration = Duration::from_secs(2);
/// Wider directories are listed every time instead of filling the cache.
const MAX_CHILDREN: usize = 4096;
const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Total {
    pub bytes: u64,
    pub partial: bool,
}

impl Total {
    fn add(&mut self, other: Self) {
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.partial |= other.partial;
    }
}

/// Identity and last change of one directory. It says nothing about the
/// contents of its files or subfolders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    modified: SystemTime,
    /// Device, inode and `ctime`: catches replaced folders and restored times.
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
    #[cfg(not(unix))]
    identity: Option<SystemTime>,
}

impl Stamp {
    fn new(meta: &Metadata) -> Option<Self> {
        let modified = meta.modified().ok()?;
        // A timestamp in the future is an error here, and is not trusted.
        if SystemTime::now().duration_since(modified).ok()? < SETTLE {
            return None;
        }
        #[cfg(unix)]
        let identity = {
            use std::os::unix::fs::MetadataExt;
            (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec())
        };
        #[cfg(not(unix))]
        let identity = meta.created().ok();
        Some(Self { modified, identity })
    }
}

/// What one directory contributes on its own, valid while its stamp holds.
struct Listing {
    stamp: Stamp,
    bytes: u64,
    children: Vec<Box<OsStr>>,
    listed: Instant,
}

struct Record {
    /// May be partial: such a total is never returned, but the listing is good.
    total: Total,
    listing: Option<Arc<Listing>>,
    expires: Instant,
    touch: u64,
}

struct Cache {
    values: HashMap<Arc<Path>, Record>,
    order: BTreeMap<u64, Arc<Path>>,
    clock: u64,
    bytes: usize,
    max_entries: usize,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            values: HashMap::new(),
            order: BTreeMap::new(),
            clock: 0,
            bytes: 0,
            max_entries: CACHE_ENTRIES,
        }
    }
}

impl Cache {
    fn touch(&mut self, path: &Path) {
        let Some((key, _)) = self.values.get_key_value(path) else {
            return;
        };
        let key = key.clone();
        if let Some(record) = self.values.get_mut(path) {
            self.order.remove(&record.touch);
            self.clock += 1;
            record.touch = self.clock;
            self.order.insert(self.clock, key);
        }
    }

    /// A complete and recent total.
    fn get(&mut self, path: &Path) -> Option<(Total, Instant)> {
        let record = self.values.get(path)?;
        if record.total.partial || record.expires <= Instant::now() {
            return None;
        }
        let found = (record.total, record.expires);
        self.touch(path);
        Some(found)
    }

    /// The remembered listing of a directory whose stamp is still `stamp`.
    fn listing(&mut self, path: &Path, stamp: Stamp) -> Option<Arc<Listing>> {
        let listing = self.values.get(path)?.listing.clone()?;
        if listing.stamp != stamp || listing.listed.elapsed() >= MAX_AGE {
            return None;
        }
        self.touch(path);
        Some(listing)
    }

    // Conservative allowance for both indexes, allocation and record overhead.
    fn cost(path: &Path, listing: Option<&Arc<Listing>>) -> usize {
        let listing = listing.map_or(0, |l| {
            128 + l.children.iter().map(|c| 32 + c.len()).sum::<usize>()
        });
        256 + path.as_os_str().len() + listing
    }

    fn remove(&mut self, path: &Path) {
        if let Some(record) = self.values.remove(path) {
            self.order.remove(&record.touch);
            self.bytes -= Self::cost(path, record.listing.as_ref());
        }
    }

    fn put(&mut self, path: &Path, total: Total, listing: Option<Arc<Listing>>, expires: Instant) {
        self.remove(path);
        if total.partial && listing.is_none() {
            return;
        }
        let key: Arc<Path> = path.into();
        self.bytes += Self::cost(path, listing.as_ref());
        self.clock += 1;
        self.order.insert(self.clock, key.clone());
        self.values.insert(
            key,
            Record {
                total,
                listing,
                expires,
                touch: self.clock,
            },
        );
        while self.bytes > CACHE_BYTES || self.values.len() > self.max_entries {
            let Some((_, oldest)) = self.order.first_key_value() else {
                break;
            };
            let oldest = oldest.clone();
            self.remove(&oldest);
        }
    }
}

enum Child {
    Leaf,
    Directory(PathBuf),
}

struct Frame {
    path: PathBuf,
    #[cfg(target_os = "linux")]
    entries: ReadDir,
    /// Opened only when the directory has to be listed.
    #[cfg(not(target_os = "linux"))]
    entries: Option<ReadDir>,
    /// A trusted earlier listing, and the next subfolder to visit.
    replay: Option<(Arc<Listing>, usize)>,
    stamp: Option<Stamp>,
    /// Bytes of the files directly inside, without subfolders.
    own: u64,
    /// Subfolder names, until an error or an excess makes them unusable.
    children: Option<Vec<Box<OsStr>>>,
    listed: Instant,
    total: Total,
    expires: Instant,
}

impl Frame {
    fn count(&mut self, bytes: u64) {
        self.own = self.own.saturating_add(bytes);
        self.total.bytes = self.total.bytes.saturating_add(bytes);
    }

    fn replay(&mut self, listing: Arc<Listing>) {
        self.count(listing.bytes);
        self.listed = listing.listed;
        self.expires = self.expires.min(listing.listed + MAX_AGE);
        self.replay = Some((listing, 0));
    }

    fn next_child(&mut self) -> std::io::Result<Option<Child>> {
        if let Some((listing, next)) = &mut self.replay {
            let name = listing.children.get(*next);
            *next += 1;
            return Ok(name.map(|name| Child::Directory(self.path.join(name.as_ref()))));
        }
        let child = self.read_child();
        match &child {
            Ok(Some(Child::Directory(path))) => {
                if let (Some(names), Some(name)) = (&mut self.children, path.file_name())
                    && names.len() < MAX_CHILDREN
                {
                    names.push(name.into());
                } else {
                    self.children = None;
                }
            }
            Ok(_) => {}
            Err(_) => self.children = None,
        }
        child
    }

    /// The listing to remember, if every entry was read under a settled stamp.
    fn listing(&mut self) -> Option<Arc<Listing>> {
        if let Some((listing, _)) = self.replay.take() {
            return Some(listing);
        }
        Some(Arc::new(Listing {
            stamp: self.stamp?,
            bytes: self.own,
            children: self.children.take()?,
            listed: self.listed,
        }))
    }

    #[cfg(target_os = "linux")]
    fn read_child(&mut self) -> std::io::Result<Option<Child>> {
        use rustix::fs::{AtFlags, FileType, statat};
        use std::os::unix::ffi::OsStrExt;
        // Only directories need an allocated full path (for cache keys).
        while let Some(entry) = self.entries.read() {
            let item = entry?;
            let name = item.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            if item.file_type() != FileType::Directory {
                let stat = statat(
                    self.entries.fd()?,
                    name,
                    AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT,
                )?;
                match FileType::from_raw_mode(stat.st_mode) {
                    FileType::RegularFile => {
                        self.count(stat.st_size as u64);
                        return Ok(Some(Child::Leaf));
                    }
                    FileType::Directory => {}
                    _ => return Ok(Some(Child::Leaf)),
                }
            }
            return Ok(Some(Child::Directory(
                self.path.join(std::ffi::OsStr::from_bytes(name.to_bytes())),
            )));
        }
        Ok(None)
    }

    #[cfg(not(target_os = "linux"))]
    fn read_child(&mut self) -> std::io::Result<Option<Child>> {
        let Some(item) = self.entries.as_mut().and_then(Iterator::next) else {
            return Ok(None);
        };
        let item = item?;
        let m = item.metadata()?;
        if !crate::properties::is_link(&m) {
            if m.is_dir() {
                return Ok(Some(Child::Directory(item.path())));
            }
            if m.is_file() {
                self.count(m.len());
            }
        }
        Ok(Some(Child::Leaf))
    }

    fn open(path: PathBuf, parent: Option<&Self>) -> std::io::Result<Self> {
        #[cfg(target_os = "linux")]
        let (entries, meta) = {
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
            let fd = if let Some(parent) = parent {
                openat2(
                    parent.entries.fd()?,
                    path.file_name().ok_or(std::io::ErrorKind::InvalidInput)?,
                    flags,
                    Mode::empty(),
                    ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
                )?
            } else {
                openat2(
                    rustix::fs::CWD,
                    &path,
                    flags,
                    Mode::empty(),
                    ResolveFlags::NO_SYMLINKS,
                )?
            };
            // Stamp the directory that is open, before reading any entry.
            let dir = std::fs::File::from(fd);
            let meta = dir.metadata()?;
            (ReadDir::new(dir)?, meta)
        };
        #[cfg(not(target_os = "linux"))]
        let (entries, meta) = {
            let _ = parent;
            let meta = std::fs::symlink_metadata(&path)?;
            if crate::properties::is_link(&meta) || !meta.is_dir() {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            (None, meta)
        };
        let now = Instant::now();
        Ok(Self {
            path,
            entries,
            replay: None,
            stamp: Stamp::new(&meta),
            own: 0,
            children: Some(Vec::new()),
            listed: now,
            total: Total::default(),
            expires: now + TTL,
        })
    }
}

/// A finite budget shared by the whole viewport. Manual requests have no deadline.
pub struct Budget {
    until: Instant,
    left: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            until: Instant::now() + Duration::from_millis(100),
            left: 4096,
        }
    }
}

impl Budget {
    pub fn exhausted(&self) -> bool {
        self.left == 0 || Instant::now() >= self.until
    }
}

/// What one pass over several folders may use.
#[derive(Clone, Copy)]
struct Limits {
    /// Directory entries, shared by all the folders.
    steps: usize,
    deadline: Instant,
    /// Longest time on one folder before moving on to the next.
    turn: Duration,
}

#[derive(Default)]
pub struct Scanner {
    cache: Arc<Mutex<Cache>>,
    parked: HashMap<PathBuf, Vec<Frame>>,
    nvme: HashSet<PathBuf>,
    stack: Vec<Frame>,
    mounts: HashSet<PathBuf>,
    local: HashSet<PathBuf>,
    /// Whether the filesystem under a root updates directory times.
    dated: HashMap<PathBuf, bool>,
    /// Directories listed and replayed.
    #[cfg(test)]
    visits: (usize, usize),
}

/// Fail open on desktops without Linux battery telemetry.
pub fn low_battery() -> bool {
    #[cfg(target_os = "linux")]
    if let Ok(supplies) = std::fs::read_dir("/sys/class/power_supply") {
        return supplies.flatten().any(|s| {
            let path = s.path();
            std::fs::read_to_string(path.join("status")).is_ok_and(|v| v.trim() == "Discharging")
                && std::fs::read_to_string(path.join("capacity"))
                    .ok()
                    .and_then(|v| v.trim().parse::<u8>().ok())
                    .is_some_and(|v| v <= 20)
        });
    }
    false
}

impl Scanner {
    pub fn discard_cursor(&mut self) {
        self.stack.clear();
        self.parked.clear();
    }

    /// A complete total computed within [`TTL`]. Never touches the disk.
    pub fn cached(&mut self, path: &Path) -> Option<Total> {
        self.cache.lock().get(path).map(|(total, _)| total)
    }

    pub fn refresh_mounts(&mut self) {
        self.mounts.clear();
        self.local.clear();
        self.nvme.clear();
        self.dated.clear();
        #[cfg(target_os = "linux")]
        if let Ok(data) = std::fs::read_to_string("/proc/self/mountinfo") {
            let records = crate::mounts::mountinfo::parse(&data);
            let mut top = std::collections::BTreeMap::new();
            for m in &records {
                top.insert(m.mount_point.clone(), m);
            }
            for m in top.into_values() {
                self.dated.insert(
                    m.mount_point.clone(),
                    matches!(
                        m.fs_type.as_str(),
                        "ext4" | "xfs" | "btrfs" | "f2fs" | "tmpfs"
                    ),
                );
                // Be conservative about secondary disks, FUSE, network and virtual mounts.
                if matches!(m.mount_point.to_str(), Some("/" | "/home"))
                    && matches!(m.fs_type.as_str(), "ext4" | "xfs" | "btrfs" | "f2fs")
                    && !records
                        .iter()
                        .any(|r| r.fs_type == "autofs" && m.mount_point.starts_with(&r.mount_point))
                {
                    self.local.insert(m.mount_point.clone());
                    let device = format!("/sys/dev/block/{}/uevent", m.device);
                    if std::fs::read_to_string(device)
                        .is_ok_and(|v| v.lines().any(|l| l.starts_with("DEVNAME=nvme")))
                    {
                        self.nvme.insert(m.mount_point.clone());
                    }
                }
                self.mounts.insert(m.mount_point.clone());
            }
        }
        #[cfg(windows)]
        for drive in cajonera_winshare::volumes::drives(false) {
            if !drive.remote && !drive.removable {
                self.local.insert(drive.root.clone());
            }
            self.mounts.insert(drive.root);
        }
    }

    pub fn automatic(&self, path: &Path) -> bool {
        path.ancestors()
            .find(|p| self.mounts.contains(*p))
            .is_some_and(|p| self.local.contains(p))
    }

    /// Whether directory times under `path` can be trusted. FAT and exFAT do not
    /// maintain them, and network filesystems may serve them late.
    fn dated(&mut self, path: &Path) -> bool {
        if let Some(known) = path.ancestors().find_map(|p| self.dated.get(p)) {
            return *known;
        }
        #[cfg(windows)]
        if let Some(root) = path.ancestors().find(|p| self.local.contains(*p)) {
            // Asked only for the drive being scanned, to let others sleep.
            let known = cajonera_winshare::volumes::local_volume_details(root)
                .is_some_and(|(fs, _)| matches!(fs.as_str(), "NTFS" | "ReFS"));
            self.dated.insert(root.to_owned(), known);
            return known;
        }
        false
    }

    pub fn invalidate(&mut self, roots: &[PathBuf]) {
        if roots.is_empty() {
            return;
        }
        self.parked.retain(|p, _| {
            !roots
                .iter()
                .any(|root| p.starts_with(root) || root.starts_with(p))
        });
        let mut cache = self.cache.lock();
        let stale: Vec<_> = cache
            .values
            .keys()
            .filter(|key| {
                roots
                    .iter()
                    .any(|root| key.starts_with(root) || root.starts_with(key))
            })
            .cloned()
            .collect();
        for key in stale {
            cache.remove(&key);
        }
    }

    /// Only complete, unfiltered listings may seed the recursive cache.
    pub fn remember_listing(
        &mut self,
        path: &Path,
        bytes: u64,
        children: &[PathBuf],
        expires: Instant,
    ) -> bool {
        let mut cache = self.cache.lock();
        let mut total = Total {
            bytes,
            partial: false,
        };
        let mut until = expires;
        for child in children {
            if self.mounts.contains(child) {
                return false;
            }
            let Some((value, deadline)) = cache.get(child) else {
                return false;
            };
            total.add(value);
            until = until.min(deadline);
        }
        // The pane's sum is newer: keep an earlier listing only if it agrees.
        let listing = cache
            .values
            .get(path)
            .and_then(|r| r.listing.clone())
            .filter(|l| l.bytes == bytes);
        cache.put(path, total, listing, until);
        true
    }

    pub fn parallel(&self, paths: &[PathBuf]) -> bool {
        paths.len() > 1
            && paths.iter().all(|p| {
                p.ancestors()
                    .find(|a| self.mounts.contains(*a))
                    .is_some_and(|m| self.nvme.contains(m))
            })
    }

    /// Split the same time and entry budget across two workers on fast storage.
    pub fn batch(
        &mut self,
        paths: &[PathBuf],
        phase: u8,
        parallel: bool,
        cancel: &CancelToken,
    ) -> HashMap<PathBuf, Total> {
        let (steps, ms) = match phase {
            0 => (4096, 25),
            1 => (16384, 100),
            _ => (65536, 200),
        };
        let limits = Limits {
            steps,
            deadline: Instant::now() + Duration::from_millis(ms),
            turn: Duration::from_millis(2),
        };
        // Release cursors for rows that left the viewport.
        self.parked.retain(|path, _| paths.contains(path));
        if !parallel || paths.len() < 2 {
            return self.rounds(paths, limits, cancel);
        }
        self.split(paths, limits, cancel)
    }

    /// Give each half of `paths` to its own worker, with half of the entries.
    fn split(
        &mut self,
        paths: &[PathBuf],
        limits: Limits,
        cancel: &CancelToken,
    ) -> HashMap<PathBuf, Total> {
        let limits = Limits {
            steps: limits.steps / 2,
            ..limits
        };
        let (left, right) = paths.split_at(paths.len() / 2);
        let mut peer = Self {
            cache: self.cache.clone(),
            mounts: self.mounts.clone(),
            local: self.local.clone(),
            dated: self.dated.clone(),
            ..Self::default()
        };
        for path in right {
            if let Some(cursor) = self.parked.remove(path) {
                peer.parked.insert(path.clone(), cursor);
            }
        }
        let mut results = std::thread::scope(|scope| {
            let other = std::thread::Builder::new()
                .name("folder-sizes-nvme".into())
                .spawn_scoped(scope, || peer.rounds(right, limits, cancel));
            let mut out = self.rounds(left, limits, cancel);
            if let Ok(handle) = other
                && let Ok(more) = handle.join()
            {
                out.extend(more);
            }
            out
        });
        self.parked.extend(peer.parked);
        if cancel.is_cancelled() {
            results.clear();
        }
        results
    }

    fn rounds(
        &mut self,
        paths: &[PathBuf],
        limits: Limits,
        cancel: &CancelToken,
    ) -> HashMap<PathBuf, Total> {
        let mut left = limits.steps;
        let mut queue: std::collections::VecDeque<_> =
            paths.iter().filter(|p| self.automatic(p)).collect();
        let mut out = HashMap::new();
        while let Some(path) = queue.pop_front() {
            if left == 0 || Instant::now() >= limits.deadline || cancel.is_cancelled() {
                break;
            }
            let slice = left.min(if queue.is_empty() { left } else { 128 });
            let mut budget = Budget {
                left: slice,
                until: limits.deadline.min(Instant::now() + limits.turn),
            };
            if let Some(value) = self.scan(path, Some(&mut budget), cancel) {
                out.insert(path.clone(), value);
                if self.parked.contains_key(path) {
                    queue.push_back(path);
                }
            }
            left -= slice - budget.left;
        }
        out
    }

    /// Open a directory and replay its remembered listing if it still holds.
    fn enter(&mut self, path: PathBuf, dated: bool) -> std::io::Result<()> {
        let mut frame = Frame::open(path, self.stack.last())?;
        if !dated {
            frame.stamp = None;
        }
        let known = frame
            .stamp
            .and_then(|stamp| self.cache.lock().listing(&frame.path, stamp));
        #[cfg(test)]
        if known.is_some() {
            self.visits.1 += 1;
        } else {
            self.visits.0 += 1;
        }
        if let Some(listing) = known {
            frame.replay(listing);
        } else {
            #[cfg(not(target_os = "linux"))]
            {
                frame.entries = Some(std::fs::read_dir(&frame.path)?);
            }
        }
        self.stack.push(frame);
        Ok(())
    }

    /// Total one directory. A budgeted pass accepts recent totals as they are;
    /// an explicit request, without a budget, checks every directory again
    /// where its time can be trusted.
    pub fn scan(
        &mut self,
        path: &Path,
        mut budget: Option<&mut Budget>,
        cancel: &CancelToken,
    ) -> Option<Total> {
        if cancel.is_cancelled() {
            return None;
        }
        let dated = self.dated(path);
        let recheck = dated && budget.is_none();
        if !recheck && let Some(total) = self.cached(path) {
            self.parked.remove(path);
            return Some(total);
        }
        self.stack = self.parked.remove(path).unwrap_or_default();
        if self
            .stack
            .first()
            .is_none_or(|f| f.path != path || f.expires <= Instant::now())
        {
            self.stack.clear();
            self.enter(path.to_owned(), dated).ok()?;
        }
        loop {
            if cancel.is_cancelled() {
                self.stack.clear();
                return None;
            }
            if let Some(b) = budget.as_deref_mut() {
                if b.exhausted() {
                    let mut sum = Total {
                        partial: true,
                        bytes: 0,
                    };
                    for f in &self.stack {
                        sum.add(f.total);
                    }
                    // Limit retained directory descriptors even in a very wide viewport.
                    if self.parked.values().map(Vec::len).sum::<usize>() + self.stack.len() <= 64 {
                        self.parked
                            .insert(path.to_owned(), std::mem::take(&mut self.stack));
                    } else {
                        self.stack.clear();
                    }
                    return Some(sum);
                }
                b.left -= 1;
            }
            let depth = self.stack.len();
            let frame = self.stack.last_mut()?;
            let Some(item) = frame.next_child().transpose() else {
                let mut done = self.stack.pop()?;
                let listing = done.listing();
                self.cache
                    .lock()
                    .put(&done.path, done.total, listing, done.expires);
                let Some(parent) = self.stack.last_mut() else {
                    return Some(done.total);
                };
                parent.total.add(done.total);
                parent.expires = parent.expires.min(done.expires);
                continue;
            };
            let Ok(child) = item else {
                frame.total.partial = true;
                continue;
            };
            let Child::Directory(child) = child else {
                continue;
            };
            if self.mounts.contains(&child) || depth >= MAX_DEPTH {
                frame.total.partial = true;
                continue;
            }
            let recent = if recheck {
                None
            } else {
                self.cache.lock().get(&child)
            };
            if let Some((total, expires)) = recent {
                frame.total.add(total);
                frame.expires = frame.expires.min(expires);
            } else if self.enter(child, dated).is_err()
                && let Some(frame) = self.stack.last_mut()
            {
                frame.total.partial = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn totals_match_properties_and_cache_descendants() {
        let root = tempfile::tempdir().unwrap();
        let sub = root.path().join("child");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join(".hidden"), b"abc").unwrap();
        fs::write(root.path().join("top"), b"12").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.path(), sub.join("cycle")).unwrap();
        let mut scanner = Scanner::default();
        let total = scanner
            .scan(root.path(), None, &CancelToken::default())
            .unwrap();
        assert_eq!(
            total,
            Total {
                bytes: 5,
                partial: false
            }
        );
        assert_eq!(scanner.cached(&sub).unwrap().bytes, 3);
        let props =
            crate::properties::scan(&[root.path().to_owned()], &Default::default(), || false)
                .unwrap();
        assert_eq!(total.bytes, props.bytes);
        scanner
            .cache
            .lock()
            .values
            .get_mut(sub.as_path())
            .unwrap()
            .expires = Instant::now();
        assert_eq!(scanner.cached(&sub), None);
    }

    #[test]
    fn partial_cursor_resumes_without_recounting_or_caching_partial_totals() {
        let root = tempfile::tempdir().unwrap();
        for n in 0..10 {
            fs::write(root.path().join(n.to_string()), b"xy").unwrap();
        }
        let mut scanner = Scanner::default();
        let mut budget = Budget {
            left: 3,
            until: Instant::now() + TTL,
        };
        let token = CancelToken::default();
        let part = scanner
            .scan(root.path(), Some(&mut budget), &token)
            .unwrap();
        assert_eq!(
            part,
            Total {
                bytes: 6,
                partial: true
            }
        );
        assert_eq!(scanner.cached(root.path()), None);
        budget.left = 2;
        assert_eq!(
            scanner
                .scan(root.path(), Some(&mut budget), &token)
                .unwrap()
                .bytes,
            10
        );
        assert_eq!(
            scanner.scan(root.path(), None, &token).unwrap(),
            Total {
                bytes: 20,
                partial: false
            }
        );
        token.cancel();
        assert_eq!(scanner.scan(root.path(), None, &token), None);
    }

    #[test]
    fn nested_mount_is_never_counted_as_an_empty_folder() {
        let root = tempfile::tempdir().unwrap();
        let sub = root.path().join("mounted");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("data"), b"abc").unwrap();
        let mut scanner = Scanner::default();
        scanner.mounts.insert(root.path().to_owned());
        scanner.local.insert(root.path().to_owned());
        scanner.mounts.insert(sub.clone());
        assert!(scanner.automatic(root.path()));
        assert!(!scanner.automatic(&sub));
        assert_eq!(
            scanner
                .scan(root.path(), None, &CancelToken::default())
                .unwrap(),
            Total {
                bytes: 0,
                partial: true
            }
        );
        assert_eq!(scanner.cached(root.path()), None);
    }

    #[test]
    fn listing_reuse_and_local_invalidation_preserve_siblings() {
        let mut s = Scanner::default();
        let parent = PathBuf::from("parent");
        let a = parent.join("a");
        let b = parent.join("b");
        let deadline = Instant::now() + TTL;
        let children = [a.clone(), b.clone()];
        assert!(!s.remember_listing(&parent, 2, &children, deadline));
        assert!(s.remember_listing(&a, 3, &[], deadline));
        assert!(s.remember_listing(&b, 5, &[], deadline));
        assert!(s.remember_listing(&parent, 2, &children, deadline));
        assert_eq!(s.cached(&parent).unwrap().bytes, 10);
        s.invalidate(&[a.join("file")]);
        assert!(s.cached(&parent).is_none());
        assert!(s.cached(&a).is_none());
        assert_eq!(s.cached(&b).unwrap().bytes, 5);
    }

    #[test]
    fn turns_finish_small_siblings_and_resume_in_parallel() {
        // Only the entry budget limits this test: with real time limits, a busy
        // machine could end a turn or a whole pass early.
        let limits = |steps| Limits {
            steps,
            deadline: Instant::now() + TTL,
            turn: TTL,
        };
        const FIRST_STEPS: usize = 300;
        const LARGE_FILES: usize = FIRST_STEPS + 1;
        let root = tempfile::tempdir().unwrap();
        let mut s = Scanner::default();
        s.local.insert(root.path().to_owned());
        s.mounts.insert(root.path().to_owned());
        let paths = ["first", "second", "tiny"].map(|name| root.path().join(name));
        for (i, path) in paths.iter().enumerate() {
            fs::create_dir(path).unwrap();
            for n in 0..if i == 2 { 1 } else { LARGE_FILES } {
                fs::write(path.join(n.to_string()), b"abc").unwrap();
            }
        }
        let cancel = CancelToken::default();
        let first = s.rounds(&paths, limits(FIRST_STEPS), &cancel);
        assert!(first[&paths[0]].partial && first[&paths[1]].partial);
        assert_eq!(
            first[&paths[2]],
            Total {
                bytes: 3,
                partial: false
            }
        );
        let next = s.split(&paths[..2], limits(4 * LARGE_FILES), &cancel);
        assert_eq!(next.len(), 2);
        for total in next.values() {
            assert_eq!(
                *total,
                Total {
                    bytes: 3 * LARGE_FILES as u64,
                    partial: false
                }
            );
        }
        assert!(s.parked.is_empty());
    }

    #[test]
    fn lru_evicts_the_oldest_under_pressure() {
        let mut cache = Cache::default();
        let expires = Instant::now() + TTL;
        for i in 0..3 {
            cache.put(Path::new(&i.to_string()), Total::default(), None, expires);
        }
        cache.get(Path::new("0"));
        cache.bytes = CACHE_BYTES;
        cache.put(Path::new("3"), Total::default(), None, expires);
        assert!(cache.get(Path::new("1")).is_none());
        assert!(cache.get(Path::new("0")).is_some());
        assert_eq!(cache.values.len(), cache.order.len());
    }

    /// Move a directory's `mtime` out of the settling window.
    fn backdate(path: &Path) {
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_WRITE_ATTRIBUTES on a handle with FILE_FLAG_BACKUP_SEMANTICS.
            options.access_mode(0x100).custom_flags(0x0200_0000);
        }
        let dir = options.open(path).unwrap();
        dir.set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
    }

    /// `root/{top, a/{f, deep/f}, b/f}`: 1 + 2 + 4 + 8 bytes in 4 directories.
    fn tree(root: &Path) -> [PathBuf; 4] {
        let a = root.join("a");
        let deep = a.join("deep");
        let b = root.join("b");
        fs::create_dir_all(&deep).unwrap();
        fs::create_dir(&b).unwrap();
        fs::write(root.join("top"), b"1").unwrap();
        fs::write(a.join("f"), b"22").unwrap();
        fs::write(deep.join("f"), b"4444").unwrap();
        fs::write(b.join("f"), b"88888888").unwrap();
        let dirs = [root.to_owned(), a, deep, b];
        dirs.iter().for_each(|d| backdate(d));
        dirs
    }

    fn dated_scanner(root: &Path) -> Scanner {
        let mut s = Scanner::default();
        s.dated.insert(root.to_owned(), true);
        s
    }

    fn full(s: &mut Scanner, path: &Path) -> Total {
        s.visits = (0, 0);
        s.scan(path, None, &CancelToken::default()).unwrap()
    }

    /// Age every total past the TTL, keeping the listings.
    fn expire(s: &Scanner) {
        for record in s.cache.lock().values.values_mut() {
            record.expires = Instant::now();
        }
    }

    fn complete(bytes: u64) -> Total {
        Total {
            bytes,
            partial: false,
        }
    }

    #[test]
    fn unchanged_tree_is_replayed_without_listing_after_the_ttl() {
        let root = tempfile::tempdir().unwrap();
        tree(root.path());
        let mut s = dated_scanner(root.path());
        assert_eq!(full(&mut s, root.path()), complete(15));
        assert_eq!(s.visits, (4, 0));
        expire(&s);
        assert_eq!(s.cached(root.path()), None);
        assert_eq!(full(&mut s, root.path()), complete(15));
        assert_eq!(s.visits, (0, 4));
        // The replay renews the total.
        assert_eq!(s.cached(root.path()), Some(complete(15)));
    }

    #[test]
    fn only_the_changed_directory_is_listed_again() {
        let root = tempfile::tempdir().unwrap();
        let [_, a, deep, b] = tree(root.path());
        let mut s = dated_scanner(root.path());
        full(&mut s, root.path());
        // An explicit request notices it even while the totals are recent.
        fs::write(deep.join("new"), [0; 16]).unwrap();
        assert_eq!(full(&mut s, root.path()), complete(31));
        assert_eq!(s.visits, (1, 3));
        fs::remove_file(deep.join("f")).unwrap();
        backdate(&deep);
        assert_eq!(full(&mut s, root.path()), complete(27));
        assert_eq!(s.visits, (1, 3));
        // A new subfolder relists its parent and is listed itself.
        fs::create_dir(b.join("sub")).unwrap();
        fs::write(b.join("sub").join("f"), [0; 32]).unwrap();
        assert_eq!(full(&mut s, root.path()), complete(59));
        assert_eq!(s.visits, (2, 3));
        fs::remove_dir_all(&a).unwrap();
        assert_eq!(full(&mut s, root.path()), complete(41));
    }

    #[test]
    fn invalidation_forces_a_clean_scan_for_files_that_grew_in_place() {
        let root = tempfile::tempdir().unwrap();
        let [_, a, _, b] = tree(root.path());
        let mut s = dated_scanner(root.path());
        full(&mut s, root.path());
        // The directory's mtime does not reveal this write.
        fs::write(b.join("f"), [0; 100]).unwrap();
        assert_eq!(full(&mut s, root.path()), complete(15));
        // A watcher event relists the folder and its ancestors only.
        s.invalidate(&[b.join("f")]);
        assert_eq!(full(&mut s, root.path()), complete(107));
        assert_eq!(s.visits, (2, 2));
        // F5 drops everything below the folder.
        fs::write(a.join("f"), [0; 50]).unwrap();
        s.invalidate(&[root.path().to_owned()]);
        assert!(s.cache.lock().values.is_empty());
        assert_eq!(full(&mut s, root.path()), complete(155));
        assert_eq!(s.visits, (4, 0));
    }

    #[test]
    fn listings_stop_being_trusted_at_the_age_limit() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("f"), b"abc").unwrap();
        backdate(root.path());
        let mut frame = Frame::open(root.path().to_owned(), None).unwrap();
        let stamp = frame.stamp.unwrap();
        let mut listing = frame.listing().unwrap();
        let expires = Instant::now() + TTL;
        let mut cache = Cache::default();
        cache.put(root.path(), complete(3), Some(listing.clone()), expires);
        assert!(cache.listing(root.path(), stamp).is_some());
        // The monotonic clock may not reach far enough back right after boot.
        if let Some(past) = Instant::now().checked_sub(MAX_AGE) {
            cache.remove(root.path());
            Arc::get_mut(&mut listing).unwrap().listed = past;
            cache.put(root.path(), complete(3), Some(listing), expires);
            assert!(cache.listing(root.path(), stamp).is_none());
        }
    }

    #[test]
    fn untrusted_times_are_never_replayed() {
        let root = tempfile::tempdir().unwrap();
        let sub = root.path().join("sub");
        fs::create_dir(&sub).unwrap();
        backdate(root.path());
        // `sub` has just changed: the same tick could hide another change.
        let mut s = dated_scanner(root.path());
        full(&mut s, root.path());
        full(&mut s, root.path());
        assert_eq!(s.visits, (1, 1));
        // A filesystem without reliable times keeps only the recent totals.
        backdate(&sub);
        let mut s = Scanner::default();
        full(&mut s, root.path());
        full(&mut s, root.path());
        assert_eq!(s.visits, (0, 0));
        expire(&s);
        full(&mut s, root.path());
        assert_eq!(s.visits, (2, 0));
    }

    #[test]
    fn partial_totals_are_replayed_but_never_returned_as_complete() {
        let root = tempfile::tempdir().unwrap();
        let [_, a, _, b] = tree(root.path());
        let mut s = dated_scanner(root.path());
        s.mounts.insert(b.clone());
        let part = Total {
            bytes: 7,
            partial: true,
        };
        assert_eq!(full(&mut s, root.path()), part);
        assert_eq!(s.cached(root.path()), None);
        assert_eq!(s.cached(&a), Some(complete(6)));
        assert_eq!(full(&mut s, root.path()), part);
        assert_eq!(s.visits, (0, 3));
        // The mount is checked again on every visit, not remembered.
        s.mounts.clear();
        assert_eq!(full(&mut s, root.path()), complete(15));
        assert_eq!(s.visits, (1, 3));
    }

    #[test]
    fn replay_keeps_the_depth_limit() {
        let root = tempfile::tempdir().unwrap();
        let mut dirs = vec![root.path().to_owned()];
        for _ in 0..MAX_DEPTH {
            dirs.push(dirs.last().unwrap().join("d"));
        }
        fs::create_dir_all(dirs.last().unwrap()).unwrap();
        dirs.iter().for_each(|d| backdate(d));
        let mut s = dated_scanner(root.path());
        // One level down everything fits, so every listing is remembered.
        assert_eq!(full(&mut s, &dirs[1]), complete(0));
        assert!(full(&mut s, root.path()).partial);
        assert!(full(&mut s, root.path()).partial);
        assert_eq!(s.visits, (0, MAX_DEPTH));
    }

    #[test]
    fn replay_respects_the_budget_and_cancellation() {
        let root = tempfile::tempdir().unwrap();
        tree(root.path());
        let mut s = dated_scanner(root.path());
        full(&mut s, root.path());
        expire(&s);
        let token = CancelToken::default();
        let mut budget = Budget {
            left: 2,
            until: Instant::now() + TTL,
        };
        let part = s.scan(root.path(), Some(&mut budget), &token).unwrap();
        assert!(part.partial && part.bytes < 15);
        budget.left = 100;
        assert_eq!(
            s.scan(root.path(), Some(&mut budget), &token),
            Some(complete(15))
        );
        token.cancel();
        assert_eq!(s.scan(root.path(), None, &token), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_replaced_by_a_link_is_not_followed() {
        let root = tempfile::tempdir().unwrap();
        let [_, _, _, b] = tree(root.path());
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("f"), [0; 64]).unwrap();
        let mut s = dated_scanner(root.path());
        full(&mut s, root.path());
        fs::remove_dir_all(&b).unwrap();
        std::os::unix::fs::symlink(outside.path(), &b).unwrap();
        // `ctime` gives the change away even with the old `mtime` restored.
        backdate(root.path());
        assert_eq!(full(&mut s, root.path()), complete(7));
    }

    #[test]
    fn cache_stays_within_its_entry_and_byte_limits() {
        let expires = Instant::now() + TTL;
        let mut cache = Cache {
            max_entries: 2,
            ..Cache::default()
        };
        for name in ["a", "b", "c"] {
            cache.put(Path::new(name), complete(1), None, expires);
        }
        assert!(cache.get(Path::new("a")).is_none());
        assert!(cache.get(Path::new("b")).is_some());
        assert!(cache.get(Path::new("c")).is_some());
        assert_eq!((cache.values.len(), cache.order.len()), (2, 2));

        // Listings are charged too, and released with their record.
        let root = tempfile::tempdir().unwrap();
        backdate(root.path());
        let stamp = Frame::open(root.path().to_owned(), None)
            .unwrap()
            .stamp
            .unwrap();
        let mut cache = Cache::default();
        for i in 0..200 {
            let children = (0..MAX_CHILDREN)
                .map(|n| Box::from(OsStr::new(&format!("{n:08}"))))
                .collect();
            let listing = Listing {
                stamp,
                bytes: 0,
                children,
                listed: Instant::now(),
            };
            cache.put(
                Path::new(&i.to_string()),
                complete(1),
                Some(Arc::new(listing)),
                expires,
            );
            assert!(cache.bytes <= CACHE_BYTES);
        }
        assert!(cache.values.len() < 200);
        for key in cache.values.keys().cloned().collect::<Vec<_>>() {
            cache.remove(&key);
        }
        assert_eq!((cache.bytes, cache.order.len()), (0, 0));
    }
}
