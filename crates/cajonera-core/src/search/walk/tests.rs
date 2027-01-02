//! Tests for the recursive search walk.

use std::fs;

use super::*;

fn opts(root: &Path, text: &str) -> SearchOptions {
    SearchOptions {
        root: root.to_path_buf(),
        text: text.to_owned(),
        ..SearchOptions::default()
    }
}

fn write_file(root: &Path, relative: &str) {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(&path, b"x").unwrap();
}

fn run_collect(options: SearchOptions) -> (Vec<SearchMatch>, SearchSummary) {
    let (tx, rx) = crossbeam_channel::unbounded();
    let job = SearchJob::new(options).expect("valid globs");
    let summary = job.run(tx);
    let hits = rx.try_iter().flat_map(|batch| batch.hits).collect();
    (hits, summary)
}

fn hit_names(hits: &[SearchMatch]) -> Vec<String> {
    let mut names: Vec<String> = hits
        .iter()
        .map(|hit| hit.name.to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn finds_nested_unicode_and_spaced_names() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "alpha.txt");
    write_file(dir.path(), "Beta File.txt");
    write_file(dir.path(), "ñandú.txt");
    write_file(dir.path(), "sub/deep/alpha2.txt");

    let (hits, summary) = run_collect(opts(dir.path(), "alpha"));
    assert_eq!(hit_names(&hits), ["alpha.txt", "alpha2.txt"]);
    assert!(summary.scanned >= 5);
    assert_eq!(summary.errors, 0);
    assert!(!summary.capped);
    assert!(!summary.cancelled);
    assert!(summary.failure.is_none());

    let (hits, _) = run_collect(opts(dir.path(), "beta file"));
    assert_eq!(hit_names(&hits), ["Beta File.txt"]);

    let (hits, _) = run_collect(opts(dir.path(), "ñand"));
    assert_eq!(hit_names(&hits), ["ñandú.txt"]);

    let (hits, _) = run_collect(opts(dir.path(), "管理"));
    assert!(hits.is_empty());
    write_file(dir.path(), "文件 管理器.txt");
    let (hits, _) = run_collect(opts(dir.path(), "管理"));
    assert_eq!(hit_names(&hits), ["文件 管理器.txt"]);
}

#[test]
fn hidden_entries_need_a_visible_flag() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), ".hidden.txt");
    write_file(dir.path(), ".hidden/inside.txt");
    write_file(dir.path(), "visible.txt");

    let (hits, _) = run_collect(opts(dir.path(), "hidden"));
    assert!(hits.is_empty());

    let mut options = opts(dir.path(), "hidden");
    options.show_hidden = true;
    let (hits, _) = run_collect(options);
    assert_eq!(hit_names(&hits), [".hidden", ".hidden.txt"]);

    let mut options = opts(dir.path(), "inside");
    options.show_hidden = true;
    let (hits, _) = run_collect(options);
    assert_eq!(hit_names(&hits), ["inside.txt"]);
}

#[test]
fn gitignore_is_respected_only_when_requested() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), ".gitignore");
    fs::write(dir.path().join(".gitignore"), "ignored.txt\n").unwrap();
    write_file(dir.path(), "ignored.txt");
    write_file(dir.path(), "kept.txt");

    let mut options = opts(dir.path(), "txt");
    options.show_hidden = true;
    let (hits, _) = run_collect(options.clone());
    assert_eq!(hit_names(&hits), ["ignored.txt", "kept.txt"]);

    options.respect_gitignore = true;
    let (hits, _) = run_collect(options);
    assert_eq!(hit_names(&hits), ["kept.txt"]);
}

#[test]
fn glob_filters_include_and_exclude() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "keep.txt");
    write_file(dir.path(), "drop.rs");
    write_file(dir.path(), "sub/keep2.txt");
    write_file(dir.path(), "sub/other.txt");

    let mut options = opts(dir.path(), "keep");
    options.include_globs = vec!["*.txt".to_owned()];
    let (hits, _) = run_collect(options);
    assert_eq!(hit_names(&hits), ["keep.txt", "keep2.txt"]);

    let mut options = opts(dir.path(), "txt");
    options.exclude_globs = vec!["sub".to_owned()];
    let (hits, _) = run_collect(options);
    assert_eq!(hit_names(&hits), ["keep.txt"]);
}

