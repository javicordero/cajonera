//! Self-event suppression for watcher events caused by Cajonera's own operations.
//!
//! Before an operation starts, its destination roots are registered together with the
//! operation id and an expiry instant. Watcher events whose final path falls under one of
//! those roots are dropped while the registration is alive, because the operation's own
//! progress events are authoritative. Registrations are removed when the operation finishes
//! and expire on their own if it never reports completion. Whenever a registration that
//! dropped events ends, the caller is told to request one rescan, so external changes that
//! landed under the same root are reconciled instead of silently lost.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::events::FsEvent;
use crate::ids::OpId;

/// One destination root guarded by an operation.
#[derive(Clone, Debug)]
struct Registration {
    op: OpId,
    root: PathBuf,
    /// Pre-lowered root used for Windows containment checks, so a burst of events does not
    /// re-normalize the same root for every event.
    #[cfg(windows)]
    root_key: String,
    expires: Instant,
    /// Whether at least one event was dropped under this registration. If so, the operation
    /// end (or the registration expiry) owes the consumer one rescan: events from other
    /// processes can land under the same root and must not be lost.
    suppressed: bool,
}

impl Registration {
    fn guards(&self, path: &Path) -> bool {
        #[cfg(windows)]
        {
            let path = path_key(path);
            path == self.root_key
                || path
                    .strip_prefix(&self.root_key)
                    .is_some_and(|rest| rest.starts_with('/'))
        }
        #[cfg(not(windows))]
        {
            path.starts_with(&self.root)
        }
    }
}

/// Time-windowed set of operation destination roots.
///
/// Pure data structure: every method takes the current instant, so the behaviour is fully
/// unit-testable without sleeping.
#[derive(Clone, Debug)]
pub struct SuppressionTable {
    window: Duration,
    registrations: Vec<Registration>,
}

impl SuppressionTable {
    pub fn new(window: Duration) -> Self {
        Self {
            window,
            registrations: Vec::new(),
        }
    }

    pub fn window(&self) -> Duration {
        self.window
    }

    /// Number of currently stored registrations (expired ones included until pruned).
    pub fn len(&self) -> usize {
        self.registrations.len()
    }

    pub fn is_empty(&self) -> bool {
        self.registrations.is_empty()
    }

    /// Register one destination root for an operation. Re-registering the same root for the
    /// same operation refreshes its expiry instead of duplicating it.
    ///
    /// Returns whether a previously expired registration had dropped events: the caller
    /// then owes the consumer one rescan to reconcile them.
    pub fn register(&mut self, op: OpId, root: PathBuf, now: Instant) -> bool {
        let reconcile = self.prune(now);
        let expires = now.checked_add(self.window).unwrap_or(now);
        if let Some(existing) = self
            .registrations
            .iter_mut()
            .find(|r| r.op == op && r.root == root)
        {
            existing.expires = expires;
            return reconcile;
        }
        #[cfg(windows)]
        let root_key = path_key(&root);
        self.registrations.push(Registration {
            op,
            root,
            #[cfg(windows)]
            root_key,
            expires,
            suppressed: false,
        });
        reconcile
    }

    /// Remove every root registered by an operation. Returns whether any of them had
    /// dropped events, so the caller can request one reconciling rescan.
    pub fn unregister(&mut self, op: OpId) -> bool {
        let mut reconcile = false;
        self.registrations.retain(|r| {
            if r.op == op {
                reconcile |= r.suppressed;
                false
            } else {
                true
            }
        });
        reconcile
    }

    /// Remove every registration for a root, regardless of operation. Returns whether any
    /// of them had dropped events.
    pub fn unregister_root(&mut self, root: &Path) -> bool {
        let mut reconcile = false;
        self.registrations.retain(|r| {
            if r.root == root {
                reconcile |= r.suppressed;
                false
            } else {
                true
            }
        });
        reconcile
    }

