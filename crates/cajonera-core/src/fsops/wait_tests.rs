//! A disk that is unplugged at every step of a copy or a move.
//!
//! The disk is a folder that is moved aside ([`simulated`]), so everything that happens
//! meanwhile finds real missing paths.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use crate::events::{
    ConflictDecision, ConflictPolicy, Destination, FsError, FsOpRequest, OpKind, OpOptions,
    OpOutcome, OpProgress, OpStatus, StepAction,
};
use crate::ids::{CancelToken, OpId};
use crate::mounts::{Place, Presence, simulated};

use super::admin::build_normal_retry;
use super::{Devices, Journal, OpContext, ScriptedResolver, Touch, WaitEnd, run};

/// What a disk that is not there answers for sure, and what it answers most of the time.
#[derive(Clone, Copy, Debug)]
enum Answer {
    Gone,
    Missing,
}

impl Answer {
    fn error(self) -> io::Error {
        match self {
            // ERROR_DEVICE_NOT_CONNECTED, ENXIO.
            Self::Gone => io::Error::from_raw_os_error(if cfg!(windows) { 1167 } else { 6 }),
            Self::Missing => io::ErrorKind::NotFound.into(),
        }
    }
}

struct Disk {
    root: PathBuf,
    aside: PathBuf,
    plugged: bool,
}

impl Disk {
    fn unplug(&mut self) {
        self.plugged = false;
        // Windows keeps a folder in place while a file inside is open; the wait tries again.
        let _ = fs::rename(&self.root, &self.aside);
    }

    fn plug(&mut self) {
        if self.aside.exists() {
            if self.root.exists() {
                fs::remove_dir_all(&self.root).unwrap();
            }
            fs::rename(&self.aside, &self.root).unwrap();
        }
        self.plugged = true;
    }
}

/// A system folder and an external disk, with the same demonstration files in one of them.
struct Bench {
    _temp: tempfile::TempDir,
    home: PathBuf,
    usb: PathBuf,
    disk: Rc<RefCell<Disk>>,
}

/// While the disk is away, decides how the wait ends.
type OnWait<'a> = Box<dyn FnMut(&mut Disk, Presence) -> WaitEnd + 'a>;

struct TestDevices<'a> {
    disk: Rc<RefCell<Disk>>,
    waits: usize,
    on_wait: OnWait<'a>,
}

impl Devices for TestDevices<'_> {
    fn presence(&mut self, place: &Place) -> Presence {
        let disk = self.disk.borrow();
        if place.root != disk.root || disk.plugged {
            place.presence()
        } else {
            Presence::Away
        }
    }

    fn wait(&mut self, place: &Place, presence: Presence, _cancel: &CancelToken) -> WaitEnd {
        self.waits += 1;
        assert!(self.waits < 50, "waits for ever");
        assert_eq!(place.label, "USB");
        let mut disk = self.disk.borrow_mut();
        if !disk.plugged && disk.root.exists() && !disk.aside.exists() {
            fs::rename(&disk.root, &disk.aside).unwrap();
        }
        (self.on_wait)(&mut disk, presence)
    }
}

struct Ran {
    outcome: OpOutcome,
    waits: usize,
    fired: bool,
}

type Tree = BTreeMap<PathBuf, String>;

fn sample() -> Tree {
    [
        ("Trip/plan.txt", "plan".to_owned()),
        ("Trip/photos/a.jpg", "a".repeat(150_000)),
        ("Trip/photos/b.jpg", "b".repeat(70_000)),
        ("Trip/photos/raw/c.raw", "c".to_owned()),
        ("Trip/zz.txt", "last".to_owned()),
    ]
    .into_iter()
    .map(|(path, text)| (path.split('/').collect(), text))
    .collect()
}

fn write_tree(root: &Path, tree: &Tree) {
    for (path, text) in tree {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        let day = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(day)
            .unwrap();
    }
}

