//! Discovery of existing network locations without touching their mount points.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::mountinfo::{self, MountClass, MountRecord};
use crate::events::Volume;

/// Marker for configured automounts whose filesystem has not been activated.
pub const AUTOMOUNT: &str = "network-automount";
/// No autofs trigger exists yet. Opening the directory could expose local files.
pub const PENDING: &str = "network-pending";
/// Marker used by the Windows native network enumeration.
pub const WINDOWS_NETWORK: &str = "windows-network";

/// Stable icon and visibility key, independent of Windows path casing.
pub fn preference_key(path: &Path) -> String {
    let value = path.to_string_lossy();
    #[cfg(windows)]
    let value = value.to_lowercase();
    format!("mount:{value}")
}

/// Compare network paths without accessing the target filesystem.
pub fn contains_path(volume: &Volume, path: &Path) -> bool {
    if !is_network(volume) {
        return false;
    }
    #[cfg(windows)]
    {
        windows_path_within(
            &volume.mount_point.to_string_lossy(),
            &path.to_string_lossy(),
        )
    }
    #[cfg(not(windows))]
    {
        path.starts_with(&volume.mount_point)
    }
}

/// Windows drive and UNC paths compare without case sensitivity and only at
/// a component boundary, including the root itself.
pub fn windows_path_within(root: &str, path: &str) -> bool {
    let root = root.trim_end_matches(['\\', '/']).to_lowercase();
    let path = path.to_lowercase();
    path == root
        || path
            .strip_prefix(&root)
            .is_some_and(|suffix| suffix.starts_with(['\\', '/']))
}

pub fn is_network(volume: &Volume) -> bool {
    volume.fs_type.as_deref().is_some_and(|fs| {
        fs == PENDING || fs == AUTOMOUNT || fs == WINDOWS_NETWORK || is_network_type(fs)
    })
}

pub fn is_network_type(fs: &str) -> bool {
    matches!(
        fs,
        "nfs"
            | "nfs4"
            | "cifs"
            | "smb3"
            | "smbfs"
            | "sshfs"
            | "fuse.sshfs"
            | "davfs"
            | "davfs2"
            | "fuse.davfs2"
            | "fuse.davfs"
            | "9p"
            | "afs"
            | "ceph"
            | "glusterfs"
    )
}

fn relevant(path: &Path) -> bool {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    relevant_with_runtime(path, runtime.as_deref())
}

fn relevant_with_runtime(path: &Path, runtime: Option<&Path>) -> bool {
    if !path.is_absolute() || path == Path::new("/") {
        return false;
    }
    if ["/proc", "/sys", "/dev", "/var/lib", "/snap"]
        .iter()
        .any(|prefix| path.starts_with(prefix))
    {
        return false;
    }
    if !path.starts_with("/run") || path.starts_with("/run/media") {
        return true;
    }
    runtime.is_some_and(|dir| {
        dir.starts_with("/run/user")
            && path.starts_with(dir)
            && path != dir
            && !path.starts_with(dir.join("doc"))
            && !path.starts_with(dir.join("gvfs"))
    })
}

fn volume(path: &Path, fs: &str) -> Volume {
    let label = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    Volume {
        id: path.to_string_lossy().into_owned(),
        label,
        mount_point: path.to_path_buf(),
        fs_type: Some(fs.to_owned()),
        total_bytes: None,
        free_bytes: None,
        removable: false,
        uuid: None,
        source: None,
        health: None,
    }
}

/// Paths explicitly configured as systemd network automounts in fstab.
pub fn fstab_automounts(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|line| {
            let fields: Vec<_> = line.split('#').next()?.split_whitespace().collect();
            if fields.len() < 4
                || !is_network_type(fields[2])
                || !fields[3].split(',').any(|o| o == "x-systemd.automount")
            {
                return None;
            }
            let path = PathBuf::from(mountinfo::unescape(fields[1]));
            relevant(&path).then_some(path)
        })
        .collect()
}

