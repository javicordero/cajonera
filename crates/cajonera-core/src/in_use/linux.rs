//! The search on Linux: one pass over `/proc`, reading the links of every process we may see.
//!
//! Links are read and never followed, so an unreachable mount cannot block the pass.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::{Budget, Holder, HolderKind, InUse, Suspect, Unknown, add_holder};

pub(super) fn search(
    suspects: &[Suspect],
    budget: &Budget,
    mut answer: impl FnMut(usize, Option<InUse>),
) {
    search_in(Path::new("/proc"), suspects, budget, &mut answer);
}

/// An entry being looked for, by the path the kernel reports.
struct Wanted {
    suspect: usize,
    path: PathBuf,
    is_dir: bool,
    /// Where each program was found, so that one entry can be named when they agree.
    seen: Vec<(PathBuf, Holder)>,
}

fn search_in(
    proc: &Path,
    suspects: &[Suspect],
    budget: &Budget,
    answer: &mut impl FnMut(usize, Option<InUse>),
) {
    let mut wanted = Vec::new();
    for (index, suspect) in suspects.iter().enumerate() {
        let entries: Vec<Wanted> = suspect
            .paths
            .iter()
            .filter_map(|path| {
                let path = resolve(path)?;
                let is_dir = fs::symlink_metadata(&path).ok()?.is_dir();
                Some(Wanted {
                    suspect: index,
                    path,
                    is_dir,
                    seen: Vec::new(),
                })
            })
            .collect();
        // Here the kernel refuses because of the mount, whoever has something open in it.
        if !suspect.whole_disk && entries.iter().any(|entry| is_mount_point(&entry.path)) {
            answer(index, None);
            continue;
        }
        wanted.extend(entries);
    }
    if wanted.is_empty() {
        return;
    }

    let mut unreadable = false;
    let mut apps = None;
    let Ok(processes) = fs::read_dir(proc) else {
        return;
    };
    for process in processes.flatten() {
        if budget.spent() {
            return;
        }
        let name = process.file_name();
        if !name.as_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        let dir = process.path();
        let open = match open_paths(&dir) {
            Ok(open) => open,
            Err(error) => {
                unreadable |= error.kind() == io::ErrorKind::PermissionDenied;
                continue;
            }
        };
        let mut holder = None;
        for entry in &mut wanted {
            let Some(found) = open
                .iter()
                .find(|path| **path == entry.path || entry.is_dir && path.starts_with(&entry.path))
            else {
                continue;
            };
            let holder = holder.get_or_insert_with(|| describe(&dir, &mut apps));
            entry.seen.push((found.clone(), holder.clone()));
        }
    }

    let mounts = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    for (index, suspect) in suspects.iter().enumerate() {
        let mut entries = wanted.iter().filter(|entry| entry.suspect == index);
        let Some(first) = entries.clone().next() else {
            continue;
        };
        let found = entries.find(|entry| !entry.seen.is_empty());
        let remote = crate::mounts::mountinfo::is_network_mount(&first.path, &mounts);
        answer(
            index,
            match found {
                Some(entry) => Some(by(entry)),
                None if !suspect.certain => None,
                None if remote => Some(InUse::Unknown(Unknown::Network)),
                None if unreadable => Some(InUse::Unknown(Unknown::NoAccess)),
                None => Some(InUse::Unknown(Unknown::Nobody)),
            },
        );
    }
}

fn by(entry: &Wanted) -> InUse {
    let mut holders = Vec::new();
    for (_, holder) in &entry.seen {
        add_holder(&mut holders, holder.clone());
    }
    let (first, _) = &entry.seen[0];
    let same = entry.seen.iter().all(|(path, _)| path == first);
    InUse::By {
        path: if same { first } else { &entry.path }.clone(),
        holders,
    }
}

/// The path without links on the way, but keeping the entry itself when it is a link.
fn resolve(path: &Path) -> Option<PathBuf> {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => Some(fs::canonicalize(parent).ok()?.join(name)),
        _ => Some(path.to_path_buf()),
    }
}

fn is_mount_point(path: &Path) -> bool {
    let device = |path: &Path| fs::symlink_metadata(path).map(|meta| meta.dev()).ok();
    match path.parent() {
        Some(parent) => device(path) != device(parent),
        None => true,
    }
}

