//! Unit tests for virtual archive listing, zip-slip protection, conflict handling,
//! cancellation, single-entry cache extraction, and round-trip compression/extraction.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::archive::password::ScriptedPasswords;
use crate::archive::{
    ArchiveFormat, CompressFormat, CompressRequest, CompressionLevel, ExtractRequest, compress,
    extract, extract_entry_to_cache, list_dir,
};
use crate::events::{ConflictDecision, ConflictPolicy, OpProgress, OpStatus};
use crate::fsops::{OpContext, PolicyResolver, ProgressSink, ScriptedResolver};
use crate::ids::{CancelToken, OpId};
use crate::model::EntryKind;
use crate::nav::Location;

struct NullProgress;

impl ProgressSink for NullProgress {
    fn progress(&mut self, _progress: OpProgress) {}
}

fn run_compress(
    sources: Vec<PathBuf>,
    destination: PathBuf,
    format: CompressFormat,
    level: CompressionLevel,
) -> crate::events::OpOutcome {
    let mut resolver = PolicyResolver::new(ConflictPolicy::Overwrite);
    let mut progress = NullProgress;
    let mut ctx = OpContext::new(
        OpId(1),
        CancelToken::default(),
        &mut resolver,
        &mut progress,
    );
    compress(
        CompressRequest {
            sources,
            destination,
            format,
            level,
            conflict: ConflictPolicy::Ask,
        },
        &mut ctx,
    )
}

fn run_extract(
    archive: PathBuf,
    destination: PathBuf,
    policy: ConflictPolicy,
) -> crate::events::OpOutcome {
    let mut resolver = PolicyResolver::new(policy);
    let mut progress = NullProgress;
    let mut ctx = OpContext::new(
        OpId(2),
        CancelToken::default(),
        &mut resolver,
        &mut progress,
    );
    extract(
        ExtractRequest {
            archive,
            destination,
            entries: None,
            conflict: policy,
        },
        &mut ctx,
    )
}

fn create_fixture_tree(root: &Path) -> PathBuf {
    let proj = root.join("project");
    fs::create_dir_all(proj.join("src/nested")).unwrap();
    fs::write(proj.join("README.md"), b"hello cajonera archive\n").unwrap();
    fs::write(proj.join(".hidden"), b"secret dotfile").unwrap();
    fs::write(proj.join("src/main.rs"), b"fn main() {}\n").unwrap();
    fs::write(proj.join("src/nested/data.bin"), vec![42u8; 4096]).unwrap();
    proj
}

#[test]
fn roundtrip_compress_list_and_extract_all_formats() {
    let tmp = tempfile::tempdir().unwrap();
    let fixture = create_fixture_tree(tmp.path());

    let cases = CompressFormat::ALL.iter().flat_map(|&format| {
        CompressionLevel::ALL
            .iter()
            .map(move |&level| (format, level))
    });

    for (format, level) in cases {
        let archive_path = tmp
            .path()
            .join(format!("{}.{}", level.name(), format.extension()));
        let c_out = run_compress(vec![fixture.clone()], archive_path.clone(), format, level);
        assert_eq!(
            c_out.status,
            OpStatus::Completed,
            "compress failed for {format:?}: {:?}",
            c_out.errors
        );
        assert!(archive_path.is_file(), "archive not created for {format:?}");

        // Virtual listing at root should contain `project` directory (readonly = true).
        let root_entries =
            list_dir(&archive_path, Path::new(""), false, &|| false).expect("list root");
        assert_eq!(root_entries.len(), 1, "root entries for {format:?}");
        assert_eq!(root_entries[0].name(), "project");
        assert_eq!(root_entries[0].kind, EntryKind::Dir);
        assert!(root_entries[0].readonly);

        // Virtual listing of `project` without hidden files omits `.hidden`.
        let proj_visible = list_dir(&archive_path, Path::new("project"), false, &|| false)
            .expect("list project visible");
        let names_visible: Vec<String> = proj_visible
            .iter()
            .map(|e| e.display_name().into_owned())
            .collect();
        assert!(names_visible.contains(&"README.md".to_owned()));
        assert!(names_visible.contains(&"src".to_owned()));
        assert!(!names_visible.contains(&".hidden".to_owned()));

        // With show_hidden = true, `.hidden` appears.
        let proj_all = list_dir(&archive_path, Path::new("project"), true, &|| false)
            .expect("list project all");
        assert!(
            proj_all
                .iter()
                .any(|e| e.display_name() == ".hidden" && e.hidden)
        );

        // Deep subfolder listing.
        let nested = list_dir(
            &archive_path,
            Path::new("project/src/nested"),
            false,
            &|| false,
        )
        .expect("list nested");
        assert_eq!(nested.len(), 1);
        assert_eq!(nested[0].name(), "data.bin");
        assert_eq!(nested[0].size, Some(4096));

        // Single-entry cache extraction.
        let cache_root = tmp
            .path()
            .join(format!("cache-{}-{}", format.name(), level.name()));
        let cached = extract_entry_to_cache(
            &archive_path,
            Path::new("project/README.md"),
            &cache_root,
            &|| false,
        )
        .expect("cache extract");
        assert_eq!(fs::read(&cached).unwrap(), b"hello cajonera archive\n");
        // Second call hits cache and returns the same path.
        let cached_again = extract_entry_to_cache(
            &archive_path,
            Path::new("project/README.md"),
            &cache_root,
            &|| false,
        )
        .expect("cache hit");
        assert_eq!(cached, cached_again);

        // Full extraction round-trip.
        let out_dir = tmp
            .path()
            .join(format!("out-{}-{}", format.name(), level.name()));
        let e_out = run_extract(
            archive_path.clone(),
            out_dir.clone(),
            ConflictPolicy::Overwrite,
        );
        assert_eq!(
            e_out.status,
            OpStatus::Completed,
            "extract failed for {format:?}: {:?}",
            e_out.errors
        );
        assert_eq!(
            fs::read(out_dir.join("project/README.md")).unwrap(),
            b"hello cajonera archive\n"
        );
        assert_eq!(
            fs::read(out_dir.join("project/src/main.rs")).unwrap(),
            b"fn main() {}\n"
        );
        assert_eq!(
            fs::read(out_dir.join("project/src/nested/data.bin")).unwrap(),
            vec![42u8; 4096]
        );
    }
}

#[test]
fn extraction_skips_nested_secret_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("files.zip");
    let mut writer = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    writer
        .start_file("private/new.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    writer.write_all(b"plain").unwrap();
    writer.finish().unwrap();
    let dest = tmp.path().join("dest");
    fs::create_dir_all(dest.join("private/abc.cajonera")).unwrap();
    let outcome = run_extract(archive, dest.clone(), ConflictPolicy::Overwrite);
    assert!(!outcome.errors.is_empty());
    assert!(!dest.join("private/new.txt").exists());
}

