//! One speculative directory read on selection rest. Only the Linux directory
//! cache is warmed: navigation still performs its normal authoritative listing.
use crate::state::AppState;
use cajonera_core::{CancelToken, EntryKind, Generation, ListingState, mounts::mountinfo};
use rustix::fs::{CWD, Dir, Mode, OFlags, ResolveFlags, openat2};
use std::path::Path;
use std::time::{Duration, Instant};

const REST: Duration = Duration::from_millis(350);
const BUDGET: Duration = Duration::from_millis(20);
const MAX_ENTRIES: usize = 128;

#[derive(Default)]
pub struct ReadAhead {
    target: Option<(Generation, u32)>,
    due: Option<Instant>,
    pending: Option<rune::task::Reply<()>>,
    cancel: CancelToken,
}

impl Drop for ReadAhead {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl ReadAhead {
    fn select(&mut self, target: Option<(Generation, u32)>, now: Instant) {
        if self.target != target {
            self.cancel.cancel();
            self.target = target;
            self.due = target.map(|_| now + REST);
        }
    }
}

pub fn poll(state: &mut AppState, tx: &mut rune::Tx) {
    let now = Instant::now();
    let candidate = state
        .workspace
        .active_pane()
        .filter(|p| {
            tx.window_visible() && state.search.is_none() && p.dir.state == ListingState::Complete
        })
        .and_then(|p| {
            let item = state.selected_entry()?;
            (item.kind == EntryKind::Dir).then_some((p.dir.generation, item.id))
        });
    let job = &mut state.read_ahead;
    job.select(candidate, now);
    if let Some(task) = &mut job.pending {
        if task.take().is_none() {
            return;
        }
        job.pending = None;
    }
    let Some(due) = job.due else {
        return;
    };
    if now < due {
        tx.wake_after(due - now);
        return;
    }
    job.due = None;
    job.cancel = CancelToken::default();
    let cancel = job.cancel.clone();
    let Some(path) = state.selected_entry().map(|e| e.path.clone()) else {
        return;
    };
    state.read_ahead.pending =
        rune::task::spawn_reply("folder-read-ahead", state.wake.clone(), move || {
            let _ = warm(&path, &cancel);
        })
        .ok();
}

fn local_mount(path: &Path, mounts: &str) -> bool {
    mountinfo::parse(mounts)
        .into_iter()
        .filter(|m| path.starts_with(&m.mount_point))
        .max_by_key(|m| m.mount_point.as_os_str().len())
        .is_some_and(|m| {
            matches!(
                m.fs_type.as_str(),
                "ext4" | "xfs" | "btrfs" | "tmpfs" | "f2fs"
            )
        })
}

fn warm(path: &Path, cancel: &CancelToken) -> std::io::Result<usize> {
    if cancel.is_cancelled()
        || !path.is_absolute()
        || !local_mount(path, &std::fs::read_to_string("/proc/self/mountinfo")?)
    {
        return Ok(0);
    }
    warm_directory(path, cancel)
}

fn warm_directory(path: &Path, cancel: &CancelToken) -> std::io::Result<usize> {
    let start = Instant::now();
    let fd = openat2(
        CWD,
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )?;
    let mut dir = Dir::read_from(&fd)?;
    let mut count = 0;
    while count < MAX_ENTRIES && !cancel.is_cancelled() && start.elapsed() < BUDGET {
        let Some(item) = dir.read() else {
            break;
        };
        let item = item?;
        let name = item.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        // O_PATH exercises lookup without opening contents, devices or pipes.
        let _ = openat2(
            &fd,
            name,
            OFlags::PATH | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
            ResolveFlags::NO_XDEV | ResolveFlags::NO_SYMLINKS,
        );
        count += 1;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_stable_selection_runs_and_switching_cancels() {
        let mut job = ReadAhead::default();
        let now = Instant::now();
        job.select(Some((Generation(1), 7)), now);
        let due = job.due;
        job.select(job.target, now + REST);
        assert_eq!(job.due, due);
        job.cancel = CancelToken::default();
        let previous = job.cancel.clone();
        job.select(Some((Generation(2), 7)), now + REST);
        assert!(previous.is_cancelled());
        assert_eq!(job.due, Some(now + REST + REST));
        job.select(None, now);
        assert!(job.due.is_none());
    }

    #[test]
    fn nested_remote_mounts_and_unknown_filesystems_are_skipped() {
        let mounts =
            "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n2 1 0:7 / /mnt/share rw - nfs host:/share rw";
        assert!(local_mount(Path::new("/mnt/shared"), mounts));
        assert!(!local_mount(Path::new("/mnt/share/docs"), mounts));
        assert!(!local_mount(Path::new("/home"), ""));
    }

    #[test]
    fn read_ahead_is_bounded_and_does_not_follow_directory_symlinks() {
        let root = std::env::temp_dir().join(format!("cajonera-ahead-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let cancel = CancelToken::default();
        for i in 0..MAX_ENTRIES + 50 {
            std::fs::write(root.join(i.to_string()), []).unwrap();
        }
        let count = warm_directory(&root, &cancel).unwrap();
        assert!(count <= MAX_ENTRIES);
        std::os::unix::fs::symlink(&root, root.join("link")).unwrap();
        assert!(warm_directory(&root.join("link"), &cancel).is_err());
        cancel.cancel();
        assert_eq!(warm(&root, &cancel).unwrap(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }
}