#[test]
fn invalid_glob_is_reported_at_construction() {
    let mut options = opts(Path::new("whatever"), "x");
    options.include_globs = vec!["[".to_owned()];
    assert!(SearchJob::new(options).is_err());
}

#[test]
fn cap_stops_at_exactly_max_results() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..5 {
        write_file(dir.path(), &format!("cap{index}.txt"));
    }
    let mut options = opts(dir.path(), "cap");
    options.max_results = 2;
    let (hits, summary) = run_collect(options);
    assert_eq!(hits.len(), 2);
    assert_eq!(summary.found, 2);
    assert_eq!(summary.delivered, 2);
    assert!(summary.capped);
    assert!(!summary.cancelled);
}

#[test]
fn zero_max_results_means_no_cap() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..5 {
        write_file(dir.path(), &format!("cap{index}.txt"));
    }
    let mut options = opts(dir.path(), "cap");
    options.max_results = 0;
    let (hits, summary) = run_collect(options);
    assert_eq!(hits.len(), 5);
    assert!(!summary.capped);
}

#[test]
fn results_stream_in_batches_of_at_most_batch_size() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..5 {
        write_file(dir.path(), &format!("match{index}.txt"));
    }
    let mut options = opts(dir.path(), "match");
    options.batch_size = 2;
    let (tx, rx) = crossbeam_channel::unbounded();
    let job = SearchJob::new(options).unwrap();
    let summary = job.run(tx);
    let batches: Vec<SearchBatch> = rx.try_iter().collect();
    assert_eq!(summary.found, 5);
    assert_eq!(summary.delivered, 5);
    assert_eq!(batches.len(), 3);
    assert!(batches.iter().all(|batch| batch.hits.len() <= 2));
}

#[test]
fn batches_are_ranked_best_first() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "footnote.txt");
    write_file(dir.path(), "my-note.txt");
    write_file(dir.path(), "note.txt");
    let (hits, _) = run_collect(opts(dir.path(), "note"));
    let names: Vec<String> = hits
        .iter()
        .map(|hit| hit.name.to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["note.txt", "my-note.txt", "footnote.txt"]);
}

#[test]
fn missing_root_is_reported_as_failure() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("does-not-exist");
    let (hits, summary) = run_collect(opts(&missing, "anything"));
    assert!(hits.is_empty());
    assert!(matches!(summary.failure, Some(FsError::NotFound { .. })));
    assert!(matches!(summary.outcome(), SearchOutcome::Failed(_)));
}

#[test]
fn cancellation_stops_early_on_a_large_tree() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..400 {
        write_file(dir.path(), &format!("match{index:03}.txt"));
    }
    let mut options = opts(dir.path(), "match");
    options.batch_size = 16;
    let (tx, rx) = crossbeam_channel::bounded(1);
    let job = SearchJob::new(options).unwrap();
    let handle = job.handle();
    let worker = std::thread::spawn(move || job.run(tx));
    let first = rx.recv().expect("first batch");
    assert!(!first.hits.is_empty());
    handle.cancel();
    drop(rx);
    let summary = worker.join().unwrap();
    assert!(summary.cancelled);
    assert!(
        summary.found < 400,
        "cancelled after {} hits",
        summary.found
    );
}

#[test]
fn already_cancelled_job_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "match.txt");
    let (tx, rx) = crossbeam_channel::unbounded();
    let job = SearchJob::new(opts(dir.path(), "match")).unwrap();
    job.cancel();
    let summary = job.run(tx);
    assert!(summary.cancelled);
    assert_eq!(summary.found, 0);
    assert_eq!(summary.delivered, 0);
    assert!(rx.try_iter().next().is_none());
}