#[test]
fn zip_slip_entries_are_rejected_and_never_escape_destination() {
    let tmp = tempfile::tempdir().unwrap();
    let malicious_zip = tmp.path().join("evil.zip");
    {
        let file = fs::File::create(&malicious_zip).unwrap();
        let mut writer = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        writer.start_file("../escaped.txt", opts).unwrap();
        writer.write_all(b"pwned").unwrap();
        writer.start_file("/abs_escaped.txt", opts).unwrap();
        writer.write_all(b"pwned").unwrap();
        writer.start_file("sub/../../escaped2.txt", opts).unwrap();
        writer.write_all(b"pwned").unwrap();
        writer.start_file("safe/ok.txt", opts).unwrap();
        writer.write_all(b"safe content").unwrap();
        writer.finish().unwrap();
    }

    let dest = tmp.path().join("target");
    fs::create_dir_all(&dest).unwrap();
    let outcome = run_extract(
        malicious_zip.clone(),
        dest.clone(),
        ConflictPolicy::Overwrite,
    );

    // Malicious entries must be recorded as errors and never written outside `dest`.
    assert!(
        outcome.errors.len() >= 3,
        "expected zip-slip errors, got {:?}",
        outcome.errors
    );
    assert!(!tmp.path().join("escaped.txt").exists());
    assert!(!tmp.path().join("escaped2.txt").exists());
    // Safe entry still extracted cleanly.
    assert_eq!(fs::read(dest.join("safe/ok.txt")).unwrap(), b"safe content");

    // Listing also skips unsafe entries and exposes only `safe`.
    let listed = list_dir(&malicious_zip, Path::new(""), false, &|| false).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name(), "safe");
}

#[test]
fn tar_malicious_symlink_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let tar_path = tmp.path().join("symlink_evil.tar");
    {
        let file = fs::File::create(&tar_path).unwrap();
        let mut builder = tar::Builder::new(file);

        let mut link_header = tar::Header::new_gnu();
        link_header.set_entry_type(tar::EntryType::Symlink);
        link_header.set_size(0);
        link_header.set_cksum();
        builder
            .append_link(&mut link_header, "sub/evil_link", "../../outside.txt")
            .unwrap();

        let data = b"hello";
        let mut file_header = tar::Header::new_gnu();
        file_header.set_entry_type(tar::EntryType::Regular);
        file_header.set_size(data.len() as u64);
        file_header.set_cksum();
        builder
            .append_data(&mut file_header, "good.txt", &data[..])
            .unwrap();
        builder.finish().unwrap();
    }

    let dest = tmp.path().join("dest");
    let outcome = run_extract(tar_path, dest.clone(), ConflictPolicy::Overwrite);
    assert!(!outcome.errors.is_empty(), "expected symlink escape error");
    assert!(!dest.join("sub/evil_link").exists());
    assert_eq!(fs::read(dest.join("good.txt")).unwrap(), b"hello");
}

#[test]
fn extraction_honors_conflict_resolver_skip_and_keep_both() {
    let tmp = tempfile::tempdir().unwrap();
    let src = tmp.path().join("note.txt");
    fs::write(&src, b"new version").unwrap();
    let zip_path = tmp.path().join("note.zip");
    assert_eq!(
        run_compress(
            vec![src],
            zip_path.clone(),
            CompressFormat::Zip,
            CompressionLevel::Fast
        )
        .status,
        OpStatus::Completed
    );

    let dest = tmp.path().join("dest");
    fs::create_dir_all(&dest).unwrap();
    fs::write(dest.join("note.txt"), b"existing").unwrap();

    // 1) Skip preserves existing file.
    {
        let mut resolver = ScriptedResolver::new([ConflictDecision::Skip]);
        let mut progress = NullProgress;
        let mut ctx = OpContext::new(
            OpId(10),
            CancelToken::default(),
            &mut resolver,
            &mut progress,
        );
        let outcome = extract(
            ExtractRequest {
                archive: zip_path.clone(),
                destination: dest.clone(),
                entries: None,
                conflict: ConflictPolicy::Ask,
            },
            &mut ctx,
        );
        assert_eq!(outcome.status, OpStatus::Completed);
        assert_eq!(resolver.asked.len(), 1);
        assert_eq!(fs::read(dest.join("note.txt")).unwrap(), b"existing");
    }

    // 2) KeepBoth preserves existing and writes `note (copy).txt`.
    {
        let mut resolver = ScriptedResolver::new([ConflictDecision::KeepBoth]);
        let mut progress = NullProgress;
        let mut ctx = OpContext::new(
            OpId(11),
            CancelToken::default(),
            &mut resolver,
            &mut progress,
        );
        let outcome = extract(
            ExtractRequest {
                archive: zip_path,
                destination: dest.clone(),
                entries: None,
                conflict: ConflictPolicy::Ask,
            },
            &mut ctx,
        );
        assert_eq!(outcome.status, OpStatus::Completed);
        assert_eq!(fs::read(dest.join("note.txt")).unwrap(), b"existing");
        assert_eq!(
            fs::read(dest.join("note (copy).txt")).unwrap(),
            b"new version"
        );
    }
}

#[test]
fn archive_location_parent_steps_out_cleanly() {
    let folder = std::env::temp_dir().join("work");
    let archive = folder.join("bundle.tar.gz");
    let deep = Location::in_archive(&archive, "a/b");
    let up1 = deep.parent_location().unwrap();
    assert_eq!(up1, Location::in_archive(&archive, "a"));
    let up2 = up1.parent_location().unwrap();
    assert_eq!(up2, Location::in_archive(&archive, ""));
    let up3 = up2.parent_location().unwrap();
    assert_eq!(up3, Location::from(folder).normalized());

    assert_eq!(
        ArchiveFormat::stem_of(Path::new("/tmp/release.tar.gz")),
        "release"
    );
    assert_eq!(
        ArchiveFormat::stem_of(Path::new("/tmp/archive.zip")),
        "archive"
    );
}

/// Text, noise and runs over several megabytes, so every encoder crosses its block and
/// window limits.
fn varied_bytes() -> Vec<u8> {
    let mut data = Vec::new();
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    for round in 0..24u32 {
        for line in 0..1500u32 {
            data.extend_from_slice(
                format!("{round} line {line}: the quick brown fox\n").as_bytes(),
            );
        }
        for _ in 0..8192 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            data.extend_from_slice(&seed.to_le_bytes());
        }
        data.resize(data.len() + 50_000, round as u8);
    }
    data
}

