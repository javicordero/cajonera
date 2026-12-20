#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::{Command, Output};

fn preview(kind: &str, path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cajonera"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .args(["--cajonera-preview-worker", kind])
        .arg(path)
        .output()
        .unwrap()
}

#[test]
fn preview_worker_needs_no_display_and_rejects_bad_sources() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let image = root.join("../../assets/icons/png/cajonera-256.png");
    let text = root.join("Cargo.toml");
    let output = preview("128", &image);
    assert!(output.status.success());
    assert_eq!(
        cajonera_core::thumb::png_dimensions(&output.stdout, cajonera_core::ThumbClass::Px128),
        Some((128, 128))
    );
    assert_eq!(preview("text", &text).stdout, std::fs::read(&text).unwrap());
    assert!(preview("text", &image).stdout.is_empty());
    let bad = preview("128", &text);
    assert!(!bad.status.success());
    assert!(bad.stdout.is_empty());
    assert!(
        !preview("text", &root.join("missing-preview-fixture"))
            .status
            .success()
    );
}
