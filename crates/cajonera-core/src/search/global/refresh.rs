//! Incremental refresh: bring the index up to date with the disk, replacing only the
//! segments whose directories changed.
//!
//! A *pass* takes some of the listed directories and compares each with the disk. Passes
//! over a tier compare stamps, which costs one system call per directory instead of
//! reading it. Passes over changes that Cajonera made or saw read those directories again.
//! Whatever differs goes into new segments together with the unchanged listings of the
//! same segment; folders that appeared are scanned, and folders that vanished take
//! everything below them along. Untouched segments keep their file.
//!
//! Workers hold one builder each, so memory does not grow with the index. A pass takes
//! effect as a whole when it ends; a cancelled one leaves no trace.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use parking_lot::Mutex;

use crate::ids::CancelToken;
use crate::model::EntryKind;

use super::Tier;
use super::scan::{DirReader, DirState, Rules, WorkItem, scan, worker_count};
use super::segment::{Listing, SEGMENT_ENTRIES, Segment, SegmentBuilder, UNKNOWN, path_key};
use super::store::IndexUpdate;

/// Segments below this size are merged with others when there are too many.
const SMALL_ENTRIES: usize = SEGMENT_ENTRIES / 8;
const MAX_SMALL: usize = 16;

/// Directories whose stamp changed but not their names: a program replaced a file there.
/// They are read again in every pass, which is cheaper than writing a segment for them,
/// up to this many per segment.
const MAX_STALE: usize = 256;

/// Paths kept before a refresh. Past this, a check of every directory is cheaper.
const MAX_CHANGES: usize = 4_096;

/// Places where Cajonera knows that something changed.
#[derive(Debug, Default)]
pub struct IndexChanges {
    /// Directories whose own names changed.
    dirs: HashSet<PathBuf>,
    /// Trees where anything may have changed.
    trees: HashSet<PathBuf>,
    overflow: bool,
}

impl IndexChanges {
    /// The names in `dir` changed.
    pub fn directory(&mut self, dir: &Path) {
        if self.has_room() {
            self.dirs.insert(dir.to_path_buf());
        }
    }

    /// The entry at `path` appeared, vanished or changed, with everything below it.
    pub fn entry(&mut self, path: &Path) {
        if let Some(parent) = path.parent() {
            self.directory(parent);
        }
        if self.has_room() {
            self.trees.insert(path.to_path_buf());
        }
    }

    fn has_room(&mut self) -> bool {
        self.overflow |= self.dirs.len() + self.trees.len() >= MAX_CHANGES;
        !self.overflow
    }

    /// Take in changes that could not be applied yet.
    pub fn restore(&mut self, other: Self) {
        self.dirs.extend(other.dirs);
        self.trees.extend(other.trees);
        self.overflow |= other.overflow;
    }

    pub fn is_empty(&self) -> bool {
        self.dirs.is_empty() && self.trees.is_empty() && !self.overflow
    }

    /// Whether some changes were not kept, so only a check of everything finds them.
    pub fn overflowed(&self) -> bool {
        self.overflow
    }
}

/// What a pass does with one directory.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Action {
    Keep,
    /// Read it if its stamp changed.
    Compare,
    /// Read it in any case.
    Read,
    /// Remove it without looking at the disk.
    Remove,
}

/// The directories of a pass, as [`path_key`]s.
enum Selection {
    Tier(Tier),
    Changes {
        dirs: HashSet<u64>,
        trees: HashSet<u64>,
    },
    Vanished(HashSet<u64>),
    /// Nothing but merging small segments.
    Merge,
}