#[test]
fn large_mixed_contents_survive_every_format_and_level() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("mixed.bin");
    let data = varied_bytes();
    fs::write(&source, &data).unwrap();
    std::thread::scope(|scope| {
        for &format in CompressFormat::ALL {
            for &level in CompressionLevel::ALL {
                let (tmp, source, data) = (tmp.path(), &source, &data);
                scope.spawn(move || {
                    let name = format!("{}.{}", level.name(), format.extension());
                    let archive = tmp.join(&name);
                    let made = run_compress(vec![source.clone()], archive.clone(), format, level);
                    assert_eq!(
                        made.status,
                        OpStatus::Completed,
                        "{name}: {:?}",
                        made.errors
                    );
                    assert!(fs::metadata(&archive).unwrap().len() < data.len() as u64 / 2);
                    let out = tmp.join(format!("out-{name}"));
                    let done = run_extract(archive, out.clone(), ConflictPolicy::Overwrite);
                    assert!(done.errors.is_empty(), "{name}: {:?}", done.errors);
                    assert!(fs::read(out.join("mixed.bin")).unwrap() == *data, "{name}");
                });
            }
        }
    });
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Cancels once the first bytes have gone through.
struct CancelOnBytes(CancelToken);

impl ProgressSink for CancelOnBytes {
    fn progress(&mut self, progress: OpProgress) {
        if progress.bytes_done > 0 {
            self.0.cancel();
        }
    }
}

#[test]
fn cancelling_ends_and_leaves_nothing_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("mixed.bin");
    // Large enough for any format to be at it when the first progress arrives.
    let large = fs::File::create(&source).unwrap();
    large.set_len(256 << 20).unwrap();
    drop(large);
    for &format in CompressFormat::ALL {
        let archive = tmp.path().join(format!("a.{}", format.extension()));
        let cancel = CancelToken::default();
        let mut resolver = PolicyResolver::new(ConflictPolicy::Overwrite);
        let mut progress = CancelOnBytes(cancel.clone());
        let mut ctx = OpContext::new(OpId(3), cancel, &mut resolver, &mut progress);
        ctx.progress_interval = std::time::Duration::ZERO;
        let request = CompressRequest {
            sources: vec![source.clone()],
            destination: archive.clone(),
            format,
            level: CompressionLevel::Fast,
            conflict: ConflictPolicy::Ask,
        };
        assert_eq!(
            compress(request, &mut ctx).status,
            OpStatus::Cancelled,
            "{format:?}"
        );
        assert_eq!(names_in(tmp.path()), ["mixed.bin"], "{format:?}");
    }

    // Extracting over an existing file: it keeps its contents.
    let archive = tmp.path().join("a.zip");
    run_compress(
        vec![source],
        archive.clone(),
        CompressFormat::Zip,
        CompressionLevel::Fast,
    );
    let out = tmp.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("mixed.bin"), b"mine").unwrap();
    let cancel = CancelToken::default();
    let mut resolver = PolicyResolver::new(ConflictPolicy::Overwrite);
    let mut progress = CancelOnBytes(cancel.clone());
    let mut ctx = OpContext::new(OpId(4), cancel, &mut resolver, &mut progress);
    ctx.progress_interval = std::time::Duration::ZERO;
    let request = ExtractRequest {
        archive,
        destination: out.clone(),
        entries: None,
        conflict: ConflictPolicy::Overwrite,
    };
    assert_eq!(extract(request, &mut ctx).status, OpStatus::Cancelled);
    assert_eq!(names_in(&out), ["mixed.bin"]);
    assert_eq!(fs::read(out.join("mixed.bin")).unwrap(), b"mine");
}

#[test]
fn an_existing_archive_is_only_replaced_when_told_to() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("a.txt");
    fs::write(&source, b"data").unwrap();
    let archive = tmp.path().join("a.tar.gz");
    fs::write(&archive, b"previous").unwrap();
    let run = |decision| {
        let mut resolver = ScriptedResolver::new([decision]);
        let mut progress = NullProgress;
        let mut ctx = OpContext::new(
            OpId(5),
            CancelToken::default(),
            &mut resolver,
            &mut progress,
        );
        let request = CompressRequest {
            sources: vec![source.clone()],
            destination: archive.clone(),
            format: CompressFormat::TarGz,
            level: CompressionLevel::Fast,
            conflict: ConflictPolicy::Ask,
        };
        let status = compress(request, &mut ctx).status;
        assert_eq!(resolver.asked.len(), 1);
        status
    };
    assert_eq!(run(ConflictDecision::Skip), OpStatus::Cancelled);
    assert_eq!(names_in(tmp.path()), ["a.tar.gz", "a.txt"]);
    assert_eq!(run(ConflictDecision::Rename), OpStatus::Completed);
    assert_eq!(names_in(tmp.path()), ["a (2).tar.gz", "a.tar.gz", "a.txt"]);
    assert_eq!(fs::read(&archive).unwrap(), b"previous");
    assert_eq!(run(ConflictDecision::Overwrite), OpStatus::Completed);
    assert_ne!(fs::read(&archive).unwrap(), b"previous");
}

#[test]
fn selected_entries_land_without_the_folders_above_them() {
    let tmp = tempfile::tempdir().unwrap();
    let fixture = create_fixture_tree(tmp.path());
    let archive = tmp.path().join("p.zip");
    run_compress(
        vec![fixture],
        archive.clone(),
        CompressFormat::Zip,
        CompressionLevel::Fast,
    );
    let out = tmp.path().join("out");
    let mut resolver = PolicyResolver::new(ConflictPolicy::Skip);
    let mut progress = NullProgress;
    let mut ctx = OpContext::new(
        OpId(6),
        CancelToken::default(),
        &mut resolver,
        &mut progress,
    );
    let request = ExtractRequest {
        archive,
        destination: out.clone(),
        entries: Some(vec![
            "project/src/nested".into(),
            "project/src/main.rs".into(),
        ]),
        conflict: ConflictPolicy::Skip,
    };
    assert_eq!(extract(request, &mut ctx).status, OpStatus::Completed);
    assert_eq!(names_in(&out), ["main.rs", "nested"]);
    assert_eq!(names_in(&out.join("nested")), ["data.bin"]);
}

/// A tar whose names are written as given: the builder refuses the unsafe ones.
fn raw_tar(path: &Path, entries: &[(&str, tar::EntryType, &str, &[u8])]) {
    let mut builder = tar::Builder::new(fs::File::create(path).unwrap());
    for (name, kind, link, data) in entries {
        let mut header = tar::Header::new_gnu();
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
        header.set_entry_type(*kind);
        header.set_mode(0o644);
        header.set_size(data.len() as u64);
        header.set_cksum();
        builder.append(&header, *data).unwrap();
    }
    builder.finish().unwrap();
}