/// Parse a systemd mount unit without following the mount location itself.
pub fn systemd_network_mount(text: &str) -> Option<PathBuf> {
    let mut in_mount = false;
    let (mut where_, mut fs, mut what) = (None, None, None);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_mount = line == "[Mount]";
            continue;
        }
        if !in_mount || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            match key.trim() {
                "Where" => where_ = Some(value.trim()),
                "Type" => fs = Some(value.trim()),
                "What" => what = Some(value.trim()),
                _ => {}
            }
        }
    }
    let network = fs.is_some_and(is_network_type)
        || what.is_some_and(|v| v.starts_with("//") || (v.contains(":/") && !v.starts_with('/')));
    let path = PathBuf::from(where_?);
    (network && relevant(&path)).then_some(path)
}

/// Merge mountinfo with configured automounts. The live network mount wins over
/// an autofs placeholder at the same path; an unrelated covering mount wins too.
pub fn linux_locations(mounts: &[MountRecord], configured: &[PathBuf]) -> Vec<Volume> {
    let mut top: BTreeMap<PathBuf, &MountRecord> = BTreeMap::new();
    for record in mounts {
        match top.get(&record.mount_point) {
            // Some mount tables list the autofs layer after the activated
            // filesystem. Keep the actual network mount in either order.
            Some(existing)
                if record.fs_type == "autofs"
                    && mountinfo::classify(existing) == MountClass::NetworkShare => {}
            _ => {
                top.insert(record.mount_point.clone(), record);
            }
        }
    }
    let mut locations = BTreeMap::new();
    for path in configured {
        if relevant(path) && !top.contains_key(path) {
            locations.insert(path.clone(), volume(path, PENDING));
        }
    }
    let live = top
        .into_iter()
        .filter_map(|(path, record)| {
            if !relevant(&path) {
                return None;
            }
            if mountinfo::classify(record) == MountClass::NetworkShare {
                Some(volume(
                    &path,
                    if record.fs_type == "fuse" {
                        "davfs"
                    } else {
                        &record.fs_type
                    },
                ))
            } else if record.fs_type == "autofs" && configured.contains(&path) {
                Some(volume(&path, AUTOMOUNT))
            } else {
                None
            }
        })
        .map(|v| (v.mount_point.clone(), v));
    locations.extend(live);
    locations.into_values().collect()
}

/// Follow only links whose targets stay directly inside known unit directories.
/// Reading the link itself never enters the mount described by the unit.
#[cfg(target_os = "linux")]
fn safe_unit_file(path: &Path, allowed_dirs: &[PathBuf]) -> Option<PathBuf> {
    let mut current = path.to_path_buf();
    for _ in 0..8 {
        let meta = std::fs::symlink_metadata(&current).ok()?;
        if meta.is_file() {
            return Some(current);
        }
        if !meta.file_type().is_symlink() {
            return None;
        }
        let link = std::fs::read_link(&current).ok()?;
        let target = if link.is_absolute() {
            link
        } else {
            current.parent()?.join(link)
        };
        let target = crate::nav::normalize_path(&target);
        if !allowed_dirs
            .iter()
            .any(|dir| target.parent() == Some(dir.as_path()))
        {
            return None;
        }
        current = target;
    }
    None
}

/// Read unit files and their regular drop-ins, honoring directory precedence
/// without opening or probing any mount point. `dirs` are highest priority first.
#[cfg(target_os = "linux")]
fn systemd_locations(dirs: &[PathBuf], mounts: &[MountRecord]) -> Vec<PathBuf> {
    let mut units = BTreeMap::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "mount") {
                // A higher-priority mask must not expose a lower unit.
                units.entry(entry.file_name()).or_insert(path);
            }
        }
    }
    let mut result = Vec::new();
    for (name, path) in units {
        let Some(path) = safe_unit_file(&path, dirs) else {
            continue;
        };
        let Ok(mut text) = std::fs::read_to_string(path) else {
            continue;
        };
        let mut dropins = BTreeMap::new();
        let mut dropin_name = name.clone();
        dropin_name.push(".d");
        for dir in dirs.iter().rev() {
            let dropin_dir = dir.join(&dropin_name);
            if !std::fs::symlink_metadata(&dropin_dir).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(dropin_dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "conf") {
                    let candidate = entry
                        .file_type()
                        .ok()
                        .and_then(|kind| (kind.is_file() || kind.is_symlink()).then_some(path));
                    dropins.insert(entry.file_name(), candidate);
                }
            }
        }
        let allowed_dropin_dirs: Vec<_> = dirs.iter().map(|dir| dir.join(&dropin_name)).collect();
        for path in dropins.into_values().flatten() {
            if let Some(path) = safe_unit_file(&path, &allowed_dropin_dirs)
                && let Ok(contents) = std::fs::read_to_string(path)
            {
                text.push('\n');
                text.push_str(&contents);
            }
        }
        if let Some(path) = systemd_network_mount(&text) {
            // A plain .mount alone is not a request for automatic activation.
            let trigger = Path::new(&name).with_extension("automount");
            let paired = dirs
                .iter()
                .map(|dir| dir.join(&trigger))
                .find(|file| std::fs::symlink_metadata(file).is_ok())
                .is_some_and(|file| safe_unit_file(&file, dirs).is_some());
            if !paired
                && !mounts
                    .iter()
                    .any(|m| m.mount_point == path && m.fs_type == "autofs")
            {
                continue;
            }
            result.push(path);
        }
    }
    result
}