    /// Drop registrations whose time window has elapsed. Returns whether any of them had
    /// dropped events, so the caller can request one reconciling rescan.
    pub fn prune(&mut self, now: Instant) -> bool {
        let mut reconcile = false;
        self.registrations.retain(|r| {
            let keep = now <= r.expires;
            reconcile |= !keep && r.suppressed;
            keep
        });
        reconcile
    }

    pub fn is_active(&self, now: Instant) -> bool {
        self.registrations.iter().any(|r| now <= r.expires)
    }

    /// Operation that currently guards `path`, if any.
    pub fn suppressed_by(&self, path: &Path, now: Instant) -> Option<OpId> {
        self.registrations
            .iter()
            .find(|r| now <= r.expires && r.guards(path))
            .map(|r| r.op)
    }

    /// Whether an event should be dropped as self-caused. Records the drop so ending the
    /// registration can trigger a reconciling rescan.
    ///
    /// Overflow and explicit Rescan events are never suppressed: they are how the watcher
    /// reports that its event stream is unreliable, and hiding them would leave the model
    /// stale. For renames the destination path decides, since that is the path the operation
    /// actually creates.
    pub fn should_drop(&mut self, event: &FsEvent, now: Instant) -> bool {
        let path = match event {
            FsEvent::Overflow | FsEvent::Rescan => return false,
            FsEvent::Created(path) | FsEvent::Removed(path) | FsEvent::Modified(path) => path,
            FsEvent::Renamed { to, .. } => to,
        };
        let Some(registration) = self
            .registrations
            .iter_mut()
            .find(|r| now <= r.expires && r.guards(path))
        else {
            return false;
        };
        registration.suppressed = true;
        true
    }
}