#[test]
fn tar_root_hard_links_and_unsafe_names() {
    use tar::EntryType::{Directory, Link, Regular, Symlink};
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("t.tar");
    raw_tar(
        &archive,
        &[
            ("./", Directory, "", b""),
            ("./a.txt", Regular, "", b"shared"),
            ("./copy.txt", Link, "./a.txt", b""),
            ("../up.txt", Regular, "", b"bad"),
            ("/abs.txt", Regular, "", b"bad"),
            // A link to the parent, then a file written "through" it.
            ("door", Symlink, "..", b""),
            ("door/through.txt", Regular, "", b"contained"),
        ],
    );
    let dest = tmp.path().join("dest");
    let outcome = run_extract(archive.clone(), dest.clone(), ConflictPolicy::Overwrite);
    // up, abs and door; never the root entry.
    assert_eq!(outcome.errors.len(), 3, "{:?}", outcome.errors);
    assert_eq!(fs::read(dest.join("copy.txt")).unwrap(), b"shared");
    assert_eq!(
        fs::read(dest.join("door/through.txt")).unwrap(),
        b"contained"
    );
    assert_eq!(names_in(tmp.path()), ["dest", "t.tar"]);

    let cache = tmp.path().join("cache");
    let opened = extract_entry_to_cache(&archive, Path::new("copy.txt"), &cache, &|| false);
    let opened = opened.unwrap();
    assert_eq!(fs::read(&opened).unwrap(), b"shared");
    assert!(fs::metadata(&opened).unwrap().permissions().readonly());
}

#[test]
fn many_small_and_empty_files_survive() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("many");
    fs::create_dir_all(source.join("nothing here")).unwrap();
    fs::write(source.join("empty.txt"), b"").unwrap();
    let contents = |n: usize| format!("{n} ").repeat(n * 7 % 3000).into_bytes();
    for n in 0..600 {
        let folder = source.join(format!("{}/{}", n % 7, n % 13));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(format!("{n}.txt")), contents(n)).unwrap();
    }
    for &format in CompressFormat::ALL {
        let archive = tmp.path().join(format!("many.{}", format.extension()));
        let made = run_compress(
            vec![source.clone()],
            archive.clone(),
            format,
            CompressionLevel::Fast,
        );
        assert_eq!(made.status, OpStatus::Completed, "{:?}", made.errors);
        let out = tmp.path().join(format.name());
        let done = run_extract(archive, out.clone(), ConflictPolicy::Overwrite);
        assert!(done.errors.is_empty(), "{format:?}: {:?}", done.errors);
        assert_eq!((made.files_done, done.files_done), (601, 601), "{format:?}");
        assert_eq!(made.bytes_done, done.bytes_done, "{format:?}");
        let out = out.join("many");
        assert!(out.join("nothing here").is_dir(), "{format:?}");
        assert_eq!(fs::read(out.join("empty.txt")).unwrap(), b"", "{format:?}");
        for n in 0..600 {
            let file = out.join(format!("{}/{}/{n}.txt", n % 7, n % 13));
            assert!(fs::read(file).unwrap() == contents(n), "{format:?} {n}");
        }
    }
}

#[test]
fn a_set_of_rar_volumes_is_read_from_any_of_them() {
    let tmp = tempfile::tempdir().unwrap();
    let data = varied_bytes();
    let mut builder = rars::Builder::new(rars::ArchiveVersion::Rar50)
        .compression_level(Some(1))
        .volume_size(Some(400_000));
    let source = tmp.path().join("mixed.bin");
    fs::write(&source, &data).unwrap();
    let small = tmp.path().join("small.txt");
    fs::write(&small, b"small").unwrap();
    for path in [&source, &small] {
        let name = path.file_name().unwrap().to_str().unwrap();
        builder
            .add_source(
                name.as_bytes().to_vec(),
                rars::EntrySource::from_path(path),
                None,
                None,
            )
            .unwrap();
    }
    let volumes = builder.build_volumes(None).unwrap();
    assert!(volumes.len() > 2);
    let part = |n: usize| tmp.path().join(format!("set.part{n}.rar"));
    for (n, volume) in volumes.iter().enumerate() {
        fs::write(part(n + 1), volume).unwrap();
    }
    for n in [1, 2] {
        let listed = list_dir(&part(n), Path::new(""), false, &|| false).unwrap();
        assert_eq!(listed.len(), 2);
        let out = tmp.path().join(format!("out{n}"));
        let done = run_extract(part(n), out.clone(), ConflictPolicy::Overwrite);
        assert_eq!(done.status, OpStatus::Completed, "{:?}", done.errors);
        assert!(fs::read(out.join("mixed.bin")).unwrap() == data);
        assert_eq!(fs::read(out.join("small.txt")).unwrap(), b"small");
    }

    // Without one of them, what depends on it is an error and leaves nothing behind.
    fs::remove_file(part(2)).unwrap();
    let out = tmp.path().join("incomplete");
    let done = run_extract(part(1), out.clone(), ConflictPolicy::Overwrite);
    assert!(!done.errors.is_empty());
    assert!(!out.join("mixed.bin").exists());
}

#[test]
fn repeated_names_follow_the_conflict_policy() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("twice.tar");
    let entries: Vec<(&str, tar::EntryType, &str, &[u8])> = [&b"1"[..], b"2", b"3"]
        .into_iter()
        .flat_map(|data| {
            ["d/a.txt", "d/b.txt"].map(|name| (name, tar::EntryType::Regular, "", data))
        })
        .collect();
    raw_tar(&archive, &entries);
    let out = |policy| {
        let out = tmp.path().join(format!("{policy:?}"));
        // Something of the user's with a name that a renamed file would take.
        fs::create_dir_all(out.join("d")).unwrap();
        fs::write(out.join("d/b (2).txt"), b"mine").unwrap();
        let outcome = run_extract(archive.clone(), out.clone(), policy);
        assert_eq!(outcome.status, OpStatus::Completed, "{:?}", outcome.errors);
        let mut files: Vec<_> = names_in(&out.join("d"))
            .into_iter()
            .map(|name| (fs::read_to_string(out.join("d").join(&name)).unwrap(), name))
            .map(|(data, name)| format!("{name}={data}"))
            .collect();
        files.sort();
        files.join(" ")
    };
    assert_eq!(
        out(ConflictPolicy::Overwrite),
        "a.txt=3 b (2).txt=mine b.txt=3"
    );
    assert_eq!(out(ConflictPolicy::Skip), "a.txt=1 b (2).txt=mine b.txt=1");
    assert_eq!(
        out(ConflictPolicy::Rename),
        "a (2).txt=2 a (3).txt=3 a.txt=1 b (2).txt=mine b (3).txt=2 b (4).txt=3 b.txt=1"
    );
}

#[test]
fn a_changed_archive_is_listed_again() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("t.tar");
    let list = || {
        list_dir(&archive, Path::new(""), true, &|| false)
            .unwrap()
            .into_iter()
            .map(|entry| entry.display_name().into_owned())
            .collect::<Vec<_>>()
    };
    raw_tar(&archive, &[("one", tar::EntryType::Regular, "", b"1")]);
    assert_eq!(list(), ["one"]);
    assert_eq!(list(), ["one"]);
    let bigger = vec![b'2'; 2048];
    raw_tar(&archive, &[("two", tar::EntryType::Regular, "", &bigger)]);
    assert_eq!(list(), ["two"]);
}

