use std::collections::HashSet;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use parking_lot::Mutex;
use tempfile::{TempDir, tempdir};

use super::scan::{HEAD_BYTES, is_system_folder};
use super::*;
use crate::events::OpKind;

const NEVER: &(dyn Fn() -> bool + Sync) = &|| false;
const QUIET: &(dyn Fn(DuplicateProgress) + Sync) = &|_| {};

fn scan_with(root: &Path, options: &DuplicateOptions) -> (Vec<DuplicateSet>, DuplicateSummary) {
    let sets = Mutex::new(Vec::new());
    let summary = scan_duplicates(root, options, NEVER, QUIET, &|set| sets.lock().push(set));
    let mut sets = sets.into_inner();
    sets.sort_by_key(|set: &DuplicateSet| std::cmp::Reverse(set.reclaimable()));
    (sets, summary)
}

fn scan(root: &Path) -> (Vec<DuplicateSet>, DuplicateSummary) {
    scan_with(root, &DuplicateOptions::default())
}

fn write(dir: &TempDir, name: &str, content: &[u8]) -> PathBuf {
    let path = dir.path().join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, content).unwrap();
    path
}

fn set_modified(path: &Path, seconds: u64) {
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
}

fn paths(set: &DuplicateSet) -> Vec<PathBuf> {
    set.copies.iter().map(|copy| copy.path.clone()).collect()
}

fn choice(set: &DuplicateSet, chosen: &[&PathBuf]) -> DuplicateChoice {
    DuplicateChoice {
        set: set.clone(),
        chosen: chosen.iter().map(|path| (*path).clone()).collect(),
    }
}

fn check(choices: &[DuplicateChoice]) -> DuplicateCheck {
    check_duplicates(choices, NEVER, QUIET)
}

/// The only set of a folder holding `a`, `b` and `c` with the same content.
fn three_copies(dir: &TempDir) -> (DuplicateSet, [PathBuf; 3]) {
    let files = ["a", "b", "c"].map(|name| write(dir, name, b"same content"));
    let (sets, _) = scan(dir.path());
    assert_eq!(sets.len(), 1);
    (sets[0].clone(), files)
}

#[test]
fn only_identical_content_counts_and_the_largest_waste_comes_first() {
    let dir = tempdir().unwrap();
    let small = [
        write(&dir, "small.txt", b"tiny"),
        write(&dir, "deep/er/renamed.bin", b"tiny"),
    ];
    let big = [
        write(&dir, "big-1", &vec![7; 200_000]),
        write(&dir, "big-2", &vec![7; 200_000]),
        write(&dir, "sub/big-3", &vec![7; 200_000]),
    ];
    // Same name and same size as others, different content.
    write(&dir, "other/small.txt", b"tony");
    write(&dir, "unique", b"nothing like it");

    let (sets, summary) = scan(dir.path());
    assert_eq!(sets.len(), 2);
    assert_eq!(paths(&sets[0]), big);
    assert_eq!(sets[0].reclaimable(), 400_000);
    let mut small = small.to_vec();
    small.sort();
    assert_eq!(paths(&sets[1]), small);
    assert_eq!(summary.outcome, DuplicateOutcome::Completed);
    assert_eq!(summary.files, 7);
    assert!(!summary.more_sets && !summary.more_files);
    assert_eq!((summary.unreadable, summary.cloud_only), (0, 0));
}

#[test]
fn same_first_block_with_a_different_ending_is_not_a_duplicate() {
    let dir = tempdir().unwrap();
    let mut content = vec![3; HEAD_BYTES as usize + 1_000];
    let first = write(&dir, "1", &content);
    let second = write(&dir, "2", &content);
    *content.last_mut().unwrap() = 4;
    write(&dir, "3", &content);

    let (sets, _) = scan(dir.path());
    assert_eq!(sets.len(), 1);
    assert_eq!(paths(&sets[0]), [first, second]);
}