/// Everything a process keeps open: files, its folder, its program and what it has mapped.
fn open_paths(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut open = Vec::new();
    for descriptor in fs::read_dir(dir.join("fd"))?.flatten() {
        if let Ok(target) = fs::read_link(descriptor.path()) {
            open.push(target);
        }
    }
    for link in ["cwd", "root", "exe"] {
        if let Ok(target) = fs::read_link(dir.join(link)) {
            open.push(target);
        }
    }
    if let Ok(maps) = fs::read(dir.join("maps")) {
        open.extend(mapped_files(&maps));
    }
    // Pipes, sockets and other things without a path.
    open.retain(|path| path.is_absolute());
    open.sort();
    open.dedup();
    Ok(open)
}

/// The paths in the last column of `/proc/<pid>/maps`.
fn mapped_files(maps: &[u8]) -> impl Iterator<Item = PathBuf> {
    maps.split(|byte| *byte == b'\n').filter_map(|line| {
        let start = line.iter().position(|byte| *byte == b'/')?;
        Some(PathBuf::from(OsStr::from_bytes(&line[start..])))
    })
}

fn describe(dir: &Path, apps: &mut Option<Vec<(String, String)>>) -> Holder {
    let cgroup = fs::read_to_string(dir.join("cgroup")).unwrap_or_default();
    if let Some(name) = service_name(&cgroup) {
        return Holder {
            name,
            kind: HolderKind::Service,
        };
    }
    let base = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    };
    let program = fs::read_link(dir.join("exe")).ok().and_then(|p| base(&p));
    let command = fs::read(dir.join("cmdline")).ok().and_then(|line| {
        let first = line.split(|byte| *byte == 0).next()?;
        base(Path::new(OsStr::from_bytes(first)))
    });
    let short = fs::read_to_string(dir.join("comm"))
        .map(|name| name.trim().to_owned())
        .ok()
        .filter(|name| !name.is_empty());
    let apps = apps.get_or_insert_with(installed_apps);
    let known = [&command, &program, &short]
        .into_iter()
        .flatten()
        .find_map(|name| apps.iter().find(|(program, _)| program == name))
        .map(|(_, name)| name.clone());
    Holder {
        name: known
            .or(short)
            .or(program)
            .or(command)
            .unwrap_or_else(|| "?".to_owned()),
        kind: HolderKind::App,
    }
}

/// The unit of a system service, from the control group of the process.
pub(super) fn service_name(cgroup: &str) -> Option<String> {
    let path = cgroup.lines().find_map(|line| {
        let path = line.splitn(3, ':').nth(2)?;
        path.starts_with("/system.slice/").then_some(path)
    })?;
    let unit = path.split('/').rev().find(|part| {
        part.ends_with(".service") && !part.starts_with("user@") && !part.starts_with("getty@")
    })?;
    Some(unit.trim_end_matches(".service").to_owned())
}

/// Program and name of every installed application.
fn installed_apps() -> Vec<(String, String)> {
    crate::desktop::DesktopApps::load()
        .entries()
        .iter()
        .filter_map(|app| {
            let command = app.exec.as_deref()?.split_whitespace().next()?;
            let program = Path::new(command.trim_matches('"')).file_name()?;
            Some((program.to_string_lossy().into_owned(), app.name.clone()))
        })
        // Launchers shared by many applications say nothing about which one it is.
        .filter(|(program, _)| !matches!(program.as_str(), "env" | "sh" | "bash" | "flatpak"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_system_units_are_services() {
        let name = |cgroup| service_name(cgroup);
        assert_eq!(
            name("0::/system.slice/cups.service\n").as_deref(),
            Some("cups")
        );
        assert_eq!(
            name("1:name=systemd:/x\n0::/system.slice/docker.service/child\n").as_deref(),
            Some("docker")
        );
        let app = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-kate.service";
        assert_eq!(name(app), None);
        assert_eq!(name("0::/system.slice/run-1.scope"), None);
        assert_eq!(name(""), None);
    }

    #[test]
    fn mapped_files_keep_their_spaces() {
        let maps = b"7f00-7f01 r-xp 00000000 08:01 42   /usr/lib/a b.so\n\
            7f02-7f03 rw-p 00000000 00:00 0\n\
            7f04-7f05 rw-p 00000000 00:00 0   [heap]\n";
        let files: Vec<PathBuf> = mapped_files(maps).collect();
        assert_eq!(files, [PathBuf::from("/usr/lib/a b.so")]);
    }

    #[test]
    fn programs_are_not_blamed_for_a_mount_point() {
        let mut suspect = Suspect::disk("/proc".into());
        let search = |suspect: &Suspect| {
            super::super::find(vec![suspect.clone()], &Default::default())
                .pop()
                .unwrap()
        };
        assert!(search(&suspect).is_some());
        suspect.whole_disk = false;
        assert_eq!(search(&suspect), None);
    }
}