#[test]
fn modification_dates_survive() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("old.txt");
    fs::write(&source, b"x").unwrap();
    let date = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
    let file = fs::File::options().write(true).open(&source).unwrap();
    file.set_modified(date).unwrap();
    drop(file);
    for &format in CompressFormat::ALL {
        let archive = tmp.path().join(format!("a.{}", format.extension()));
        run_compress(
            vec![source.clone()],
            archive.clone(),
            format,
            CompressionLevel::Fast,
        );
        let out = tmp.path().join(format!("out-{}", format.name()));
        run_extract(archive, out.clone(), ConflictPolicy::Overwrite);
        let restored = fs::metadata(out.join("old.txt"))
            .unwrap()
            .modified()
            .unwrap();
        assert_eq!(restored, date, "{format:?}");
    }
}

#[cfg(unix)]
#[test]
fn links_and_modes_survive() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("d");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("run.sh"), b"#!/bin/sh\n").unwrap();
    fs::set_permissions(dir.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("run.sh", dir.join("link")).unwrap();
    for format in [CompressFormat::Zip, CompressFormat::TarGz] {
        let archive = tmp.path().join(format!("a.{}", format.extension()));
        run_compress(
            vec![dir.clone()],
            archive.clone(),
            format,
            CompressionLevel::Fast,
        );
        let out = tmp.path().join(format!("out-{}", format.name()));
        let outcome = run_extract(archive, out.clone(), ConflictPolicy::Overwrite);
        assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
        let mode = fs::metadata(out.join("d/run.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
        assert_eq!(
            fs::read_link(out.join("d/link")).unwrap(),
            Path::new("run.sh")
        );
    }
}

/// The system's own tar reads what we write, and we read an ISO through it.
#[cfg(windows)]
#[test]
fn the_system_tar_agrees() {
    let Some(tar) = super::bsdtar::program() else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let fixture = create_fixture_tree(tmp.path());
    for &format in CompressFormat::ALL {
        let archive = tmp.path().join(format!("a.{}", format.extension()));
        run_compress(
            vec![fixture.clone()],
            archive.clone(),
            format,
            CompressionLevel::Maximum,
        );
        let out = std::process::Command::new(tar)
            .arg("-xOf")
            .arg(&archive)
            .arg("project/README.md")
            .output()
            .unwrap();
        assert_eq!(out.stdout, b"hello cajonera archive\n", "{format:?}");
    }
    let iso = tmp.path().join("a.iso");
    let made = std::process::Command::new(tar)
        .args(["-c", "--format=iso9660", "-f"])
        .arg(&iso)
        .arg("-C")
        .arg(tmp.path())
        .arg("project")
        .status()
        .unwrap();
    assert!(made.success());
    let out = tmp.path().join("iso-out");
    let outcome = run_extract(iso, out.clone(), ConflictPolicy::Overwrite);
    assert_eq!(outcome.status, OpStatus::Completed, "{:?}", outcome.errors);
    assert_eq!(
        fs::read(out.join("project/src/main.rs")).unwrap(),
        b"fn main() {}\n"
    );
}

/// A RAR 5 with stored files, small enough to write by hand.
fn stored_rar(files: &[(&str, &[u8])]) -> Vec<u8> {
    fn number(mut value: usize) -> Vec<u8> {
        let mut out = Vec::new();
        while value > 127 {
            out.push((value & 127) as u8 | 128);
            value >>= 7;
        }
        out.push(value as u8);
        out
    }
    fn crc(data: &[u8]) -> [u8; 4] {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        crc.sum().to_le_bytes()
    }
    fn block(body: &[u8]) -> Vec<u8> {
        let sized = [number(body.len()), body.to_vec()].concat();
        [crc(&sized).to_vec(), sized].concat()
    }
    let mut out = b"Rar!\x1a\x07\x01\x00".to_vec();
    out.extend(block(&[1, 0, 0]));
    for (name, data) in files {
        let mut body = vec![2, 2];
        body.extend(number(data.len()));
        body.push(4);
        body.extend(number(data.len()));
        body.push(0x20);
        body.extend(crc(data));
        body.extend([0, 0]);
        body.extend(number(name.len()));
        body.extend(name.as_bytes());
        out.extend(block(&body));
        out.extend(*data);
    }
    out.extend(block(&[5, 0, 0]));
    out
}

#[test]
fn rar_names_and_errors_survive() {
    names_and_errors_survive("rar");
}

/// The system tool looks at the contents and not at the extension.
#[cfg(windows)]
#[test]
fn names_and_errors_survive_the_system_tar() {
    if super::bsdtar_available() {
        names_and_errors_survive("iso");
    }
}

fn names_and_errors_survive(extension: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = tmp.path().join(name).with_extension(extension);
        fs::write(&path, bytes).unwrap();
        path
    };
    let extracted = |archive: &Path, to: &str| {
        run_extract(
            archive.to_path_buf(),
            tmp.path().join(to),
            ConflictPolicy::Overwrite,
        )
    };
    let files: [(&str, &[u8]); 2] = [
        ("datos/plain.txt", b"plain"),
        ("datos/ñu é.txt", b"accents"),
    ];
    // The name of the archive does not depend on the code page.
    let archive = write("日本.rar", &stored_rar(&files));
    let names = |archive: &Path, inner: &str| {
        let mut names: Vec<_> = list_dir(archive, Path::new(inner), false, &|| false)
            .unwrap()
            .iter()
            .map(|entry| entry.display_name().into_owned())
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(&archive, "datos"), ["plain.txt", "ñu é.txt"]);
    let outcome = extracted(&archive, "out");
    assert_eq!(outcome.status, OpStatus::Completed, "{:?}", outcome.errors);
    for (name, data) in files {
        assert_eq!(fs::read(tmp.path().join("out").join(name)).unwrap(), data);
        let cache = tmp.path().join("cache");
        let copy = extract_entry_to_cache(&archive, Path::new(name), &cache, &|| false).unwrap();
        assert_eq!(fs::read(copy).unwrap(), data, "{name}");
    }

    // A name that the system cannot give is reported, and the rest still comes out.
    let entries: [(&str, &[u8]); 3] = [
        ("first.txt", b"first"),
        ("日本語.txt", b"japanese"),
        ("plain.txt", b"plain"),
    ];
    let foreign = write("foreign.rar", &stored_rar(&entries));
    assert!(names(&foreign, "").contains(&"plain.txt".to_owned()));
    let outcome = extracted(&foreign, "foreign");
    assert_eq!(
        fs::read(tmp.path().join("foreign/plain.txt")).unwrap(),
        b"plain"
    );
    let copy = extract_entry_to_cache(
        &foreign,
        Path::new("plain.txt"),
        &tmp.path().join("cache"),
        &|| false,
    );
    assert_eq!(fs::read(copy.unwrap()).unwrap(), b"plain");
    let complete = tmp.path().join("foreign/日本語.txt").exists();
    assert_eq!(complete, outcome.errors.is_empty(), "{:?}", outcome.errors);

    // Half an archive is an error, with or without that complaint.
    let long = vec![b'x'; 300_000];
    for (name, first) in [("half.rar", "é.txt"), ("foreign-half.rar", "日本.txt")] {
        let mut bytes = stored_rar(&[(first, b"first"), ("ok.txt", b"ok"), ("long.txt", &long)]);
        bytes.truncate(bytes.len() / 2);
        let to = format!("{name}-out");
        let outcome = extracted(&write(name, &bytes), &to);
        assert!(!outcome.errors.is_empty(), "{name}");
        let out = tmp.path().join(to);
        assert_eq!(fs::read(out.join("ok.txt")).unwrap(), b"ok", "{name}");
        assert!(!out.join("long.txt").exists(), "{name}");
    }
}

fn run_extract_with_passwords(
    archive: PathBuf,
    destination: PathBuf,
    passwords: &mut ScriptedPasswords,
) -> crate::events::OpOutcome {
    let mut resolver = PolicyResolver::new(ConflictPolicy::Overwrite);
    let mut progress = NullProgress;
    let mut ctx = OpContext::new(
        OpId(3),
        CancelToken::default(),
        &mut resolver,
        &mut progress,
    )
    .with_passwords(passwords);
    extract(
        ExtractRequest {
            archive,
            destination,
            entries: None,
            conflict: ConflictPolicy::Overwrite,
        },
        &mut ctx,
    )
}

fn write_zipcrypto(path: &Path, name: &str, data: &[u8], password: &[u8]) {
    use zip::unstable::write::FileOptionsExt;
    let file = fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file(
        name,
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .with_deprecated_encryption(password)
            .unwrap(),
    )
    .unwrap();
    zip.write_all(data).unwrap();
    zip.finish().unwrap();
}

fn write_zip_aes(path: &Path, name: &str, data: &[u8], password: &str) {
    let file = fs::File::create(path).unwrap();
    let mut zip = zip::ZipWriter::new(file);
    zip.start_file(
        name,
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .with_aes_encryption(zip::AesMode::Aes256, password),
    )
    .unwrap();
    zip.write_all(data).unwrap();
    zip.finish().unwrap();
}

fn write_7z_encrypted(path: &Path, name: &str, data: &[u8], password: &str) {
    let folder = path.with_extension("src");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(name), data).unwrap();
    let dest = fs::File::create(path).unwrap();
    sevenz_rust2::compress_encrypted(
        folder.join(name),
        dest,
        sevenz_rust2::Password::new(password),
    )
    .unwrap();
}