#[cfg(target_os = "linux")]
pub fn discover_linux(mounts: &[MountRecord]) -> Vec<Volume> {
    let mut configured = std::fs::read_to_string("/etc/fstab")
        .map(|s| fstab_automounts(&s))
        .unwrap_or_default();
    let system_dirs = [
        "/run/systemd/transient",
        "/run/systemd/generator.early",
        "/etc/systemd/system",
        "/run/systemd/system",
        "/run/systemd/generator",
        "/usr/local/lib/systemd/system",
        "/usr/lib/systemd/system",
        "/run/systemd/generator.late",
    ]
    .map(PathBuf::from);
    configured.extend(systemd_locations(&system_dirs, mounts));
    let mut user_dirs = Vec::new();
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        let runtime = PathBuf::from(runtime);
        if runtime.starts_with("/run/user") {
            user_dirs.push(runtime.join("systemd/transient"));
        }
    }
    if let Some(config) = std::env::var_os("XDG_CONFIG_HOME") {
        user_dirs.push(PathBuf::from(config).join("systemd/user"));
    } else if let Some(home) = std::env::var_os("HOME") {
        user_dirs.push(PathBuf::from(home).join(".config/systemd/user"));
    }
    user_dirs.extend([
        PathBuf::from("/etc/systemd/user"),
        PathBuf::from("/usr/lib/systemd/user"),
    ]);
    configured.extend(systemd_locations(&user_dirs, mounts));
    linux_locations(mounts, &configured)
}

/// Local drive letters take precedence over stale remembered network mappings.
pub fn append_network(local: &mut Vec<Volume>, network: &[Volume]) {
    for row in network {
        if !local.iter().any(|v| {
            v.mount_point
                .as_os_str()
                .eq_ignore_ascii_case(row.mount_point.as_os_str())
        }) {
            local.push(row.clone());
        }
    }
}

