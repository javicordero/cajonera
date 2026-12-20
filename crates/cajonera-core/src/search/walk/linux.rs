//! Linux name-only traversal for ordinary searches. Keep names borrowed from
//! getdents until a hit or directory needs a path. Bound descriptors and stack
//! depth; the portable walker takes over below the last buffered level.
use super::*;
use rustix::fd::OwnedFd;
use rustix::fs::{AtFlags, FileType, Mode, OFlags, RawDir, open, openat, statat};
use std::os::unix::ffi::OsStrExt;

const FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::CLOEXEC);
const LEVELS: usize = 16;

pub(super) fn walk(scan: &mut Scan<'_>, root: &Path) {
    scan.summary.scanned += 1;
    if scan.job.options.max_depth == Some(0) {
        return;
    }
    match open(root, FLAGS, Mode::empty()) {
        Ok(fd) => {
            visit(scan, root, fd, 1);
        }
        Err(err) => scan.error(err),
    }
}

fn visit(scan: &mut Scan<'_>, parent: &Path, fd: OwnedFd, depth: usize) -> bool {
    let mut buf = Vec::with_capacity(16384);
    let mut dir = RawDir::new(&fd, buf.spare_capacity_mut());
    let options = scan.job.options();
    while let Some(entry) = dir.next() {
        if scan.cancelled() {
            return false;
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(err) => {
                scan.error(err);
                break;
            }
        };
        let raw = entry.file_name();
        let name = OsStr::from_bytes(raw.to_bytes());
        if name == "." || name == ".." || (!options.show_hidden && is_hidden_name(name)) {
            continue;
        }
        let ty = match entry.file_type() {
            FileType::Unknown => match statat(&fd, raw, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => FileType::from_raw_mode(stat.st_mode),
                Err(err) => {
                    scan.error(err);
                    continue;
                }
            },
            ty => ty,
        };
        let kind = match ty {
            FileType::Directory => EntryKind::Dir,
            FileType::RegularFile => EntryKind::File,
            FileType::Symlink => EntryKind::Symlink,
            _ => EntryKind::Other,
        };
        let child = (kind == EntryKind::Dir).then(|| parent.join(name));
        if child.as_deref().is_some_and(is_skipped_dir) {
            continue;
        }
        if !scan.scanned_entry() {
            return false;
        }
        if let Some(score) = scan.matcher.score_os(name)
            && !scan.hit(parent.join(name), name, kind, score)
        {
            return false;
        }
        if let Some(path) = child
            && options.max_depth.is_none_or(|max| depth < max)
        {
            if depth == LEVELS {
                if !scan.portable(&path, depth) {
                    return false;
                }
            } else {
                match openat(&fd, raw, FLAGS | OFlags::NOFOLLOW, Mode::empty()) {
                    Ok(next) => {
                        if !visit(scan, &path, next, depth + 1) {
                            return false;
                        }
                    }
                    Err(err) => scan.error(err),
                }
            }
        }
    }
    true
}