fn write_rar_encrypted(path: &Path, name: &str, data: &[u8], password: &[u8], headers: bool) {
    let mut builder = rars::Builder::new(rars::ArchiveVersion::Rar50)
        .password(Some(password.to_vec()))
        .header_encryption(headers);
    builder
        .add_bytes(name.as_bytes().to_vec(), data.to_vec(), None, None)
        .unwrap();
    builder.write_to_path(path, None).unwrap();
}

#[test]
fn password_protected_archives_ask_and_extract() {
    let tmp = tempfile::tempdir().unwrap();
    let cases = [
        ("secret.zip", "zipcrypto"),
        ("aes.zip", "aes"),
        ("secret.7z", "7z"),
        ("secret.rar", "rar"),
        ("headers.rar", "rar-headers"),
    ];
    for (name, kind) in cases {
        let archive = tmp.path().join(name);
        match kind {
            "zipcrypto" => write_zipcrypto(&archive, "note.txt", b"hidden zip", b"open-sesame"),
            "aes" => write_zip_aes(&archive, "note.txt", b"hidden aes", "open-sesame"),
            "7z" => write_7z_encrypted(&archive, "note.txt", b"hidden 7z", "open-sesame"),
            "rar" => {
                write_rar_encrypted(&archive, "note.txt", b"hidden rar", b"open-sesame", false)
            }
            "rar-headers" => write_rar_encrypted(
                &archive,
                "note.txt",
                b"hidden headers",
                b"open-sesame",
                true,
            ),
            _ => unreachable!(),
        }
        let dest = tmp.path().join(format!("{name}-out"));
        fs::create_dir_all(&dest).unwrap();
        let mut passwords = ScriptedPasswords::new(["wrong", "open-sesame"]);
        let outcome = run_extract_with_passwords(archive.clone(), dest.clone(), &mut passwords);
        assert_eq!(
            outcome.status,
            OpStatus::Completed,
            "{name}: {:?}",
            outcome.errors
        );
        assert!(
            passwords.asked.len() >= 2,
            "{name} should ask again after a wrong password: {:?}",
            passwords.asked
        );
        let extracted = fs::read(dest.join("note.txt")).unwrap();
        assert!(
            extracted.starts_with(b"hidden"),
            "{name}: {:?}",
            String::from_utf8_lossy(&extracted)
        );
    }
}

#[test]
fn cancelling_the_password_prompt_extracts_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("secret.zip");
    write_zipcrypto(&archive, "note.txt", b"hidden zip", b"open-sesame");
    let dest = tmp.path().join("out");
    fs::create_dir_all(&dest).unwrap();
    let mut passwords = ScriptedPasswords::default();
    let outcome = run_extract_with_passwords(archive, dest.clone(), &mut passwords);
    assert_eq!(outcome.status, OpStatus::Cancelled);
    assert!(!dest.join("note.txt").exists());
}

#[test]
fn listing_a_header_encrypted_rar_needs_the_password() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("headers.rar");
    write_rar_encrypted(
        &archive,
        "note.txt",
        b"hidden headers",
        b"open-sesame",
        true,
    );
    let cancel = || false;
    let denied = crate::archive::list::list_dir(&archive, Path::new(""), true, &cancel);
    assert!(matches!(
        denied,
        Err(crate::archive::ArchiveError::PasswordRequired { .. }
            | crate::archive::ArchiveError::WrongPassword { .. })
    ));
    let listed = crate::archive::list::list_dir_with(
        &archive,
        Path::new(""),
        true,
        Some(&crate::archive::password::ArchivePassword::new(
            "open-sesame",
        )),
        &cancel,
    )
    .unwrap();
    assert!(listed.iter().any(|entry| entry.name() == "note.txt"));
}