#[test]
fn files_around_the_first_block_size_are_compared_in_full() {
    for size in [HEAD_BYTES - 1, HEAD_BYTES, HEAD_BYTES + 1] {
        let dir = tempdir().unwrap();
        let mut content = vec![1; size as usize];
        write(&dir, "a", &content);
        write(&dir, "b", &content);
        *content.last_mut().unwrap() = 2;
        write(&dir, "c", &content);
        let (sets, _) = scan(dir.path());
        assert_eq!(sets.len(), 1, "size {size}");
        assert_eq!(sets[0].copies.len(), 2, "size {size}");
    }
}

#[test]
fn empty_and_hidden_entries_are_skipped() {
    let dir = tempdir().unwrap();
    write(&dir, "empty-1", b"");
    write(&dir, "empty-2", b"");
    write(&dir, "seen", b"content");
    write(&dir, ".hidden", b"content");
    write(&dir, ".git/objects/1", b"content");
    let (sets, summary) = scan(dir.path());
    assert!(sets.is_empty());
    assert_eq!(summary.files, 1);
}

#[test]
fn hard_links_count_once() {
    let dir = tempdir().unwrap();
    let original = write(&dir, "a", b"linked content");
    fs::hard_link(&original, dir.path().join("b")).unwrap();
    assert!(scan(dir.path()).0.is_empty(), "one file, two names");

    let copy = write(&dir, "c", b"linked content");
    let (sets, _) = scan(dir.path());
    assert_eq!(sets.len(), 1);
    assert_eq!(paths(&sets[0]), [original, copy.clone()]);
    assert_eq!(sets[0].copies[0].other_names, 1);
    assert_eq!(sets[0].copies[1].other_names, 0);
    assert_eq!(sets[0].reclaimable(), 14);
    // Giving up a file with other names frees nothing, so no rule proposes it.
    assert_eq!(sets[0].choose(&KeepRule::Only(copy)), Vec::<PathBuf>::new());
}

/// Returns false where the platform refuses to create links (Windows without
/// developer mode).
fn symlink(target: &Path, link: &Path, dir: bool) -> bool {
    #[cfg(unix)]
    {
        let _ = dir;
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        if dir {
            std::os::windows::fs::symlink_dir(target, link).is_ok()
        } else {
            std::os::windows::fs::symlink_file(target, link).is_ok()
        }
    }
}

#[test]
fn symlinks_are_not_followed() {
    let dir = tempdir().unwrap();
    let outside = tempdir().unwrap();
    let file = write(&dir, "file", b"content");
    write(&outside, "copy", b"content");
    if !symlink(&file, &dir.path().join("link"), false) {
        eprintln!("skipped: this account cannot create symlinks");
        return;
    }
    assert!(symlink(outside.path(), &dir.path().join("folder"), true));
    assert!(symlink(dir.path(), &dir.path().join("loop"), true));
    let (sets, summary) = scan(dir.path());
    assert!(sets.is_empty());
    assert_eq!(summary.files, 1);
}

/// Junctions need no privilege and are how Windows mounts a drive inside a folder.
#[cfg(windows)]
#[test]
fn junctions_are_not_followed() {
    let dir = tempdir().unwrap();
    let outside = tempdir().unwrap();
    write(&dir, "file", b"content");
    write(&outside, "copy", b"content");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(dir.path().join("junction"))
        .arg(outside.path())
        .output()
        .unwrap();
    assert!(made.status.success());
    assert!(dir.path().join("junction").join("copy").exists());
    let (sets, summary) = scan(dir.path());
    assert!(sets.is_empty());
    assert_eq!(summary.files, 1);
}

#[test]
fn cloud_attributes_are_recognised() {
    use super::read::recalls;
    assert!(recalls(0x1000), "offline");
    assert!(recalls(0x4_0000 | 0x20), "recall on open");
    assert!(recalls(0x40_0000 | 0x400), "recall on data access");
    // Archive, reparse point and pinned: a OneDrive file that is on this computer.
    assert!(!recalls(0x20 | 0x400 | 0x8_0000));
}