fn read_tree(root: &Path) -> Tree {
    fn walk(root: &Path, dir: &Path, tree: &mut Tree) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_name() == ".simulated-disk" {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, tree);
            } else {
                let text = fs::read_to_string(&path).unwrap_or_default();
                tree.insert(path.strip_prefix(root).unwrap().to_path_buf(), text);
            }
        }
    }
    let mut tree = Tree::new();
    walk(root, root, &mut tree);
    tree
}

/// The part of a tree at its final names.
fn finished(tree: &Tree) -> Tree {
    let temporary = |path: &Path| {
        path.components()
            .any(|part| part.as_os_str().to_string_lossy().starts_with(".cajonera-"))
    };
    tree.iter()
        .filter(|(path, _)| !temporary(path))
        .map(|(path, text)| (path.clone(), text.clone()))
        .collect()
}

impl Bench {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(temp.path()).unwrap();
        let (home, usb) = (base.join("home"), base.join("usb"));
        fs::create_dir_all(&home).unwrap();
        simulated::format(&usb, "USB");
        let disk = Rc::new(RefCell::new(Disk {
            root: usb.clone(),
            aside: base.join("unplugged"),
            plugged: true,
        }));
        Self {
            _temp: temp,
            home,
            usb,
            disk,
        }
    }

    /// Run with the disk unplugged the `nth` time that `at` happens.
    fn run<'a>(
        &self,
        request: FsOpRequest,
        cut: Option<(Touch, usize, Answer)>,
        on_wait: impl FnMut(&mut Disk, Presence) -> WaitEnd + 'a,
    ) -> Ran {
        self.run_with(request, cut, on_wait, &mut ScriptedResolver::new([]), None)
    }

    fn run_with<'a>(
        &self,
        request: FsOpRequest,
        cut: Option<(Touch, usize, Answer)>,
        on_wait: impl FnMut(&mut Disk, Presence) -> WaitEnd + 'a,
        resolver: &mut ScriptedResolver,
        journal: Option<&mut Journal>,
    ) -> Ran {
        let disk = Rc::clone(&self.disk);
        let mut seen = 0;
        let mut fired = false;
        let mut fault = |at: Touch, _path: &Path| {
            let mut disk = disk.borrow_mut();
            if let Some((when, nth, answer)) = cut {
                if !disk.plugged {
                    return Err(answer.error());
                }
                if at == when && !fired {
                    seen += 1;
                    if seen == nth {
                        fired = true;
                        disk.unplug();
                        return Err(answer.error());
                    }
                }
            }
            Ok(())
        };
        let mut devices = TestDevices {
            disk: Rc::clone(&self.disk),
            waits: 0,
            on_wait: Box::new(on_wait),
        };
        let mut sink = |_: OpProgress| {};
        let mut ctx = OpContext::new(OpId(7), CancelToken::default(), resolver, &mut sink)
            .with_devices(&mut devices);
        ctx.journal = journal;
        ctx.force_cross_device = true;
        ctx.fault = Some(&mut fault);
        let outcome = run(request, &mut ctx);
        drop(ctx);
        Ran {
            outcome,
            waits: devices.waits,
            fired,
        }
    }
}

fn request(kind: OpKind, sources: &[PathBuf], into: &Path, verify: bool) -> FsOpRequest {
    FsOpRequest {
        sources: sources.to_vec(),
        destination: Destination::IntoDir(into.to_path_buf()),
        kind,
        options: OpOptions {
            conflict: ConflictPolicy::Ask,
            verify_after_copy: verify,
            ..OpOptions::default()
        },
    }
}

const TOUCHES: [Touch; 8] = [
    Touch::Look,
    Touch::CreateDir,
    Touch::Open,
    Touch::Block,
    Touch::Publish,
    Touch::Install,
    Touch::RemoveSource,
    Touch::Discard,
];

