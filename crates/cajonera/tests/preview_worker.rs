//! The program as a preview worker, driven by the same pool the app uses.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use cajonera_core::ThumbClass;
use cajonera_core::preview::MAX_SHOWN_TEXT_BYTES;
use cajonera_core::thumb::png_dimensions;
use cajonera_core::worker_pool::{Pool, PoolLimits, Reply};

// As in `src/preview_worker.rs`.
const FLAG: &str = "--cajonera-preview-worker";
const PROTOCOL: &str = "3";
const TEXT: u8 = 0;
const PX_128: u8 = 1;

fn pool() -> Pool {
    Pool::new(
        PathBuf::from(env!("CARGO_BIN_EXE_cajonera")),
        vec![FLAG.into(), PROTOCOL.into()],
        PoolLimits {
            request: Duration::from_secs(60),
            cancel_grace: Duration::from_millis(50),
            idle: Duration::from_secs(60),
            kept: 1,
            processes: 1,
        },
    )
}

fn pdf(width: u32, height: u32) -> String {
    // No cross-reference table: the reader has to repair it.
    format!(
        "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
         3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] >>\nendobj\n\
         trailer\n<< /Root 1 0 R >>\n%%EOF\n"
    )
}

#[test]
fn one_worker_answers_good_and_bad_sources() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let image = root.join("../../assets/icons/png/cajonera-256.png");
    let text = root.join("Cargo.toml");
    let dir = tempfile::tempdir().unwrap();
    let page = dir.path().join("página.pdf");
    std::fs::write(&page, pdf(200, 400)).unwrap();

    let long = dir.path().join("long.txt");
    std::fs::write(&long, "x".repeat(MAX_SHOWN_TEXT_BYTES + 1)).unwrap();

    let pool = pool();
    // One process at most, so a worker that ended would make the next request fail or start
    // over; either way each answer has to be the right one.
    let ask = |kind: u8, path: &Path| -> Reply { pool.request(kind, path, &|| false).unwrap() };
    let size = |reply: &Reply| png_dimensions(&reply.bytes, ThumbClass::Px128);
    for _ in 0..3 {
        assert_eq!(size(&ask(PX_128, &image)), Some((128, 128)));
        let whole = [&[0], std::fs::read(&text).unwrap().as_slice()].concat();
        assert_eq!(ask(TEXT, &text).bytes, whole);
        let cut = ask(TEXT, &long).bytes;
        assert_eq!((cut[0], cut.len()), (1, MAX_SHOWN_TEXT_BYTES + 1));
        assert_eq!(ask(TEXT, &image).bytes, b"");
        assert_eq!(size(&ask(PX_128, &page)), Some((64, 128)));
        let bad = ask(PX_128, &text);
        assert_ne!(bad.status, 0);
        assert_eq!(bad.bytes, b"");
        assert_ne!(ask(TEXT, &root.join("missing-preview-fixture")).status, 0);
        assert_ne!(ask(200, &image).status, 0, "an unknown kind");
        assert_eq!(pool.processes(), 1);
    }
}

#[test]
fn a_worker_needs_no_display_and_refuses_another_protocol() {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_cajonera"))
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .args(args)
            .output()
            .unwrap()
    };
    // Standard input is empty: a worker with nothing to do ends well.
    assert!(run(&[FLAG, PROTOCOL]).status.success());
    // What the version before the pool passed.
    assert_eq!(run(&[FLAG, "128", "x.png"]).status.code(), Some(2));
    assert_eq!(run(&[FLAG]).status.code(), Some(2));
}
