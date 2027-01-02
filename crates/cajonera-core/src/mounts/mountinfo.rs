//! Parsing and filtering of `/proc/self/mountinfo`.
//!
//! Kernel documentation, `man 5 proc_pid_mountinfo`:
//!
//! ```text
//! 36 35 98:0 /mnt1 /mnt2 rw,noatime master:1 - ext3 /dev/root rw,errors=continue
//! (1)(2)(3)  (4)   (5)    (6)     (7...)  - (8) (9)      (10)
//! ```
//!
//! 1 mount id, 2 parent id, 3 major:minor, 4 root, 5 mount point, 6 mount options,
//! 7+ optional fields, `-`, 8 filesystem type, 9 mount source, 10 super options.
//! Fields are escaped with octal sequences (`\040` space, `\011` tab, `\012`
//! newline, `\134` backslash).

use std::path::{Path, PathBuf};

/// One entry of `/proc/self/mountinfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountRecord {
    pub mount_id: u32,
    pub parent_id: u32,
    /// `major:minor` as printed by the kernel.
    pub device: String,
    pub root: String,
    pub mount_point: PathBuf,
    pub options: String,
    pub fs_type: String,
    pub source: String,
    pub super_options: String,
}

/// Coarse classification used by the sidebar filter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MountClass {
    /// A real block-device filesystem (or a filesystem living on one).
    BlockDevice,
    /// `tmpfs` (or similar) mounted somewhere users keep data.
    TmpfsUser,
    /// Network filesystem (NFS, CIFS, SSHFS...).
    NetworkShare,
    /// Kernel/daemon filesystem that must never clutter the sidebar.
    Pseudo,
}

/// Directories where a tmpfs mount is meaningful to the user.
pub const USER_MEDIA_DIRS: &[&str] = &["/mnt", "/media", "/run/media"];

/// Filesystem types that are kernel/daemon plumbing.
const PSEUDO_FS: &[&str] = &[
    "proc",
    "sysfs",
    "devtmpfs",
    "devpts",
    "cgroup",
    "cgroup2",
    "pstore",
    "bpf",
    "tracefs",
    "debugfs",
    "securityfs",
    "fusectl",
    "configfs",
    "mqueue",
    "hugetlbfs",
    "autofs",
    "rpc_pipefs",
    "nsfs",
    "ramfs",
    "efivarfs",
    "binfmt_misc",
    "selinuxfs",
    "overlay",
    "fuse.lxcfs",
    "procfs",
];

/// Filesystem types that indicate a network share.
const NETWORK_FS: &[&str] = &[
    "nfs",
    "nfs4",
    "cifs",
    "smb3",
    "smbfs",
    "sshfs",
    "fuse.sshfs",
    "davfs",
    "davfs2",
    "fuse.davfs2",
    "fuse.davfs",
    "9p",
    "afs",
    "ceph",
    "glusterfs",
];

/// Filesystem types that imply a real (non-pseudo) backing store even when the
/// source is not a `/dev/...` path (ZFS pools, btrfs subvolumes, bind mounts).
const REAL_FS: &[&str] = &[
    "ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "vfat", "exfat", "ntfs", "ntfs3", "fuseblk",
    "iso9660", "udf", "hfsplus", "zfs", "jfs", "reiserfs", "bcachefs",
];

/// Parse the whole file; malformed lines are skipped rather than failing the list.
pub fn parse(text: &str) -> Vec<MountRecord> {
    text.lines().filter_map(parse_line).collect()
}

/// Parse one mountinfo line.
pub fn parse_line(line: &str) -> Option<MountRecord> {
    let (left, right) = line.split_once(" - ")?;
    let fields: Vec<&str> = left.split_whitespace().collect();
    if fields.len() < 6 {
        return None;
    }
    let right: Vec<&str> = right.split_whitespace().collect();
    if right.len() < 3 {
        return None;
    }
    Some(MountRecord {
        mount_id: fields[0].parse().ok()?,
        parent_id: fields[1].parse().ok()?,
        device: fields[2].to_owned(),
        root: unescape(fields[3]),
        mount_point: PathBuf::from(unescape(fields[4])),
        options: fields[5].to_owned(),
        fs_type: right[0].to_owned(),
        source: unescape(right[1]),
        super_options: right[2..].join(" "),
    })
}