/// Unplug at every occurrence of every step. While the disk is away nothing incomplete may
/// have its final name and no file may be missing on both sides; once it is back the result
/// is the same as without the cut.
fn cut_everywhere(kind: OpKind, to_disk: bool, verify: bool, answer: Answer) -> usize {
    let mut cuts = 0;
    for at in TOUCHES {
        for nth in 1.. {
            let bench = Bench::new();
            let (from, into) = match to_disk {
                true => (bench.home.clone(), bench.usb.join("Backup")),
                false => (bench.usb.clone(), bench.home.join("Backup")),
            };
            write_tree(&from, &sample());
            fs::write(from.join("note.txt"), "note").unwrap();
            fs::create_dir_all(&into).unwrap();
            let mut all = sample();
            all.insert("note.txt".into(), "note".into());
            let sources = [from.join("Trip"), from.join("note.txt")];
            let case = format!("{kind:?} to_disk={to_disk} verify={verify} {at:?} #{nth}");

            let aside = bench.disk.borrow().aside.clone();
            let there = |path: &Path| match path.strip_prefix(&bench.usb) {
                Ok(rest) => aside.join(rest),
                Err(_) => path.to_path_buf(),
            };
            let (from_now, into_now) = (there(&from), there(&into));
            let ran = bench.run(
                request(kind, &sources, &into, verify),
                Some((at, nth, answer)),
                |disk, _| {
                    let copied = finished(&read_tree(&into_now));
                    let mut left = read_tree(&from_now);
                    left.retain(|path, _| !path.starts_with("Backup"));
                    for (path, text) in &copied {
                        assert_eq!(all.get(path), Some(text), "incomplete {path:?}: {case}");
                    }
                    for (path, text) in &all {
                        assert!(
                            left.get(path) == Some(text) || copied.get(path) == Some(text),
                            "lost {path:?}: {case}"
                        );
                    }
                    disk.plug();
                    WaitEnd::Back
                },
            );
            if !ran.fired {
                break;
            }
            cuts += 1;
            assert_eq!(ran.outcome.status, OpStatus::Completed, "{case}");
            assert!(
                ran.outcome.errors.is_empty(),
                "{case}: {:?}",
                ran.outcome.errors
            );
            // A cut while tidying up at the end leaves nothing to wait for.
            assert!(
                ran.waits == 1 || at == Touch::Discard,
                "{case}: {} waits",
                ran.waits
            );
            bench.disk.borrow_mut().plug();
            if at != Touch::Discard {
                assert_eq!(read_tree(&into), all, "{case}");
            } else {
                assert_eq!(finished(&read_tree(&into)), all, "{case}");
            }
            let mut left = read_tree(&from);
            left.retain(|path, _| !path.starts_with("Backup"));
            match kind {
                OpKind::Move => assert!(left.is_empty(), "{case}: {left:?}"),
                _ => assert_eq!(left, all, "{case}"),
            }
            assert_eq!(ran.outcome.files_done, 9, "{case}");
            if kind == OpKind::Copy {
                let bytes: usize = all.values().map(String::len).sum();
                assert_eq!(ran.outcome.bytes_done, bytes as u64, "{case}");
            }
        }
    }
    cuts
}

#[test]
fn a_copy_to_a_disk_survives_a_cut_at_every_step() {
    assert!(cut_everywhere(OpKind::Copy, true, true, Answer::Gone) > 20);
}

#[test]
fn a_copy_to_a_disk_that_only_answers_missing_paths() {
    assert!(cut_everywhere(OpKind::Copy, true, true, Answer::Missing) > 20);
}

#[test]
fn a_copy_from_a_disk_survives_a_cut_at_every_step() {
    assert!(cut_everywhere(OpKind::Copy, false, true, Answer::Gone) > 20);
}

#[test]
fn a_parallel_copy_survives_a_cut_around_it() {
    assert!(cut_everywhere(OpKind::Copy, true, false, Answer::Gone) > 3);
    assert!(cut_everywhere(OpKind::Copy, false, false, Answer::Missing) > 3);
}

