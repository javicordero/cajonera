//! Which disk or share holds a path, and whether that same one is still there.
//!
//! A copy that waits for an unplugged disk must not go on into whatever took its letter or
//! its mount point. A [`Place`] remembers what identifies the volume, not only where it was.

use std::path::{Path, PathBuf};

/// Whether the volume of a [`Place`] can be used now.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Presence {
    /// The same volume is mounted where it was.
    Here,
    /// Nothing usable is mounted there, or it does not answer.
    Away,
    /// Another volume took its letter or its mount point.
    Another,
}

/// The volume behind a path at one moment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Place {
    /// Drive root, share root or mount point.
    pub root: PathBuf,
    /// Name to show: the volume's label, the share or the drive letter.
    pub label: String,
    /// It can go away while the computer runs: external, removable or remote.
    pub detachable: bool,
    /// It holds the running system, so it cannot go away at all.
    pub system: bool,
    /// On a network, where asking can take long.
    pub remote: bool,
    /// What only this volume has: serial number or UUID, filesystem, share and the like.
    identity: Vec<String>,
}

impl Place {
    /// The volume that holds `path`. `None` when the platform cannot identify it, and then
    /// nothing can wait for it.
    ///
    /// Blocking: it asks the volume itself.
    pub fn of(path: &Path) -> Option<Self> {
        #[cfg(test)]
        if let Some(place) = path.ancestors().find_map(simulated::place_at) {
            return Some(place);
        }
        imp::place_of(path)
    }

    /// Whether this same volume is mounted now. Blocking, and for a share that does not
    /// answer it can take minutes: ask from a thread nobody waits for.
    pub fn presence(&self) -> Presence {
        #[cfg(test)]
        if self.identity.first().is_some_and(|id| id == simulated::ID) {
            return match simulated::place_at(&self.root) {
                None => Presence::Away,
                Some(now) if now.identity == self.identity => Presence::Here,
                Some(_) => Presence::Another,
            };
        }
        match imp::place_at(&self.root) {
            None => Presence::Away,
            Some(now) if now.identity == self.identity => {
                // Listed is not usable yet: the root has to answer as well.
                match std::fs::read_dir(&self.root) {
                    Ok(_) => Presence::Here,
                    Err(_) => Presence::Away,
                }
            }
            Some(_) => Presence::Another,
        }
    }

    /// Whether `path` is on this volume, judging by its name alone.
    pub fn holds(&self, path: &Path) -> bool {
        volume_holds(&self.root, path)
    }
}

/// Whether `path` is on the volume mounted at `root`, judging by its name alone.
pub fn volume_holds(root: &Path, path: &Path) -> bool {
    #[cfg(windows)]
    {
        super::network::windows_path_within(
            &dunce::simplified(root).to_string_lossy(),
            &dunce::simplified(path).to_string_lossy(),
        )
    }
    #[cfg(not(windows))]
    {
        path.starts_with(root)
    }
}

/// A folder that plays an external disk in tests: moving it aside unplugs it.
#[cfg(test)]
pub(crate) mod simulated {
    use super::{Path, Place};

    pub(super) const ID: &str = "simulated";
    const MARK: &str = ".simulated-disk";

    /// Make `root` the disk called `name`.
    pub(crate) fn format(root: &Path, name: &str) {
        std::fs::create_dir_all(root).unwrap();
        std::fs::write(root.join(MARK), name).unwrap();
    }

    pub(super) fn place_at(root: &Path) -> Option<Place> {
        let name = std::fs::read_to_string(root.join(MARK)).ok()?;
        Some(Place {
            root: root.to_path_buf(),
            label: name.clone(),
            detachable: true,
            system: false,
            remote: false,
            identity: vec![ID.to_owned(), name],
        })
    }
}

#[cfg(windows)]
mod imp {
    use super::{Path, Place};
    use cajonera_winshare::volumes;

    pub(super) fn place_of(path: &Path) -> Option<Place> {
        place_at(&volumes::volume_root(path)?)
    }

