use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Lines, Read};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use super::*;
use crate::events::FailedStep;
#[cfg(any(windows, target_os = "linux"))]
use crate::events::{
    ConflictDecision, Destination, FsOpRequest, OpOptions, OpOutcome, OpProgress, OpStatus,
};
#[cfg(any(windows, target_os = "linux"))]
use crate::fsops::{OpContext, ScriptedResolver, run};
#[cfg(any(windows, target_os = "linux"))]
use crate::ids::OpId;

const HOLD: &str = "CAJONERA_TEST_HOLD";
const ALONE: &str = "CAJONERA_TEST_HOLD_ALONE";

/// Not a test of its own: another test starts this program again to be the other process.
#[test]
fn hold_a_file_for_another_test() {
    let Some(path) = std::env::var_os(HOLD) else {
        return;
    };
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Alone: nobody else may even read. Otherwise like a program that lets others read.
        options.share_mode(u32::from(std::env::var_os(ALONE).is_none()));
    }
    let _file = options.open(path).unwrap();
    println!("\nholding");
    // Until the test that started this one closes its end.
    let _ = std::io::stdin().read(&mut [0]);
}

/// Another process with a file open, until it is dropped.
struct Other {
    child: Child,
    stdin: Option<ChildStdin>,
    /// Kept open: the process still prints when it ends.
    _stdout: Lines<BufReader<ChildStdout>>,
}

impl Other {
    fn holding(path: &Path, alone: bool) -> Self {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "--nocapture"])
            .arg("in_use::tests::hold_a_file_for_another_test")
            .env(HOLD, path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if alone {
            command.env(ALONE, "1");
        }
        let mut child = command.spawn().unwrap();
        let stdin = child.stdin.take();
        let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();
        let ready = stdout
            .by_ref()
            .map_while(Result::ok)
            .any(|line| line == "holding");
        assert!(ready, "the other process could not open the file");
        Self {
            child,
            stdin,
            _stdout: stdout,
        }
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        drop(self.stdin.take());
        let _ = self.child.wait();
    }
}

fn step(source: &Path, target: &Path, action: StepAction) -> Option<FailedStep> {
    Some(FailedStep {
        source: source.to_path_buf(),
        target: target.to_path_buf(),
        action,
    })
}

#[test]
fn only_failures_a_program_can_explain_are_looked_into() {
    let root = std::env::temp_dir();
    let (source, target) = (root.join("a"), root.join("folder").join("a"));
    let failure = |error, action| OpError {
        path: source.clone(),
        error,
        step: step(&source, &target, action),
    };
    let busy = || FsError::Busy {
        path: source.clone(),
    };
    let supported = cfg!(any(windows, target_os = "linux"));

    let found = suspect(Some(OpKind::Move), &failure(busy(), StepAction::Replace));
    assert_eq!(found.is_some(), supported);
    if let Some(found) = found {
        assert!(found.certain);
        assert_eq!(found.paths, [source.clone(), target.clone()]);
        assert_eq!(found.into, target.parent().map(Path::to_path_buf));
        // The copy is not what could not be removed.
        let left = suspect(
            Some(OpKind::Move),
            &failure(busy(), StepAction::RemoveSource),
        )
        .unwrap();
        assert_eq!(left.paths, std::slice::from_ref(&source));
        assert_eq!(left.into, None);
    }

    let denied = || FsError::PermissionDenied {
        path: source.clone(),
    };
    let moved = suspect(Some(OpKind::Move), &failure(denied(), StepAction::Create));
    assert_eq!(moved.is_some_and(|found| !found.certain), cfg!(windows));
    // Nobody has to close anything for a copy that may not read its source.
    assert!(suspect(Some(OpKind::Copy), &failure(denied(), StepAction::Create)).is_none());
    let missing = FsError::NotFound {
        path: source.clone(),
    };
    assert!(suspect(Some(OpKind::Move), &failure(missing, StepAction::Create)).is_none());
}

