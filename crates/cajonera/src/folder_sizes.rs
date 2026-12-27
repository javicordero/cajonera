//! Only the active viewport schedules work. A lazy worker owns the
//! directory handles and LRU. The UI only keeps results for the current rows.
use crate::{state::AppState, views::files::FilesHost};
use cajonera_core::{
    CancelToken, Generation, ListingState, PaneId, ViewMode,
    config::FolderSizes,
    folder_sizes::{Scanner, TTL, Total, low_battery},
};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender},
    time::{Duration, Instant},
};

const REST: Duration = Duration::from_millis(400);

#[derive(PartialEq)]
struct Window {
    pane: PaneId,
    generation: Generation,
    rows: Range<usize>,
    version: Option<u64>,
    mode: FolderSizes,
}

#[derive(Clone, Copy, PartialEq)]
enum Work {
    Lookup,
    Smart,
    Manual,
}

struct Listing {
    path: PathBuf,
    bytes: u64,
    children: Vec<PathBuf>,
    expires: Instant,
}

#[derive(Default)]
struct Changes {
    dirty: Vec<PathBuf>,
    listings: Vec<Listing>,
}

struct Request {
    changes: Changes,
    phase: u8,
    kind: Work,
    paths: Vec<PathBuf>,
    cancel: CancelToken,
    epoch: u64,
    generation: Generation,
}

type Results = HashMap<PathBuf, Total>;

struct Worker {
    send: SyncSender<Request>,
    receive: Receiver<Results>,
}

impl Worker {
    fn start(wake: Option<rune::Waker>) -> std::io::Result<Self> {
        let (send, requests) = mpsc::sync_channel::<Request>(1);
        let (results, receive) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("folder-sizes".into())
            .spawn(move || {
                #[cfg(target_os = "linux")]
                let _ = rustix::process::nice(10);
                let mut scanner = Scanner::default();
                let mut previous = None;
                let mut epoch = 0;
                loop {
                    let request = match requests.recv_timeout(TTL) {
                        Ok(request) => request,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            scanner = Scanner::default();
                            match requests.recv() {
                                Ok(request) => request,
                                Err(_) => break,
                            }
                        }
                    };
                    if epoch != request.epoch {
                        scanner = Scanner::default();
                        epoch = request.epoch;
                    }
                    if previous != Some(request.generation) {
                        scanner.discard_cursor();
                        previous = Some(request.generation);
                    }
                    let updates = run(&mut scanner, request);
                    if results.send(updates).is_err() {
                        break;
                    }
                    if let Some(wake) = &wake {
                        wake();
                    }
                }
            })?;
        Ok(Self { send, receive })
    }
}

fn run(scanner: &mut Scanner, request: Request) -> Results {
    scanner.invalidate(&request.changes.dirty);
    let needs_mounts = request
        .changes
        .listings
        .iter()
        .any(|l| !l.children.is_empty());
    if needs_mounts {
        scanner.refresh_mounts();
    }
    for listing in request.changes.listings {
        scanner.remember_listing(
            &listing.path,
            listing.bytes,
            &listing.children,
            listing.expires,
        );
    }
    let mut updates = Results::new();
    if request.cancel.is_cancelled() {
        return updates;
    }
    if request.kind == Work::Manual
        && let [path] = request.paths.as_slice()
        && let Some(value) = scanner.cached(path)
    {
        updates.insert(path.clone(), value);
        return updates;
    }
    if !needs_mounts && request.kind != Work::Lookup {
        scanner.refresh_mounts();
    }
    if request.kind == Work::Smart && !low_battery() {
        let parallel = request.phase > 0 && scanner.parallel(&request.paths);
        return scanner.batch(&request.paths, request.phase, parallel, &request.cancel);
    }
    for path in request.paths {
        if request.cancel.is_cancelled() {
            break;
        }
        let total = match request.kind {
            Work::Lookup => scanner.cached(&path),
            Work::Manual => scanner.scan(&path, None, &request.cancel),
            Work::Smart => scanner.cached(&path),
        };
        if let Some(total) = total {
            updates.insert(path, total);
        }
    }
    updates
}

#[derive(Default)]
pub struct Sizes {
    changes: Changes,
    phase: u8,
    worker: Option<Worker>,
    pending: Option<CancelToken>,
    window: Option<Window>,
    epoch: u64,
    lookup: Option<Instant>,
    due: Option<Instant>,
    expires: Option<Instant>,
    manual: Option<PathBuf>,
    running: HashSet<PathBuf>,
    values: Results,
}

impl Drop for Sizes {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl Sizes {
    pub fn started(&self) -> bool {
        self.worker.is_some()
    }
    fn cancel(&mut self) {
        if let Some(token) = &self.pending {
            token.cancel();
        }
        self.running.clear();
    }