/// Case-insensitive, separator-normalized key for Windows path containment. Verbatim
/// (`\\?\`) prefixes are stripped because the same directory can be spelled either way.
#[cfg(windows)]
fn path_key(path: &Path) -> String {
    let mut s = path.to_string_lossy().replace('\\', "/").to_lowercase();
    if let Some(rest) = s.strip_prefix("//?/") {
        // Verbatim UNC keeps its server/share spelling without the prefix.
        s = match rest.strip_prefix("unc/") {
            Some(rest) => format!("//{rest}"),
            None => rest.to_owned(),
        };
    } else if let Some(rest) = s.strip_prefix("//./") {
        s = rest.to_owned();
    }
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> PathBuf {
        std::env::temp_dir().join("cajonera-watch-filter")
    }

    fn at(base: Instant, millis: u64) -> Instant {
        base + Duration::from_millis(millis)
    }

    #[test]
    fn suppresses_descendants_of_registered_root() {
        let base = Instant::now();
        let root = temp_root();
        let mut table = SuppressionTable::new(Duration::from_secs(3));
        table.register(OpId(1), root.clone(), base);

        assert_eq!(
            table.suppressed_by(&root.join("a").join("b.txt"), at(base, 10)),
            Some(OpId(1))
        );
        assert!(table.should_drop(&FsEvent::Created(root.join("a").join("b.txt")), base));
        assert!(table.should_drop(&FsEvent::Modified(root.join("x")), base));
        assert!(table.should_drop(
            &FsEvent::Renamed {
                from: temp_root().join("elsewhere"),
                to: root.join("moved"),
            },
            base
        ));
    }

    #[test]
    fn does_not_suppress_siblings_or_prefix_lookalikes() {
        let base = Instant::now();
        let root = temp_root().join("b");
        let mut table = SuppressionTable::new(Duration::from_secs(3));
        table.register(OpId(1), root, base);

        assert_eq!(
            table.suppressed_by(&temp_root().join("bc").join("file"), base),
            None
        );
        assert_eq!(table.suppressed_by(&temp_root().join("other"), base), None);
    }

    #[test]
    fn registration_expires_after_window() {
        let base = Instant::now();
        let root = temp_root();
        let mut table = SuppressionTable::new(Duration::from_secs(3));
        table.register(OpId(1), root.clone(), base);

        assert_eq!(
            table.suppressed_by(&root.join("f"), at(base, 2_999)),
            Some(OpId(1))
        );
        assert_eq!(table.suppressed_by(&root.join("f"), at(base, 3_001)), None);
    }

    #[test]
    fn unregister_stops_suppression() {
        let base = Instant::now();
        let root = temp_root();
        let mut table = SuppressionTable::new(Duration::from_secs(3));
        table.register(OpId(1), root.clone(), base);
        table.register(OpId(2), root.join("nested"), base);
        table.unregister(OpId(1));

        assert_eq!(table.suppressed_by(&root.join("f"), base), None);
        assert_eq!(
            table.suppressed_by(&root.join("nested").join("f"), base),
            Some(OpId(2))
        );
    }

    #[test]
    fn overflow_and_rescan_are_never_suppressed() {
        let base = Instant::now();
        let mut table = SuppressionTable::new(Duration::from_secs(3));
        table.register(OpId(1), temp_root(), base);

        assert!(!table.should_drop(&FsEvent::Overflow, base));
        assert!(!table.should_drop(&FsEvent::Rescan, base));
    }

    #[test]
    fn rename_out_of_guarded_root_is_kept() {
        let base = Instant::now();
        let root = temp_root().join("guarded");
        let mut table = SuppressionTable::new(Duration::from_secs(3));
        table.register(OpId(1), root.clone(), base);

        let event = FsEvent::Renamed {
            from: root.join("inside"),
            to: temp_root().join("outside"),
        };
        assert!(!table.should_drop(&event, base));
    }

    #[cfg(windows)]
    #[test]
    fn verbatim_unc_root_matches_plain_spelling() {
        let base = Instant::now();
        let mut table = SuppressionTable::new(Duration::from_secs(3));
        table.register(OpId(1), PathBuf::from(r"\\server\share\dir"), base);
        assert!(
            table
                .suppressed_by(Path::new(r"\\?\UNC\server\share\dir\file.txt"), base)
                .is_some(),
            "verbatim UNC and plain UNC must be the same root"
        );
    }

    #[test]
    fn unregister_reports_dropped_events_once() {
        let base = Instant::now();
        let root = temp_root();
        let mut table = SuppressionTable::new(Duration::from_secs(3));
        table.register(OpId(1), root.clone(), base);
        assert!(table.should_drop(&FsEvent::Created(root.join("f")), base));
        assert!(
            table.unregister(OpId(1)),
            "dropped events must request a reconciling rescan"
        );
        assert!(!table.unregister(OpId(1)), "reported exactly once");
    }

    #[test]
    fn expiry_reports_dropped_events_once() {
        let base = Instant::now();
        let root = temp_root();
        let mut table = SuppressionTable::new(Duration::from_secs(1));
        table.register(OpId(1), root.clone(), base);
        assert!(table.should_drop(&FsEvent::Created(root.join("f")), base));
        assert!(!table.prune(at(base, 500)), "registration still active");
        assert!(
            table.prune(at(base, 1_001)),
            "expired drop must request a reconciling rescan"
        );
        assert!(!table.prune(at(base, 2_000)), "reported exactly once");
    }

    #[test]
    fn unregister_without_dropped_events_does_not_rescan() {
        let base = Instant::now();
        let mut table = SuppressionTable::new(Duration::from_secs(3));
        table.register(OpId(1), temp_root(), base);
        assert!(!table.unregister(OpId(1)));
    }

    #[test]
    fn pruning_removes_expired_entries() {
        let base = Instant::now();
        let mut table = SuppressionTable::new(Duration::from_secs(1));
        table.register(OpId(1), temp_root(), base);
        table.prune(at(base, 2_000));
        assert!(table.is_empty());
        assert!(!table.is_active(at(base, 2_000)));
    }

    #[test]
    fn rename_into_guarded_root_is_dropped() {
        let base = Instant::now();
        let root = temp_root().join("guarded");
        let mut table = SuppressionTable::new(Duration::from_secs(3));
        table.register(OpId(1), root.clone(), base);

        let event = FsEvent::Renamed {
            from: temp_root().join("outside"),
            to: root.join("inside"),
        };
        assert!(table.should_drop(&event, base));
    }
}
