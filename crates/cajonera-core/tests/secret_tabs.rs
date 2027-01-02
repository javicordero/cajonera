//! Secret Folder sessions follow the tab that opened them.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cajonera_core::ids::{Generation, OpId, PaneId};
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
            Err(_) => panic!("core event channel closed; saw {seen:?}"),
        }
    }
}

fn any_event(seen: &[UiEvent], mut pred: impl FnMut(&UiEvent) -> bool) -> bool {
    seen.iter().any(&mut pred)
}

/// Closing a tab while its passphrase is being checked must not leave the
/// vault open behind it.
#[test]
fn closing_a_tab_cancels_its_unlock() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("notes.txt"), b"hello").unwrap();
    let key = dir.path().join("key");
    cajonera_core::secret::set_up(&key, "pw").unwrap();
    let config = Config {
        cache_dir: Some(dir.path().join("cache")),
        secret_key_path: Some(key),
        ..Default::default()
    };
    let mut core = CoreHandle::start(config, Arc::new(NoopWake)).unwrap();
    let password = || SecretPassword("pw".to_string());
    let send = |command| core.commands.send(command).unwrap();
    send(Command::SecretEncrypt {
        op: OpId(1),
        path: vault.clone(),
        password: password(),
    });
    wait_for(&core, vec![], |e| {
        matches!(e, UiEvent::SecretOpFinished { success: true, .. })
    });

    let (closed, open) = (PaneId(1), PaneId(2));
    for pane in [closed, open] {
        send(Command::SecretUnlock {
            pane,
            root: vault.clone(),
            password: password(),
        });
    }
    send(Command::ReleasePane { pane: closed });
    let mut seen = wait_for(
        &core,
        vec![],
        |e| matches!(e, UiEvent::SecretUnlocked { pane } if *pane == open),
    );
    while let Ok(event) = core.events.recv_timeout(Duration::from_millis(400)) {
        seen.push(event);
    }
    assert!(!any_event(
        &seen,
        |e| matches!(e, UiEvent::SecretUnlocked { pane } if *pane == closed)
    ));
    send(Command::ListSecret {
        pane: closed,
        root: vault.clone(),
        inner: PathBuf::new(),
        generation: Generation(1),
    });
    wait_for(
        &core,
        vec![],
        |e| matches!(e, UiEvent::ListingFailed { pane, .. } if *pane == closed),
    );
    core.shutdown();
}