#[cfg(any(windows, target_os = "linux"))]
fn certain(path: &Path) -> Suspect {
    Suspect {
        paths: vec![path.to_path_buf()],
        into: None,
        certain: true,
        whole_disk: false,
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn assert_other_program(answer: &Option<InUse>, file: &Path) {
    let Some(InUse::By { path, holders }) = answer else {
        panic!("no program found: {answer:?}");
    };
    assert_eq!(path, file);
    assert_eq!(holders.len(), 1, "{holders:?}");
    // On CI runners that execute jobs inside a systemd system service, the child inherits
    // that unit and Linux reports the service rather than the executable name.
    #[cfg(target_os = "linux")]
    if let Some(service) = fs::read_to_string("/proc/self/cgroup")
        .ok()
        .and_then(|cg| linux::service_name(&cg))
    {
        assert_eq!(
            holders[0],
            Holder {
                name: service,
                kind: HolderKind::Service,
            }
        );
        return;
    }
    // The other process is this same program, whose name Linux cuts at 15 characters.
    assert!(holders[0].name.starts_with("cajonera_core"), "{holders:?}");
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn a_file_open_in_another_process_is_found_by_itself_and_inside_its_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    #[cfg(windows)]
    let root = dunce::simplified(&root).to_path_buf();
    let deep = root.join("one").join("two");
    fs::create_dir_all(&deep).unwrap();
    let file = deep.join("report.txt");
    fs::write(&file, "text").unwrap();
    fs::write(root.join("other.txt"), "text").unwrap();

    let never = CancelToken::default();
    let suspects = || {
        vec![
            certain(&file),
            certain(&root),
            certain(&root.join("other.txt")),
        ]
    };
    {
        let _other = Other::holding(&file, true);
        let started = Instant::now();
        let found = find(suspects(), &never);
        assert_other_program(&found[0], &file);
        assert_other_program(&found[1], &file);
        assert!(matches!(found[2], Some(InUse::Unknown(_))), "{found:?}");
        assert!(started.elapsed() < MAX_WAIT);
    }
    let found = find(suspects(), &never);
    assert!(
        found
            .iter()
            .all(|answer| matches!(answer, Some(InUse::Unknown(_)))),
        "nothing has it open any more: {found:?}"
    );
}

#[test]
fn a_search_ends_when_it_is_cancelled_or_out_of_time() {
    let suspects = |certain| {
        vec![Suspect {
            paths: vec![std::env::temp_dir()],
            into: None,
            certain,
            whole_disk: false,
        }]
    };
    let limit = Some(InUse::Unknown(Unknown::Limit));
    let cancelled = CancelToken::default();
    cancelled.cancel();
    assert_eq!(
        find(suspects(true), &cancelled),
        std::slice::from_ref(&limit)
    );
    // A denied access that nobody explains stays what it was.
    assert_eq!(find(suspects(false), &cancelled), [None]);
    let late = find_within(suspects(true), &CancelToken::default(), Duration::ZERO);
    assert_eq!(late, [limit]);
}

#[cfg(any(windows, target_os = "linux"))]
fn perform(request: &FsOpRequest, answers: &[ConflictDecision], across_devices: bool) -> OpOutcome {
    let mut resolver = ScriptedResolver::new(answers.iter().copied());
    let mut progress = |_: OpProgress| {};
    let mut ctx = OpContext::new(
        OpId(1),
        CancelToken::default(),
        &mut resolver,
        &mut progress,
    );
    ctx.force_cross_device = across_devices;
    run(request.clone(), &mut ctx)
}

#[cfg(any(windows, target_os = "linux"))]
fn request(kind: OpKind, sources: &[&Path], destination: Destination) -> FsOpRequest {
    FsOpRequest {
        sources: sources.iter().map(|path| path.to_path_buf()).collect(),
        destination,
        kind,
        options: OpOptions::default(),
    }
}

/// The copy is at the target; a retry must neither copy again nor ask about the copy.
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn finishing_a_move_removes_what_was_copied_and_moves_what_changed() {
    let dir = tempfile::tempdir().unwrap();
    let (source, target) = (dir.path().join("source"), dir.path().join("target"));
    for folder in [&source, &target] {
        fs::create_dir(folder).unwrap();
        fs::write(folder.join("same"), "same").unwrap();
    }
    fs::write(target.join("changed"), "before").unwrap();
    fs::write(source.join("changed"), "saved after the copy").unwrap();
    fs::write(source.join("new"), "new").unwrap();
    let modified = fs::metadata(source.join("same"))
        .unwrap()
        .modified()
        .unwrap();
    let copy = OpenOptions::new()
        .write(true)
        .open(target.join("same"))
        .unwrap();
    copy.set_modified(modified).unwrap();
    drop(copy);

    let mut finish = request(
        OpKind::Move,
        &[&source],
        Destination::Replace(target.clone()),
    );
    finish.options.finish_move = true;
    // Only the file that changed is a question.
    let outcome = perform(&finish, &[ConflictDecision::Skip], false);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(outcome.status, OpStatus::Completed);
    assert!(!source.join("same").exists() && !source.join("new").exists());
    assert_eq!(
        fs::read_to_string(target.join("changed")).unwrap(),
        "before"
    );
    assert!(source.join("changed").exists(), "what was skipped stays");

    let outcome = perform(&finish, &[ConflictDecision::Overwrite], false);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert!(!source.exists());
    assert_eq!(fs::read_to_string(target.join("new")).unwrap(), "new");
    let changed = fs::read_to_string(target.join("changed")).unwrap();
    assert_eq!(changed, "saved after the copy");
}

/// Real operations against a file that another process has open.
#[cfg(windows)]
mod windows_locks {
    use super::*;
    use crate::fsops::admin::build_normal_retry;

    fn found(request: &FsOpRequest, outcome: &OpOutcome) -> Vec<Option<InUse>> {
        let suspects = outcome
            .errors
            .iter()
            .map(|error| suspect(Some(request.kind), error).expect("a suspect"))
            .collect();
        find(suspects, &CancelToken::default())
    }

    #[test]
    fn each_operation_names_the_program_and_the_retry_finishes_it() {
        let into = |dir: &Path| Destination::IntoDir(dir.to_path_buf());
        for case in ["rename", "delete", "move", "move folder", "replace"] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let folder = root.join("folder");
            let there = root.join("there");
            fs::create_dir_all(&folder).unwrap();
            fs::create_dir_all(&there).unwrap();
            let (locked, free) = (folder.join("locked.txt"), folder.join("free.txt"));
            fs::write(&locked, "locked").unwrap();
            fs::write(&free, "free").unwrap();
            let taken = there.join("free.txt");

            let (mut request, held, gone) = match case {
                "rename" => {
                    let to = Destination::Replace(folder.join("new.txt"));
                    (request(OpKind::Rename, &[&locked], to), &locked, &locked)
                }
                "delete" => (
                    request(OpKind::Delete, &[&folder], into(Path::new(""))),
                    &locked,
                    &folder,
                ),
                "move" => (
                    request(OpKind::Move, &[&free, &locked], into(&there)),
                    &locked,
                    &locked,
                ),
                "move folder" => (
                    request(OpKind::Move, &[&folder], into(&there)),
                    &locked,
                    &folder,
                ),
                _ => {
                    fs::write(&taken, "old").unwrap();
                    (request(OpKind::Move, &[&free], into(&there)), &taken, &free)
                }
            };
            if case == "replace" {
                request.options.conflict = crate::events::ConflictPolicy::Overwrite;
            }

            let other = Other::holding(held, true);
            let outcome = perform(&request, &[], false);
            assert_eq!(outcome.errors.len(), 1, "{case}: {:?}", outcome.errors);
            assert!(gone.exists(), "{case}");
            assert_other_program(&found(&request, &outcome)[0], held);

            drop(other);
            let retries = build_normal_retry(&request, &outcome);
            assert_eq!(retries.len(), 1, "{case}");
            let again = perform(&retries[0], &[], false);
            assert!(again.errors.is_empty(), "{case}: {:?}", again.errors);
            assert!(!gone.exists(), "{case}");
        }
    }

    #[test]
    fn a_move_to_another_disk_only_has_its_source_left() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, there) = (dir.path().join("folder"), dir.path().join("there"));
        fs::create_dir(&folder).unwrap();
        fs::create_dir(&there).unwrap();
        let locked = folder.join("locked.txt");
        fs::write(&locked, "locked").unwrap();
        fs::write(folder.join("free.txt"), "free").unwrap();
        let request = request(
            OpKind::Move,
            &[&folder],
            Destination::IntoDir(there.clone()),
        );

        // It can be read, and so copied, but not removed.
        let other = Other::holding(&locked, false);
        let outcome = perform(&request, &[], true);
        let copy = there.join("folder").join("locked.txt");
        assert_eq!(fs::read_to_string(&copy).unwrap(), "locked");
        assert!(locked.exists() && !folder.join("free.txt").exists());
        let answers = found(&request, &outcome);
        assert!(!answers.is_empty());
        assert_other_program(&answers[0], &locked);

        drop(other);
        let retries = build_normal_retry(&request, &outcome);
        assert_eq!(retries.len(), 1);
        let again = perform(&retries[0], &[], true);
        assert!(again.errors.is_empty(), "{:?}", again.errors);
        assert!(!folder.exists());
        assert_eq!(fs::read_to_string(&copy).unwrap(), "locked");
        assert!(there.join("folder").join("free.txt").exists());
    }

    #[test]
    fn a_network_path_is_never_opened() {
        let share = Path::new(r"\\cajonera-no-such-server\share\file.txt");
        let started = Instant::now();
        assert_eq!(
            find(vec![certain(share)], &CancelToken::default()),
            [Some(InUse::Unknown(Unknown::Network))]
        );
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