#[test]
fn a_move_to_a_disk_survives_a_cut_at_every_step() {
    assert!(cut_everywhere(OpKind::Move, true, true, Answer::Gone) > 20);
    assert!(cut_everywhere(OpKind::Move, true, false, Answer::Missing) > 5);
}

#[test]
fn a_move_from_a_disk_survives_a_cut_at_every_step() {
    assert!(cut_everywhere(OpKind::Move, false, true, Answer::Gone) > 20);
    assert!(cut_everywhere(OpKind::Move, false, false, Answer::Missing) > 5);
}

/// Finishing early at every step, and then the retry that the summary offers.
fn skip_everywhere(kind: OpKind, to_disk: bool) {
    for at in TOUCHES {
        for nth in 1.. {
            let bench = Bench::new();
            let (from, into) = match to_disk {
                true => (bench.home.clone(), bench.usb.join("Backup")),
                false => (bench.usb.clone(), bench.home.join("Backup")),
            };
            write_tree(&from, &sample());
            fs::write(from.join("note.txt"), "note").unwrap();
            fs::create_dir_all(&into).unwrap();
            let mut all = sample();
            all.insert("note.txt".into(), "note".into());
            let sources = [from.join("Trip"), from.join("note.txt")];
            let original = request(kind, &sources, &into, true);
            let case = format!("{kind:?} to_disk={to_disk} {at:?} #{nth}");
            let ran = bench.run(original.clone(), Some((at, nth, Answer::Gone)), |_, _| {
                WaitEnd::Skip
            });
            if !ran.fired {
                break;
            }
            bench.disk.borrow_mut().plug();
            assert_eq!(ran.outcome.status, OpStatus::Completed, "{case}");
            for (path, text) in finished(&read_tree(&into)) {
                assert_eq!(all.get(&path), Some(&text), "incomplete {path:?}: {case}");
            }
            if ran.waits == 0 {
                continue;
            }
            assert!(!ran.outcome.errors.is_empty(), "{case}");
            for error in &ran.outcome.errors {
                assert!(
                    matches!(&error.error, FsError::Disconnected { device, .. } if device == "USB"),
                    "{case}: {:?}",
                    error.error
                );
            }
            let retries = build_normal_retry(&original, &ran.outcome);
            assert!(!retries.is_empty(), "{case}");
            for retry in retries {
                // Repeating only what is pending never finds a conflict.
                let again = bench.run(retry, None, |_, _| unreachable!());
                assert_eq!(again.outcome.status, OpStatus::Completed, "{case}");
                assert!(
                    again.outcome.errors.is_empty(),
                    "{case}: {:?}",
                    again.outcome.errors
                );
            }
            assert_eq!(finished(&read_tree(&into)), all, "{case}");
            let mut left = read_tree(&from);
            left.retain(|path, _| !path.starts_with("Backup"));
            match kind {
                OpKind::Move => assert!(finished(&left).is_empty(), "{case}: {left:?}"),
                _ => assert_eq!(left, all, "{case}"),
            }
        }
    }
}

#[test]
fn what_is_pending_after_finishing_early_can_be_retried() {
    skip_everywhere(OpKind::Copy, true);
    skip_everywhere(OpKind::Copy, false);
}

#[test]
fn a_move_finished_early_can_be_retried() {
    skip_everywhere(OpKind::Move, true);
    skip_everywhere(OpKind::Move, false);
}