fn extract_protected(
    archive: &Path,
    destination: &Path,
    passwords: &[&str],
    decision: ConflictDecision,
) -> (crate::events::OpOutcome, usize, usize) {
    let mut passwords = ScriptedPasswords::new(passwords.iter().copied());
    let mut resolver = Counting(decision, 0);
    let mut progress = NullProgress;
    let mut ctx = OpContext::new(
        OpId(4),
        CancelToken::default(),
        &mut resolver,
        &mut progress,
    )
    .with_passwords(&mut passwords);
    let outcome = extract(
        ExtractRequest {
            archive: archive.to_path_buf(),
            destination: destination.to_path_buf(),
            entries: None,
            conflict: ConflictPolicy::Ask,
        },
        &mut ctx,
    );
    drop(ctx);
    (outcome, passwords.asked.len(), resolver.1)
}

/// Gives the same answer every time and counts the questions.
struct Counting(ConflictDecision, usize);

impl crate::fsops::ConflictResolver for Counting {
    fn decide(
        &mut self,
        _: &crate::events::OpConflict,
        _: &CancelToken,
    ) -> crate::fsops::ConflictAnswer {
        self.1 += 1;
        crate::fsops::ConflictAnswer::once(self.0)
    }
}

#[test]
fn a_protected_file_asks_about_its_conflict_once() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["s.zip", "s.7z", "s.rar"] {
        let archive = tmp.path().join(name);
        match name {
            "s.zip" => write_zip_aes(&archive, "note.txt", b"new", "ok"),
            "s.7z" => write_7z_encrypted(&archive, "note.txt", b"new", "ok"),
            _ => write_rar_encrypted(&archive, "note.txt", b"new", b"ok", false),
        }
        for (decision, files) in [
            (ConflictDecision::Overwrite, 1),
            (ConflictDecision::KeepBoth, 2),
        ] {
            let out = tmp.path().join(format!("{name}-{files}"));
            fs::create_dir_all(&out).unwrap();
            fs::write(out.join("note.txt"), b"old").unwrap();
            let (outcome, asked, conflicts) =
                extract_protected(&archive, &out, &["bad", "ok"], decision);
            assert_eq!(outcome.status, OpStatus::Completed, "{name}");
            assert!(outcome.errors.is_empty(), "{name}: {:?}", outcome.errors);
            assert_eq!((asked, conflicts), (2, 1), "{name} {decision:?}");
            assert_eq!(fs::read_dir(&out).unwrap().count(), files, "{name}");
        }
    }
}

#[test]
fn a_failure_in_a_folder_named_passwords_asks_for_none() {
    let tmp = tempfile::tempdir().unwrap();
    let plain = tmp.path().join("plain.rar");
    let mut builder = rars::Builder::new(rars::ArchiveVersion::Rar50);
    builder
        .add_bytes(b"note.txt".to_vec(), b"plain".to_vec(), None, None)
        .unwrap();
    builder.write_to_path(&plain, None).unwrap();
    let locked = tmp.path().join("locked.zip");
    write_zip_aes(&locked, "note.txt", b"new", "ok");
    for (expected, archive) in [&plain, &locked].into_iter().enumerate() {
        let out = tmp.path().join(format!("passwords-{expected}"));
        // A folder in the way: the file cannot be written.
        fs::create_dir_all(out.join("note.txt")).unwrap();
        let (outcome, asked, _) =
            extract_protected(archive, &out, &["ok", "ok"], ConflictDecision::Overwrite);
        assert_eq!(asked, expected);
        assert_eq!(outcome.errors.len(), 1, "{:?}", outcome.errors);
    }
}

/// A password that the one-byte check of ZipCrypto lets through.
fn slips_through(archive: &Path) -> String {
    let mut zip = zip::ZipArchive::new(fs::File::open(archive).unwrap()).unwrap();
    (0..100_000)
        .map(|at| format!("bad{at}"))
        .find(|password| zip.by_index_decrypt(0, password.as_bytes()).is_ok())
        .unwrap()
}

#[test]
fn a_wrong_zip_password_found_by_the_checksum_asks_again() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("old.zip");
    write_zipcrypto(&archive, "note.txt", b"hidden zip", b"ok");
    let wrong = slips_through(&archive);
    let out = tmp.path().join("out");
    let (outcome, asked, _) =
        extract_protected(&archive, &out, &[&wrong, "ok"], ConflictDecision::Cancel);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!(asked, 2);
    assert_eq!(fs::read(out.join("note.txt")).unwrap(), b"hidden zip");

    // The same one twice: the file is taken for damaged instead of asking for ever.
    let out = tmp.path().join("damaged");
    let (outcome, asked, _) = extract_protected(
        &archive,
        &out,
        &[wrong.as_str(); 5],
        ConflictDecision::Cancel,
    );
    assert_eq!((outcome.status, asked), (OpStatus::Failed, 2));
    assert!(!out.join("note.txt").exists());
}

#[test]
fn opening_a_protected_file_tells_a_wrong_password() {
    let tmp = tempfile::tempdir().unwrap();
    let body = vec![7u8; 100_000];
    for name in ["s.zip", "s.7z", "s.rar"] {
        let archive = tmp.path().join(name);
        let mut wrong = "bad".to_owned();
        match name {
            "s.zip" => {
                write_zipcrypto(&archive, "note.txt", &body, b"ok");
                wrong = slips_through(&archive);
            }
            "s.7z" => write_7z_encrypted(&archive, "note.txt", &body, "ok"),
            _ => write_rar_encrypted(&archive, "note.txt", &body, b"ok", false),
        }
        let open = |password: Option<&str>| {
            crate::archive::extract_entry_to_cache_with(
                &archive,
                Path::new("note.txt"),
                &tmp.path().join("cache"),
                password
                    .map(crate::archive::password::ArchivePassword::new)
                    .as_ref(),
                &|| false,
            )
        };
        for password in [None, Some(wrong.as_str())] {
            let result = open(password);
            assert!(
                matches!(result, Err(crate::FsError::PasswordRequired { .. })),
                "{name}: {result:?}"
            );
        }
        assert_eq!(fs::read(open(Some("ok")).unwrap()).unwrap(), body, "{name}");
    }
}

#[test]
fn an_encrypted_zip_link_asks_for_the_password() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("link.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    let options =
        zip::write::SimpleFileOptions::default().with_aes_encryption(zip::AesMode::Aes256, "ok");
    zip.add_symlink("link", "note.txt", options).unwrap();
    zip.start_file("note.txt", options).unwrap();
    zip.write_all(b"x").unwrap();
    zip.finish().unwrap();
    let out = tmp.path().join("out");
    let (outcome, asked, _) =
        extract_protected(&archive, &out, &["bad", "ok"], ConflictDecision::Cancel);
    assert_eq!(asked, 2);
    assert!(out.join("note.txt").is_file());
    // Windows may not let this user create links, but it must not be a matter of passwords.
    let message = format!("{:?}", outcome.errors).to_lowercase();
    assert!(!message.contains("password"), "{message}");
    #[cfg(unix)]
    assert_eq!(
        fs::read_link(out.join("link")).unwrap(),
        Path::new("note.txt")
    );
}