#[cfg(unix)]
#[test]
fn unreadable_directory_is_counted_not_fatal() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "readable.txt");
    write_file(dir.path(), "locked/inside.txt");
    let locked = dir.path().join("locked");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let readable = fs::read_dir(&locked).is_ok();
    let (hits, summary) = run_collect(opts(dir.path(), "txt"));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
    if readable {
        // Running as root (or a privileged user): permissions do not block.
        return;
    }
    assert!(summary.errors >= 1);
    assert_eq!(hit_names(&hits), ["readable.txt"]);
}

#[cfg(unix)]
#[test]
fn symlinked_directories_are_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "target/secret.txt");
    std::os::unix::fs::symlink(dir.path().join("target"), dir.path().join("link")).unwrap();
    let (hits, _) = run_collect(opts(dir.path(), "secret"));
    assert_eq!(hits.len(), 1);
    assert!(hits[0].path.ends_with("target/secret.txt"));
}

#[cfg(unix)]
#[test]
fn non_utf8_names_are_matched_lossily() {
    #[cfg(not(target_os = "macos"))]
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    #[cfg(not(target_os = "macos"))]
    let name = OsStr::from_bytes(b"caf\xe9.txt");
    // APFS rejects invalid UTF-8. Exercise a literal replacement character there.
    #[cfg(target_os = "macos")]
    let name = OsStr::new("caf\u{fffd}.txt");
    fs::write(dir.path().join(name), b"x").unwrap();
    let (hits, _) = run_collect(opts(dir.path(), "caf"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].name, name);
}

#[test]
fn pseudo_fs_pruning_keeps_removable_mounts_searchable() {
    assert!(is_pseudo_fs_path(Path::new("/proc/1/fd")));
    assert!(is_pseudo_fs_path(Path::new("/sys/class")));
    assert!(is_pseudo_fs_path(Path::new("/dev/sda")));
    assert!(!is_pseudo_fs_path(Path::new("/run")));
    assert!(!is_pseudo_fs_path(Path::new("/run/media/usuario/USB")));
    assert!(!is_pseudo_fs_path(Path::new("/run/user/1000")));
    assert!(is_pseudo_fs_path(Path::new("/run/systemd")));
    assert!(!is_pseudo_fs_path(Path::new("/home/usuario")));
}

#[test]
fn trash_named_files_are_not_pruned() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), ".Trash/inside.txt");
    write_file(dir.path(), ".Trash-1000");
    let mut options = opts(dir.path(), "Trash");
    options.show_hidden = true;
    let (hits, _) = run_collect(options);
    assert_eq!(hit_names(&hits), [".Trash-1000"]);
}

#[test]
fn file_root_is_a_single_entry() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("note.txt");
    fs::write(&file, b"x").unwrap();
    let (hits, summary) = run_collect(opts(&file, "note"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].parent, dir.path().to_path_buf());
    assert_eq!(summary.found, 1);
    assert_eq!(summary.delivered, 1);

    let hidden = dir.path().join(".note.txt");
    fs::write(&hidden, b"x").unwrap();
    let (hits, _) = run_collect(opts(&hidden, "note"));
    assert!(hits.is_empty(), "hidden root files need the visible flag");
    let mut options = opts(&hidden, "note");
    options.show_hidden = true;
    assert_eq!(run_collect(options).0.len(), 1);

    let mut options = opts(&file, "note");
    options.include_globs = vec!["*.txt".to_owned()];
    assert_eq!(
        run_collect(options).0.len(),
        1,
        "include globs apply to a file root"
    );
    let mut options = opts(&file, "note");
    options.exclude_globs = vec!["note.txt".to_owned()];
    assert!(
        run_collect(options).0.is_empty(),
        "exclude globs apply to a file root"
    );
}

#[test]
fn cap_flag_is_set_when_max_equals_the_number_of_matches() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..3 {
        write_file(dir.path(), &format!("cap{index}.txt"));
    }
    let mut options = opts(dir.path(), "cap");
    options.max_results = 3;
    let (hits, summary) = run_collect(options);
    assert_eq!(hits.len(), 3);
    assert!(summary.capped, "reaching the cap stops the walk by design");
    assert!(matches!(
        summary.outcome(),
        SearchOutcome::Completed { capped: true, .. }
    ));
}