impl Selection {
    /// One action per listing of `segment`, or `None` if it keeps all of them.
    fn actions(&self, segment: &Segment) -> Option<Vec<Action>> {
        let of_dir: Box<dyn Fn(Listing) -> Action> = match self {
            Self::Merge => return None,
            Self::Tier(tier) => Box::new(|listing| match listing.tier == *tier {
                true => Action::Compare,
                false => Action::Keep,
            }),
            Self::Changes { dirs, trees } => {
                let keys = segment.dir_keys();
                let below = below(&keys, trees);
                let dirs: Vec<bool> = keys.iter().map(|(key, _)| dirs.contains(key)).collect();
                Box::new(move |listing| {
                    let dir = listing.dir as usize;
                    match (dirs[dir], below[dir]) {
                        (true, _) => Action::Read,
                        (false, true) => Action::Compare,
                        (false, false) => Action::Keep,
                    }
                })
            }
            Self::Vanished(trees) => {
                let below = below(&segment.dir_keys(), trees);
                Box::new(move |listing| match below[listing.dir as usize] {
                    true => Action::Remove,
                    false => Action::Keep,
                })
            }
        };
        let actions: Vec<Action> = segment.listings().map(of_dir).collect();
        actions
            .iter()
            .any(|action| *action != Action::Keep)
            .then_some(actions)
    }
}

/// Which directories are in `trees` or below one of them.
fn below(keys: &[(u64, Option<u32>)], trees: &HashSet<u64>) -> Vec<bool> {
    let mut below: Vec<bool> = Vec::with_capacity(keys.len());
    for (key, parent) in keys {
        let inherited = parent.is_some_and(|parent| below[parent as usize]);
        below.push(inherited || trees.contains(key));
    }
    below
}

/// A directory read again.
struct Fresh {
    stamp: u64,
    entries: Vec<(String, EntryKind, bool)>,
}

/// What a worker found out about one segment.
#[derive(Default)]
struct Findings {
    /// By listing: its new contents, or `None` if the directory is gone.
    changed: HashMap<usize, Option<Fresh>>,
    /// By listing: a new stamp for the same names.
    stale: HashMap<usize, u64>,
}

/// Joins listings into segments of a useful size.
struct Output<'a> {
    update: Option<&'a IndexUpdate>,
    finished: Mutex<Vec<Arc<Segment>>>,
    rest: Mutex<SegmentBuilder>,
}

impl<'a> Output<'a> {
    fn new(update: Option<&'a IndexUpdate>) -> Self {
        Self {
            update,
            finished: Mutex::default(),
            rest: Mutex::default(),
        }
    }

    fn write(&self, builder: &mut SegmentBuilder) -> io::Result<()> {
        if builder.is_empty() {
            return Ok(());
        }
        let bytes = builder.finish();
        let segment = match self.update {
            Some(update) => update.write(bytes)?,
            None => Segment::from_memory(bytes)?,
        };
        self.finished.lock().push(Arc::new(segment));
        Ok(())
    }

    /// Take what is left in a worker's builder, joining small remains of several workers.
    fn finish_worker(&self, builder: &mut SegmentBuilder) -> io::Result<()> {
        if builder.entry_count() >= SEGMENT_ENTRIES / 2 {
            return self.write(builder);
        }
        if builder.is_empty() {
            return Ok(());
        }
        self.join(&Segment::from_memory(builder.finish())?)
    }

    fn join(&self, segment: &Segment) -> io::Result<()> {
        let mut rest = self.rest.lock();
        for listing in segment.listings() {
            copy(&mut rest, segment, listing, listing.stamp)?;
        }
        if rest.entry_count() >= SEGMENT_ENTRIES {
            self.write(&mut rest)?;
        }
        Ok(())
    }

    fn finish(self) -> io::Result<Vec<Arc<Segment>>> {
        self.write(&mut self.rest.lock())?;
        Ok(self.finished.into_inner())
    }
}

fn copy(
    builder: &mut SegmentBuilder,
    segment: &Segment,
    listing: Listing,
    stamp: u64,
) -> io::Result<()> {
    builder
        .copy(segment, listing, stamp)
        .ok_or_else(|| io::Error::other("a global index segment is full"))
}

/// One refresh of an index: its segments change from pass to pass.
pub(super) struct Refresh<'a> {
    pub segments: Vec<Arc<Segment>>,
    pub rules: Rules,
    pub update: Option<&'a IndexUpdate>,
    pub cancel: &'a CancelToken,
}