#[test]
fn another_password_does_not_repeat_what_was_extracted() {
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("mixed.7z");
    let mut writer = sevenz_rust2::ArchiveWriter::create(&archive).unwrap();
    writer.set_encrypt_header(false);
    let file = sevenz_rust2::ArchiveEntry::new_file;
    writer
        .push_archive_entry(file("a.txt"), Some(&[1u8; 5000][..]))
        .unwrap();
    let password = sevenz_rust2::Password::new("ok");
    writer.set_content_methods(vec![
        sevenz_rust2::encoder_options::AesEncoderOptions::new(password).into(),
        sevenz_rust2::EncoderMethod::LZMA2.into(),
    ]);
    writer
        .push_archive_entry(file("b.txt"), Some(&[7u8; 5000][..]))
        .unwrap();
    writer.finish().unwrap();
    let names: Vec<_> = sevenz_rust2::Archive::open(&archive).unwrap().files;
    assert_eq!(names[0].name(), "a.txt", "the plain file goes first");
    let out = tmp.path().join("out");
    let (outcome, asked, conflicts) =
        extract_protected(&archive, &out, &["bad", "ok"], ConflictDecision::KeepBoth);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!((asked, conflicts), (2, 0));
    assert_eq!(outcome.status, OpStatus::Completed);
    assert_eq!(fs::read_dir(&out).unwrap().count(), 2);
}

#[test]
fn cancelling_the_password_leaves_the_destination_as_it_was() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["s.zip", "s.rar"] {
        let archive = tmp.path().join(name);
        if name == "s.zip" {
            write_zip_aes(&archive, "dir/note.txt", b"new", "ok");
        } else {
            let mut builder = rars::Builder::new(rars::ArchiveVersion::Rar50)
                .password(Some(b"ok".to_vec()))
                .header_encryption(false);
            builder
                .add_directory(b"empty".to_vec(), None, None)
                .unwrap();
            builder
                .add_bytes(b"dir/note.txt".to_vec(), b"new".to_vec(), None, None)
                .unwrap();
            builder.write_to_path(&archive, None).unwrap();
        }
        let out = tmp.path().join(format!("{name}-out"));
        let (outcome, asked, conflicts) =
            extract_protected(&archive, &out, &[], ConflictDecision::RenameExisting);
        assert_eq!(outcome.status, OpStatus::Cancelled, "{name}");
        assert_eq!((asked, conflicts), (1, 0), "{name}");
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0, "{name}");
    }
    // A wrong password does not move what was there either, even one that only the checksum
    // gives away.
    let old = tmp.path().join("old.zip");
    write_zipcrypto(&old, "dir/note.txt", b"new", b"ok");
    let sly = slips_through(&old);
    for (archive, wrong) in [(tmp.path().join("s.zip"), "bad"), (old, sly.as_str())] {
        let out = archive.with_extension("kept");
        fs::create_dir_all(out.join("dir")).unwrap();
        fs::write(out.join("dir/note.txt"), b"old").unwrap();
        let (outcome, asked, conflicts) =
            extract_protected(&archive, &out, &[wrong], ConflictDecision::RenameExisting);
        assert_eq!(outcome.status, OpStatus::Cancelled);
        assert_eq!((asked, conflicts), (2, 0));
        assert_eq!(fs::read(out.join("dir/note.txt")).unwrap(), b"old");
    }
}

#[test]
fn folders_and_empty_files_do_not_mix_up_what_is_encrypted_in_a_7z() {
    use sevenz_rust2::ArchiveEntry;
    let tmp = tempfile::tempdir().unwrap();
    let archive = tmp.path().join("mixed.7z");
    let mut writer = sevenz_rust2::ArchiveWriter::create(&archive).unwrap();
    writer.set_encrypt_header(false);
    let nothing = None::<&[u8]>;
    for round in ["plain", "secret"] {
        writer
            .push_archive_entry(
                ArchiveEntry::new_directory(&format!("{round}-dir")),
                nothing,
            )
            .unwrap();
        writer
            .push_archive_entry(ArchiveEntry::new_file(&format!("{round}-empty")), nothing)
            .unwrap();
        writer
            .push_archive_entry(ArchiveEntry::new_file(round), Some(&[7u8; 5000][..]))
            .unwrap();
        let password = sevenz_rust2::Password::new("ok");
        writer.set_content_methods(vec![
            sevenz_rust2::encoder_options::AesEncoderOptions::new(password).into(),
            sevenz_rust2::EncoderMethod::LZMA2.into(),
        ]);
    }
    writer.finish().unwrap();
    let out = tmp.path().join("out");
    let (outcome, asked, conflicts) =
        extract_protected(&archive, &out, &["bad", "ok"], ConflictDecision::KeepBoth);
    assert!(outcome.errors.is_empty(), "{:?}", outcome.errors);
    assert_eq!((asked, conflicts), (2, 0));
    assert_eq!(fs::read_dir(&out).unwrap().count(), 6);
}

#[test]
fn the_same_password_twice_stops_asking() {
    use crate::archive::password::with_password;
    let path = Path::new("a.zip");
    let refuse = |_: Option<&crate::archive::password::ArchivePassword>| {
        Err::<(), _>(crate::FsError::PasswordRequired {
            path: path.to_path_buf(),
        })
    };
    let mut passwords = ScriptedPasswords::new(["one", "two", "two", "two"]);
    let result = with_password(&mut passwords, path, None, refuse);
    assert!(
        matches!(result, Err(crate::FsError::Io { .. })),
        "{result:?}"
    );
    let wrong: Vec<bool> = passwords.asked.iter().map(|(_, wrong)| *wrong).collect();
    assert_eq!(wrong, [false, true, true]);
}

#[test]
fn encrypted_names_already_read_still_need_the_password() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["names.rar", "names.7z"] {
        let archive = tmp.path().join(name);
        if name == "names.rar" {
            write_rar_encrypted(&archive, "note.txt", b"x", b"ok", true);
        } else {
            write_7z_encrypted(&archive, "note.txt", b"x", "ok");
        }
        let list = |password: Option<&str>| {
            let password = password.map(crate::archive::password::ArchivePassword::new);
            let inner = Path::new("");
            crate::archive::list_dir_with(&archive, inner, true, password.as_ref(), &|| false)
        };
        assert_eq!(list(Some("ok")).unwrap().len(), 1, "{name}");
        for password in [None, Some("bad")] {
            let result = list(password);
            assert!(
                matches!(result, Err(crate::FsError::PasswordRequired { .. })),
                "{name}: {result:?}"
            );
        }
        assert_eq!(list(Some("ok")).unwrap().len(), 1, "{name}");
    }
}