#[test]
fn cancellation_unblocks_a_full_channel() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..64 {
        write_file(dir.path(), &format!("match{index:02}.txt"));
    }
    let mut options = opts(dir.path(), "match");
    options.batch_size = 4;
    let (tx, rx) = crossbeam_channel::bounded(1);
    let job = SearchJob::new(options).unwrap();
    let handle = job.handle();
    let worker = std::thread::spawn(move || job.run(tx));
    // Keep the receiver alive but never drain it: the second batch blocks.
    std::thread::sleep(std::time::Duration::from_millis(150));
    handle.cancel();
    let summary = worker.join().expect("worker must return after cancel");
    drop(rx);
    assert!(summary.cancelled);
}

#[test]
fn multi_batch_stream_keeps_each_batch_ranked() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "footnote.txt");
    write_file(dir.path(), "my-note.txt");
    write_file(dir.path(), "note.txt");
    let mut options = opts(dir.path(), "note");
    options.batch_size = 2;
    let (tx, rx) = crossbeam_channel::unbounded();
    let job = SearchJob::new(options).unwrap();
    let summary = job.run(tx);
    let batches: Vec<SearchBatch> = rx.try_iter().collect();
    assert_eq!(summary.found, 3);
    for batch in &batches {
        let scores: Vec<u32> = batch.hits.iter().map(|hit| hit.score).collect();
        assert!(scores.windows(2).all(|pair| pair[0] >= pair[1]));
    }
    let mut names: Vec<String> = batches
        .iter()
        .flat_map(|batch| batch.hits.iter())
        .map(|hit| hit.name.to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["footnote.txt", "my-note.txt", "note.txt"]);
}

#[test]
fn outcome_precedence_is_failure_capped_cancelled() {
    let mut summary = SearchSummary::default();
    assert!(matches!(
        summary.outcome(),
        SearchOutcome::Completed { capped: false, .. }
    ));

    summary.cancelled = true;
    assert!(matches!(summary.outcome(), SearchOutcome::Cancelled));

    summary.capped = true;
    assert!(matches!(
        summary.outcome(),
        SearchOutcome::Completed { capped: true, .. }
    ));

    summary.failure = Some(FsError::NotFound {
        path: PathBuf::from("gone"),
    });
    assert!(matches!(summary.outcome(), SearchOutcome::Failed(_)));
}

#[test]
fn hidden_directory_children_stay_hidden() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), ".hidden/inside.txt");
    let (hits, _) = run_collect(opts(dir.path(), "inside"));
    assert!(hits.is_empty());
}

#[test]
fn dot_ignore_files_are_honoured_with_gitignore_option() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join(".ignore"),
        "ignored.txt
",
    )
    .unwrap();
    write_file(dir.path(), "ignored.txt");
    write_file(dir.path(), "kept.txt");
    let mut options = opts(dir.path(), "txt");
    options.respect_gitignore = true;
    let (hits, _) = run_collect(options);
    assert_eq!(hit_names(&hits), ["kept.txt"]);
}

#[test]
fn max_depth_limits_the_walk() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "top.txt");
    write_file(dir.path(), "one/level1.txt");
    write_file(dir.path(), "one/two/level2.txt");

    let mut options = opts(dir.path(), "level");
    options.max_depth = Some(2);
    let (hits, _) = run_collect(options);
    assert_eq!(hit_names(&hits), ["level1.txt"]);

    let mut options = opts(dir.path(), "level");
    options.max_depth = Some(3);
    let (hits, _) = run_collect(options);
    assert_eq!(hit_names(&hits), ["level1.txt", "level2.txt"]);
}

#[test]
fn max_depth_zero_yields_only_the_root() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "top.txt");
    let mut options = opts(dir.path(), "top");
    options.max_depth = Some(0);
    let (hits, summary) = run_collect(options);
    assert!(hits.is_empty());
    assert_eq!(summary.scanned, 1, "only the root entry is visited");
}

