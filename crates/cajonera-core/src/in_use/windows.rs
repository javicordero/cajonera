//! The search on Windows, over the bridges in `cajonera-winshare`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::{fs, io, thread};

use cajonera_winshare::in_use::{Access, MAX_FILES, Probe, User, UserKind};
use cajonera_winshare::in_use::{describe, probe, processes_using, users_of_files};
use cajonera_winshare::volumes::is_local_drive;

use super::{Budget, Holder, HolderKind, InUse, MAX_ENTRIES, Suspect, Unknown, add_holder};

/// Threads that look inside a folder at once.
const THREADS: usize = 4;

pub(super) fn search(
    suspects: &[Suspect],
    budget: &Budget,
    mut answer: impl FnMut(usize, Option<InUse>),
) {
    for (index, suspect) in suspects.iter().enumerate() {
        if budget.spent() {
            return;
        }
        answer(index, look_into(suspect, budget));
    }
}

fn look_into(suspect: &Suspect, budget: &Budget) -> Option<InUse> {
    let mut why = Unknown::Nobody;
    // Open somewhere, but shared: worth naming only when nothing else explains the failure.
    let mut shared = None;
    // Still blocked, and nobody to be seen: the system, or a program we may not look at.
    let mut hidden = false;
    for path in &suspect.paths {
        if !is_local_drive(path) {
            why = Unknown::Network;
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(path) else {
            continue;
        };
        let removal = probe(path, Access::Remove);
        if !suspect.certain && removal == Probe::Denied {
            return None;
        }
        if meta.is_dir() {
            // Whoever watches the folder has it open too, but shares it; that is no obstacle.
            if removal == Probe::InUse {
                match answer(path, processes(path)) {
                    Some(found @ InUse::By { .. }) => return Some(found),
                    _ => hidden = true,
                }
            }
            match inside(path, budget) {
                Ok(Some(found)) => {
                    shared.get_or_insert(found);
                }
                Ok(None) => {}
                Err(limit) => why = limit,
            }
            continue;
        }
        let blocked = removal == Probe::InUse || probe(path, Access::Read) == Probe::InUse;
        match users(path) {
            Some(found @ InUse::By { .. }) if blocked => return Some(found),
            _ if blocked => hidden = true,
            Some(found) => {
                shared.get_or_insert(found);
            }
            None => {}
        }
    }
    let writable = || {
        suspect
            .into
            .as_deref()
            .is_none_or(|folder| probe(folder, Access::AddInside) != Probe::Denied)
    };
    if suspect.certain {
        if hidden {
            why = Unknown::NoAccess;
        }
        Some(
            shared
                .filter(|found| !hidden || matches!(found, InUse::By { .. }))
                .unwrap_or(InUse::Unknown(why)),
        )
    } else {
        shared
            .filter(|found| matches!(found, InUse::By { .. }))
            .filter(|_| writable())
    }
}

/// Who has this file open.
fn users(file: &Path) -> Option<InUse> {
    let mut found = users_of_files(&[file.to_path_buf()]).unwrap_or_default();
    if found.is_empty() {
        found = processes(file);
    }
    answer(file, found)
}

/// Who has this file or folder open, going by the process alone.
fn processes(path: &Path) -> Vec<User> {
    processes_using(path)
        .unwrap_or_default()
        .into_iter()
        .map(describe)
        .collect()
}

fn answer(path: &Path, users: Vec<User>) -> Option<InUse> {
    if users.is_empty() {
        return None;
    }
    let mut holders = Vec::new();
    for user in users {
        let kind = match user.kind {
            UserKind::App => HolderKind::App,
            UserKind::Background => HolderKind::Background,
            UserKind::Service => HolderKind::Service,
        };
        if let Some(name) = user.name {
            add_holder(&mut holders, Holder { name, kind });
        }
    }
    Some(if holders.is_empty() {
        InUse::Unknown(Unknown::NoAccess)
    } else {
        InUse::By {
            path: path.to_path_buf(),
            holders,
        }
    })
}

/// The first entry in use inside a folder: any of them keeps the folder where it is. Never
/// goes through a link.
fn inside(root: &Path, budget: &Budget) -> Result<Option<InUse>, Unknown> {
    let mut left = MAX_ENTRIES;
    let mut hidden = None;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut folders: Vec<PathBuf> = Vec::new();
    let mut pending: Vec<PathBuf> = vec![root.to_path_buf()];
    let mut whole = true;
    'walk: while let Some(folder) = pending.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if budget.spent() {
                return Err(Unknown::Limit);
            }
            if left == 0 {
                whole = false;
                break 'walk;
            }
            left -= 1;
            let path = entry.path();
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                files.push(path);
                continue;
            }
            // A program working in a folder does not let anybody else remove it.
            if probe(&path, Access::Remove) == Probe::InUse {
                match answer(&path, processes(&path)) {
                    Some(found @ InUse::By { .. }) => return Ok(Some(found)),
                    _ => hidden = Some(InUse::Unknown(Unknown::NoAccess)),
                }
            }
            folders.push(path.clone());
            pending.push(path);
        }
    }

    let batches: Vec<&[PathBuf]> = files.chunks(MAX_FILES).collect();
    let (found, all) = first_named(&batches, budget, |batch| open_file(batch));
    whole &= all;
    if found.is_some() {
        return Ok(found);
    }
    // Whoever only watches a folder shares it, and that still pins the ones above. Asking is
    // slow, so it comes last.
    let (found, all) = first_named(&folders, budget, |folder| {
        Ok(answer(folder, processes(folder)))
    });
    whole &= all;
    match found.or(hidden) {
        Some(found) => Ok(Some(found)),
        None if whole => Ok(None),
        None => Err(Unknown::Limit),
    }
}

