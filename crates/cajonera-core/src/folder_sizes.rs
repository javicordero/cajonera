//! Logical directory totals. Background workers share only the bounded cache.
use crate::CancelToken;
use parking_lot::Mutex;
#[cfg(target_os = "linux")]
use rustix::fs::{Dir as ReadDir, Mode, OFlags, ResolveFlags, openat2};
use std::collections::{BTreeMap, HashMap, HashSet};
#[cfg(not(target_os = "linux"))]
use std::fs::ReadDir;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const CACHE_BYTES: usize = 16 * 1024 * 1024;
pub const TTL: Duration = Duration::from_secs(60);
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

struct Record {
    total: Total,
    expires: Instant,
    touch: u64,
}

#[derive(Default)]
struct Cache {
    values: HashMap<Arc<Path>, Record>,
    order: BTreeMap<u64, Arc<Path>>,
    clock: u64,
    bytes: usize,
}

impl Cache {
    fn get(&mut self, path: &Path) -> Option<(Total, Instant)> {
        let (key, record) = self.values.get_key_value(path)?;
        if record.expires <= Instant::now() {
            return None;
        }
        let key = key.clone();
        let record = self.values.get_mut(path)?;
        self.order.remove(&record.touch);
        self.clock += 1;
        record.touch = self.clock;
        self.order.insert(self.clock, key);
        Some((record.total, record.expires))
    }

    // Conservative allowance for both indexes, allocation and record overhead.
    fn cost(path: &Path) -> usize {
        256 + path.as_os_str().len()
    }

    fn put(&mut self, path: &Path, total: Total, expires: Instant) {
        if total.partial {
            return;
        }
        let key: Arc<Path> = path.into();
        self.clock += 1;
        self.order.insert(self.clock, key.clone());
        if let Some(old) = self.values.insert(
            key,
            Record {
                total,
                expires,
                touch: self.clock,
            },
        ) {
            self.order.remove(&old.touch);
        } else {
            self.bytes += Self::cost(path);
        }
        while self.bytes > CACHE_BYTES {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            self.values.remove(&oldest);
            self.bytes -= Self::cost(&oldest);
        }
    }
}

enum Child {
    Leaf,
    Directory(PathBuf),
}

struct Frame {
    path: PathBuf,
    entries: ReadDir,
    total: Total,
    expires: Instant,
}