/// Undo the kernel's octal escaping of spaces, tabs, newlines and backslashes.
///
/// The escape encodes one *byte*, so decoding is byte-wise and the result is
/// interpreted as UTF-8 (lossily): `\303\261` becomes `ñ`. Invalid sequences are
/// kept verbatim.
pub fn unescape(field: &str) -> String {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && bytes[i + 1..i + 4]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            let value = u32::from(bytes[i + 1] - b'0') * 64
                + u32::from(bytes[i + 2] - b'0') * 8
                + u32::from(bytes[i + 3] - b'0');
            if value <= 0xFF {
                out.push(value as u8);
                i += 4;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
/// Whether `mount_point` is inside one of `dirs` (or equal to it).
pub fn under(mount_point: &Path, dirs: &[&str]) -> bool {
    dirs.iter().any(|dir| {
        let dir = Path::new(dir);
        mount_point == dir || mount_point.starts_with(dir)
    })
}

/// Classify a mount for the sidebar.
pub fn classify(record: &MountRecord) -> MountClass {
    let fs = record.fs_type.as_str();

    if NETWORK_FS.contains(&fs)
        || (fs == "fuse"
            && (record.source.starts_with("https://")
                || record.source.starts_with("http://")
                || record.source.starts_with("davfs")))
    {
        return MountClass::NetworkShare;
    }

    if fs == "tmpfs" || fs == "ramfs" {
        return if under(&record.mount_point, USER_MEDIA_DIRS) {
            MountClass::TmpfsUser
        } else {
            MountClass::Pseudo
        };
    }

    if fs == "squashfs" {
        // Snap/Flatpak squashfs images are hidden; an ISO mounted by the user is not.
        return if under(&record.mount_point, USER_MEDIA_DIRS) {
            MountClass::BlockDevice
        } else {
            MountClass::Pseudo
        };
    }

    if PSEUDO_FS.contains(&fs) {
        return MountClass::Pseudo;
    }

    if record.source.starts_with("/dev/") || REAL_FS.contains(&fs) {
        return MountClass::BlockDevice;
    }

    MountClass::Pseudo
}

/// Whether the sidebar should list this mount (features §1.1).
pub fn is_user_facing(record: &MountRecord) -> bool {
    matches!(
        classify(record),
        MountClass::BlockDevice | MountClass::TmpfsUser
    )
}

/// Reject any network or automount ancestor before touching a saved path.
pub fn is_network_or_automount(path: &Path, mounts: &str) -> bool {
    parse(mounts).iter().any(|m| {
        path.starts_with(&m.mount_point)
            && (m.fs_type == "autofs"
                || m.fs_type == "fuse"
                || m.fs_type.starts_with("fuse.")
                || classify(m) == MountClass::NetworkShare)
    })
}

/// Whether the mount holding `path` is a network or cloud filesystem, including GVfs and
/// `rclone`. Other FUSE filesystems (gocryptfs, cryfs, mergerfs...) can be local, so they
/// do not count.
///
/// Selects the longest matching mount point (last entry wins on ties).
pub fn is_network_mount(path: &Path, mounts: &str) -> bool {
    parse(mounts)
        .into_iter()
        .filter(|m| path.starts_with(&m.mount_point))
        .max_by_key(|m| m.mount_point.as_os_str().len())
        .is_some_and(|m| {
            m.fs_type == "fuse.gvfsd-fuse"
                || super::cloud::is_cloud_fs(&m.fs_type)
                || classify(&m) == MountClass::NetworkShare
        })
}

/// Whether `path` sits on a known local filesystem according to `mounts`
/// (the raw contents of `/proc/self/mountinfo`).
///
/// Selects the longest matching mount point (last entry wins on ties) and
/// accepts only local filesystems safe for speculative scanning/read-ahead.
pub fn is_local_mount(path: &Path, mounts: &str) -> bool {
    let records = parse(mounts);
    if records
        .iter()
        .any(|m| m.fs_type == "autofs" && path.starts_with(&m.mount_point))
    {
        return false;
    }
    records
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

/// User-facing mounts, one per mount point (the last, topmost entry wins) and sorted.
///
/// Bind mounts of a subdirectory are dropped when another entry of the same
/// filesystem already contains it, so one disk is not repeated once per bind mount.
pub fn user_facing_mounts(mounts: &[MountRecord]) -> Vec<&MountRecord> {
    let mut seen: Vec<(&Path, &MountRecord)> = Vec::new();
    for record in mounts {
        match seen
            .iter_mut()
            .find(|(path, _)| *path == record.mount_point.as_path())
        {
            Some((_, existing)) => *existing = record,
            None => seen.push((record.mount_point.as_path(), record)),
        }
    }
    seen.sort_by(|a, b| a.0.cmp(b.0));
    let facing: Vec<&MountRecord> = seen
        .into_iter()
        .map(|(_, record)| record)
        .filter(|record| is_user_facing(record))
        .collect();
    facing
        .iter()
        .copied()
        .filter(|record| !is_bind_of_listed_filesystem(record, &facing))
        .collect()
}

/// Whether `record` exposes a subdirectory that is already reachable through
/// another entry of `listed` on the same device (a bind mount, e.g. a container
/// volume).
///
/// `/` and btrfs subvolume mounts (`/@`, `/@home`) always keep their own entries,
/// even when the filesystem root is mounted too.
fn is_bind_of_listed_filesystem(record: &MountRecord, listed: &[&MountRecord]) -> bool {
    let is_subvolume = record
        .super_options
        .split(',')
        .any(|option| option.strip_prefix("subvol=") == Some(record.root.as_str()));
    record.mount_point != Path::new("/")
        && !is_subvolume
        && listed.iter().any(|other| {
            other.device == record.device
                && other.root != record.root
                && Path::new(&record.root).starts_with(&other.root)
        })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn parse_never_panics(text in ".*") {
            let _ = parse(&text);
        }

        #[test]
        fn unescape_never_panics(field in ".*") {
            let _ = unescape(&field);
        }
    }

    const FIXTURE: &str = "\
22 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw,errors=remount-ro
23 22 8:1 / /boot rw,relatime shared:2 - ext4 /dev/sda1 rw
24 22 0:5 / /proc rw,nosuid,nodev,noexec,relatime shared:3 - proc proc rw
25 22 0:6 / /sys rw,nosuid,nodev,noexec,relatime shared:4 - sysfs sysfs rw
26 22 0:7 / /dev rw,nosuid shared:5 - devtmpfs devtmpfs rw,size=4096k
27 22 0:8 / /run rw,nosuid,nodev shared:6 - tmpfs tmpfs rw,mode=755
28 22 0:9 / /dev/shm rw,nosuid,nodev shared:7 - tmpfs tmpfs rw
29 22 0:10 / /run/media/me/USB rw,nosuid,nodev shared:8 - tmpfs tmpfs rw
30 22 8:17 / /run/media/me/KINGSTON rw,relatime shared:9 - vfat /dev/sdb1 rw,fmask=0022
31 22 0:11 / /snap/core/123 rw,relatime shared:10 - squashfs /dev/loop0 ro
32 22 0:12 / /var/lib/docker/overlay2/x rw,relatime shared:11 - overlay overlay rw
33 22 0:13 / /mnt/nas rw,relatime shared:12 - nfs4 nas:/export rw
34 22 0:14 / /mnt/win rw,relatime shared:13 - cifs //server/share rw
35 22 0:15 / /mnt/mytmp rw,nosuid shared:14 - tmpfs tmpfs rw
36 22 0:16 / /sys/fs/cgroup rw shared:15 - cgroup2 cgroup2 rw
";

    fn fixture() -> Vec<MountRecord> {
        parse(FIXTURE)
    }

    #[test]
    fn parses_all_fixture_lines() {
        assert_eq!(fixture().len(), 15);
    }

    #[test]
    fn parses_fields() {
        let mounts = fixture();
        let root = &mounts[0];
        assert_eq!(root.mount_id, 22);
        assert_eq!(root.parent_id, 1);
        assert_eq!(root.device, "8:2");
        assert_eq!(root.mount_point, Path::new("/"));
        assert_eq!(root.fs_type, "ext4");
        assert_eq!(root.source, "/dev/sda2");
        assert!(root.super_options.contains("errors=remount-ro"));
    }

    #[test]
    fn skips_malformed_lines() {
        assert!(parse("garbage\n1 2 3\n").is_empty());
        assert!(parse("").is_empty());
    }

    #[test]
    fn unescapes_octal_sequences() {
        assert_eq!(unescape(r"/media/my\040disk"), "/media/my disk");
        assert_eq!(unescape(r"a\134b"), r"a\b");
        assert_eq!(unescape("plain"), "plain");
    }

    #[test]
    fn unescape_decodes_bytes_then_utf8() {
        // The kernel escapes bytes; two escaped bytes may form one UTF-8 char.
        assert_eq!(unescape(r"\303\261"), "ñ");
    }

    #[test]
    fn unescape_keeps_invalid_and_trailing_sequences() {
        // Not three octal digits: the backslash is preserved verbatim.
        assert_eq!(unescape(r"a\09b"), r"a\09b");
        // A trailing backslash must not panic.
        assert_eq!(unescape("trailing\\"), "trailing\\");
        // Escaped space in the source device field.
        let mounts = parse("1 1 8:1 / /mnt/x rw - ext4 /dev/disk\\040one rw\n");
        assert_eq!(mounts[0].source, "/dev/disk one");
    }

    #[test]
    fn classifies_mounts() {
        let mounts = fixture();
        let by_point = |point: &str| {
            mounts
                .iter()
                .find(|m| m.mount_point == Path::new(point))
                .unwrap()
        };
        assert_eq!(classify(by_point("/")), MountClass::BlockDevice);
        assert_eq!(classify(by_point("/boot")), MountClass::BlockDevice);
        assert_eq!(classify(by_point("/proc")), MountClass::Pseudo);
        assert_eq!(classify(by_point("/sys")), MountClass::Pseudo);
        assert_eq!(classify(by_point("/dev")), MountClass::Pseudo);
        assert_eq!(classify(by_point("/run")), MountClass::Pseudo);
        assert_eq!(classify(by_point("/dev/shm")), MountClass::Pseudo);
        assert_eq!(
            classify(by_point("/run/media/me/USB")),
            MountClass::TmpfsUser
        );
        assert_eq!(
            classify(by_point("/run/media/me/KINGSTON")),
            MountClass::BlockDevice
        );
        assert_eq!(classify(by_point("/snap/core/123")), MountClass::Pseudo);
        assert_eq!(
            classify(by_point("/var/lib/docker/overlay2/x")),
            MountClass::Pseudo
        );
        assert_eq!(classify(by_point("/mnt/nas")), MountClass::NetworkShare);
        assert_eq!(classify(by_point("/mnt/win")), MountClass::NetworkShare);
        assert_eq!(classify(by_point("/mnt/mytmp")), MountClass::TmpfsUser);
        assert_eq!(classify(by_point("/sys/fs/cgroup")), MountClass::Pseudo);
    }

    #[test]
    fn user_facing_filter_hides_pseudo_and_network_mounts() {
        let mounts = fixture();
        let points: Vec<&Path> = user_facing_mounts(&mounts)
            .iter()
            .map(|m| m.mount_point.as_path())
            .collect();
        assert_eq!(
            points,
            vec![
                Path::new("/"),
                Path::new("/boot"),
                Path::new("/mnt/mytmp"),
                Path::new("/run/media/me/KINGSTON"),
                Path::new("/run/media/me/USB"),
            ]
        );
    }

    #[test]
    fn last_mount_wins_for_the_same_mount_point() {
        let mounts = parse(
            "1 1 8:1 / /mnt/x rw - ext4 /dev/sda1 rw\n2 1 8:2 / /mnt/x rw - ext4 /dev/sda2 rw\n",
        );
        let filtered = user_facing_mounts(&mounts);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].source, "/dev/sda2");
    }

    #[test]
    fn hidden_topmost_mount_hides_the_underlying_local_mount() {
        let mounts = parse(
            "1 1 8:1 / /mnt/x rw - ext4 /dev/sda1 rw\n2 1 0:2 / /mnt/x rw - cifs //server/share rw\n",
        );
        assert!(user_facing_mounts(&mounts).is_empty());
    }

    #[test]
    fn bind_mounts_of_a_listed_filesystem_are_hidden() {
        let mounts = parse(
            "\
22 1 8:2 / / rw - ext4 /dev/sda2 rw
40 22 8:33 / /home/me/apps rw - ext4 /dev/sdc1 rw
41 22 8:33 /models/loras /home/me/comfy/models/loras rw - ext4 /dev/sdc1 rw
42 22 8:33 /proxy/data /var/lib/docker/volumes/proxy/_data rw - ext4 /dev/sdc1 rw
",
        );

        let points: Vec<&Path> = user_facing_mounts(&mounts)
            .iter()
            .map(|m| m.mount_point.as_path())
            .collect();

        assert_eq!(points, vec![Path::new("/"), Path::new("/home/me/apps")]);
    }

    #[test]
    fn subdirectory_mounts_stay_when_the_filesystem_root_is_not_listed() {
        // btrfs subvolumes share one device and none of them is mounted from `/`.
        let mounts = parse(
            "\
22 1 0:30 /@ / rw - btrfs /dev/sda2 rw,subvol=/@
23 22 0:30 /@home /home rw - btrfs /dev/sda2 rw,subvol=/@home
",
        );

        let points: Vec<&Path> = user_facing_mounts(&mounts)
            .iter()
            .map(|m| m.mount_point.as_path())
            .collect();

        assert_eq!(points, vec![Path::new("/"), Path::new("/home")]);
    }

    #[test]
    fn btrfs_subvolumes_stay_when_the_top_level_is_also_mounted() {
        let mounts = parse(
            "\
22 1 0:30 /@ / rw - btrfs /dev/sda2 rw,subvolid=256,subvol=/@
23 22 0:30 /@home /home rw - btrfs /dev/sda2 rw,subvolid=257,subvol=/@home
24 22 0:30 / /mnt/btrfs-top rw - btrfs /dev/sda2 rw,subvolid=5,subvol=/
",
        );

        let points: Vec<&Path> = user_facing_mounts(&mounts)
            .iter()
            .map(|m| m.mount_point.as_path())
            .collect();

        assert_eq!(
            points,
            vec![
                Path::new("/"),
                Path::new("/home"),
                Path::new("/mnt/btrfs-top")
            ]
        );
    }

    #[test]
    fn system_root_stays_when_it_is_a_subdirectory_of_a_listed_filesystem() {
        // ostree deployments run from a subdirectory of the disk mounted at /sysroot.
        let mounts = parse(
            "\
22 1 8:3 /ostree/deploy/os/deploy/abc.0 / rw - xfs /dev/sda3 rw
23 22 8:3 / /sysroot rw - xfs /dev/sda3 rw
",
        );

        let points: Vec<&Path> = user_facing_mounts(&mounts)
            .iter()
            .map(|m| m.mount_point.as_path())
            .collect();

        assert_eq!(points, vec![Path::new("/"), Path::new("/sysroot")]);
    }

    #[test]
    fn bind_mounts_inside_a_listed_subvolume_are_hidden() {
        let mounts = parse(
            "\
22 1 0:30 /@ / rw - btrfs /dev/sda2 rw,subvolid=256,subvol=/@
23 22 0:30 /@home /home rw - btrfs /dev/sda2 rw,subvolid=257,subvol=/@home
24 22 0:30 /@home/me/volume /srv/volume rw - btrfs /dev/sda2 rw,subvolid=257,subvol=/@home
",
        );

        let points: Vec<&Path> = user_facing_mounts(&mounts)
            .iter()
            .map(|m| m.mount_point.as_path())
            .collect();

        assert_eq!(points, vec![Path::new("/"), Path::new("/home")]);
    }

    #[test]
    fn escaped_mount_points_round_trip() {
        let mounts = parse("1 1 8:1 / /run/media/me/My\\040Disk rw - exfat /dev/sdc1 rw\n");
        assert_eq!(mounts[0].mount_point, Path::new("/run/media/me/My Disk"));
        assert!(is_user_facing(&mounts[0]));
    }

    #[test]
    fn saved_network_and_automount_paths_are_classified_without_opening_them() {
        let mounts = "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n2 1 0:7 / /mnt/auto rw - autofs systemd rw\n3 1 0:8 / /mnt/nas rw - nfs host:/x rw\n4 1 0:9 / /mnt/unknown rw - fuse.some-client unknown rw";
        assert!(!is_network_or_automount(Path::new("/home/user"), mounts));
        assert!(is_network_or_automount(
            Path::new("/mnt/auto/inactive"),
            mounts
        ));
        assert!(is_network_or_automount(
            Path::new("/mnt/nas/folder"),
            mounts
        ));
        assert!(is_network_or_automount(
            Path::new("/mnt/unknown/path"),
            mounts
        ));
    }

    #[test]
    fn network_mounts_exclude_local_fuse_filesystems() {
        let mounts = "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n2 1 0:7 / /home/u/Vault rw - fuse.gocryptfs /home/u/.vault rw\n3 1 0:8 / /mnt/pool rw - fuse.mergerfs a:b rw\n4 1 0:9 / /mnt/nas rw - nfs host:/x rw\n5 1 0:10 / /mnt/ssh rw - fuse.sshfs host:/ rw\n6 1 0:11 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw";
        for local in ["/home/u/docs", "/home/u/Vault/docs", "/mnt/pool/docs"] {
            assert!(!is_network_mount(Path::new(local), mounts), "{local}");
        }
        for network in [
            "/mnt/nas/docs",
            "/mnt/ssh/docs",
            "/run/user/1000/gvfs/dav:host=cloud.example.com,ssl=true/docs",
        ] {
            assert!(is_network_mount(Path::new(network), mounts), "{network}");
        }
    }

    #[test]
    fn local_mount_skips_nested_remote_and_unknown_filesystems() {
        let mounts =
            "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n2 1 0:7 / /mnt/share rw - nfs host:/share rw";
        assert!(is_local_mount(Path::new("/home/user/Pictures"), mounts));
        assert!(is_local_mount(Path::new("/mnt/shared"), mounts));
        assert!(!is_local_mount(Path::new("/mnt/share/docs"), mounts));
        assert!(!is_local_mount(Path::new("/home"), ""));
    }
}