    pub fn changed(&mut self, root: &Path) {
        if self.worker.is_none() && self.changes.listings.is_empty() {
            return;
        }
        self.cancel();
        self.changes
            .listings
            .retain(|l| !l.path.starts_with(root) && !root.starts_with(&l.path));
        self.values
            .retain(|p, _| !p.starts_with(root) && !root.starts_with(p));
        if self.worker.is_some() && !self.changes.dirty.iter().any(|r| root.starts_with(r)) {
            if self.changes.dirty.len() >= 64 {
                self.invalidate();
                return;
            }
            self.changes.dirty.push(root.to_owned());
        }
    }

    pub fn invalidate(&mut self) {
        self.changes = Changes::default();
        self.cancel();
        self.epoch = self.epoch.wrapping_add(1);
        self.window = None;
        self.manual = None;
        self.values.clear();
        self.expires = None;
    }

    pub fn request(&mut self, path: PathBuf) {
        self.cancel();
        self.manual = Some(path);
    }

    pub fn bytes(&self, path: &Path) -> Option<u64> {
        self.values.get(path).map(|total| total.bytes)
    }

    pub fn label(&self, path: &Path) -> String {
        if self.manual.as_deref() == Some(path) || self.running.contains(path) {
            return "…".into();
        }
        let Some(total) = self.values.get(path) else {
            return "–".into();
        };
        let size = crate::i18n::size(total.bytes);
        if total.partial {
            format!("≥ {size}")
        } else {
            size
        }
    }

    fn collect(&mut self) -> bool {
        let (Some(worker), Some(token)) = (&self.worker, &self.pending) else {
            return false;
        };
        match worker.receive.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => self.worker = None,
            Ok(updates) if !token.is_cancelled() => {
                if !updates.is_empty() {
                    self.expires.get_or_insert_with(|| Instant::now() + TTL);
                }
                self.values.extend(updates);
            }
            Ok(_) => {}
        }
        self.running.clear();
        self.pending = None;
        true
    }
}

/// Use the listing worker's byte sum. Never rescan an unbounded UI listing.
pub fn remember(s: &mut AppState, pane: PaneId, stats: cajonera_core::DirStats) {
    if !stats.complete_bytes
        || mode(s) == FolderSizes::Off
        || !s.ops.is_empty()
        || stats.dirs > 64
        || (stats.dirs != 0 && stats.entries > 512)
    {
        return;
    }
    let Some(p) = s.pane(pane) else {
        return;
    };
    let path = p.dir.path.clone();
    let mut children = Vec::new();
    if stats.dirs > 0 {
        let Some(files) = s.files.get(&pane) else {
            return;
        };
        let entries = files.source_entries();
        if entries.len() as u64 != stats.entries {
            return;
        }
        children.extend(
            entries
                .iter()
                .filter(|e| e.kind.is_dir())
                .map(|e| e.path.clone()),
        );
        if children.len() as u64 != stats.dirs {
            return;
        }
    }
    let listings = &mut s.folder_sizes.changes.listings;
    if listings.len() >= 16 {
        listings.remove(0);
    }
    listings.push(Listing {
        path,
        bytes: stats.bytes,
        children,
        expires: Instant::now() + TTL,
    });
}

pub fn mode(s: &AppState) -> FolderSizes {
    // Before startup loads config (and in headless scenes with no config), stay
    // on demand so automatic scans never touch the disk unconfigured.
    s.config
        .as_ref()
        .map(|file| file.config().appearance.folder_sizes)
        .unwrap_or(FolderSizes::Manual)
}

