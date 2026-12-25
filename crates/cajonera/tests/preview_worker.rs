#![cfg(any(target_os = "linux", windows))]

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
    // No cross-reference table: the reader has to repair it.
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("página.pdf");
    std::fs::write(
        &pdf,
        "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
         2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
         3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 400] >>\nendobj\n\
         trailer\n<< /Root 1 0 R >>\n%%EOF\n",
    )
    .unwrap();
    let page = preview("128", &pdf);
    assert!(page.status.success());
    assert_eq!(
        cajonera_core::thumb::png_dimensions(&page.stdout, cajonera_core::ThumbClass::Px128),
        Some((64, 128))
    );
    let bad = preview("128", &text);
    assert!(!bad.status.success());
    assert!(bad.stdout.is_empty());
    assert!(
        !preview("text", &root.join("missing-preview-fixture"))
            .status
            .success()
    );
}
