//! Updates are opt-in and limited to a per-user Developer ID signed bundle.
use crate::{
    Config,
    install::boot,
    release::{Release, Result},
};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::Command,
};

fn bundle_name() -> Option<&'static str> {
    let name = option_env!("RUNE_UPDATE_MAC_BUNDLE")?;
    let team = option_env!("RUNE_UPDATE_MAC_TEAM")?;
    (team.len() == 10
        && team
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && name.ends_with(".app")
        && name.len() > 4
        && !name.contains('/'))
    .then_some(name)
}

pub(crate) fn executable(folder: &Path, app: &str) -> Option<PathBuf> {
    let exe = folder.join(bundle_name()?).join("Contents/MacOS").join(app);
    (exe.canonicalize().ok()? == exe).then_some(exe)
}

fn plist(bundle: &Path, key: &str) -> Result<String> {
    let result = Command::new("/usr/bin/plutil")
        .args(["-extract", key, "raw", "-o", "-"])
        .arg(bundle.join("Contents/Info.plist"))
        .output()?;
    if !result.status.success() {
        return Err("invalid bundle metadata".into());
    }
    Ok(String::from_utf8(result.stdout)?.trim().to_owned())
}

fn verify(bundle: &Path, app: &str, version: &str) -> Result<String> {
    let team = option_env!("RUNE_UPDATE_MAC_TEAM").ok_or("missing signing team")?;
    let requirement = format!(
        "anchor apple generic and certificate leaf[subject.OU] = \"{team}\" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"
    );
    let exe = bundle.join("Contents/MacOS").join(app);
    if exe.canonicalize()? != exe
        || !exe.is_file()
        || !Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "--deep", "-R", &requirement])
            .arg(bundle)
            .status()?
            .success()
        || plist(bundle, "CFBundleExecutable")? != app
        || plist(bundle, "CFBundleShortVersionString")? != version
    {
        return Err("unexpected macOS application or signature".into());
    }
    plist(bundle, "CFBundleIdentifier")
}

fn exchange(a: &Path, b: &Path) -> Result<()> {
    renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE)?;
    Ok(())
}

pub(crate) fn install(c: &Config, release: &Release, instances: File, restart: bool) -> Result<()> {
    let current = c.exe.ancestors().nth(3).ok_or("invalid bundle path")?;
    let id = verify(current, c.app, &c.version.to_string())?;
    let stage = tempfile::tempdir_in(&c.dir)?;
    let archive = stage.path().join("update.zip");
    fs::copy(c.file("payload"), &archive)?;
    release.verify(&archive)?;
    let next = stage
        .path()
        .join(bundle_name().ok_or("missing bundle name")?);
    if !Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(&archive)
        .arg(stage.path())
        .status()?
        .success()
        || verify(&next, c.app, &release.version.to_string())? != id
        || !Command::new("/usr/sbin/spctl")
            .args(["--assess", "--type", "execute"])
            .arg(&next)
            .status()?
            .success()
    {
        return Err("macOS rejected the update".into());
    }
    exchange(current, &next)?;
    // Preserve the old app even if unlocking or rollback fails.
    let backup = stage.keep();
    drop(instances);
    if restart && let Err(error) = boot(c) {
        exchange(current, &next)?;
        let _ = fs::remove_file(c.file("manifest"));
        let _ = fs::remove_dir_all(backup);
        Command::new(&c.exe).spawn()?;
        return Err(error);
    }
    let _ = fs::remove_dir_all(backup);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundle_exchange_can_roll_back_without_mixing_resources() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("Current.app");
        let b = root.path().join("Next.app");
        for (dir, version) in [(&a, "old"), (&b, "new")] {
            fs::create_dir(dir).unwrap();
            fs::write(dir.join("resource"), version).unwrap();
        }
        for expected in ["new", "old"] {
            exchange(&a, &b).unwrap();
            assert_eq!(fs::read_to_string(a.join("resource")).unwrap(), expected);
        }
    }
}