    pub(super) fn place_at(root: &Path) -> Option<Place> {
        let info = volumes::volume_info(root)?;
        let letter = root.to_string_lossy();
        let letter = letter.trim_end_matches('\\');
        let remote = info.stamp.remote.is_some();
        let label = match &info.stamp.remote {
            Some(share) => share.clone(),
            None if info.label.is_empty() => letter.to_owned(),
            None => format!("{} ({letter})", info.label),
        };
        let mut identity = vec![
            info.stamp.serial.to_string(),
            info.stamp.filesystem,
            info.stamp.remote.unwrap_or_default(),
        ];
        if !remote {
            // Two disks can share a serial number (a cloned one), hardly the moment they
            // were formatted too. A server may make this date up, so it is not asked there.
            identity.push(created(root));
        }
        Some(Place {
            system: volumes::is_system_volume(root),
            root: info.root,
            label,
            detachable: info.detachable,
            remote,
            identity,
        })
    }

    fn created(root: &Path) -> String {
        std::fs::metadata(root)
            .and_then(|meta| meta.created())
            .map(|time| format!("{time:?}"))
            .unwrap_or_default()
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{Path, PathBuf, Place};
    use crate::mounts::mountinfo::{self, MountClass, MountRecord};

    pub(super) fn place_of(path: &Path) -> Option<Place> {
        // A path through a link belongs to the disk it leads to.
        let path = std::fs::canonicalize(path).ok()?;
        let mounts = crate::mounts::read_mountinfo();
        place(super::record_of(&path, &mounts)?)
    }

    pub(super) fn place_at(root: &Path) -> Option<Place> {
        let mounts = crate::mounts::read_mountinfo();
        place(super::record_of(root, &mounts).filter(|record| record.mount_point == root)?)
    }

    /// What the kernel knows of the disk behind a mount. Some filesystems (btrfs, FUSE)
    /// have a device number of their own, so there the name of the source counts.
    fn block_device(record: &MountRecord) -> Option<PathBuf> {
        let name = record.source.strip_prefix("/dev/")?;
        if !record.device.starts_with("0:") {
            return Some(Path::new("/sys/dev/block").join(&record.device));
        }
        let name = std::fs::canonicalize(&record.source)
            .ok()
            .and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
            .unwrap_or_else(|| name.replace('/', "!"));
        Some(Path::new("/sys/class/block").join(name))
    }

    fn place(record: &MountRecord) -> Option<Place> {
        let device = block_device(record);
        // An unplugged disk stays in the table until somebody unmounts it.
        if let Some(device) = &device
            && !device.exists()
        {
            return None;
        }
        let gvfs = record.fs_type == "fuse.gvfsd-fuse";
        let remote = gvfs || mountinfo::classify(record) == MountClass::NetworkShare;
        let system = record.mount_point == Path::new("/");
        let uuid = crate::mounts::uuid_for(record);
        let label = crate::mounts::label_for(record)
            .filter(|label| !label.is_empty())
            .unwrap_or_else(|| crate::mounts::default_label(record));
        // The device name changes with the port, so it only counts without a UUID.
        let source = match &uuid {
            Some(uuid) => uuid.clone(),
            None => record.source.clone(),
        };
        Some(Place {
            root: record.mount_point.clone(),
            label: label.replace("\\x20", " "),
            detachable: remote
                || device.is_some_and(|device| crate::mounts::is_external_device(&device)),
            system,
            remote,
            identity: vec![record.fs_type.clone(), source, record.root.clone()],
        })
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{Path, Place};
    use std::process::{Command, Stdio};

    fn output(program: &str, args: &[&std::ffi::OsStr]) -> Option<String> {
        let output = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    pub(super) fn place_of(path: &Path) -> Option<Place> {
        let path = std::fs::canonicalize(path).ok()?;
        // Everything outside /Volumes is the startup disk.
        let mut parts = path.strip_prefix("/Volumes").ok()?.components();
        place_at(&Path::new("/Volumes").join(parts.next()?))
    }

    pub(super) fn place_at(root: &Path) -> Option<Place> {
        // `mount` prints the kernel's table without asking the volumes.
        let table = output("/sbin/mount", &[])?;
        let (source, fs_type) = super::mac_mount(&table, root)?;
        let local = source.starts_with("/dev/");
        let uuid = if local {
            let info = output(
                "/usr/sbin/diskutil",
                &["info".as_ref(), "-plist".as_ref(), root.as_os_str()],
            )?;
            super::plist_string(&info, "VolumeUUID")
        } else {
            None
        };
        // The disk number changes each time it is plugged in.
        let source = uuid.unwrap_or_else(|| {
            if local {
                std::fs::metadata(root)
                    .and_then(|meta| meta.created())
                    .map(|time| format!("{time:?}"))
                    .unwrap_or_default()
            } else {
                source
            }
        });
        Some(Place {
            root: root.to_path_buf(),
            label: root.file_name()?.to_string_lossy().into_owned(),
            detachable: true,
            system: false,
            remote: !local,
            identity: vec![fs_type, source],
        })
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod imp {
    use super::{Path, Place};

    pub(super) fn place_of(_path: &Path) -> Option<Place> {
        None
    }

    pub(super) fn place_at(_root: &Path) -> Option<Place> {
        None
    }
}

/// The mount that holds `path`: the longest mount point, the last one on ties.
#[cfg(any(test, target_os = "linux"))]
fn record_of<'a>(
    path: &Path,
    mounts: &'a [super::mountinfo::MountRecord],
) -> Option<&'a super::mountinfo::MountRecord> {
    mounts
        .iter()
        .filter(|record| path.starts_with(&record.mount_point))
        .max_by_key(|record| record.mount_point.as_os_str().len())
}

/// Source and filesystem of the volume mounted at `root`, from the output of `mount`:
/// `/dev/disk4s1 on /Volumes/USB (exfat, local, nodev)`.
#[cfg(any(test, target_os = "macos"))]
fn mac_mount(table: &str, root: &Path) -> Option<(String, String)> {
    let suffix = format!(" on {}", root.to_str()?);
    table.lines().rev().find_map(|line| {
        let (head, options) = line.rsplit_once(" (")?;
        let options = options.strip_suffix(')')?;
        let source = head.strip_suffix(&suffix)?;
        let fs_type = options.split(',').next()?;
        Some((source.to_owned(), fs_type.trim().to_owned()))
    })
}

/// The text of one key of a property list, as `diskutil -plist` writes it.
#[cfg(any(test, target_os = "macos"))]
fn plist_string(plist: &str, key: &str) -> Option<String> {
    let (_, rest) = plist.split_once(&format!("<key>{key}</key>"))?;
    let rest = rest.trim_start().strip_prefix("<string>")?;
    let (value, _) = rest.split_once("</string>")?;
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mounts::mountinfo;

    #[test]
    fn a_path_belongs_to_its_deepest_and_latest_mount() {
        let mounts = mountinfo::parse(
            "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n\
             2 1 8:17 / /run/media/me/USB rw - vfat /dev/sdb1 rw\n\
             3 1 8:33 / /run/media/me/USB rw - ext4 /dev/sdc1 rw\n",
        );
        let source = |path: &str| record_of(Path::new(path), &mounts).unwrap().source.clone();
        assert_eq!(source("/run/media/me/USB/photos/a.jpg"), "/dev/sdc1");
        assert_eq!(source("/run/media/me/USB2/a.jpg"), "/dev/sda1");
    }

    #[test]
    fn mac_tables_give_the_source_and_the_uuid() {
        let table = "/dev/disk3s1s1 on / (apfs, sealed, local, read-only)\n\
                     /dev/disk4s1 on /Volumes/USB (exfat, local, nodev, nosuid)\n\
                     //me@nas/photos on /Volumes/photos (1) (smbfs, nodev, nosuid)\n";
        assert_eq!(
            mac_mount(table, Path::new("/Volumes/USB")),
            Some(("/dev/disk4s1".into(), "exfat".into()))
        );
        assert_eq!(
            mac_mount(table, Path::new("/Volumes/photos (1)")),
            Some(("//me@nas/photos".into(), "smbfs".into()))
        );
        assert_eq!(mac_mount(table, Path::new("/Volumes/photos")), None);
        let plist = "<key>VolumeName</key>\n\t<string>USB</string>\n\
                     \t<key>VolumeUUID</key>\n\t<string>AB-12</string>";
        assert_eq!(plist_string(plist, "VolumeUUID").as_deref(), Some("AB-12"));
        assert_eq!(plist_string(plist, "DiskUUID"), None);
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_volume_in_use_is_here_and_holds_its_paths() {
        let folder = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(folder.path()).unwrap();
        let Some(place) = Place::of(&folder) else {
            return; // a container without a real mount table
        };
        assert_eq!(place.presence(), Presence::Here);
        assert!(place.holds(&folder.join("a")));
        let other = Place {
            identity: vec!["another disk".into()],
            ..place.clone()
        };
        assert_eq!(other.presence(), Presence::Another);
        let gone = Place {
            root: folder.join("not-mounted"),
            ..place
        };
        assert_eq!(gone.presence(), Presence::Away);
    }
}