#[test]
fn cancelling_a_wait_keeps_both_sides_whole() {
    for at in [
        Touch::Block,
        Touch::Publish,
        Touch::Install,
        Touch::RemoveSource,
    ] {
        let bench = Bench::new();
        write_tree(&bench.home, &sample());
        let into = bench.usb.join("Backup");
        fs::create_dir(&into).unwrap();
        let ran = bench.run(
            request(OpKind::Move, &[bench.home.join("Trip")], &into, true),
            Some((at, 1, Answer::Gone)),
            |_, _| WaitEnd::Cancel,
        );
        assert_eq!(ran.outcome.status, OpStatus::Cancelled, "{at:?}");
        assert!(ran.outcome.errors.is_empty(), "{at:?}");
        assert_eq!(read_tree(&bench.home), sample(), "{at:?}");
        bench.disk.borrow_mut().plug();
        let copied = finished(&read_tree(&into));
        assert!(copied.is_empty() || copied == sample(), "{at:?}");
    }
}

#[test]
fn another_disk_in_its_place_is_not_written_to() {
    let bench = Bench::new();
    write_tree(&bench.home, &sample());
    let into = bench.usb.join("Backup");
    fs::create_dir(&into).unwrap();
    let mut seen = Vec::new();
    let ran = bench.run(
        request(OpKind::Copy, &[bench.home.join("Trip")], &into, true),
        Some((Touch::Block, 1, Answer::Missing)),
        |disk, presence| {
            seen.push(presence);
            match seen.len() {
                1 => {
                    // Another disk with the same folder takes the same place.
                    simulated::format(&disk.root, "OTHER");
                    fs::create_dir(disk.root.join("Backup")).unwrap();
                    disk.plugged = true;
                    // The place says it is not the same one, so the job waits again.
                    WaitEnd::Back
                }
                _ => {
                    assert_eq!(read_tree(&disk.root), Tree::new());
                    disk.plug();
                    WaitEnd::Back
                }
            }
        },
    );
    assert_eq!(seen, [Presence::Away, Presence::Another]);
    assert!(ran.outcome.errors.is_empty(), "{:?}", ran.outcome.errors);
    assert_eq!(read_tree(&into), sample());
}

#[test]
fn a_source_that_changed_meanwhile_is_copied_as_it_is_now() {
    let bench = Bench::new();
    let source = bench.home.join("report.txt");
    fs::write(&source, "x".repeat(200_000)).unwrap();
    let ran = bench.run(
        request(
            OpKind::Copy,
            std::slice::from_ref(&source),
            &bench.usb,
            true,
        ),
        Some((Touch::Block, 2, Answer::Gone)),
        |disk, _| {
            fs::write(&source, "new contents").unwrap();
            disk.plug();
            WaitEnd::Back
        },
    );
    assert!(ran.outcome.errors.is_empty());
    let copied = fs::read_to_string(bench.usb.join("report.txt")).unwrap();
    assert_eq!(copied, "new contents");
}

#[test]
fn a_moved_source_that_changed_after_its_copy_is_not_removed() {
    let bench = Bench::new();
    let source = bench.home.join("report.txt");
    fs::write(&source, "old").unwrap();
    let ran = bench.run(
        request(
            OpKind::Move,
            std::slice::from_ref(&source),
            &bench.usb,
            false,
        ),
        Some((Touch::RemoveSource, 1, Answer::Gone)),
        |disk, _| {
            fs::write(&source, "edited while it waited").unwrap();
            disk.plug();
            WaitEnd::Back
        },
    );
    assert_eq!(ran.outcome.errors.len(), 1);
    let step = ran.outcome.errors[0].step.as_ref().unwrap();
    assert_eq!(step.action, StepAction::RemoveSource);
    assert_eq!(
        fs::read_to_string(&source).unwrap(),
        "edited while it waited"
    );
    assert_eq!(
        fs::read_to_string(bench.usb.join("report.txt")).unwrap(),
        "old"
    );
}

