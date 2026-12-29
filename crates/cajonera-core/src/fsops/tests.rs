//! Integration-style tests for the filesystem operations engine.
//!
//! Everything destructive runs inside `tempfile::tempdir()` roots only.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use proptest::prelude::*;

use crate::events::{
    ConflictDecision, ConflictPolicy, Destination, FsOpRequest, OpKind, OpOptions, OpOutcome,
    OpProgress, OpStatus,
};
use crate::ids::{CancelToken, OpId};

use super::{ConflictResolver, FsOpsError, Journal, OpContext, ScriptedResolver, run, validate};

struct Run {
    outcome: OpOutcome,
    #[allow(dead_code)]
    events: Vec<OpProgress>,
}

fn options(conflict: ConflictPolicy) -> OpOptions {
    OpOptions {
        conflict,
        preserve_metadata: true,
        follow_symlinks: false,
    }
}

fn request(
    kind: OpKind,
    sources: Vec<PathBuf>,
    destination: Destination,
    conflict: ConflictPolicy,
) -> FsOpRequest {
    FsOpRequest {
        sources,
        destination,
        kind,
        options: options(conflict),
    }
}

fn run_with(request: FsOpRequest, resolver: &mut dyn ConflictResolver) -> Run {
    run_configured(request, resolver, |_| {})
}

fn run_configured(
    request: FsOpRequest,
    resolver: &mut dyn ConflictResolver,
    configure: impl FnOnce(&mut OpContext<'_>),
) -> Run {
    let id = OpId(1);
    let cancel = CancelToken::default();
    let mut events = Vec::new();
    let outcome;
    {
        let mut sink = |progress: OpProgress| events.push(progress);
        let mut ctx = OpContext {
            id,
            cancel,
            resolver,
            progress: &mut sink,
            journal: None,
            bin: None,
            changes: Default::default(),
            privileged: false,
            progress_interval: Duration::ZERO,
            force_cross_device: false,
            fail_verify: false,
        };
        configure(&mut ctx);
        outcome = run(request, &mut ctx);
    }
    Run { outcome, events }
}

/// Ask policy with no scripted answer: any unexpected conflict cancels the job.
fn run_default(request: FsOpRequest) -> Run {
    let mut resolver = ScriptedResolver::new([]);
    run_with(request, &mut resolver)
}

fn write(path: &Path, contents: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap()
}

fn temp_entries(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .map(|name| name.to_string_lossy().starts_with(".cajonera-"))
                .unwrap_or(false)
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Copy
// ---------------------------------------------------------------------------------------

#[test]
fn copies_a_tree_and_keeps_the_source() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("src");
    write(&source.join("a.txt"), "alpha");
    write(&source.join("sub/b.bin"), "beta");
    let destination = root.path().join("dest");
    fs::create_dir(&destination).unwrap();

    let run = run_default(request(
        OpKind::Copy,
        vec![source.clone()],
        Destination::IntoDir(destination.clone()),
        ConflictPolicy::Ask,
    ));

    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert!(run.outcome.errors.is_empty(), "{:?}", run.outcome.errors);
    assert_eq!(read(&destination.join("src/a.txt")), "alpha");
    assert_eq!(read(&destination.join("src/sub/b.bin")), "beta");
    assert_eq!(read(&source.join("a.txt")), "alpha");
}

#[test]
fn copies_empty_files_and_unicode_names() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("café ñ");
    fs::create_dir_all(&source).unwrap();
    fs::write(source.join("vacío.txt"), b"").unwrap();
    write(&source.join("dir con espacio/项目.txt"), "x");
    let destination = root.path().join("dest");
    fs::create_dir(&destination).unwrap();

    let run = run_default(request(
        OpKind::Copy,
        vec![source],
        Destination::IntoDir(destination.clone()),
        ConflictPolicy::Ask,
    ));

    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(
        fs::read(destination.join("café ñ/vacío.txt")).unwrap(),
        Vec::<u8>::new()
    );
    assert_eq!(
        read(&destination.join("café ñ/dir con espacio/项目.txt")),
        "x"
    );
}