impl Refresh<'_> {
    /// Compare every directory of `tier` with the disk. `roots` are where that tier starts;
    /// one that is not in the index yet, such as a new drive, is scanned.
    /// Returns whether anything changed.
    pub fn tier(&mut self, tier: Tier, roots: Vec<WorkItem>) -> io::Result<bool> {
        let listed = self.listed(roots.iter().map(|root| path_key(&root.path)).collect());
        let new = roots
            .into_iter()
            .filter(|root| !listed.contains(&path_key(&root.path)) && root.path.is_dir())
            .collect();
        self.pass(&Selection::Tier(tier), new)
    }

    /// Bring the places in `changes` up to date. Returns whether anything changed.
    pub fn changes(&mut self, changes: &IndexChanges) -> io::Result<bool> {
        let ancestors = |path: &Path| -> Vec<u64> { path.ancestors().map(path_key).collect() };
        let dirs: Vec<Vec<u64>> = changes.dirs.iter().map(|dir| ancestors(dir)).collect();
        // A directory that is not in the index is new, or below one that is new: reading the
        // closest one that is there finds it.
        let listed = self.listed(dirs.iter().flatten().copied().collect());
        let dirs: HashSet<u64> = dirs
            .into_iter()
            .filter_map(|keys| keys.into_iter().find(|key| listed.contains(key)))
            .collect();
        let trees = changes.trees.iter().map(|tree| path_key(tree)).collect();
        self.pass(&Selection::Changes { dirs, trees }, Vec::new())
    }

    /// Which of `keys` have a listing.
    fn listed(&self, keys: HashSet<u64>) -> HashSet<u64> {
        if keys.is_empty() {
            return keys;
        }
        let found = crate::batch::filter_map(&self.segments, |_, segment| {
            let dirs = segment.dir_keys();
            let found: Vec<u64> = segment
                .listings()
                .map(|listing| dirs[listing.dir as usize].0)
                .filter(|key| keys.contains(key))
                .collect();
            (!found.is_empty()).then_some(found)
        });
        found.into_iter().flatten().collect()
    }

    fn pass(&mut self, selection: &Selection, mut new: Vec<WorkItem>) -> io::Result<bool> {
        let output = Output::new(self.update);
        let (mut segments, found) = self.rewrite(selection, &self.segments, &output)?;
        new.extend(found.new);
        let changed = segments.len() < self.segments.len() || !new.is_empty();

        // Before scanning anything new: a folder may have vanished and come back.
        if !found.vanished.is_empty() {
            // What this pass rewrote can also hold folders below the vanished ones.
            segments.extend(output.finish()?);
            let output = Output::new(self.update);
            let vanished = Selection::Vanished(found.vanished);
            let (kept, _) = self.rewrite(&vanished, &segments, &output)?;
            segments = kept;
            self.scan_new(new, &output)?;
            segments.extend(output.finish()?);
        } else {
            self.scan_new(new, &output)?;
            segments.extend(output.finish()?);
        }
        if self.cancel.is_cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }

        if changed {
            let small = |segment: &&Arc<Segment>| segment.entry_count() < SMALL_ENTRIES as u32;
            if segments.iter().filter(small).count() > MAX_SMALL {
                let output = Output::new(self.update);
                let (mut kept, _) = self.rewrite(&Selection::Merge, &segments, &output)?;
                kept.extend(output.finish()?);
                segments = kept;
            }
            self.segments = segments;
        }
        Ok(changed)
    }

    fn scan_new(&self, new: Vec<WorkItem>, output: &Output<'_>) -> io::Result<()> {
        if new.is_empty() {
            return Ok(());
        }
        let failed = Mutex::new(None);
        scan(new, &self.rules, self.cancel, &|bytes| {
            let joined = Segment::from_memory(bytes).and_then(|segment| output.join(&segment));
            if let Err(error) = joined {
                failed.lock().get_or_insert(error);
            }
        });
        failed.into_inner().map_or(Ok(()), Err)
    }

    /// Apply `selection` to `segments`. The segments it changes go to `output`; the others
    /// are returned.
    fn rewrite(
        &self,
        selection: &Selection,
        segments: &[Arc<Segment>],
        output: &Output<'_>,
    ) -> io::Result<(Vec<Arc<Segment>>, Found)> {
        let next = AtomicUsize::new(0);
        let kept = Mutex::new(Vec::new());
        let found = Mutex::new(Found::default());
        let failed = Mutex::new(None);
        let work = || -> io::Result<()> {
            let mut builder = SegmentBuilder::default();
            let mut reader = DirReader::new();
            let mut mine = Found::default();
            while let Some(segment) = segments.get(next.fetch_add(1, Ordering::Relaxed)) {
                if self.cancel.is_cancelled() {
                    return Ok(());
                }
                let findings = match selection.actions(segment) {
                    Some(actions) => self.inspect(segment, &actions, &mut reader, &mut mine),
                    None => Findings::default(),
                };
                let merge = matches!(selection, Selection::Merge)
                    && segment.entry_count() < SMALL_ENTRIES as u32;
                if findings.changed.is_empty() && findings.stale.len() <= MAX_STALE && !merge {
                    kept.lock().push(Arc::clone(segment));
                    continue;
                }
                rewrite_segment(segment, findings, &mut builder)?;
                if builder.entry_count() >= SEGMENT_ENTRIES {
                    output.write(&mut builder)?;
                }
            }
            output.finish_worker(&mut builder)?;
            let mut found = found.lock();
            found.new.append(&mut mine.new);
            found.vanished.extend(mine.vanished);
            Ok(())
        };
        std::thread::scope(|scope| {
            for _ in 0..worker_count().min(segments.len()) {
                scope.spawn(|| {
                    if let Err(error) = work() {
                        failed.lock().get_or_insert(error);
                    }
                });
            }
        });
        match failed.into_inner() {
            Some(error) => Err(error),
            None if self.cancel.is_cancelled() => Err(io::ErrorKind::Interrupted.into()),
            None => Ok((kept.into_inner(), found.into_inner())),
        }
    }

    /// Carry out `actions` against the disk.
    fn inspect(
        &self,
        segment: &Segment,
        actions: &[Action],
        reader: &mut DirReader,
        found: &mut Found,
    ) -> Findings {
        let mut findings = Findings::default();
        for (index, (listing, action)) in segment.listings().zip(actions).enumerate() {
            if self.cancel.is_cancelled() {
                break;
            }
            match action {
                Action::Keep => continue,
                Action::Remove => {
                    findings.changed.insert(index, None);
                    continue;
                }
                Action::Compare | Action::Read => {}
            }
            let item = WorkItem {
                path: segment.dir_path(listing.dir),
                depth: listing.depth,
                tier: listing.tier,
            };
            let DirState::Present(stamp) = self.rules.state(&item, reader) else {
                findings.changed.insert(index, None);
                continue;
            };
            if *action == Action::Compare && stamp != UNKNOWN && stamp == listing.stamp {
                continue;
            }
            let mut entries = Vec::with_capacity(listing.entries as usize);
            let read = reader.read(&item.path, &mut |name, kind, hidden| {
                entries.push((name.to_owned(), kind, hidden));
                !self.cancel.is_cancelled()
            });
            match read {
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    findings.changed.insert(index, None);
                    continue;
                }
                // Not readable now: what it held is the best answer there is.
                Err(_) => continue,
            }
            let before: HashMap<&str, (EntryKind, bool)> = segment
                .entries(listing)
                .map(|entry| (entry.name(), (entry.kind(), entry.is_hidden())))
                .collect();
            let same = entries.len() == listing.entries as usize
                && entries
                    .iter()
                    .all(|(name, kind, hidden)| before.get(&**name) == Some(&(*kind, *hidden)));
            if same {
                if stamp != listing.stamp && stamp != UNKNOWN {
                    findings.stale.insert(index, stamp);
                }
                continue;
            }
            let was_dir = |name: &str| matches!(before.get(name), Some((EntryKind::Dir, _)));
            let mut dirs = HashSet::new();
            for (name, kind, hidden) in &entries {
                if *kind == EntryKind::Dir {
                    dirs.insert(name.as_str());
                    if !was_dir(name) {
                        found.new.extend(self.rules.child(&item, name, *hidden));
                    }
                }
            }
            found.vanished.extend(
                before
                    .keys()
                    .filter(|name| was_dir(name) && !dirs.contains(*name))
                    .map(|name| path_key(&item.path.join(name))),
            );
            findings
                .changed
                .insert(index, Some(Fresh { stamp, entries }));
        }
        findings
    }
}