#[test]
fn a_target_that_appeared_meanwhile_needs_a_decision() {
    for kind in [OpKind::Copy, OpKind::Move] {
        for (decision, first, second) in [
            (ConflictDecision::Skip, "someone else", None),
            (ConflictDecision::KeepBoth, "someone else", Some("mine")),
            (ConflictDecision::Overwrite, "mine", None),
        ] {
            let bench = Bench::new();
            let source = bench.home.join("report.txt");
            fs::write(&source, "mine").unwrap();
            let mut resolver = ScriptedResolver::new([decision]);
            let ran = bench.run_with(
                request(kind, std::slice::from_ref(&source), &bench.usb, true),
                Some((Touch::Publish, 1, Answer::Gone)),
                |disk, _| {
                    disk.plug();
                    fs::write(disk.root.join("report.txt"), "someone else").unwrap();
                    WaitEnd::Back
                },
                &mut resolver,
                None,
            );
            let case = format!("{kind:?} {decision:?}: {:?}", ran.outcome.errors);
            assert_eq!(resolver.asked.len(), 1, "{case}");
            let now = finished(&read_tree(&bench.usb));
            assert_eq!(now[Path::new("report.txt")], first, "{case}");
            let other = now
                .iter()
                .find(|(path, _)| *path != Path::new("report.txt"));
            assert_eq!(other.map(|(_, text)| text.as_str()), second, "{case}");
            let kept = kind == OpKind::Copy || decision == ConflictDecision::Skip;
            assert_eq!(source.exists(), kept, "{case}");
        }
    }
}

#[test]
fn a_target_that_changed_meanwhile_is_not_replaced_without_asking() {
    let bench = Bench::new();
    let source = bench.home.join("report.txt");
    fs::write(&source, "mine").unwrap();
    fs::write(bench.usb.join("report.txt"), "old").unwrap();
    let mut request = request(
        OpKind::Copy,
        std::slice::from_ref(&source),
        &bench.usb,
        true,
    );
    request.options.conflict = ConflictPolicy::Ask;
    // Replace what was there, then leave alone what is there now.
    let mut resolver = ScriptedResolver::new([ConflictDecision::Overwrite, ConflictDecision::Skip]);
    bench.run_with(
        request,
        Some((Touch::Publish, 1, Answer::Gone)),
        |disk, _| {
            disk.plug();
            fs::write(disk.root.join("report.txt"), "edited elsewhere").unwrap();
            WaitEnd::Back
        },
        &mut resolver,
        None,
    );
    assert_eq!(resolver.asked.len(), 2);
    assert_eq!(
        fs::read_to_string(bench.usb.join("report.txt")).unwrap(),
        "edited elsewhere"
    );
}

#[test]
fn replacing_a_folder_never_loses_the_old_one() {
    for kind in [OpKind::Copy, OpKind::Move] {
        for at in TOUCHES {
            for nth in 1.. {
                let bench = Bench::new();
                write_tree(&bench.home, &sample());
                let into = bench.usb.join("Backup");
                let old: Tree = [("Trip/old.txt".into(), "old".to_owned())].into();
                write_tree(&into, &old);
                let mut request = request(kind, &[bench.home.join("Trip")], &into, true);
                request.options.conflict = ConflictPolicy::Overwrite;
                let case = format!("{kind:?} {at:?} #{nth}");
                let aside = bench.disk.borrow().aside.join("Backup");
                let ran = bench.run(request, Some((at, nth, Answer::Gone)), |disk, _| {
                    let everything = read_tree(&aside);
                    let old = everything.values().any(|text| text == "old");
                    assert!(old || finished(&everything) == sample(), "{case}");
                    disk.plug();
                    WaitEnd::Back
                });
                if !ran.fired {
                    break;
                }
                bench.disk.borrow_mut().plug();
                assert!(
                    ran.outcome.errors.is_empty(),
                    "{case}: {:?}",
                    ran.outcome.errors
                );
                assert_eq!(finished(&read_tree(&into)), sample(), "{case}");
            }
        }
    }
}