#[test]
fn preserves_modification_time_best_effort() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("stamped.txt");
    write(&source, "stamped");
    let old = SystemTime::now() - Duration::from_secs(3600);
    std::fs::set_times(&source, std::fs::FileTimes::new().set_modified(old)).unwrap();

    let destination = root.path().join("dest");
    fs::create_dir(&destination).unwrap();
    let run = run_default(request(
        OpKind::Copy,
        vec![source],
        Destination::IntoDir(destination.clone()),
        ConflictPolicy::Ask,
    ));

    assert_eq!(run.outcome.status, OpStatus::Completed);
    let copied = fs::metadata(destination.join("stamped.txt")).unwrap();
    let copied_time = copied.modified().unwrap();
    let difference = copied_time
        .duration_since(old)
        .or_else(|_| old.duration_since(copied_time))
        .unwrap();
    assert!(
        difference < Duration::from_secs(5),
        "mtime not preserved: {difference:?}"
    );
}

#[test]
fn copy_into_the_same_directory_auto_suffixes_without_asking() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("notes.txt");
    write(&source, "notes");
    // An empty script would cancel if the engine asked.
    let mut resolver = ScriptedResolver::new([]);
    let run = run_with(
        request(
            OpKind::Copy,
            vec![source.clone()],
            Destination::IntoDir(root.path().to_path_buf()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );
    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert!(resolver.asked.is_empty());
    assert_eq!(read(&root.path().join("notes (copy).txt")), "notes");
    assert_eq!(read(&source), "notes");
}

// ---------------------------------------------------------------------------------------
// Conflicts
// ---------------------------------------------------------------------------------------

#[test]
fn conflict_overwrite_replaces_only_after_a_decision() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("a.txt");
    let destination_dir = root.path().join("dest");
    write(&source, "new");
    write(&destination_dir.join("a.txt"), "old");

    let mut resolver = ScriptedResolver::new([ConflictDecision::Overwrite]);
    let run = run_with(
        request(
            OpKind::Copy,
            vec![source],
            Destination::IntoDir(destination_dir.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );

    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(resolver.asked.len(), 1);
    assert_eq!(read(&destination_dir.join("a.txt")), "new");
}

#[test]
fn conflict_skip_keeps_the_destination() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("a.txt");
    let destination_dir = root.path().join("dest");
    write(&source, "new");
    write(&destination_dir.join("a.txt"), "old");

    let mut resolver = ScriptedResolver::new([ConflictDecision::Skip]);
    let run = run_with(
        request(
            OpKind::Copy,
            vec![source],
            Destination::IntoDir(destination_dir.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );

    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(read(&destination_dir.join("a.txt")), "old");
}

#[test]
fn no_overwrite_without_a_decision() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("a.txt");
    let destination_dir = root.path().join("dest");
    write(&source, "new");
    write(&destination_dir.join("a.txt"), "old");

    // Empty script -> resolver answers Cancel.
    let run = run_default(request(
        OpKind::Copy,
        vec![source],
        Destination::IntoDir(destination_dir.clone()),
        ConflictPolicy::Ask,
    ));

    assert_eq!(run.outcome.status, OpStatus::Cancelled);
    assert_eq!(read(&destination_dir.join("a.txt")), "old");
}

#[test]
fn conflict_rename_and_keep_both_pick_free_names() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("report.tar.gz");
    let destination_dir = root.path().join("dest");
    write(&source, "new");
    write(&destination_dir.join("report.tar.gz"), "old");

    let mut resolver = ScriptedResolver::new([ConflictDecision::Rename]);
    let run = run_with(
        request(
            OpKind::Copy,
            vec![source.clone()],
            Destination::IntoDir(destination_dir.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );
    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(read(&destination_dir.join("report.tar (2).gz")), "new");
    assert_eq!(read(&destination_dir.join("report.tar.gz")), "old");

    let mut resolver = ScriptedResolver::new([ConflictDecision::KeepBoth]);
    let run = run_with(
        request(
            OpKind::Copy,
            vec![source],
            Destination::IntoDir(destination_dir.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );
    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(read(&destination_dir.join("report.tar (copy).gz")), "new");
}

#[test]
fn merge_directory_into_directory() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("src");
    let destination_dir = root.path().join("dest");
    write(&source.join("a.txt"), "new a");
    write(&source.join("b.txt"), "new b");
    write(&destination_dir.join("src/a.txt"), "old a");
    write(&destination_dir.join("src/only-here.txt"), "kept");

    let mut resolver =
        ScriptedResolver::new([ConflictDecision::Merge, ConflictDecision::Overwrite]);
    let run = run_with(
        request(
            OpKind::Copy,
            vec![source],
            Destination::IntoDir(destination_dir.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );

    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(read(&destination_dir.join("src/a.txt")), "new a");
    assert_eq!(read(&destination_dir.join("src/b.txt")), "new b");
    assert_eq!(read(&destination_dir.join("src/only-here.txt")), "kept");
}

#[test]
fn apply_to_all_asks_once_per_job() {
    let root = tempfile::tempdir().unwrap();
    let source_a = root.path().join("a.txt");
    let source_b = root.path().join("b.txt");
    let destination_dir = root.path().join("dest");
    write(&source_a, "new a");
    write(&source_b, "new b");
    write(&destination_dir.join("a.txt"), "old a");
    write(&destination_dir.join("b.txt"), "old b");

    let mut resolver = ScriptedResolver::new([ConflictDecision::Overwrite]).with_apply_to_all(true);
    let run = run_with(
        request(
            OpKind::Copy,
            vec![source_a, source_b],
            Destination::IntoDir(destination_dir.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );

    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(
        resolver.asked.len(),
        1,
        "apply-to-all answers the second conflict"
    );
    assert_eq!(read(&destination_dir.join("a.txt")), "new a");
    assert_eq!(read(&destination_dir.join("b.txt")), "new b");
}

#[test]
fn type_mismatch_is_never_replaced() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("thing");
    let destination_dir = root.path().join("dest");
    write(&source, "i am a file");
    write(&destination_dir.join("thing/inside.txt"), "i am a dir");

    let mut resolver = ScriptedResolver::new([ConflictDecision::Overwrite]);
    let run = run_with(
        request(
            OpKind::Copy,
            vec![source.clone()],
            Destination::IntoDir(destination_dir.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );

    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert!(destination_dir.join("thing").is_dir());
    assert_eq!(
        read(&destination_dir.join("thing/inside.txt")),
        "i am a dir"
    );
    assert_eq!(read(&source), "i am a file");
}

// ---------------------------------------------------------------------------------------
// Cancellation
// ---------------------------------------------------------------------------------------

#[test]
fn cancel_mid_copy_leaves_no_partial_final_file() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("big.bin");
    fs::write(&source, vec![7u8; 1024 * 1024]).unwrap();
    let destination_dir = root.path().join("dest");
    fs::create_dir(&destination_dir).unwrap();

    let cancel = CancelToken::default();
    let mut resolver = ScriptedResolver::new([]);
    let outcome = {
        let cancel_from_sink = cancel.clone();
        let mut sink = move |progress: OpProgress| {
            if progress.bytes_done > 0 {
                cancel_from_sink.cancel();
            }
        };
        let mut ctx = OpContext {
            id: OpId(2),
            cancel: cancel.clone(),
            resolver: &mut resolver,
            progress: &mut sink,
            journal: None,
            bin: None,
            changes: Default::default(),
            privileged: false,
            progress_interval: Duration::ZERO,
            force_cross_device: false,
            fail_verify: false,
        };
        run(
            request(
                OpKind::Copy,
                vec![source],
                Destination::IntoDir(destination_dir.clone()),
                ConflictPolicy::Ask,
            ),
            &mut ctx,
        )
    };

    assert_eq!(outcome.status, OpStatus::Cancelled);
    assert!(!destination_dir.join("big.bin").exists());
    assert!(temp_entries(&destination_dir).is_empty(), "temp leftovers");
}

// ---------------------------------------------------------------------------------------
// Move
// ---------------------------------------------------------------------------------------

#[test]
fn same_filesystem_move_renames_and_counts() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("src");
    write(&source.join("a.txt"), "alpha");
    let destination_dir = root.path().join("dest");
    fs::create_dir(&destination_dir).unwrap();

    let run = run_default(request(
        OpKind::Move,
        vec![source.clone()],
        Destination::IntoDir(destination_dir.clone()),
        ConflictPolicy::Ask,
    ));

    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert!(!source.exists());
    assert_eq!(read(&destination_dir.join("src/a.txt")), "alpha");
    assert_eq!(run.outcome.files_done, 2); // dir + file
}

#[test]
fn cross_device_move_copies_verifies_and_removes_source() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("src");
    write(&source.join("a.txt"), "alpha");
    write(&source.join("sub/b.txt"), "beta");
    let destination_dir = root.path().join("dest");
    fs::create_dir(&destination_dir).unwrap();

    let mut resolver = ScriptedResolver::new([]);
    let run = run_configured(
        request(
            OpKind::Move,
            vec![source.clone()],
            Destination::IntoDir(destination_dir.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
        |ctx| ctx.force_cross_device = true,
    );

    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert!(!source.exists());
    assert_eq!(read(&destination_dir.join("src/a.txt")), "alpha");
    assert_eq!(read(&destination_dir.join("src/sub/b.txt")), "beta");
}

#[test]
fn cross_device_move_failure_keeps_the_source() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("src");
    write(&source.join("a.txt"), "alpha");
    let destination_dir = root.path().join("dest");
    fs::create_dir(&destination_dir).unwrap();

    let mut resolver = ScriptedResolver::new([]);
    let run = run_configured(
        request(
            OpKind::Move,
            vec![source.clone()],
            Destination::IntoDir(destination_dir.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
        |ctx| {
            ctx.force_cross_device = true;
            ctx.fail_verify = true;
        },
    );

    assert!(!run.outcome.errors.is_empty());
    assert_eq!(read(&source.join("a.txt")), "alpha");
    assert!(!destination_dir.join("src").exists());
}

#[test]
fn move_into_itself_is_refused_before_io() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("src");
    fs::create_dir_all(source.join("sub")).unwrap();
    let run = run_default(request(
        OpKind::Move,
        vec![source.clone()],
        Destination::IntoDir(source.join("sub")),
        ConflictPolicy::Ask,
    ));
    assert_eq!(run.outcome.status, OpStatus::Failed);
    assert!(!source.join("sub/src").exists());
}

// ---------------------------------------------------------------------------------------
// Trash, restore, delete
// ---------------------------------------------------------------------------------------

#[cfg(target_os = "linux")]
#[test]
fn trash_then_restore_round_trips() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("trash me.txt");
    write(&file, "bye");
    let destination = Destination::IntoDir(root.path().to_path_buf());

    let trashed = run_default(request(
        OpKind::Trash,
        vec![file.clone()],
        destination.clone(),
        ConflictPolicy::Ask,
    ));
    assert_eq!(
        trashed.outcome.status,
        OpStatus::Completed,
        "{:?}",
        trashed.outcome.errors
    );
    assert!(!file.exists());

    let restored = run_default(request(
        OpKind::RestoreTrash,
        vec![file.clone()],
        destination,
        ConflictPolicy::Ask,
    ));
    assert_eq!(
        restored.outcome.status,
        OpStatus::Completed,
        "{:?}",
        restored.outcome.errors
    );
    assert_eq!(read(&file), "bye");
}

#[test]
fn delete_is_recursive_and_never_follows_symlinks() {
    let root = tempfile::tempdir().unwrap();
    let tree = root.path().join("tree");
    write(&tree.join("a.txt"), "a");
    write(&tree.join("sub/b.txt"), "b");
    let outside = root.path().join("outside.txt");
    write(&outside, "outside");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, tree.join("link")).unwrap();

    let run = run_default(request(
        OpKind::Delete,
        vec![tree.clone()],
        Destination::IntoDir(root.path().to_path_buf()),
        ConflictPolicy::Ask,
    ));

    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert!(!tree.exists());
    assert_eq!(read(&outside), "outside");
}

// ---------------------------------------------------------------------------------------
// Rename and create
// ---------------------------------------------------------------------------------------

#[test]
fn rename_conflict_overwrites_only_with_a_decision() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.txt");
    let b = root.path().join("b.txt");
    write(&a, "A");
    write(&b, "B");

    let mut resolver = ScriptedResolver::new([ConflictDecision::Overwrite]);
    let run = run_with(
        request(
            OpKind::Rename,
            vec![a.clone()],
            Destination::Replace(b.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );
    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert!(!a.exists());
    assert_eq!(read(&b), "A");

    let c = root.path().join("c.txt");
    write(&a, "A");
    write(&c, "C");
    let mut resolver = ScriptedResolver::new([ConflictDecision::Skip]);
    let run = run_with(
        request(
            OpKind::Rename,
            vec![a.clone()],
            Destination::Replace(c.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );
    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(read(&a), "A");
    assert_eq!(read(&c), "C");
}

#[test]
fn case_only_rename_works() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("case.txt");
    write(&source, "case");
    let target = root.path().join("CASE.txt");

    let run = run_default(request(
        OpKind::Rename,
        vec![source.clone()],
        Destination::Replace(target.clone()),
        ConflictPolicy::Ask,
    ));

    assert_eq!(
        run.outcome.status,
        OpStatus::Completed,
        "{:?}",
        run.outcome.errors
    );
    assert!(run.outcome.errors.is_empty(), "{:?}", run.outcome.errors);
    let names: Vec<_> = fs::read_dir(root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["CASE.txt"], "the name on disk really changed");
    assert_eq!(read(&target), "case");
}

#[test]
fn creates_files_and_dirs_and_rejects_existing() {
    let root = tempfile::tempdir().unwrap();
    let run = run_default(request(
        OpKind::CreateDir,
        vec![PathBuf::from("new folder")],
        Destination::IntoDir(root.path().to_path_buf()),
        ConflictPolicy::Ask,
    ));
    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert!(root.path().join("new folder").is_dir());

    let run = run_default(request(
        OpKind::CreateFile,
        vec![PathBuf::from("new.txt")],
        Destination::IntoDir(root.path().to_path_buf()),
        ConflictPolicy::Ask,
    ));
    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(read(&root.path().join("new.txt")), "");

    let run = run_default(request(
        OpKind::CreateDir,
        vec![PathBuf::from("new folder")],
        Destination::IntoDir(root.path().to_path_buf()),
        ConflictPolicy::Ask,
    ));
    assert_eq!(run.outcome.status, OpStatus::Failed);
}

#[test]
fn duplicate_auto_names_without_a_conflict() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("a.txt");
    write(&source, "A");
    let destination = Destination::IntoDir(root.path().to_path_buf());

    let mut resolver = ScriptedResolver::new([]);
    let first = run_with(
        request(
            OpKind::Duplicate,
            vec![source.clone()],
            destination.clone(),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );
    assert_eq!(first.outcome.status, OpStatus::Completed);
    let second = run_with(
        request(
            OpKind::Duplicate,
            vec![source.clone()],
            destination,
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );
    assert_eq!(second.outcome.status, OpStatus::Completed);
    assert!(resolver.asked.is_empty());
    assert_eq!(read(&root.path().join("a (copy).txt")), "A");
    assert_eq!(read(&root.path().join("a (copy 2).txt")), "A");
    assert_eq!(read(&source), "A");
}

#[test]
fn folders_are_duplicated_and_pasted_beside_themselves() {
    for kind in [OpKind::Duplicate, OpKind::Copy] {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("docs");
        write(&source.join("sub/a.txt"), "A");
        let run = run_default(request(
            kind,
            vec![source.clone()],
            Destination::IntoDir(root.path().to_path_buf()),
            ConflictPolicy::Ask,
        ));
        assert_eq!(
            run.outcome.status,
            OpStatus::Completed,
            "{:?}",
            run.outcome.errors
        );
        assert_eq!(
            read(&root.path().join("docs (copy)").join("sub/a.txt")),
            "A"
        );
        assert_eq!(read(&source.join("sub/a.txt")), "A");
        assert!(!source.join("docs").exists());
    }
}

// ---------------------------------------------------------------------------------------
// Validation and journal
// ---------------------------------------------------------------------------------------

#[test]
fn validation_reports_missing_source_and_bad_destination() {
    let root = tempfile::tempdir().unwrap();
    let missing = root.path().join("nope");
    let req = request(
        OpKind::Copy,
        vec![missing.clone()],
        Destination::IntoDir(root.path().to_path_buf()),
        ConflictPolicy::Ask,
    );
    match validate(&req) {
        Err(FsOpsError::SourceMissing { path, .. }) => assert_eq!(path, missing),
        other => panic!("unexpected: {other:?}"),
    }

    let file = root.path().join("file");
    write(&file, "x");
    let req = request(
        OpKind::Copy,
        vec![file.clone()],
        Destination::IntoDir(file.clone()), // a file, not a directory
        ConflictPolicy::Ask,
    );
    assert!(matches!(validate(&req), Err(FsOpsError::NotADirectory(_))));
}

#[cfg(unix)]
#[test]
fn refuses_read_only_destination() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let read_only = root.path().join("readonly");
    fs::create_dir(&read_only).unwrap();
    let source = root.path().join("a.txt");
    write(&source, "a");
    fs::set_permissions(&read_only, fs::Permissions::from_mode(0o555)).unwrap();

    let request = request(
        OpKind::Copy,
        vec![source],
        Destination::IntoDir(read_only.clone()),
        ConflictPolicy::Ask,
    );
    let result = validate(&request);

    fs::set_permissions(&read_only, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(result, Err(FsOpsError::ReadOnlyDestination(_))));
}

#[test]
fn journal_records_start_temps_and_end() {
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join("state");
    let source = root.path().join("a.txt");
    write(&source, "alpha");
    let destination = root.path().join("dest");
    fs::create_dir(&destination).unwrap();

    let mut resolver = ScriptedResolver::new([]);
    let mut journal = Journal::open(&state, OpId(9)).unwrap();
    let mut events = Vec::new();
    let outcome;
    {
        let mut sink = |progress: OpProgress| events.push(progress);
        let mut ctx = OpContext {
            id: OpId(9),
            cancel: CancelToken::default(),
            resolver: &mut resolver,
            progress: &mut sink,
            bin: None,
            changes: Default::default(),
            journal: Some(&mut journal),
            privileged: false,
            progress_interval: Duration::ZERO,
            force_cross_device: false,
            fail_verify: false,
        };
        outcome = run(
            request(
                OpKind::Copy,
                vec![source],
                Destination::IntoDir(destination),
                ConflictPolicy::Ask,
            ),
            &mut ctx,
        );
    }
    assert_eq!(outcome.status, OpStatus::Completed);
    drop(journal);

    let text = fs::read_to_string(state.join("journal/op-9.jsonl")).unwrap();
    assert!(text.contains("\"event\":\"start\""));
    assert!(text.contains("\"event\":\"temp_file\""));
    assert!(text.contains("\"event\":\"end\""));
}

// ---------------------------------------------------------------------------------------
// Extra edge cases
// ---------------------------------------------------------------------------------------

#[test]
fn creates_a_missing_destination_directory() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("a.txt");
    write(&source, "a");
    let destination = root.path().join("missing/nested");
    let run = run_default(request(
        OpKind::Copy,
        vec![source],
        Destination::IntoDir(destination.clone()),
        ConflictPolicy::Ask,
    ));
    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(read(&destination.join("a.txt")), "a");
}

#[cfg(unix)]
#[test]
fn copies_symlinks_as_links() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("src");
    fs::create_dir_all(&source).unwrap();
    let target = root.path().join("real.txt");
    write(&target, "real");
    std::os::unix::fs::symlink(&target, source.join("link")).unwrap();
    let destination = root.path().join("dest");
    fs::create_dir(&destination).unwrap();

    let run = run_default(request(
        OpKind::Copy,
        vec![source],
        Destination::IntoDir(destination.clone()),
        ConflictPolicy::Ask,
    ));

    assert_eq!(run.outcome.status, OpStatus::Completed);
    let copied = destination.join("src/link");
    assert!(
        fs::symlink_metadata(&copied)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_link(&copied).unwrap(), target);
}

#[test]
fn move_into_the_same_directory_is_a_no_op() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("a.txt");
    write(&source, "a");
    let run = run_default(request(
        OpKind::Move,
        vec![source.clone()],
        Destination::IntoDir(root.path().to_path_buf()),
        ConflictPolicy::Ask,
    ));
    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(read(&source), "a");
}

#[test]
fn explicit_overwrite_policy_needs_no_dialog() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("a.txt");
    let destination = root.path().join("dest");
    write(&source, "new");
    write(&destination.join("a.txt"), "old");
    let run = run_default(request(
        OpKind::Copy,
        vec![source],
        Destination::IntoDir(destination.clone()),
        ConflictPolicy::Overwrite,
    ));
    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(read(&destination.join("a.txt")), "new");
}

#[test]
fn refuses_to_trash_or_delete_a_filesystem_root() {
    let root = if cfg!(windows) {
        PathBuf::from("C:\\")
    } else {
        PathBuf::from("/")
    };
    let req = request(
        OpKind::Delete,
        vec![root],
        Destination::IntoDir(PathBuf::from(".")),
        ConflictPolicy::Ask,
    );
    assert!(matches!(validate(&req), Err(FsOpsError::InvalidRequest(_))));
}
// ---------------------------------------------------------------------------------------
// Robustness: verification, transactional replacement, cancellation, recovery
// ---------------------------------------------------------------------------------------

#[test]
fn cross_device_move_without_metadata_preservation_still_verifies() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("old.txt");
    write(&source, "alpha");
    let old = SystemTime::now() - Duration::from_secs(3600);
    fs::set_times(&source, fs::FileTimes::new().set_modified(old)).unwrap();
    let destination_dir = root.path().join("dest");
    fs::create_dir(&destination_dir).unwrap();

    let mut resolver = ScriptedResolver::new([]);
    let mut req = request(
        OpKind::Move,
        vec![source.clone()],
        Destination::IntoDir(destination_dir.clone()),
        ConflictPolicy::Ask,
    );
    req.options.preserve_metadata = false;
    let run = run_configured(req, &mut resolver, |ctx| ctx.force_cross_device = true);

    assert_eq!(
        run.outcome.status,
        OpStatus::Completed,
        "{:?}",
        run.outcome.errors
    );
    assert!(!source.exists());
    assert_eq!(read(&destination_dir.join("old.txt")), "alpha");
}

#[test]
fn overwrite_copy_replaces_the_old_directory() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("src");
    write(&source.join("new.txt"), "new");
    let destination_dir = root.path().join("dest");
    write(&destination_dir.join("src/old-only.txt"), "old");

    let mut resolver = ScriptedResolver::new([ConflictDecision::Overwrite]);
    let run = run_with(
        request(
            OpKind::Copy,
            vec![source],
            Destination::IntoDir(destination_dir.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );

    assert_eq!(
        run.outcome.status,
        OpStatus::Completed,
        "{:?}",
        run.outcome.errors
    );
    assert_eq!(read(&destination_dir.join("src/new.txt")), "new");
    assert!(!destination_dir.join("src/old-only.txt").exists());
    assert!(
        temp_entries(&destination_dir).is_empty(),
        "staging leftovers"
    );
}

#[test]
fn cancelled_overwrite_copy_keeps_the_old_directory() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("src");
    write(&source.join("a.txt"), "new");
    fs::write(source.join("big.bin"), vec![7u8; 1024 * 1024]).unwrap();
    let destination_dir = root.path().join("dest");
    write(&destination_dir.join("src/keep.txt"), "old");

    let cancel = CancelToken::default();
    let mut resolver = ScriptedResolver::new([]);
    let outcome = {
        let cancel_from_sink = cancel.clone();
        let mut sink = move |progress: OpProgress| {
            if progress.bytes_done > 0 {
                cancel_from_sink.cancel();
            }
        };
        let mut ctx = OpContext {
            id: OpId(3),
            cancel: cancel.clone(),
            resolver: &mut resolver,
            progress: &mut sink,
            journal: None,
            bin: None,
            changes: Default::default(),
            privileged: false,
            progress_interval: Duration::ZERO,
            force_cross_device: false,
            fail_verify: false,
        };
        run(
            request(
                OpKind::Copy,
                vec![source],
                Destination::IntoDir(destination_dir.clone()),
                ConflictPolicy::Overwrite,
            ),
            &mut ctx,
        )
    };

    assert_eq!(outcome.status, OpStatus::Cancelled);
    assert_eq!(read(&destination_dir.join("src/keep.txt")), "old");
    assert!(
        temp_entries(&destination_dir).is_empty(),
        "staging leftovers"
    );
}

#[test]
fn move_overwrite_replaces_a_non_empty_directory() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("src");
    write(&source.join("new.txt"), "new");
    let destination_dir = root.path().join("dest");
    write(&destination_dir.join("src/old-only.txt"), "old");

    let run = run_default(request(
        OpKind::Move,
        vec![source.clone()],
        Destination::IntoDir(destination_dir.clone()),
        ConflictPolicy::Overwrite,
    ));

    assert_eq!(
        run.outcome.status,
        OpStatus::Completed,
        "{:?}",
        run.outcome.errors
    );
    assert!(!source.exists());
    assert_eq!(read(&destination_dir.join("src/new.txt")), "new");
    assert!(!destination_dir.join("src/old-only.txt").exists());
}

#[test]
fn failed_cross_device_overwrite_keeps_the_old_target() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("src.txt");
    write(&source, "new");
    let destination_dir = root.path().join("dest");
    write(&destination_dir.join("src.txt"), "old");

    let mut resolver = ScriptedResolver::new([]);
    let run = run_configured(
        request(
            OpKind::Move,
            vec![source.clone()],
            Destination::IntoDir(destination_dir.clone()),
            ConflictPolicy::Overwrite,
        ),
        &mut resolver,
        |ctx| {
            ctx.force_cross_device = true;
            ctx.fail_verify = true;
        },
    );

    assert!(!run.outcome.errors.is_empty());
    assert_eq!(read(&source), "new");
    assert_eq!(read(&destination_dir.join("src.txt")), "old");
    assert!(
        temp_entries(&destination_dir).is_empty(),
        "staging leftovers"
    );
}

#[test]
fn keep_both_works_on_a_type_mismatch() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("thing");
    let destination_dir = root.path().join("dest");
    write(&source, "i am a file");
    write(&destination_dir.join("thing/inside.txt"), "i am a dir");

    let mut resolver = ScriptedResolver::new([ConflictDecision::KeepBoth]);
    let run = run_with(
        request(
            OpKind::Copy,
            vec![source],
            Destination::IntoDir(destination_dir.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );

    assert_eq!(
        run.outcome.status,
        OpStatus::Completed,
        "{:?}",
        run.outcome.errors
    );
    assert!(destination_dir.join("thing").is_dir());
    assert_eq!(read(&destination_dir.join("thing (copy)")), "i am a file");
}

#[test]
fn delete_reports_the_bytes_it_removes() {
    let root = tempfile::tempdir().unwrap();
    let tree = root.path().join("tree");
    write(&tree.join("a.txt"), "12345");
    write(&tree.join("sub/b.txt"), "678");
    let run = run_default(request(
        OpKind::Delete,
        vec![tree],
        Destination::IntoDir(root.path().to_path_buf()),
        ConflictPolicy::Ask,
    ));
    assert_eq!(run.outcome.status, OpStatus::Completed);
    assert_eq!(run.outcome.bytes_done, 8);
}

// ---------------------------------------------------------------------------------------
// Property test: a copy never damages the source
// ---------------------------------------------------------------------------------------

proptest! {
    #[test]
    fn copy_keeps_the_source_intact(
        contents in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..128), 1..4)
    ) {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("src");
        fs::create_dir(&source).unwrap();
        let mut expected = Vec::new();
        for (index, content) in contents.iter().enumerate() {
            let path = source.join(format!("f{index}.bin"));
            fs::write(&path, content).unwrap();
            expected.push((path, content.clone()));
        }
        let destination = root.path().join("dest");
        fs::create_dir(&destination).unwrap();

        let run = run_default(request(
            OpKind::Copy,
            vec![source.clone()],
            Destination::IntoDir(destination.clone()),
            ConflictPolicy::Ask,
        ));
        prop_assert_eq!(run.outcome.status, OpStatus::Completed);

        for (path, content) in expected {
            prop_assert_eq!(fs::read(&path).unwrap(), content.clone());
            let copied = destination.join("src").join(path.file_name().unwrap());
            prop_assert_eq!(fs::read(copied).unwrap(), content);
        }
    }
}