#[test]
fn zero_batch_size_streams_one_hit_batches() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..3 {
        write_file(dir.path(), &format!("match{index}.txt"));
    }
    let mut options = opts(dir.path(), "match");
    options.batch_size = 0;
    let (tx, rx) = crossbeam_channel::unbounded();
    let job = SearchJob::new(options).unwrap();
    let summary = job.run(tx);
    let batches: Vec<SearchBatch> = rx.try_iter().collect();
    assert_eq!(summary.found, 3);
    assert_eq!(batches.len(), 3);
    assert!(batches.iter().all(|batch| batch.hits.len() == 1));
}

#[test]
fn unbounded_batch_size_is_clamped() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..3 {
        write_file(dir.path(), &format!("match{index}.txt"));
    }
    let mut options = opts(dir.path(), "match");
    options.batch_size = usize::MAX;
    options.max_results = 0;
    let (hits, summary) = run_collect(options);
    assert_eq!(hits.len(), 3);
    assert_eq!(summary.found, 3);
    assert_eq!(summary.delivered, 3);
}

#[test]
fn cap_smaller_than_batch_size_stops_exactly() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..5 {
        write_file(dir.path(), &format!("cap{index}.txt"));
    }
    let mut options = opts(dir.path(), "cap");
    options.max_results = 2;
    options.batch_size = 256;
    let (hits, summary) = run_collect(options);
    assert_eq!(hits.len(), 2);
    assert_eq!(summary.found, 2);
    assert_eq!(summary.delivered, 2);
    assert!(summary.capped);
}

#[test]
fn dropped_receiver_is_not_a_user_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    for index in 0..5 {
        write_file(dir.path(), &format!("match{index}.txt"));
    }
    let (tx, rx) = crossbeam_channel::unbounded();
    drop(rx);
    let job = SearchJob::new(opts(dir.path(), "match")).unwrap();
    let summary = job.run(tx);
    assert_eq!(summary.found, 5);
    assert_eq!(summary.delivered, 0);
    assert!(summary.receiver_closed);
    assert!(!summary.cancelled);
    assert!(matches!(summary.outcome(), SearchOutcome::Cancelled));
}

#[test]
fn from_query_maps_the_shared_contract() {
    let query = SearchQuery {
        text: "  note ".to_owned(),
        smart_case: false,
        respect_gitignore: true,
        max_results: 7,
    };
    let options = SearchOptions::from_query(PathBuf::from("root"), &query, true);
    assert_eq!(options.root, PathBuf::from("root"));
    assert_eq!(options.text, "note");
    assert!(!options.smart_case);
    assert!(options.respect_gitignore);
    assert!(options.show_hidden);
    assert_eq!(options.max_results, 7);
    assert_eq!(options.batch_size, BATCH_SIZE);
    assert_eq!(options.max_depth, None);
    assert!(options.include_globs.is_empty());
    assert!(options.exclude_globs.is_empty());
}

#[test]
fn include_globs_match_nested_paths() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "keep.txt");
    write_file(dir.path(), "sub/keep2.txt");
    write_file(dir.path(), "sub/drop.rs");
    let mut options = opts(dir.path(), "keep");
    options.include_globs = vec!["sub/*.txt".to_owned()];
    let (hits, _) = run_collect(options);
    assert_eq!(hit_names(&hits), ["keep2.txt"]);
}

#[test]
fn exclude_glob_prunes_the_subtree_instead_of_visiting_it() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "keep.txt");
    write_file(dir.path(), "sub/skip.txt");
    let mut options = opts(dir.path(), "txt");
    options.exclude_globs = vec!["sub".to_owned()];
    let (hits, summary) = run_collect(options);
    assert_eq!(hit_names(&hits), ["keep.txt"]);
    assert_eq!(summary.scanned, 2, "root + keep.txt; sub was pruned");
}