pub fn poll(s: &mut AppState, tx: &mut rune::Tx) -> bool {
    let mode = mode(s);
    if mode != FolderSizes::Smart
        && s.folder_sizes.worker.is_none()
        && s.folder_sizes.manual.is_none()
    {
        return false;
    }
    let now = Instant::now();
    let window = s
        .workspace
        .active_pane()
        .filter(|p| {
            mode != FolderSizes::Off
                && tx.window_visible()
                && s.search.is_none()
                && p.dir.state == ListingState::Complete
                && !matches!(p.view, ViewMode::Grid | ViewMode::Columns)
        })
        .map(|p| Window {
            pane: p.id,
            generation: p.dir.generation,
            rows: s.files().visible.clone(),
            version: s.files().rows_version,
            mode,
        });
    let busy = !s.ops.is_empty();
    let sizes = &mut s.folder_sizes;
    let mut changed = sizes.collect();
    // Do not schedule recurring scans of a stationary window. Recheck
    // expired values when the user changes the viewport or requests a size.
    if (sizes.window != window || sizes.manual.is_some()) && sizes.expires.is_some_and(|t| t <= now)
    {
        changed |= !sizes.values.is_empty();
        sizes.values.clear();
        sizes.expires = None;
    }
    if sizes.window != window {
        sizes.cancel();
        if sizes.window.as_ref().map(|w| (w.pane, w.generation))
            != window.as_ref().map(|w| (w.pane, w.generation))
        {
            changed |= !sizes.values.is_empty();
            sizes.values.clear();
            sizes.expires = None;
            if sizes.window.is_some() {
                sizes.manual = None;
            }
        }
        sizes.window = window;
        // Even cache-only messages should coalesce during a fast scroll.
        sizes.lookup = sizes
            .worker
            .is_some()
            .then_some(now + Duration::from_millis(70));
        sizes.phase = 0;
        sizes.due = (mode == FolderSizes::Smart).then_some(now + REST);
    }
    let Some(window) = &sizes.window else {
        sizes.manual = None;
        if mode == FolderSizes::Off && sizes.pending.is_none() {
            sizes.worker = None;
        }
        return changed;
    };
    if busy {
        sizes.cancel();
        return changed;
    }
    if sizes.pending.is_none() {
        let kind = if sizes.manual.is_some() {
            Work::Manual
        } else if sizes.lookup.is_some_and(|due| now >= due) {
            Work::Lookup
        } else if sizes.due.is_some_and(|due| now >= due) {
            Work::Smart
        } else {
            if let Some(due) = sizes.lookup.or(sizes.due) {
                tx.wake_after(due - now);
            }
            return changed;
        };
        let paths = if let Some(path) = sizes.manual.take() {
            vec![path]
        } else {
            sizes.lookup = None;
            if kind == Work::Smart {
                sizes.due = None;
            }
            let Some(files) = s.files.get(&window.pane) else {
                return changed;
            };
            let entries = files.entries();
            let range = window.rows.start.min(entries.len())..window.rows.end.min(entries.len());
            let visible = &entries[range];
            let mut retained = Results::new();
            let mut missing = Vec::new();
            for entry in visible.iter().filter(|e| e.kind.is_dir()) {
                if let Some((path, value)) = sizes.values.remove_entry(&entry.path) {
                    if kind == Work::Smart && value.partial {
                        missing.push(path.clone());
                    }
                    retained.insert(path, value);
                } else {
                    missing.push(entry.path.clone());
                }
            }
            sizes.values = retained;
            missing
        };
        if paths.is_empty() {
            // No missing rows, so there is no need to wake up for a disk scan.
            sizes.due = None;
            return changed;
        }
        if sizes.worker.is_none() {
            sizes.worker = Worker::start(s.wake.clone()).ok();
        }
        if let Some(worker) = &sizes.worker {
            let cancel = CancelToken::default();
            if kind != Work::Lookup {
                sizes.running.extend(
                    paths
                        .iter()
                        .filter(|p| kind == Work::Manual || !sizes.values.contains_key(*p))
                        .cloned(),
                );
            }
            let phase = sizes.phase;
            if kind == Work::Smart && phase < 2 {
                sizes.phase += 1;
                sizes.due = Some(now + Duration::from_millis(if phase == 0 { 800 } else { 2000 }));
            }
            let job = Request {
                changes: std::mem::take(&mut sizes.changes),
                phase,
                paths,
                kind,
                epoch: sizes.epoch,
                generation: window.generation,
                cancel: cancel.clone(),
            };
            if worker.send.try_send(job).is_ok() {
                sizes.pending = Some(cancel);
            } else {
                sizes.worker = None;
                sizes.running.clear();
            }
            changed |= kind != Work::Lookup;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_reuses_results_and_discards_invalidated_data() {
        let root = tempfile::tempdir().unwrap();
        let sub = root.path().join("child");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("file"), b"abcd").unwrap();
        let worker = Worker::start(None).unwrap();
        let request = |path: &Path, kind, epoch| {
            worker
                .send
                .send(Request {
                    phase: 0,
                    changes: Changes::default(),
                    kind,
                    epoch,
                    generation: Generation(1),
                    paths: vec![path.to_owned()],
                    cancel: CancelToken::default(),
                })
                .unwrap();
            worker.receive.recv_timeout(Duration::from_secs(5)).unwrap()
        };
        assert!(request(&sub, Work::Lookup, 0).is_empty());
        assert_eq!(request(root.path(), Work::Manual, 0)[root.path()].bytes, 4);
        assert_eq!(request(&sub, Work::Lookup, 0)[&sub].bytes, 4);
        assert!(request(&sub, Work::Lookup, 1).is_empty());
    }

    #[test]
    fn smart_poll_calculates_visible_folders() {
        use cajonera_core::config::ConfigFile;
        use cajonera_core::session::Workspace;
        use cajonera_core::{EntryKind, FileEntry, ListingState, MetaState, ViewMode};

        // Smart only scans folders on local filesystems; a $TMPDIR on tmpfs
        // would be skipped by design, so prefer a home-based temp dir.
        let root = match std::env::home_dir() {
            Some(home) => tempfile::tempdir_in(home).unwrap(),
            None => tempfile::tempdir().unwrap(),
        };
        let sub = root.path().join("child");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("file"), b"abcd").unwrap();
        // Smart skips disks of unknown kind, as on some virtual machines.
        let mut scanner = Scanner::default();
        scanner.refresh_mounts();
        if !scanner.automatic(&sub) {
            eprintln!("skipped: the temp disk is not eligible for Smart sizes");
            return;
        }
        let cfg_dir = tempfile::tempdir().unwrap();
        std::fs::write(
            cfg_dir.path().join("config.toml"),
            "[appearance]\nfolder_sizes = \"smart\"\n",
        )
        .unwrap();

        let mut workspace = Workspace::new();
        workspace.open_tab(root.path(), ViewMode::Details);
        let pane = workspace.active_pane().unwrap().id;
        let mut state = crate::state::AppState {
            workspace,
            config: Some(ConfigFile::load(cfg_dir.path().join("config.toml"))),
            ..crate::state::AppState::default()
        };
        state.sync_shell();
        if let Some(p) = state.pane_mut(pane) {
            p.dir.state = ListingState::Complete;
        }
        let mut files = crate::views::files::FilesPane::new(crate::theme::Appearance::Dark);
        files.change_directory(
            root.path().to_path_buf(),
            vec![FileEntry {
                id: 0,
                path: sub.clone(),
                name: "child".into(),
                kind: EntryKind::Dir,
                hidden: false,
                size: None,
                modified: None,
                mime: None,
                icon: String::new(),
                meta: MetaState::Ready,
            }],
        );
        files.files_mut().set_visible(0..1);
        state.files.insert(pane, files);

        let mut tx = rune::Tx::default();
        let mut label = String::new();
        // Smart scanning can emit partial results across its 400 + 800 + 2000 ms
        // phases, so wait for a settled non-partial result with a bounded margin.
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let _ = poll(&mut state, &mut tx);
            label = state.folder_sizes.label(&sub);
            let done = state
                .folder_sizes
                .values
                .get(&sub)
                .is_some_and(|total| !total.partial)
                && state.folder_sizes.pending.is_none()
                && state.folder_sizes.running.is_empty();
            if done {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(mode(&state), FolderSizes::Smart);
        assert_eq!(label, "4 B", "smart poll must calculate the visible folder");
    }

    #[test]
    fn cancelled_batch_cannot_update_a_new_viewport() {
        let (send, _requests) = mpsc::sync_channel(1);
        let (results, receive) = mpsc::sync_channel(1);
        let mut sizes = Sizes::default();
        sizes.worker = Some(Worker { send, receive });
        sizes.pending = Some(CancelToken::default());
        results
            .send(HashMap::from([(PathBuf::from("old"), Total::default())]))
            .unwrap();
        sizes.invalidate();
        assert!(sizes.collect());
        assert!(sizes.values.is_empty());
    }

    #[test]
    fn scrolling_same_pane_does_not_mark_poll_changed() {
        use cajonera_core::config::ConfigFile;
        use cajonera_core::session::Workspace;
        use cajonera_core::{ListingState, ViewMode};

        let cfg_dir = tempfile::tempdir().unwrap();
        std::fs::write(
            cfg_dir.path().join("config.toml"),
            "[appearance]\nfolder_sizes = \"smart\"\n",
        )
        .unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut workspace = Workspace::new();
        workspace.open_tab(root.path(), ViewMode::Details);
        let pane = workspace.active_pane().unwrap().id;
        let mut state = crate::state::AppState {
            workspace,
            config: Some(ConfigFile::load(cfg_dir.path().join("config.toml"))),
            ..crate::state::AppState::default()
        };
        state.sync_shell();
        if let Some(p) = state.pane_mut(pane) {
            p.dir.state = ListingState::Complete;
        }
        let mut files = crate::views::files::FilesPane::new(crate::theme::Appearance::Dark);
        files.change_directory(root.path().to_path_buf(), Vec::new());
        files.files_mut().set_visible(0..10);
        state.files.insert(pane, files);

        let mut tx = rune::Tx::default();
        assert!(!poll(&mut state, &mut tx));
        // Simulate scrolling within the same pane and generation.
        state
            .files
            .get_mut(&pane)
            .unwrap()
            .files_mut()
            .set_visible(5..15);
        assert!(
            !poll(&mut state, &mut tx),
            "scroll-only visible window update must not trigger a view commit"
        );
    }
}
