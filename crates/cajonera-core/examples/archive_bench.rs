//! Time compressing a folder and extracting the result, per format and level.
//!
//! `cargo run --release -p cajonera-core --example archive_bench -- <folder> <scratch dir> [formats] [levels]`
//!
//! `formats` and `levels` are comma-separated names, all of them by default. Everything is
//! written to a new folder inside the scratch directory, which is removed at the end.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use cajonera_core::archive::{
    CompressFormat, CompressRequest, CompressionLevel, ExtractRequest, compress, extract,
};
use cajonera_core::events::{ConflictPolicy, OpOutcome, OpProgress, OpStatus};
use cajonera_core::fsops::{OpContext, PolicyResolver, ProgressSink};
use cajonera_core::ids::{CancelToken, OpId};

struct Quiet;

impl ProgressSink for Quiet {
    fn progress(&mut self, _progress: OpProgress) {}
}

fn run(work: impl FnOnce(&mut OpContext<'_>) -> OpOutcome) -> OpOutcome {
    let mut resolver = PolicyResolver::new(ConflictPolicy::Overwrite);
    let mut progress = Quiet;
    let mut ctx = OpContext::new(
        OpId(1),
        CancelToken::default(),
        &mut resolver,
        &mut progress,
    );
    let outcome = work(&mut ctx);
    assert_eq!(outcome.status, OpStatus::Completed, "{:?}", outcome.errors);
    outcome
}

fn chosen<T: Copy>(arg: Option<String>, all: &[T], name: impl Fn(T) -> &'static str) -> Vec<T> {
    all.iter()
        .copied()
        .filter(|item| {
            arg.as_deref()
                .is_none_or(|names| names.split(',').any(|wanted| wanted == name(*item)))
        })
        .collect()
}

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(folder), Some(scratch)) = (args.next(), args.next()) else {
        eprintln!("usage: archive_bench <folder> <scratch dir> [formats] [levels]");
        std::process::exit(2);
    };
    let folder = PathBuf::from(folder);
    let formats = chosen(args.next(), CompressFormat::ALL, CompressFormat::name);
    let levels = chosen(args.next(), CompressionLevel::ALL, CompressionLevel::name);
    let work = Path::new(&scratch).join(format!("archive-bench-{}", std::process::id()));
    std::fs::create_dir(&work)?;

    println!("format   level    compress s   MB/s   size MB open s   extract s   MB/s");
    for &format in &formats {
        for &level in &levels {
            let archive = work.join(format!("{}.{}", level.name(), format.extension()));
            let started = Instant::now();
            let made = run(|ctx| {
                compress(
                    CompressRequest {
                        sources: vec![folder.clone()],
                        destination: archive.clone(),
                        format,
                        level,
                        conflict: ConflictPolicy::Overwrite,
                    },
                    ctx,
                )
            });
            let packing = started.elapsed().as_secs_f64();
            let megabytes = made.bytes_done as f64 / 1e6;
            let out = work.join("out");
            // An antivirus looks at the new archive when it is first opened.
            let started = Instant::now();
            std::fs::File::open(&archive)?.read_exact(&mut [0])?;
            let opening = started.elapsed().as_secs_f64();
            let started = Instant::now();
            let done = run(|ctx| {
                extract(
                    ExtractRequest {
                        archive: archive.clone(),
                        destination: out.clone(),
                        entries: None,
                        conflict: ConflictPolicy::Overwrite,
                    },
                    ctx,
                )
            });
            let unpacking = started.elapsed().as_secs_f64();
            assert_eq!(
                (done.files_done, done.bytes_done),
                (made.files_done, made.bytes_done)
            );
            println!(
                "{:<8} {:<8} {packing:>10.2} {:>6.0} {:>9.1} {opening:>6.2} {unpacking:>11.2} {:>6.0}",
                format.name(),
                level.name(),
                megabytes / packing,
                std::fs::metadata(&archive)?.len() as f64 / 1e6,
                megabytes / unpacking,
            );
            std::fs::remove_dir_all(&out)?;
            std::fs::remove_file(&archive)?;
        }
    }
    std::fs::remove_dir(&work)
}