/// Deduplicate Windows connected and remembered resources by case-insensitive
/// drive and UNC identity. Mapped drives take precedence over their UNC alias.
pub fn windows_locations(
    drives: Vec<String>,
    connections: Vec<(Option<String>, String)>,
) -> Vec<Volume> {
    let mut mapped = BTreeMap::<String, (String, String)>::new();
    let mut unc = BTreeMap::<String, String>::new();
    for (local, remote) in connections {
        if !remote.starts_with(r"\\") {
            continue;
        }
        let remote_key = remote.trim_end_matches('\\').to_lowercase();
        if let Some(local) = local
            .filter(|s| s.len() == 2 && s.as_bytes()[0].is_ascii_alphabetic() && s.ends_with(':'))
        {
            let root = format!("{}\\", local.to_ascii_uppercase());
            mapped.entry(root.to_lowercase()).or_insert((root, remote));
        } else {
            unc.entry(remote_key).or_insert(remote);
        }
    }
    for drive in drives {
        let key = drive.to_lowercase();
        mapped.entry(key).or_insert((drive, String::new()));
    }
    for (_, remote) in mapped.values() {
        if !remote.is_empty() {
            unc.remove(&remote.trim_end_matches('\\').to_lowercase());
        }
    }
    mapped
        .into_values()
        .map(|(root, remote)| {
            let path = PathBuf::from(&root);
            let mut item = volume(&path, WINDOWS_NETWORK);
            item.label = match remote.trim_matches('\\').split_once('\\') {
                Some((host, share)) if !share.is_empty() => {
                    format!("{share} — {host} ({})", root.trim_end_matches('\\'))
                }
                _ => root,
            };
            item
        })
        .chain(unc.into_values().map(|remote| {
            let mut item = volume(Path::new(&remote), WINDOWS_NETWORK);
            item.label = remote;
            item
        }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run with a disposable mounted share and its expected sidebar label.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    #[ignore = "requires CAJONERA_TEST_SHARE and CAJONERA_TEST_LABEL"]
    fn native_network_snapshot() {
        let path = PathBuf::from(std::env::var_os("CAJONERA_TEST_SHARE").unwrap());
        let label = std::env::var("CAJONERA_TEST_LABEL").unwrap();
        let snapshot = crate::mounts::snapshot();
        let rows: Vec<_> = snapshot.iter().filter(|v| v.mount_point == path).collect();
        assert_eq!(rows.len(), 1);
        let row = rows[0];
        assert_eq!(row.label, label);
        assert!(is_network(row));
        assert!(!row.removable);
        assert_eq!((row.total_bytes, row.free_bytes), (None, None));
        assert!(!crate::mounts::is_local_filesystem(&path));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn configured_automounts_and_topmost_network_are_merged() {
        let config = fstab_automounts(
            "//nas/share /mnt/My\\040Share cifs noauto,x-systemd.automount 0 0\nhost:/x /mnt/plain nfs defaults 0 0\n",
        );
        assert_eq!(config, [PathBuf::from("/mnt/My Share")]);
        let pending = linux_locations(&[], &config);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].fs_type.as_deref(), Some(PENDING));
        assert!(is_network(&pending[0]));
        let local = mountinfo::parse("1 1 8:1 / /mnt/My\\040Share rw - ext4 /dev/sda1 rw\n");
        assert!(linux_locations(&local, &config).is_empty());
        let auto = mountinfo::parse(
            "1 1 0:1 / /mnt/My\\040Share rw - autofs systemd rw\n2 1 0:2 / /proc/internal rw - cifs //nas/x rw\n",
        );
        let locations = linux_locations(&auto, &config);
        assert_eq!(locations.len(), 1);
        assert_eq!(locations[0].fs_type.as_deref(), Some(AUTOMOUNT));
        let mut active = auto;
        active.extend(mountinfo::parse(
            "3 1 0:3 / /mnt/My\\040Share rw - cifs //nas/share rw\n",
        ));
        let locations = linux_locations(&active, &config);
        assert_eq!(locations.len(), 1);
        assert_eq!(locations[0].fs_type.as_deref(), Some("cifs"));
        let mut reversed = active.clone();
        reversed.reverse();
        assert_eq!(
            linux_locations(&reversed, &config)[0].fs_type.as_deref(),
            Some("cifs")
        );
        assert_eq!(locations[0].total_bytes, None);
        assert!(!locations[0].removable);
    }
    #[test]
    fn windows_network_paths_match_components_without_case_sensitivity() {
        assert!(windows_path_within(r"Z:\\", r"z:\folder"));
        assert!(windows_path_within(r"\\NAS\share", r"\\nas\SHARE\folder"));
        assert!(!windows_path_within(r"\\NAS\share", r"\\nas\shared"));
    }
    #[test]
    fn windows_deduplicates_connected_and_remembered_without_capacity() {
        let volumes = windows_locations(
            vec!["Z:\\".into()],
            vec![
                (Some("z:".into()), r"\\Server\Share".into()),
                (Some("Z:".into()), r"\\server\share".into()),
                (None, r"\\SERVER\SHARE".into()),
                (None, r"\\server\other".into()),
                (Some("Y:".into()), r"\\server\offline".into()),
            ],
        );
        assert_eq!(volumes.len(), 3);
        assert!(volumes.iter().any(|v| v.label == "Share — Server (Z:)"));
        let mut merged = vec![volume(Path::new("y:\\"), "ntfs")];
        append_network(&mut merged, &volumes);
        assert_eq!(merged.len(), 3);
        assert!(!is_network(&merged[0]));
        assert!(volumes.iter().any(|v| v.label == "offline — server (Y:)"));
        assert!(
            volumes
                .iter()
                .all(|v| v.total_bytes.is_none() && !v.removable && is_network(v))
        );
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn user_runtime_mounts_are_allowed_but_desktop_internals_are_not() {
        let runtime = Path::new("/run/user/1000");
        assert!(relevant_with_runtime(
            Path::new("/run/user/1000/mounts/nas"),
            Some(runtime)
        ));
        assert!(!relevant_with_runtime(
            Path::new("/run/user/1000/doc"),
            Some(runtime)
        ));
        assert!(!relevant_with_runtime(
            Path::new("/run/user/1000/gvfs/share"),
            Some(runtime)
        ));
        assert!(!relevant_with_runtime(
            Path::new("/run/user/1001/mounts/nas"),
            Some(runtime)
        ));
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn webdav_on_generic_fuse_is_a_network_location() {
        let mounts =
            mountinfo::parse("1 1 0:1 / /mnt/dav rw - fuse https://example.invalid/dav rw\n");
        let locations = linux_locations(&mounts, &[]);
        assert_eq!(locations.len(), 1);
        assert!(is_network(&locations[0]));
        assert_eq!(locations[0].total_bytes, None);
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn systemd_unit_links_are_confined_to_known_unit_directories() {
        let tmp = tempfile::tempdir().unwrap();
        let high = tmp.path().join("etc");
        let low = tmp.path().join("usr");
        std::fs::create_dir_all(&high).unwrap();
        std::fs::create_dir_all(&low).unwrap();
        std::fs::write(
            low.join("mnt-data.automount"),
            "[Automount]\nWhere=/mnt/data",
        )
        .unwrap();
        let unit = low.join("mnt-data.mount");
        std::fs::write(
            &unit,
            "[Mount]\nWhere=/mnt/data\nWhat=nas:/data\nType=nfs\n",
        )
        .unwrap();
        std::os::unix::fs::symlink(&unit, high.join("mnt-data.mount")).unwrap();
        assert_eq!(
            systemd_locations(&[high.clone(), low.clone()], &[]),
            [PathBuf::from("/mnt/data")]
        );
        std::fs::remove_file(high.join("mnt-data.mount")).unwrap();
        std::os::unix::fs::symlink("/dev/null", high.join("mnt-data.mount")).unwrap();
        assert!(systemd_locations(&[high, low], &[]).is_empty());
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn systemd_dropins_override_lower_priority_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let high = tmp.path().join("etc");
        let low = tmp.path().join("usr");
        std::fs::create_dir_all(high.join("mnt-data.mount.d")).unwrap();
        std::fs::create_dir_all(&low).unwrap();
        std::fs::write(
            low.join("mnt-data.mount"),
            "[Mount]\nWhere=/mnt/data\nWhat=/dev/sda1\nType=ext4\n",
        )
        .unwrap();
        std::fs::write(
            high.join("mnt-data.mount.d/override.conf"),
            "[Mount]\nWhat=nas:/data\nType=nfs\n",
        )
        .unwrap();
        assert!(systemd_locations(&[high.clone(), low.clone()], &[]).is_empty());
        std::fs::write(
            low.join("mnt-data.automount"),
            "[Automount]\nWhere=/mnt/data",
        )
        .unwrap();
        assert_eq!(
            systemd_locations(&[high, low], &[]),
            [PathBuf::from("/mnt/data")]
        );
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn only_relevant_network_systemd_units_are_used() {
        assert_eq!(
            systemd_network_mount("[Mount]\nWhat=nas:/data\nWhere=/mnt/nas\nType=nfs\n"),
            Some(PathBuf::from("/mnt/nas"))
        );
        assert_eq!(
            systemd_network_mount("[Mount]\nWhat=/dev/sda1\nWhere=/mnt/disk\nType=ext4\n"),
            None
        );
        assert_eq!(
            systemd_network_mount("[Mount]\nWhat=nas:/data\nWhere=/proc/internal\nType=nfs\n"),
            None
        );
    }
}
