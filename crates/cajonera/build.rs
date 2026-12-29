use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../packaging/windows/cajonera.rc");
    println!("cargo:rerun-if-changed=../../packaging/windows/cajonera.ico");
    // `rust_i18n::i18n!` embeds the catalogs without telling Cargo that it read them.
    println!("cargo:rerun-if-changed=../../locales");
    println!("cargo:rerun-if-env-changed=RC");
    // Rune's debug layout can exceed the 1 MiB default Windows main stack.
    // Reserve address space only; stack pages are committed on demand.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let flag = if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            "/STACK:16777216"
        } else {
            "-Wl,--stack,16777216"
        };
        println!("cargo:rustc-link-arg-bin=cajonera={flag}");
    }
    embed_windows_icon();
}

/// Embeds the product icon in the Windows executable on MSVC targets.
///
/// Finds `rc.exe` (`RC`, `PATH` or the Windows SDK), compiles
/// `packaging/windows/cajonera.rc` and passes the `.res` to the linker.
/// Without an SDK it warns and the build continues without an icon; Linux
/// never depends on this resource.
fn embed_windows_icon() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let rc_dir = manifest.join("../..").join("packaging").join("windows");
    let rc_file = rc_dir.join("cajonera.rc");
    if !rc_file.is_file() {
        println!(
            "cargo:warning={} not found; the executable gets no icon",
            rc_file.display()
        );
        return;
    }
    let Some(rc) = find_rc() else {
        println!("cargo:warning=rc.exe not found (Windows SDK); the executable gets no icon");
        return;
    };
    let res = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("cajonera.res");
    let status = Command::new(&rc)
        .current_dir(&rc_dir)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res)
        .arg("cajonera.rc")
        .status();
    match status {
        Ok(status) if status.success() && res.is_file() => {
            println!("cargo:rustc-link-arg={}", res.display());
        }
        Ok(status) => println!(
            "cargo:warning={} exited with {status}; the executable gets no icon",
            rc.display()
        ),
        Err(error) => println!(
            "cargo:warning=could not run {}: {error}; the executable gets no icon",
            rc.display()
        ),
    }
}

/// `rc.exe` from the environment, `PATH` or the installed Windows SDK.
fn find_rc() -> Option<PathBuf> {
    if let Some(rc) = env::var_os("RC") {
        let rc = PathBuf::from(rc);
        if rc.is_file() {
            return Some(rc);
        }
    }
    if let Some(path) = env::var_os("PATH") {
        for dir in env::split_paths(&path) {
            let candidate = dir.join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let sdk_root = env::var_os("WindowsSdkDir")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("ProgramFiles(x86)")
                .map(|base| PathBuf::from(base).join("Windows Kits").join("10"))
        })?;
    find_sdk_rc(&sdk_root.join("bin"))
}

fn find_sdk_rc(bin: &Path) -> Option<PathBuf> {
    let mut versions: Vec<PathBuf> = std::fs::read_dir(bin)
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    versions.sort();
    for version in versions.iter().rev() {
        for arch in ["x64", "x86"] {
            let candidate = version.join(arch).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