impl Frame {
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
                        self.total.bytes = self.total.bytes.saturating_add(stat.st_size as u64);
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
        let Some(item) = self.entries.next() else {
            return Ok(None);
        };
        let item = item?;
        let m = item.metadata()?;
        if !crate::properties::is_link(&m) {
            if m.is_dir() {
                return Ok(Some(Child::Directory(item.path())));
            }
            if m.is_file() {
                self.total.bytes = self.total.bytes.saturating_add(m.len());
            }
        }
        Ok(Some(Child::Leaf))
    }

    fn open(path: PathBuf, parent: Option<&Self>) -> std::io::Result<Self> {
        #[cfg(target_os = "linux")]
        let entries = {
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
            ReadDir::new(fd)?
        };
        #[cfg(not(target_os = "linux"))]
        let entries = {
            let _ = parent;
            if crate::properties::is_link(&std::fs::symlink_metadata(&path)?) {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            std::fs::read_dir(&path)?
        };
        Ok(Self {
            path,
            entries,
            total: Total::default(),
            expires: Instant::now() + TTL,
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

#[derive(Default)]
pub struct Scanner {
    cache: Arc<Mutex<Cache>>,
    parked: HashMap<PathBuf, Vec<Frame>>,
    nvme: HashSet<PathBuf>,
    stack: Vec<Frame>,
    mounts: HashSet<PathBuf>,
    local: HashSet<PathBuf>,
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

    pub fn cached(&mut self, path: &Path) -> Option<Total> {
        self.cache.lock().get(path).map(|(total, _)| total)
    }

    pub fn refresh_mounts(&mut self) {
        self.mounts.clear();
        self.local.clear();
        self.nvme.clear();
        #[cfg(target_os = "linux")]
        if let Ok(data) = std::fs::read_to_string("/proc/self/mountinfo") {
            let records = crate::mounts::mountinfo::parse(&data);
            let mut top = std::collections::BTreeMap::new();
            for m in &records {
                top.insert(m.mount_point.clone(), m);
            }
            for m in top.into_values() {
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
        let Cache {
            values,
            order,
            bytes,
            ..
        } = &mut *cache;
        values.retain(|key, record| {
            if roots
                .iter()
                .any(|root| key.starts_with(root) || root.starts_with(key))
            {
                order.remove(&record.touch);
                *bytes -= Cache::cost(key);
                false
            } else {
                true
            }
        });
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
        cache.put(path, total, until);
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
        let deadline = Instant::now() + Duration::from_millis(ms);
        // Release cursors for rows that left the viewport.
        self.parked.retain(|path, _| paths.contains(path));
        if !parallel || paths.len() < 2 {
            return self.rounds(paths, steps, deadline, cancel);
        }
        let (left, right) = paths.split_at(paths.len() / 2);
        let mut peer = Self {
            cache: self.cache.clone(),
            mounts: self.mounts.clone(),
            local: self.local.clone(),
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
                .spawn_scoped(scope, || peer.rounds(right, steps / 2, deadline, cancel));
            let mut out = self.rounds(left, steps / 2, deadline, cancel);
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
        mut left: usize,
        deadline: Instant,
        cancel: &CancelToken,
    ) -> HashMap<PathBuf, Total> {
        let mut queue: std::collections::VecDeque<_> =
            paths.iter().filter(|p| self.automatic(p)).collect();
        let mut out = HashMap::new();
        while let Some(path) = queue.pop_front() {
            if left == 0 || Instant::now() >= deadline || cancel.is_cancelled() {
                break;
            }
            let slice = left.min(if queue.is_empty() { left } else { 128 });
            let mut budget = Budget {
                left: slice,
                until: deadline.min(Instant::now() + Duration::from_millis(2)),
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

    pub fn scan(
        &mut self,
        path: &Path,
        mut budget: Option<&mut Budget>,
        cancel: &CancelToken,
    ) -> Option<Total> {
        if cancel.is_cancelled() {
            return None;
        }
        if let Some(total) = self.cached(path) {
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
            self.stack.push(Frame::open(path.to_owned(), None).ok()?);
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
            let Some(item) = frame.read_child().transpose() else {
                let done = self.stack.pop()?;
                self.cache.lock().put(&done.path, done.total, done.expires);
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
            } else if let Some((total, expires)) = {
                let mut cache = self.cache.lock();
                cache.get(&child)
            } {
                frame.total.add(total);
                frame.expires = frame.expires.min(expires);
            } else if let Ok(next) = Frame::open(child, Some(frame)) {
                self.stack.push(next);
            } else {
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
        // A 2 ms turn may expire before its 128 entries are consumed. Even
        // if one sibling gets nearly all steps, it must still need a resume.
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
        let first = s.rounds(&paths, FIRST_STEPS, Instant::now() + TTL, &cancel);
        assert!(first[&paths[0]].partial && first[&paths[1]].partial);
        assert_eq!(
            first[&paths[2]],
            Total {
                bytes: 3,
                partial: false
            }
        );
        let next = s.batch(&paths[..2], 2, true, &cancel);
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
            cache.put(Path::new(&i.to_string()), Total::default(), expires);
        }
        cache.get(Path::new("0"));
        cache.bytes = CACHE_BYTES;
        cache.put(Path::new("3"), Total::default(), expires);
        assert!(cache.get(Path::new("1")).is_none());
        assert!(cache.get(Path::new("0")).is_some());
        assert_eq!(cache.values.len(), cache.order.len());
    }
}