#[test]
fn temporary_files_left_on_the_disk_are_deleted_when_it_is_back() {
    let bench = Bench::new();
    write_tree(&bench.home, &sample());
    let state = tempfile::tempdir().unwrap();
    let mut journal = Journal::open(state.path(), OpId(7)).unwrap();
    let mut leftovers = 0;
    let aside = bench.disk.borrow().aside.clone();
    let ran = bench.run_with(
        request(OpKind::Copy, &[bench.home.join("Trip")], &bench.usb, true),
        Some((Touch::Block, 2, Answer::Gone)),
        |disk, _| {
            let everything = read_tree(&aside);
            leftovers = everything.len() - finished(&everything).len();
            disk.plug();
            WaitEnd::Back
        },
        &mut ScriptedResolver::new([]),
        Some(&mut journal),
    );
    assert_eq!(leftovers, 1);
    assert!(ran.outcome.errors.is_empty());
    assert_eq!(read_tree(&bench.usb), sample());
    journal.discard_if_settled().unwrap();
    let journals = fs::read_dir(state.path().join("journal")).unwrap().count();
    assert_eq!(journals, 0, "nothing is left to recover");
}

#[test]
fn a_temporary_file_that_stays_on_a_lost_disk_keeps_its_journal() {
    let bench = Bench::new();
    write_tree(&bench.home, &sample());
    let state = tempfile::tempdir().unwrap();
    let mut journal = Journal::open(state.path(), OpId(7)).unwrap();
    bench.run_with(
        request(OpKind::Copy, &[bench.home.join("Trip")], &bench.usb, true),
        Some((Touch::Block, 2, Answer::Gone)),
        |_, _| WaitEnd::Skip,
        &mut ScriptedResolver::new([]),
        Some(&mut journal),
    );
    journal.discard_if_settled().unwrap();
    let journals = fs::read_dir(state.path().join("journal")).unwrap().count();
    assert_eq!(journals, 1, "the recovery has to find it");
}

/// The disk answers, so these errors are of one file and the rest is copied.
#[test]
fn other_errors_do_not_wait() {
    let denied = if cfg!(windows) { 5 } else { 13 };
    let busy = if cfg!(windows) { 32 } else { 16 };
    let damaged = if cfg!(windows) { 1117 } else { 5 };
    for code in [denied, busy, damaged] {
        let bench = Bench::new();
        write_tree(&bench.home, &sample());
        let mut resolver = ScriptedResolver::new([]);
        let mut sink = |_: OpProgress| {};
        let mut fault = |at: Touch, path: &Path| match path.ends_with("a.jpg") {
            true if at == Touch::Open => Err(io::Error::from_raw_os_error(code)),
            _ => Ok(()),
        };
        let mut devices = TestDevices {
            disk: Rc::clone(&bench.disk),
            waits: 0,
            on_wait: Box::new(|_, _| unreachable!("it does not wait")),
        };
        let mut ctx = OpContext::new(OpId(7), CancelToken::default(), &mut resolver, &mut sink)
            .with_devices(&mut devices);
        ctx.fault = Some(&mut fault);
        let request = request(OpKind::Copy, &[bench.home.join("Trip")], &bench.usb, true);
        let outcome = run(request, &mut ctx);
        assert_eq!(outcome.status, OpStatus::Completed, "{code}");
        assert_eq!(outcome.errors.len(), 1, "{code}: {:?}", outcome.errors);
        let mut rest = sample();
        rest.remove(Path::new("Trip/photos/a.jpg"));
        assert_eq!(read_tree(&bench.usb), rest, "{code}");
    }
}