/// `FILE_ATTRIBUTE_OFFLINE` can be set on an ordinary file, which makes a real stand-in for
/// a cloud placeholder.
#[cfg(windows)]
#[test]
fn cloud_files_are_neither_compared_nor_accepted_as_the_remaining_copy() {
    let dir = tempdir().unwrap();
    let (set, [a, b, c]) = three_copies(&dir);
    let set_offline = |path: &Path| {
        let done = std::process::Command::new("attrib")
            .arg("+O")
            .arg(path)
            .status()
            .unwrap();
        assert!(done.success());
        use std::os::windows::fs::MetadataExt;
        assert_ne!(fs::metadata(path).unwrap().file_attributes() & 0x1000, 0);
    };
    set_offline(&c);

    let (sets, summary) = scan(dir.path());
    assert_eq!(summary.cloud_only, 1);
    assert_eq!(paths(&sets[0]), [a.clone(), b.clone()]);

    // The search predates the change: only the cloud copy would remain.
    let result = check(&[choice(&set, &[&a, &b])]);
    assert_eq!(
        result.refused,
        [(set.id.clone(), DuplicateRefusal::Changed)]
    );
    assert!(result.trash_request().is_none());
}

#[test]
fn system_folders_are_only_skipped_at_the_drive_root() {
    let (root, name) = if cfg!(windows) {
        (Path::new(r"C:\"), "windows")
    } else {
        (Path::new("/"), "usr")
    };
    assert!(is_system_folder(&root.join(name)));
    assert!(!is_system_folder(&root.join("home").join(name)));
    assert!(!is_system_folder(&root.join("photos")));
    assert!(!is_system_folder(root));
}

#[test]
fn a_search_can_be_cancelled_while_listing_and_while_comparing() {
    let dir = tempdir().unwrap();
    for index in 0..40 {
        write(&dir, &format!("{index}"), &vec![5; 100_000]);
    }
    for allowed in [0, 10, 60, 120] {
        let asked = AtomicUsize::new(0);
        let found = AtomicUsize::new(0);
        let stop = || asked.fetch_add(1, Ordering::Relaxed) >= allowed;
        let summary = scan_duplicates(
            dir.path(),
            &DuplicateOptions::default(),
            &stop,
            QUIET,
            &|_| {
                found.fetch_add(1, Ordering::Relaxed);
            },
        );
        assert_eq!(summary.outcome, DuplicateOutcome::Cancelled, "{allowed}");
        assert_eq!(found.into_inner(), 0, "{allowed}");
    }
}

#[test]
fn progress_reports_both_phases() {
    let dir = tempdir().unwrap();
    three_copies(&dir);
    let seen = Mutex::new(Vec::new());
    scan_duplicates(
        dir.path(),
        &DuplicateOptions::default(),
        NEVER,
        &|progress| seen.lock().push(progress),
        &|_| {},
    );
    let seen = seen.into_inner();
    assert_eq!(seen[0], DuplicateProgress::Listing { files: 1 });
    assert!(
        seen.iter()
            .any(|p| matches!(p, DuplicateProgress::Comparing { total: 3, .. }))
    );
}

#[test]
fn searches_are_bounded_and_say_so() {
    let dir = tempdir().unwrap();
    for size in 1..=6 {
        for copy in ["a", "b"] {
            write(&dir, &format!("{size}-{copy}"), &vec![9; size]);
        }
    }
    let options = DuplicateOptions {
        max_sets: 2,
        ..DuplicateOptions::default()
    };
    let (sets, summary) = scan_with(dir.path(), &options);
    assert!(summary.more_sets);
    // The two that free the most are always among the ones reported.
    let sizes: Vec<u64> = sets.iter().map(|set| set.size).take(2).collect();
    assert_eq!(sizes, [6, 5]);

    let options = DuplicateOptions {
        max_files: 3,
        ..DuplicateOptions::default()
    };
    let (_, summary) = scan_with(dir.path(), &options);
    assert!(summary.more_files);
    assert_eq!(summary.files, 3);
}

#[test]
fn an_unreadable_folder_is_reported() {
    let dir = tempdir().unwrap();
    let file = write(&dir, "file", b"x");
    for root in [dir.path().join("missing"), file] {
        let (sets, summary) = scan(&root);
        assert!(sets.is_empty());
        assert_eq!(summary.outcome, DuplicateOutcome::FolderUnreadable);
    }
}

/// Keeps `path` unreadable while the guard lives: another process holding it exclusively
/// on Windows, no read permission on Unix.
#[cfg(windows)]
fn block_reads(path: &Path) -> Option<File> {
    use std::os::windows::fs::OpenOptionsExt;
    Some(File::options().read(true).share_mode(0).open(path).unwrap())
}

#[cfg(unix)]
fn block_reads(path: &Path) -> Option<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads everything.
    File::open(path).is_err().then_some(())
}

#[test]
fn unreadable_files_are_counted_and_never_approved() {
    let dir = tempdir().unwrap();
    let (set, [a, b, c]) = three_copies(&dir);
    let Some(_blocked) = block_reads(&c) else {
        return;
    };
    let (sets, summary) = scan(dir.path());
    assert_eq!(summary.unreadable, 1);
    assert_eq!(paths(&sets[0]), [a.clone(), b.clone()]);

    for chosen in [vec![&c], vec![&a, &b]] {
        let result = check(&[choice(&set, &chosen)]);
        assert_eq!(
            result.refused,
            [(set.id.clone(), DuplicateRefusal::Changed)]
        );
        assert!(result.trash_request().is_none());
    }
}

#[test]
fn approved_copies_become_one_trash_request() {
    let dir = tempdir().unwrap();
    let (set, [a, b, _]) = three_copies(&dir);
    write(&dir, "x1", b"another set");
    let x2 = write(&dir, "x2", b"another set");
    let (sets, _) = scan(dir.path());
    let other = sets.iter().find(|found| found.id != set.id).unwrap();

    let result = check(&[choice(&set, &[&a, &b]), choice(other, &[&x2])]);
    assert!(result.refused.is_empty());
    let request = result.trash_request().unwrap();
    assert_eq!(request.kind, OpKind::Trash);
    assert_eq!(request.sources, [a.clone(), b, x2]);
    assert!(a.exists(), "checking moves nothing");
}

#[test]
fn one_copy_always_remains() {
    let dir = tempdir().unwrap();
    let (set, [a, b, c]) = three_copies(&dir);
    let result = check(&[choice(&set, &[&a, &b, &c])]);
    assert_eq!(
        result.refused,
        [(set.id.clone(), DuplicateRefusal::NoCopyLeft)]
    );
    assert!(result.trash_request().is_none());

    // A path that is not a copy of the set is not covered by it.
    let stranger = write(&dir, "stranger", b"only one like this");
    let result = check(&[choice(&set, &[&a, &stranger])]);
    assert_eq!(result.refused, [(set.id, DuplicateRefusal::Changed)]);
    assert!(result.trash_request().is_none());
}

/// Split over several choices, the copies of a set still cannot vouch for each other.
#[test]
fn choices_of_the_same_set_do_not_count_on_each_other() {
    let dir = tempdir().unwrap();
    let (set, [a, b, c]) = three_copies(&dir);
    let result = check(&[choice(&set, &[&a, &b]), choice(&set, &[&c])]);
    assert_eq!(result.refused.len(), 2);
    assert!(result.trash_request().is_none());

    let result = check(&[choice(&set, &[&a]), choice(&set, &[&b])]);
    assert_eq!(result.trash_request().unwrap().sources, [a, b]);
}

#[test]
fn a_hard_link_to_a_chosen_copy_is_not_the_remaining_copy() {
    let dir = tempdir().unwrap();
    let files = ["a", "b"].map(|name| write(&dir, name, b"same content"));
    let (sets, _) = scan(dir.path());
    fs::remove_file(&files[1]).unwrap();
    fs::hard_link(&files[0], &files[1]).unwrap();
    let result = check(&[choice(&sets[0], &[&files[0]])]);
    assert_eq!(
        result.refused,
        [(sets[0].id.clone(), DuplicateRefusal::Changed)]
    );
}

#[test]
fn changes_after_the_search_leave_the_set_alone() {
    type Change = fn(&[PathBuf; 3]);
    let cases: [(&str, Change, bool); 6] = [
        (
            "chosen modified",
            |f| fs::write(&f[0], b"SAME content").unwrap(),
            false,
        ),
        ("chosen deleted", |f| fs::remove_file(&f[0]).unwrap(), false),
        (
            "chosen grew",
            |f| fs::write(&f[0], b"same content!").unwrap(),
            false,
        ),
        (
            "every remaining copy gone",
            |f| {
                fs::remove_file(&f[1]).unwrap();
                fs::write(&f[2], b"same CONTENT").unwrap();
            },
            false,
        ),
        (
            "one remaining copy left",
            |f| fs::remove_file(&f[1]).unwrap(),
            true,
        ),
        ("nothing changed", |_| {}, true),
    ];
    for (name, change, approved) in cases {
        let dir = tempdir().unwrap();
        let (set, files) = three_copies(&dir);
        let intact = [
            write(&dir, "other-1", b"unrelated"),
            write(&dir, "other-2", b"unrelated"),
        ];
        let (sets, _) = scan(dir.path());
        let other = sets.iter().find(|found| found.id != set.id).unwrap();
        change(&files);

        let result = check(&[choice(&set, &[&files[0]]), choice(other, &[&intact[0]])]);
        let mut expected = vec![intact[0].clone()];
        if approved {
            expected.insert(0, files[0].clone());
            assert!(result.refused.is_empty(), "{name}");
        } else {
            assert_eq!(
                result.refused,
                [(set.id, DuplicateRefusal::Changed)],
                "{name}"
            );
        }
        assert_eq!(result.trash_request().unwrap().sources, expected, "{name}");
    }
}

/// Same size and same date do not hide a change: the content is read again.
#[test]
fn a_change_that_restores_the_date_is_noticed() {
    let dir = tempdir().unwrap();
    let (set, [a, _, _]) = three_copies(&dir);
    let modified = fs::metadata(&a).unwrap().modified().unwrap();
    fs::write(&a, b"SAME content").unwrap();
    File::options()
        .write(true)
        .open(&a)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let result = check(&[choice(&set, &[&a])]);
    assert_eq!(result.refused, [(set.id, DuplicateRefusal::Changed)]);
}

#[test]
fn a_cancelled_check_approves_nothing() {
    let dir = tempdir().unwrap();
    let (set, [a, _, _]) = three_copies(&dir);
    for allowed in 0..4 {
        let asked = AtomicUsize::new(0);
        let stop = || asked.fetch_add(1, Ordering::Relaxed) >= allowed;
        let result = check_duplicates(&[choice(&set, &[&a])], &stop, QUIET);
        assert!(result.cancelled, "{allowed}");
        assert!(result.trash_request().is_none(), "{allowed}");
    }
}

#[test]
fn keep_rules_choose_the_other_copies() {
    let dir = tempdir().unwrap();
    let old = write(&dir, "z/old", b"content");
    let middle = write(&dir, "photos/middle", b"content");
    let new = write(&dir, "a/new", b"content");
    set_modified(&old, 1_000);
    set_modified(&middle, 2_000);
    set_modified(&new, 3_000);
    let (sets, _) = scan(dir.path());
    let choose = |rule| -> HashSet<PathBuf> { sets[0].choose(&rule).into_iter().collect() };
    let set_of = |paths: &[&PathBuf]| paths.iter().map(|p| (*p).clone()).collect::<HashSet<_>>();

    assert_eq!(choose(KeepRule::Oldest), set_of(&[&middle, &new]));
    assert_eq!(choose(KeepRule::Newest), set_of(&[&old, &middle]));
    assert_eq!(
        choose(KeepRule::Only(middle.clone())),
        set_of(&[&old, &new])
    );
    let photos = dir.path().join("photos");
    assert_eq!(choose(KeepRule::InFolder(photos)), set_of(&[&old, &new]));
    assert!(choose(KeepRule::InFolder(dir.path().join("elsewhere"))).is_empty());
    // A folder holding every copy keeps every copy.
    assert!(choose(KeepRule::InFolder(dir.path().to_path_buf())).is_empty());
}

#[test]
fn date_rules_never_choose_every_copy_nor_guess_a_missing_date() {
    let copy = |name: &str, modified| DuplicateCopy {
        path: PathBuf::from(name),
        modified,
        other_names: 0,
    };
    let same = Some(SystemTime::UNIX_EPOCH);
    let tied = DuplicateSet::new(1, [0; 32], vec![copy("b", same), copy("a", same)]);
    for rule in [KeepRule::Oldest, KeepRule::Newest] {
        assert_eq!(tied.choose(&rule), [PathBuf::from("b")]);
    }
    let undated = DuplicateSet::new(1, [0; 32], vec![copy("a", same), copy("b", None)]);
    assert!(undated.choose(&KeepRule::Oldest).is_empty());
}

/// Timing on generated files: `cargo test --release -p cajonera-core duplicate_scan_timing
/// -- --ignored --nocapture`.
#[test]
#[ignore = "measurement, not a check"]
fn duplicate_scan_timing() {
    let dir = tempdir().unwrap();
    let mut random = fastrand_like(42);
    // 20,000 small files (one in four repeated) and 60 files of 32 MiB (half repeated).
    for index in 0..20_000_u64 {
        let seed = if index % 4 == 0 {
            index / 40
        } else {
            index + 1_000_000
        };
        let mut content = vec![0; 4_096 + (seed % 64) as usize * 512];
        content[..8].copy_from_slice(&seed.to_le_bytes());
        write(&dir, &format!("small/{}/{index}", index % 200), &content);
    }
    for index in 0..60_u64 {
        let mut content = vec![0; 32 * 1024 * 1024];
        random(&mut content);
        write(&dir, &format!("large/{index}"), &content);
        if index % 2 == 0 {
            write(&dir, &format!("large/{index}-copy"), &content);
        }
    }
    for run in 1..=3 {
        let started = std::time::Instant::now();
        let (sets, summary) = scan(dir.path());
        let scanned = started.elapsed();
        let choices: Vec<DuplicateChoice> = sets
            .iter()
            .map(|set| DuplicateChoice {
                set: set.clone(),
                chosen: set.choose(&KeepRule::Oldest).into_iter().collect(),
            })
            .collect();
        let started = std::time::Instant::now();
        let approved = check(&choices).trash_request().unwrap().sources.len();
        println!(
            "run {run}: {} files, {} sets, scan {scanned:?}, check of {approved} copies {:?}",
            summary.files,
            sets.len(),
            started.elapsed()
        );
    }
}

/// Fills buffers with xorshift noise; no dependency needed for test data.
fn fastrand_like(mut state: u64) -> impl FnMut(&mut [u8]) {
    move |buffer| {
        for chunk in buffer.chunks_mut(8) {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            chunk.copy_from_slice(&state.to_le_bytes()[..chunk.len()]);
        }
    }
}
