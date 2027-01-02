//! End-to-end Secret Folders checks through the real core command
//! pipeline, in a fully temporary environment: the key, database,
//! VMK envelope and cache all live under a temp directory, never in
//! the user's home.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cajonera_core::ids::{Generation, OpId, PaneId, SearchId};
use cajonera_core::{Command, Config, CoreHandle, SecretPassword, UiEvent, Wake};

struct NoopWake;
impl Wake for NoopWake {
    fn wake(&self) {}
}

const WAIT: Duration = Duration::from_secs(180);

fn wait_for(
    core: &CoreHandle,
    mut seen: Vec<UiEvent>,
    mut done: impl FnMut(&UiEvent) -> bool,
) -> Vec<UiEvent> {
    let deadline = Instant::now() + WAIT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for event; saw {seen:?}"
        );
        match core.events.recv_timeout(remaining) {
            Ok(event) => {
                let finished = done(&event);
                seen.push(event);
                if finished {
                    return seen;
                }
            }
            Err(error) => panic!("waiting for core event failed: {error}; saw {seen:?}"),
        }
    }
}

fn any_event(seen: &[UiEvent], mut pred: impl FnMut(&UiEvent) -> bool) -> bool {
    seen.iter().any(&mut pred)
}

#[test]
fn secret_folder_lifecycle_through_core_commands() {
    let dir = tempfile::tempdir().unwrap();
    let key = dir.path().join("cajonera/cajonera_rsa_key");
    let cache = dir.path().join("cache");
    let vault = dir.path().join("vault");
    fs::create_dir_all(vault.join("sub")).unwrap();
    fs::write(vault.join("notes.txt"), b"hello secret\n").unwrap();
    fs::write(vault.join("sub/clip.mp4"), b"video-bytes").unwrap();

    let config = Config {
        cache_dir: Some(cache.clone()),
        secret_key_path: Some(key.clone()),
        ..Default::default()
    };
    let mut core = CoreHandle::start(config, Arc::new(NoopWake)).expect("core starts");
    // Fake installed application discoverable via XDG_DATA_HOME.
    // Set before the core starts: desktop discovery may cache paths.
    #[cfg(not(windows))]
    {
        let data_home = dir.path().join("datahome");
        let apps_dir = data_home.join("applications");
        fs::create_dir_all(&apps_dir).unwrap();
        let true_bin = if Path::new("/usr/bin/true").exists() {
            "/usr/bin/true"
        } else {
            "/bin/true"
        };
        fs::write(
            apps_dir.join("fake-reader.desktop"),
            format!(
                "[Desktop Entry]\nType=Application\nName=Fake Reader\nExec={true_bin} %f\nMimeType=text/plain;\nCategories=Utility;\n"
            ),
        )
        .unwrap();
        // SAFETY: this test binary has a single test; no other thread
        // reads the environment concurrently with this write.
        unsafe { std::env::set_var("XDG_DATA_HOME", &data_home) };
    }

    let pane = PaneId(7);

    // 1. Setup creates key + public key + database + VMK envelope.
    assert_eq!(
        cajonera_core::secret::classify_dir(&vault),
        cajonera_core::secret::SecretClass::Normal
    );
    core.commands
        .send(Command::SecretSetup {
            password: SecretPassword("correct horse".to_string()),
        })
        .unwrap();
    let seen = wait_for(&core, vec![], |e| {
        matches!(e, UiEvent::SecretSetupDone { ok: true, .. })
    });
    assert!(any_event(&seen, |e| matches!(
        e,
        UiEvent::SecretSetupDone { ok: true, .. }
    )));
    assert!(key.is_file(), "private key written");
    assert!(Path::new(&format!("{}.pub", key.display())).is_file());
    assert!(cajonera_core::secret::database_path(&key).is_file());
    assert!(ciphernest_envelope(&key).is_file(), "VMK envelope written");

    // 2. Encrypt in place through the command pipeline.
    core.commands
        .send(Command::SecretEncrypt {
            op: OpId(1),
            path: vault.clone(),
            password: SecretPassword("correct horse".to_string()),
        })
        .unwrap();
    let seen = wait_for(&core, vec![], |e| {
        matches!(e, UiEvent::SecretOpFinished { op: OpId(1), .. })
    });
    assert!(
        any_event(&seen, |e| matches!(
            e,
            UiEvent::SecretOpFinished { success: true, .. }
        )),
        "{seen:?}"
    );
    assert_eq!(
        cajonera_core::secret::classify_dir(&vault),
        cajonera_core::secret::SecretClass::SecretLocked
    );
    assert!(!vault.join("notes.txt").exists(), "plaintext name gone");

    // 3. Wrong passphrase: unlock fails, no session.
    core.commands
        .send(Command::SecretUnlock {
            pane,
            root: vault.clone(),
            password: SecretPassword("wrong".to_string()),
        })
        .unwrap();
    let _ = wait_for(
        &core,
        vec![],
        |e| matches!(e, UiEvent::SecretUnlockFailed { pane: p, .. } if *p == pane),
    );

    // 4. Correct passphrase unlocks; listing shows original names.
    core.commands
        .send(Command::SecretUnlock {
            pane,
            root: vault.clone(),
            password: SecretPassword("correct horse".to_string()),
        })
        .unwrap();
    let _ = wait_for(
        &core,
        vec![],
        |e| matches!(e, UiEvent::SecretUnlocked { pane: p } if *p == pane),
    );
    core.commands
        .send(Command::ListSecret {
            pane,
            root: vault.clone(),
            inner: PathBuf::new(),
            generation: Generation(11),
        })
        .unwrap();
    let seen = wait_for(&core, vec![], |e| {
        matches!(
            e,
            UiEvent::ListingDone {
                generation: Generation(11),
                ..
            }
        )
    });
    let names: Vec<String> = seen
        .iter()
        .filter_map(|e| match e {
            UiEvent::ListingBatch { entries, .. } => Some(
                entries
                    .iter()
                    .map(|en| en.display_name().to_string())
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(names.iter().any(|n| n == "notes.txt"), "{names:?}");
    assert!(names.iter().any(|n| n == "sub"), "{names:?}");

    // 5. In-vault recursive search finds the nested original name.
    core.commands
        .send(Command::SecretSearch {
            id: SearchId(3),
            pane,
            root: vault.clone(),
            query: "clip".to_string(),
            generation: Generation(12),
        })
        .unwrap();
    let seen = wait_for(&core, vec![], |e| {
        matches!(
            e,
            UiEvent::SearchDone {
                generation: Generation(12),
                ..
            }
        )
    });
    let hit_paths: Vec<String> = seen
        .iter()
        .filter_map(|e| match e {
            UiEvent::SearchBatch { hits, .. } => Some(
                hits.iter()
                    .map(|h| h.path.display().to_string())
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        hit_paths
            .iter()
            .any(|p| std::path::Path::new(p).ends_with("sub/clip.mp4")),
        "{hit_paths:?}"
    );

    // 6. Opening a file materializes verified cache plaintext.
    core.commands
        .send(Command::SecretOpenEntry {
            pane,
            root: vault.clone(),
            original: PathBuf::from("sub/clip.mp4"),
            preview: true,
            app: None,
            config_home: None,
        })
        .unwrap();
    let seen = wait_for(
        &core,
        vec![],
        |e| matches!(e, UiEvent::SecretEntryReady { pane: p, .. } if *p == pane),
    );
    let cached = seen
        .iter()
        .find_map(|e| match e {
            UiEvent::SecretEntryReady { path, .. } => Some(path.clone()),
            _ => None,
        })
        .expect("cache path");
    assert_eq!(fs::read(&cached).unwrap(), b"video-bytes");
    let cached_name = cached.file_name().unwrap().to_string_lossy().to_string();
    assert!(
        !cached_name.starts_with("clip"),
        "cache name must not be the original: {cached_name}"
    );
    assert!(cached_name.ends_with(".mp4"), "{cached_name}");
    assert!(cached.starts_with(cache.join("secret")), "{cached:?}");

    // 6b. Windows opens an interactive system chooser regardless of desktop_id.
    // Exercise the failure path there with a missing entry instead.
    #[cfg(windows)]
    let missing = PathBuf::from("missing.txt");
    #[cfg(not(windows))]
    let missing = PathBuf::from("notes.txt");
    core.commands
        .send(Command::SecretOpenEntry {
            pane,
            root: vault.clone(),
            original: missing,
            preview: false,
            app: Some(cajonera_core::SecretAppChoice {
                desktop_id: "no-such-app-xyz.desktop".to_string(),
                mime: "text/plain".to_string(),
                set_default: false,
            }),
            config_home: None,
        })
        .unwrap();
    let _ = wait_for(
        &core,
        vec![],
        |e| matches!(e, UiEvent::SecretEntryFailed { pane: p, .. } if *p == pane),
    );
    assert!(
        cached.exists(),
        "cache remains session-owned after failed launch"
    );

    // 6c. Open With a real (fake) installed application, remembered as
    // the text/plain default in an isolated config home.
    #[cfg(not(windows))]
    {
        let config_home = dir.path().join("confighome");
        core.commands
            .send(Command::SecretOpenEntry {
                pane,
                root: vault.clone(),
                original: PathBuf::from("notes.txt"),
                preview: false,
                app: Some(cajonera_core::SecretAppChoice {
                    desktop_id: "fake-reader".to_string(),
                    mime: "text/plain".to_string(),
                    set_default: true,
                }),
                config_home: Some(config_home.clone()),
            })
            .unwrap();
        let mimeapps = config_home.join("mimeapps.list");
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            assert!(
                Instant::now() < deadline,
                "default application was not recorded in {mimeapps:?}"
            );
            if mimeapps.is_file() {
                break;
            }
            match core.events.recv_timeout(Duration::from_millis(200)) {
                Ok(UiEvent::SecretEntryFailed { message, .. }) => {
                    panic!("fake application launch failed: {message}")
                }
                Ok(_) => {}
                Err(_) => {}
            }
        }
        let saved = fs::read_to_string(&mimeapps).unwrap();
        assert!(
            saved.contains("text/plain=fake-reader"),
            "remembered default missing: {saved}"
        );
    }

    // 7. Lock ends the session and deletes the cache file.
    core.commands.send(Command::SecretLock { pane }).unwrap();
    let _ = wait_for(
        &core,
        vec![],
        |e| matches!(e, UiEvent::SecretLocked { pane: p, .. } if *p == pane),
    );
    assert!(!cached.exists(), "cache removed on lock");

    // 8. Tab close (ReleasePane) releases a fresh session too.
    let pane2 = PaneId(8);
    core.commands
        .send(Command::SecretUnlock {
            pane: pane2,
            root: vault.clone(),
            password: SecretPassword("correct horse".to_string()),
        })
        .unwrap();
    let _ = wait_for(
        &core,
        vec![],
        |e| matches!(e, UiEvent::SecretUnlocked { pane: p } if *p == pane2),
    );
    core.commands
        .send(Command::ReleasePane { pane: pane2 })
        .unwrap();
    core.commands
        .send(Command::ListSecret {
            pane: pane2,
            root: vault.clone(),
            inner: PathBuf::new(),
            generation: Generation(21),
        })
        .unwrap();
    let _ = wait_for(&core, vec![], |e| {
        matches!(
            e,
            UiEvent::ListingFailed {
                generation: Generation(21),
                ..
            }
        )
    });

    // 9. Decrypt locks live sessions first, then restores plaintext.
    core.commands
        .send(Command::SecretUnlock {
            pane,
            root: vault.clone(),
            password: SecretPassword("correct horse".to_string()),
        })
        .unwrap();
    let _ = wait_for(
        &core,
        vec![],
        |e| matches!(e, UiEvent::SecretUnlocked { pane: p } if *p == pane),
    );
    core.commands
        .send(Command::SecretDecrypt {
            op: OpId(2),
            path: vault.clone(),
            password: SecretPassword("correct horse".to_string()),
        })
        .unwrap();
    let seen = wait_for(&core, vec![], |e| {
        matches!(e, UiEvent::SecretOpFinished { op: OpId(2), .. })
    });
    assert!(
        any_event(&seen, |e| matches!(
            e,
            UiEvent::SecretLocked { pane: p, .. } if *p == pane
        )),
        "vault tab locked before decrypt: {seen:?}"
    );
    assert!(
        any_event(&seen, |e| matches!(
            e,
            UiEvent::SecretOpFinished { success: true, .. }
        )),
        "{seen:?}"
    );
    assert_eq!(
        fs::read(vault.join("notes.txt")).unwrap(),
        b"hello secret\n"
    );
    assert!(vault.join("sub/clip.mp4").is_file());
    assert_eq!(
        cajonera_core::secret::classify_dir(&vault),
        cajonera_core::secret::SecretClass::Normal
    );

    core.shutdown();
}

fn ciphernest_envelope(key: &Path) -> PathBuf {
    let mut os = key.as_os_str().to_os_string();
    os.push(".vmk");
    PathBuf::from(os)
}