/// Folders that a pass has to follow up.
#[derive(Default)]
struct Found {
    new: Vec<WorkItem>,
    vanished: HashSet<u64>,
}

fn rewrite_segment(
    segment: &Segment,
    mut findings: Findings,
    builder: &mut SegmentBuilder,
) -> io::Result<()> {
    for (index, listing) in segment.listings().enumerate() {
        match findings.changed.remove(&index) {
            None => {
                let stamp = findings.stale.remove(&index).unwrap_or(listing.stamp);
                copy(builder, segment, listing, stamp)?;
            }
            Some(None) => {}
            Some(Some(fresh)) => {
                builder
                    .begin(
                        &segment.dir_path(listing.dir),
                        listing.depth,
                        listing.tier,
                        fresh.stamp,
                    )
                    .ok_or_else(|| io::Error::other("a global index segment is full"))?;
                for (name, kind, hidden) in &fresh.entries {
                    builder.add(name, *kind, *hidden);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use super::super::{GlobalIndex, IndexRoots, IndexStore, Segment};
    use super::*;

    fn roots(root: &Path) -> IndexRoots {
        IndexRoots {
            hot: vec![root.to_path_buf()],
            ..Default::default()
        }
    }

    fn build(root: &Path) -> GlobalIndex {
        let index = GlobalIndex::new();
        index.build(&roots(root), None, &CancelToken::default(), |_| {});
        index
    }

    /// Everything in an index: entries, and the directories that were listed.
    fn contents(index: &GlobalIndex) -> Vec<String> {
        let mut all = Vec::new();
        for segment in index.segments.read().iter() {
            for listing in segment.listings() {
                let dir = segment.dir_path(listing.dir);
                all.push(format!("{} {:?}", dir.display(), listing.tier));
                all.extend(segment.entries(listing).map(|entry| {
                    let path = segment.path(listing, entry.name());
                    format!("{} {:?}", path.display(), entry.kind())
                }));
            }
        }
        all.sort();
        all
    }

    fn check_all(index: &GlobalIndex, root: &Path, update: Option<&IndexUpdate>) -> bool {
        [Tier::Hot, Tier::Normal, Tier::Cold]
            .into_iter()
            .fold(false, |changed, tier| {
                changed
                    | index
                        .refresh_tier(tier, &roots(root), update, &CancelToken::default())
                        .unwrap()
            })
    }

    fn apply(index: &GlobalIndex, root: &Path, change: impl FnOnce(&mut IndexChanges)) -> bool {
        let mut changes = IndexChanges::default();
        change(&mut changes);
        index
            .apply_changes(&changes, &roots(root), None, &CancelToken::default())
            .unwrap()
    }

    fn tree() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for folder in [
            "Documents/2025/tax",
            "Documents/2026",
            "other/deep/er",
            "app/node_modules/pkg/lib",
            "app/src",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
            fs::write(root.join(folder).join("file.txt"), b"x").unwrap();
        }
        dir
    }

    #[test]
    fn checks_find_every_change_and_match_a_new_scan() {
        let dir = tree();
        let root = dir.path();
        let index = build(root);
        assert!(!check_all(&index, root, None), "nothing changed");

        fs::write(root.join("Documents/2026/new.pdf"), b"x").unwrap();
        fs::remove_file(root.join("app/src/file.txt")).unwrap();
        // Vanished with folders of another tier inside, and a new tree in its place.
        fs::remove_dir_all(root.join("app/node_modules")).unwrap();
        fs::rename(root.join("other/deep"), root.join("app/moved")).unwrap();
        fs::create_dir_all(root.join("Documents/2025/tax/a/b/c")).unwrap();
        // The same name with another kind.
        fs::remove_dir_all(root.join("Documents/2026")).unwrap();
        fs::write(root.join("Documents/2026"), b"now a file").unwrap();
        assert!(check_all(&index, root, None));
        assert_eq!(contents(&index), contents(&build(root)));

        // Back again, before and after a check of its own tier.
        fs::create_dir_all(root.join("app/node_modules/pkg/lib")).unwrap();
        assert!(check_all(&index, root, None));
        assert_eq!(contents(&index), contents(&build(root)));
        assert!(!check_all(&index, root, None));
    }

    #[test]
    fn a_folder_that_comes_back_between_checks_is_not_listed_twice() {
        let dir = tree();
        let root = dir.path();
        let index = build(root);
        let modules = root.join("app/node_modules");
        let hot = || {
            // Only the tier of `app`, not the one of `node_modules`.
            index
                .refresh_tier(Tier::Normal, &roots(root), None, &CancelToken::default())
                .unwrap()
        };
        fs::remove_dir_all(&modules).unwrap();
        assert!(hot());
        assert_eq!(contents(&index), contents(&build(root)));
        fs::create_dir_all(modules.join("pkg/lib")).unwrap();
        assert!(hot());
        assert_eq!(contents(&index), contents(&build(root)));
    }

    #[test]
    fn known_changes_update_their_folders_only() {
        let dir = tree();
        let root = dir.path();
        let index = build(root);

        // A change that nobody reported stays unknown.
        fs::write(root.join("app/src/unseen.rs"), b"x").unwrap();
        // In folders that the index has never seen: the closest known one leads there.
        fs::create_dir_all(root.join("other/x/y/z")).unwrap();
        fs::write(root.join("other/x/y/z/deep.txt"), b"x").unwrap();
        assert!(apply(&index, root, |changes| changes
            .directory(&root.join("other/x/y/z"))));
        let has = |text: &str| contents(&index).iter().any(|line| line.contains(text));
        assert!(has("deep.txt") && !has("unseen.rs"));

        // A moved folder: old and new place.
        let (from, to) = (root.join("Documents/2025"), root.join("other/2025"));
        fs::rename(&from, &to).unwrap();
        assert!(apply(&index, root, |changes| {
            changes.entry(&from);
            changes.entry(&to);
        }));
        // A merge changes folders below the entry that the operation names.
        fs::write(to.join("tax/merged.txt"), b"x").unwrap();
        assert!(apply(&index, root, |changes| changes.entry(&to)));
        assert!(has("merged.txt"));
        assert!(!apply(&index, root, |changes| changes.entry(&to)));
        // Outside the index.
        assert!(!apply(&index, root, |changes| changes
            .entry(&root.with_file_name("elsewhere"))));

        assert!(apply(&index, root, |changes| changes
            .directory(&root.join("app/src"))));
        assert_eq!(contents(&index), contents(&build(root)));
    }

    #[test]
    fn unchanged_stamps_skip_reading_and_untouched_segments_keep_their_file() {
        let dir = tree();
        let root = dir.path();
        let cache = tempfile::tempdir().unwrap();
        // Folders that just changed have no stamp.
        std::thread::sleep(Duration::from_nanos(
            super::super::scan::RACY_NS + 200_000_000,
        ));
        let store = IndexStore::new(cache.path());
        let update = store.begin_update().unwrap();
        let index = GlobalIndex::new();
        // One segment per folder below the root, as if there were many more entries.
        for name in ["Documents", "app"] {
            let part = GlobalIndex::new();
            part.build(
                &roots(&root.join(name)),
                Some(&update),
                &CancelToken::default(),
                |_| {},
            );
            index.segments.write().extend(part.segments.read().clone());
        }
        let all: Vec<Arc<Segment>> = index.segments.read().clone();
        let stamped = |segment: &Arc<Segment>| segment.listings().all(|l| l.stamp != UNKNOWN);
        assert!(all.iter().all(stamped));

        let both = IndexRoots {
            hot: vec![root.join("Documents"), root.join("app")],
            ..Default::default()
        };
        let refresh = |tier| {
            index
                .refresh_tier(tier, &both, Some(&update), &CancelToken::default())
                .unwrap()
        };
        assert!(!refresh(Tier::Hot) && !refresh(Tier::Normal) && !refresh(Tier::Cold));
        assert!(
            index
                .segments
                .read()
                .iter()
                .all(|now| all.iter().any(|before| Arc::ptr_eq(before, now)))
        );

        fs::write(root.join("Documents/2026/new.pdf"), b"x").unwrap();
        // Hot, because `Documents` is a root here and its folders are not special names.
        assert!(refresh(Tier::Hot) | refresh(Tier::Normal));
        let now = index.segments.read().clone();
        let kept = |before: &&Arc<Segment>| now.iter().any(|now| Arc::ptr_eq(before, now));
        let untouched: Vec<_> = all.iter().filter(kept).collect();
        assert!(!untouched.is_empty() && untouched.len() < all.len());

        index.save(&update).unwrap();
        drop(update);
        let loaded = GlobalIndex::new();
        loaded.load(&store).unwrap();
        assert_eq!(contents(&loaded), contents(&index));
        assert!(contents(&loaded).iter().any(|l| l.contains("new.pdf")));
    }

    /// Such as a second drive that is taken out and put back.
    #[test]
    fn a_root_can_go_and_come_back() {
        let dir = tree();
        let index = build(dir.path());
        let before = contents(&index);
        let away = dir.path().with_extension("away");
        fs::rename(dir.path(), &away).unwrap();
        assert!(check_all(&index, dir.path(), None));
        assert!(contents(&index).is_empty());
        assert!(!check_all(&index, dir.path(), None));
        fs::rename(&away, dir.path()).unwrap();
        assert!(check_all(&index, dir.path(), None));
        assert_eq!(contents(&index), before);
    }

    #[test]
    fn a_cancelled_check_changes_nothing() {
        let dir = tree();
        let root = dir.path();
        let index = build(root);
        let before = contents(&index);
        fs::write(root.join("new.txt"), b"x").unwrap();
        let cancel = CancelToken::default();
        cancel.cancel();
        assert!(
            index
                .refresh_tier(Tier::Hot, &roots(root), None, &cancel)
                .is_err()
        );
        assert_eq!(contents(&index), before);
    }

    #[test]
    fn too_many_changes_ask_for_a_full_check() {
        let mut changes = IndexChanges::default();
        assert!(changes.is_empty());
        for index in 0..MAX_CHANGES {
            changes.directory(&PathBuf::from(format!("/dir-{index}")));
        }
        assert!(!changes.overflowed());
        changes.entry(Path::new("/one/more"));
        assert!(changes.overflowed() && !changes.is_empty());
        let mut later = IndexChanges::default();
        later.restore(changes);
        assert!(later.overflowed());
    }

    /// Many refreshes must not leave the index in ever smaller pieces.
    #[test]
    fn small_segments_are_merged() {
        let dir = tree();
        let root = dir.path();
        let index = build(root);
        for _ in 0..MAX_SMALL * 2 {
            let one = build(root);
            index.segments.write().extend(one.segments.read().clone());
        }
        assert!(index.segments.read().len() > MAX_SMALL);
        fs::write(root.join("Documents/new.txt"), b"x").unwrap();
        assert!(check_all(&index, root, None));
        assert!(index.segments.read().len() <= MAX_SMALL);
    }
}