/// A socket: an entry the engine reports as failed on any platform with Unix files.
#[cfg(unix)]
fn socket(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::os::unix::net::UnixListener::bind(path).unwrap();
}

#[cfg(unix)]
#[test]
fn a_failed_entry_names_its_step_and_its_final_target() {
    use crate::events::StepAction;
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("tree");
    let into = dir.path().join("into");
    write(&source.join("sub/fine.txt"), "fine");
    socket(&source.join("sub/bad"));
    write(&into.join("tree/old.txt"), "old");

    // Replacing the folder stages it under another name, which must not leak out.
    let mut resolver = ScriptedResolver::new([ConflictDecision::Overwrite]);
    let run = run_with(
        request(
            OpKind::Copy,
            vec![source.clone()],
            Destination::IntoDir(into.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
    );
    let [error] = run.outcome.errors.as_slice() else {
        panic!("one entry failed: {:?}", run.outcome.errors);
    };
    let step = error.step.as_ref().expect("a copy reports its step");
    assert_eq!(step.source, source.join("sub/bad"));
    assert_eq!(step.target, into.join("tree/sub/bad"));
    assert_eq!(step.action, StepAction::Create);
}

#[cfg(unix)]
#[test]
fn a_move_across_devices_fails_as_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("tree");
    let into = dir.path().join("into");
    write(&source.join("fine.txt"), "fine");
    socket(&source.join("bad"));
    fs::create_dir(&into).unwrap();
    let mut resolver = ScriptedResolver::new([]);
    let run = run_configured(
        request(
            OpKind::Move,
            vec![source.clone()],
            Destination::IntoDir(into.clone()),
            ConflictPolicy::Ask,
        ),
        &mut resolver,
        |ctx| ctx.force_cross_device = true,
    );
    assert!(!run.outcome.errors.is_empty());
    for error in &run.outcome.errors {
        let step = error.step.as_ref().expect("a move reports its step");
        assert_eq!(step.source, source);
        assert_eq!(step.target, into.join("tree"));
    }
    assert!(source.join("fine.txt").exists() && !into.join("tree").exists());
}