#[cfg(unix)]
#[test]
fn symlinked_root_is_walked_but_links_below_are_not() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "target/secret.txt");
    std::os::unix::fs::symlink(dir.path().join("target"), dir.path().join("link")).unwrap();
    let (hits, _) = run_collect(opts(&dir.path().join("link"), "secret"));
    assert_eq!(hits.len(), 1);
    assert!(hits[0].path.starts_with(dir.path().join("link")));
}

#[cfg(unix)]
#[test]
fn symlink_entries_are_reported_as_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "target.txt");
    std::os::unix::fs::symlink(dir.path().join("target.txt"), dir.path().join("alias.txt"))
        .unwrap();
    let (hits, _) = run_collect(opts(dir.path(), "alias"));
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].kind, EntryKind::Symlink);
}

#[test]
fn ui_stream_preserves_detailed_hits_across_deep_subtrees() {
    let dir = tempfile::tempdir().unwrap();
    let deep = "level/".repeat(20);
    write_file(dir.path(), &format!("{deep}Über-needle.txt"));
    write_file(dir.path(), "needle.txt");
    write_file(dir.path(), "n-e-e-d-l-e");
    write_file(dir.path(), ".hidden/needle");
    for depth in [None, Some(16), Some(20), Some(21)] {
        let mut options = opts(dir.path(), "needle");
        options.max_depth = depth;
        let mut ui = Vec::new();
        let summary = SearchJob::new(options.clone()).unwrap().run_ui(|batch| {
            ui.extend(batch);
            true
        });
        // A non-matching exclusion selects the portable walker.
        options.exclude_globs.push("unused".into());
        let (expected, reference) = run_collect(options);
        assert_eq!(summary.scanned, reference.scanned);
        assert_eq!(summary.delivered, reference.delivered);
        assert_eq!(ui.len(), expected.len());
        for (hit, detail) in ui.iter().zip(expected) {
            assert_eq!(
                (&hit.path, &hit.name, hit.kind, hit.score),
                (&detail.path, &detail.name, detail.kind, detail.score)
            );
            assert_eq!(detail.size, Some(1));
        }
    }
}

#[test]
fn sparse_ui_search_can_cancel_after_first_partial_batch() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..24 {
        for j in 0..100 {
            write_file(dir.path(), &format!("{i}/{j}.txt"));
        }
        write_file(dir.path(), &format!("{i}/needle"));
    }
    let job = SearchJob::new(opts(dir.path(), "needle")).unwrap();
    let result = job.run_ui(|batch| {
        assert!(!batch.is_empty() && batch.len() < 24);
        job.cancel();
        true
    });
    assert!(result.cancelled);
    // On Windows parallel walkers, sibling workers may finish scanning the
    // small fixture before observing cancellation after the first batch.
    #[cfg(not(windows))]
    assert!(result.scanned < 2400);
    assert_eq!(result.found, result.delivered);
}

#[test]
fn cancellation_during_delivery_is_preserved_when_receiver_closes() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "match.txt");
    let job = SearchJob::new(opts(dir.path(), "match")).unwrap();
    let summary = job.run_ui(|_| {
        job.cancel();
        false
    });
    assert!(summary.cancelled && summary.receiver_closed);
    assert_eq!(summary.delivered, 0);
}

#[test]
fn ui_hits_carry_filter_metadata() {
    let dir = tempfile::tempdir().unwrap();
    write_file(dir.path(), "sub/.notes.txt");
    let path = dir.path().join("sub/.notes.txt");
    let permissions = fs::metadata(&path).unwrap().permissions();
    let mut readonly = permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();
    let mut options = opts(dir.path(), "notes");
    options.show_hidden = true;
    let mut hits = Vec::new();
    SearchJob::new(options).unwrap().run_ui(|batch| {
        hits.extend(batch);
        true
    });
    fs::set_permissions(&path, permissions).unwrap();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].hidden);
    let meta = hits[0].metadata.as_ref().unwrap();
    assert!(meta.readonly);
    assert_eq!(meta.size, Some(1));
    assert!(meta.modified.is_some());
}
