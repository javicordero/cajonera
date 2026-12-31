use crate::release::fingerprint;
use crate::{Config, lockfile, release::Result};
use std::{
    fs,
    process::Command,
    thread,
    time::{Duration, Instant},
};

pub(crate) fn apply(c: &Config, restart: bool) -> Result<()> {
    let worker = lockfile(&c.file("worker"))?;
    worker.try_lock()?;
    let r = c.read_release()?;
    if r.version <= c.version {
        return Err("refusing downgrade".into());
    }
    let instances = lockfile(&c.file("instances"))?;
    let deadline = Instant::now() + Duration::from_secs(30);
    while instances.try_lock().is_err() {
        if Instant::now() >= deadline {
            return Err("another instance is open".into());
        }
        thread::sleep(Duration::from_millis(100));
    }
    // A second instance may have updated the installation while we waited.
    if fingerprint(&c.exe)? != fingerprint(&c.helper())? {
        return Err("installation changed".into());
    }
    #[cfg(target_os = "macos")]
    crate::macos::install(c, &r, instances, restart)?;
    #[cfg(not(target_os = "macos"))]
    {
        let next = c.file("next");
        let previous = c.file("previous");
        fs::copy(c.file("payload"), &next)?;
        r.verify(&next)?;
        fs::OpenOptions::new().write(true).open(&next)?.sync_all()?;
        // Keep an independent backup until the new main window reports readiness.
        fs::copy(&c.exe, &previous)?;
        fs::OpenOptions::new()
            .write(true)
            .open(&previous)?
            .sync_all()?;
        let mut paused = Paused::new();
        fs::rename(next, &c.exe)?;
        instances.unlock()?;
        if restart && let Err(error) = boot(c) {
            paused = paused.again();
            fs::rename(&previous, &c.exe)?;
            drop(paused);
            let _ = fs::remove_file(c.file("manifest"));
            Command::new(&c.exe).spawn()?;
            return Err(error);
        }
        let _ = fs::remove_file(previous);
    }
    let _ = fs::remove_file(c.file("payload"));
    let _ = fs::remove_file(c.file("manifest"));
    Ok(())
}
/// Keeps the resident process of the application closed until it goes.
#[cfg(not(target_os = "macos"))]
struct Paused;

#[cfg(not(target_os = "macos"))]
impl Paused {
    fn new() -> Self {
        Self.again()
    }
    /// The new version may have started it.
    fn again(self) -> Self {
        if let Some((pause, _)) = crate::ON_REPLACE.get() {
            pause();
        }
        self
    }
}

#[cfg(not(target_os = "macos"))]
impl Drop for Paused {
    fn drop(&mut self) {
        if let Some((_, resume)) = crate::ON_REPLACE.get() {
            resume();
        }
    }
}

pub(crate) fn boot(c: &Config) -> Result<()> {
    let marker = c.file("booted");
    let _ = fs::remove_file(&marker);
    let mut child = Command::new(&c.exe).env("RUNE_UPDATE_BOOT", "1").spawn()?;
    let expected = child.id().to_string();
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if child.try_wait()?.is_some() {
            return Err("new version exited before first frame".into());
        }
        if fs::read_to_string(&marker).ok().as_ref() == Some(&expected) {
            let _ = fs::remove_file(marker);
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    child.wait()?;
    Err("first frame timed out".into())
}