/// The first file of the batch in use, found by halves.
fn open_file(batch: &[PathBuf]) -> io::Result<Option<InUse>> {
    let own = std::process::id();
    let mut batch = batch;
    loop {
        let mut found = users_of_files(batch)?;
        found.retain(|user| user.pid != own);
        if found.is_empty() {
            return Ok(None);
        }
        let [file] = batch else {
            let (first, second) = batch.split_at(batch.len() / 2);
            let in_first = users_of_files(first)?.iter().any(|user| user.pid != own);
            batch = if in_first { first } else { second };
            continue;
        };
        return Ok(answer(file, found));
    }
}

/// Look through `items` on a few threads, in order, until one names a program. Also says
/// whether every item was checked.
fn first_named<T: Sync>(
    items: &[T],
    budget: &Budget,
    look: impl Fn(&T) -> io::Result<Option<InUse>> + Sync,
) -> (Option<InUse>, bool) {
    let next = AtomicUsize::new(0);
    let done = AtomicBool::new(false);
    let whole = AtomicBool::new(true);
    let found = Mutex::new(None::<(usize, InUse)>);
    let work = || {
        while !done.load(Ordering::Relaxed) {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(index) else {
                return;
            };
            if budget.spent() {
                whole.store(false, Ordering::Relaxed);
                return;
            }
            match look(item) {
                Ok(Some(answer @ InUse::By { .. })) => {
                    done.store(true, Ordering::Relaxed);
                    let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
                    if found.as_ref().is_none_or(|(at, _)| index < *at) {
                        *found = Some((index, answer));
                    }
                }
                Ok(None) => {}
                // Somebody we cannot name, or a check that failed.
                Ok(Some(_)) | Err(_) => whole.store(false, Ordering::Relaxed),
            }
        }
    };
    thread::scope(|scope| {
        for _ in 0..THREADS.min(items.len()) {
            scope.spawn(work);
        }
    });
    let found = found.into_inner().unwrap_or_else(PoisonError::into_inner);
    (found.map(|(_, answer)| answer), whole.into_inner())
}