#[test]
fn a_full_disk_still_ends_the_operation() {
    let bench = Bench::new();
    write_tree(&bench.home, &sample());
    let full = if cfg!(windows) { 112 } else { 28 };
    let mut resolver = ScriptedResolver::new([]);
    let mut sink = |_: OpProgress| {};
    let mut fault = |at: Touch, _: &Path| match at {
        Touch::Block => Err(io::Error::from_raw_os_error(full)),
        _ => Ok(()),
    };
    let mut devices = TestDevices {
        disk: Rc::clone(&bench.disk),
        waits: 0,
        on_wait: Box::new(|_, _| unreachable!("it does not wait")),
    };
    let mut ctx = OpContext::new(OpId(7), CancelToken::default(), &mut resolver, &mut sink)
        .with_devices(&mut devices);
    ctx.fault = Some(&mut fault);
    let request = request(OpKind::Copy, &[bench.home.join("Trip")], &bench.usb, true);
    let outcome = run(request, &mut ctx);
    assert_eq!(outcome.status, OpStatus::Failed);
    assert!(matches!(outcome.errors[..], [ref one] if matches!(one.error, FsError::NoSpace)));
}

/// A connection that drops for a moment is tried again a few times, not for ever.
#[test]
fn a_brief_failure_is_tried_again_without_waiting() {
    for (failures, errors) in [(2, 0), (usize::MAX, 1)] {
        let bench = Bench::new();
        let source = bench.home.join("a.txt");
        fs::write(&source, "a").unwrap();
        let mut left = failures;
        let mut resolver = ScriptedResolver::new([]);
        let mut sink = |_: OpProgress| {};
        let mut fault = |at: Touch, _: &Path| {
            if at == Touch::Open && left > 0 {
                left -= 1;
                return Err(Answer::Gone.error());
            }
            Ok(())
        };
        let mut devices = TestDevices {
            disk: Rc::clone(&bench.disk),
            waits: 0,
            on_wait: Box::new(|_, _| unreachable!("the disk answers")),
        };
        let mut ctx = OpContext::new(OpId(7), CancelToken::default(), &mut resolver, &mut sink)
            .with_devices(&mut devices);
        ctx.fault = Some(&mut fault);
        let request = request(
            OpKind::Copy,
            std::slice::from_ref(&source),
            &bench.usb,
            true,
        );
        let outcome = run(request, &mut ctx);
        assert_eq!(outcome.errors.len(), errors);
        assert_eq!(bench.usb.join("a.txt").exists(), errors == 0);
    }
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn a_parallel_copy_only_repeats_what_is_missing() {
    #[cfg(target_os = "linux")]
    use super::unix_fast as fast;
    #[cfg(windows)]
    use super::win_fast as fast;
    for publish in [
        super::Publish::Direct,
        super::Publish::Rename,
        super::Publish::Durable,
    ] {
        let temp = tempfile::tempdir().unwrap();
        let (source, target) = (temp.path().join("a"), temp.path().join("b"));
        write_tree(&source, &sample());
        let cancel = CancelToken::default();
        let mut options = fast::DirCopy {
            preserve_metadata: true,
            publish,
            temp_prefix: ".cajonera-7-0-",
            resume: false,
            cancel: &cancel,
            interval: Duration::from_millis(100),
        };
        let full = fast::copy_dir_new_fast(&source, &target, &options, |_, _| {}).unwrap();
        assert!(full.errors.is_empty() && full.interrupted.is_none());
        assert_eq!(read_tree(&target), sample());

        // One file and one folder did not arrive, and one file is not the same.
        fs::remove_file(target.join("Trip/zz.txt")).unwrap();
        fs::remove_dir_all(target.join("Trip/photos/raw")).unwrap();
        fs::write(target.join("Trip/plan.txt"), "something else").unwrap();
        options.resume = true;
        let again = fast::copy_dir_new_fast(&source, &target, &options, |_, _| {}).unwrap();
        assert!(again.errors.is_empty() && again.interrupted.is_none());
        assert_eq!(
            again.differing,
            [(source.join("Trip/plan.txt"), target.join("Trip/plan.txt"))]
        );
        assert_eq!(again.files_done + 1, full.files_done);
        let mut expected = sample();
        expected.insert("Trip/plan.txt".into(), "something else".into());
        assert_eq!(read_tree(&target), expected);
    }
}
