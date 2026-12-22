//! In-app file drags and spring-loaded folder cascades.
//!
//! Dragging a file or folder row starts a Rune payload drag carrying a [`FileDrag`].
//! Hovering a folder row for [`SPRING_DELAY`] opens an anchored panel listing that
//! folder; hovering a subfolder inside a panel cascades another panel from that row.
//! Dropping on a folder row, on a cascade panel background, or on a sidebar favorite
//! runs the move/copy through the core worker (`AppState::run_op`).
//!
//! The UI thread never touches the filesystem here: cascade listings run on
//! `rune::task::spawn_reply` workers and their replies are drained from `poll`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cajonera_core::{Destination, EntryId, FileEntry, FsOpRequest, MetaState, OpKind};
use rune::Tx;

use crate::i18n::{self, t};
use crate::state::AppState;
use crate::views::files::FilesHost;

/// Time the pointer must stay on a folder row before its cascade panel opens.
pub const SPRING_DELAY: Duration = Duration::from_millis(450);
/// Panel entrance animation length (fade + slide from the anchor row).
pub const ENTER: Duration = Duration::from_millis(180);
/// Maximum number of nested cascade panels.
pub const MAX_DEPTH: usize = 8;
/// Panel width in logical points.
pub const PANEL_WIDTH: f32 = 260.0;
/// Panel body maximum height in logical points.
pub const PANEL_HEIGHT: f32 = 360.0;
/// Entries read per cascade directory (the rest are ignored).
pub const LIST_LIMIT: usize = 400;

/// What a row drag carries: all moved/copied paths and the entry under the pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileDrag {
    /// Paths being moved or copied, in listing order.
    pub sources: Vec<PathBuf>,
    /// The row the drag started from.
    pub lead: PathBuf,
}

impl FileDrag {
    /// Text for the drag preview pill: the file name for one item, a count otherwise.
    pub fn label(&self) -> String {
        if self.sources.len() <= 1 {
            self.lead
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.lead.display().to_string())
        } else {
            i18n::plural("drag.items", self.sources.len() as u64)
        }
    }
}

/// Entries shown by one cascade panel.
#[derive(Debug)]
pub enum CascadeEntries {
    /// Listed off-thread still.
    Loading,
    /// Sorted, metadata-filled entries (folders first).
    Ready(Vec<FileEntry>),
    /// The directory could not be read.
    Error(String),
}

/// One open cascade panel.
pub struct CascadeLevel {
    /// Directory listed by the panel and used as its drop target.
    pub dir: PathBuf,
    /// Key of the row that opened this panel (used for anchoring).
    pub anchor: String,
    /// Stable key of the panel itself.
    pub key: String,
    /// Listed entries or state.
    pub entries: CascadeEntries,
    /// Worker reply while the directory is being listed.
    pub job: Option<rune::task::Reply<Result<Vec<FileEntry>, String>>>,
    /// When the panel opened; drives its entrance animation in the view.
    pub born: Instant,
}

/// A folder hover waiting for the spring deadline.
#[derive(Debug)]
pub struct PendingSpring {
    /// Folder that will open.
    pub dir: PathBuf,
    /// Row key the new panel anchors to.
    pub anchor: String,
    /// Cascade depth the new panel will occupy (0 = from the file view).
    pub level: usize,
    /// When the hover has lasted long enough.
    pub deadline: Instant,
}

/// Drag-and-drop UI state (active cascade, pending spring, hovered drop target).
#[derive(Default)]
pub struct DragCascade {
    /// Folder hover waiting to open a panel.
    pub pending: Option<PendingSpring>,
    /// Open panels, outermost first.
    pub levels: Vec<CascadeLevel>,
    /// Current drop target (folder row, panel directory or sidebar favorite).
    pub target: Option<PathBuf>,
}

impl DragCascade {
    /// Whether any drag UI state is live.
    pub fn is_active(&self) -> bool {
        self.pending.is_some() || !self.levels.is_empty() || self.target.is_some()
    }

    /// Drops every panel, timer and hover highlight.
    pub fn clear(&mut self) {
        self.pending = None;
        self.levels.clear();
        self.target = None;
    }
}

/// Whether dropping `sources` into `target` is meaningful.
///
/// Rejects empty payloads, a source dropped onto itself or into one of its own
/// descendants, and a source already directly inside `target`.
pub fn can_drop_into(target: &Path, sources: &[PathBuf]) -> bool {
    !sources.is_empty()
        && !sources.iter().any(|source| {
            source == target || target.starts_with(source) || source.parent() == Some(target)
        })
}

/// Whether an in-app payload can be dropped on a target directory.
pub fn accepts_payload(payload: &rune::DragPayload, target: &Path) -> bool {
    payload
        .downcast_ref::<FileDrag>()
        .is_some_and(|drag| can_drop_into(target, &drag.sources))
}

/// Mirrors the current drop target into every mounted file view for row highlight.
pub fn sync_hover(state: &mut AppState) {
    let target = state.drag.target.clone();
    for files in state.files.values_mut() {
        files.files_mut().drag.hovered = target.clone();
    }
}

/// Updates the drag state from a payload hover event over a drop target.
///
/// `parent_level` is `None` for targets outside the cascade (a row of the file view
/// or a sidebar favorite) and `Some(level)` for rows/background of panel `level`.
/// `spring` is true for folder rows that open a child panel after the delay.
pub fn hover(
    state: &mut AppState,
    target: &Path,
    anchor: &str,
    parent_level: Option<usize>,
    spring: bool,
    over: bool,
    tx: &mut Tx,
) {
    if !over {
        if state
            .drag
            .pending
            .as_ref()
            .is_some_and(|pending| pending.anchor == anchor && pending.dir == target)
        {
            state.drag.pending = None;
        }
        if state.drag.target.as_deref() == Some(target) {
            state.drag.target = None;
            sync_hover(state);
        }
        return;
    }

    if spring {
        let level = parent_level.map_or(0, |parent| parent + 1);
        if level >= MAX_DEPTH {
            state.drag.pending = None;
            if state.drag.target.as_deref() != Some(target) {
                state.drag.target = Some(target.to_path_buf());
                sync_hover(state);
            }
            return;
        }
        if state.drag.target.as_deref() != Some(target) {
            state.drag.target = Some(target.to_path_buf());
            sync_hover(state);
        }
        let already_open = state
            .drag
            .levels
            .get(level)
            .is_some_and(|open| open.dir == target);
        if already_open {
            state.drag.pending = None;
            return;
        }
        let same_pending = state.drag.pending.as_ref().is_some_and(|pending| {
            pending.dir == target && pending.anchor == anchor && pending.level == level
        });
        if !same_pending {
            state.drag.pending = Some(PendingSpring {
                dir: target.to_path_buf(),
                anchor: anchor.to_owned(),
                level,
                deadline: Instant::now() + SPRING_DELAY,
            });
            tx.wake_after(SPRING_DELAY);
        }
        return;
    }

    // A panel background (or a sidebar favorite) accepts the drop. A cascade panel
    // keeps its open descendants: crossing the narrow gap between a row and its child
    // panel must not tear the child down. A target outside the cascade closes them all.
    if parent_level.is_none() && !state.drag.levels.is_empty() {
        state.drag.levels.clear();
    }
    state.drag.pending = None;
    if state.drag.target.as_deref() != Some(target) {
        state.drag.target = Some(target.to_path_buf());
        sync_hover(state);
    }
}

/// Applies a drop on `target`. Defaults to moving; Ctrl copies.
pub fn drop_on_target(state: &mut AppState, payload: &FileDrag, target: &Path, copy: bool) {
    state.drag.clear();
    sync_hover(state);

    if payload.sources.is_empty() {
        return;
    }
    if payload
        .sources
        .iter()
        .any(|source| source == target || target.starts_with(source))
    {
        state.push_toast(t("ops.error.inside_itself"));
        return;
    }
    if payload
        .sources
        .iter()
        .any(|source| source.parent() == Some(target))
    {
        state.push_toast(t("ops.already_here"));
        return;
    }
    if !can_drop_into(target, &payload.sources) {
        state.push_toast(t("ops.error.inside_itself"));
        return;
    }
    let request = FsOpRequest {
        sources: payload.sources.clone(),
        destination: Destination::IntoDir(target.to_path_buf()),
        kind: if copy { OpKind::Copy } else { OpKind::Move },
        options: Default::default(),
    };
    let _ = state.run_op(request);
}

/// Ends a drag session, discarding any cascade panels and highlights.
pub fn end_drag(state: &mut AppState) {
    if state.drag.is_active() {
        state.drag.clear();
        sync_hover(state);
    }
}

/// Advances spring timers and drains cascade listing replies. Called from `poll`.
///
/// Panels and listings are born in these poll commits, which no input caused:
/// Rune mounts them instantly there despite any entrance transition, and
/// `tx.animated()` disturbs payload-drop delivery mid-drag, so the entrance
/// is interpolated manually in the view from each level's `born` instant.
pub fn poll(state: &mut AppState, tx: &mut Tx) -> bool {
    let mut changed = false;

    // A drag can end without a source callback (window focus loss, external
    // handoff edge cases): never leave panels floating outside a drag session.
    if state.drag.is_active() && tx.active_app_drag().is_none() {
        state.drag.clear();
        sync_hover(state);
        changed = true;
    }

    if let Some(pending) = &state.drag.pending {
        let now = Instant::now();
        if now >= pending.deadline {
            let pending = state.drag.pending.take().expect("checked pending");
            changed |= open_level(state, pending, tx);
        } else {
            tx.wake_after(pending.deadline.saturating_duration_since(now));
        }
    }

    for index in 0..state.drag.levels.len() {
        let result = state.drag.levels[index]
            .job
            .as_mut()
            .and_then(rune::task::Reply::take);
        let Some(result) = result else {
            continue;
        };
        state.drag.levels[index].job = None;
        state.drag.levels[index].entries = match result {
            Ok(Ok(entries)) => CascadeEntries::Ready(entries),
            Ok(Err(error)) => CascadeEntries::Error(error),
            Err(error) => CascadeEntries::Error(error.to_string()),
        };
        changed = true;
    }

    // Entrance animations are interpolated in the view from `born`; keep
    // frames coming (and report the change) until every panel has settled.
    if state
        .drag
        .levels
        .iter()
        .any(|level| level.born.elapsed() < ENTER)
    {
        tx.wake_after(Duration::from_millis(16));
        changed = true;
    }

    changed
}

/// Opens a cascade panel for `pending`, replacing anything at or below its level.
fn open_level(state: &mut AppState, pending: PendingSpring, tx: &mut Tx) -> bool {
    let _ = tx;
    state.drag.levels.truncate(pending.level);
    let show_hidden = state.show_hidden;
    let dir = pending.dir.clone();
    let worker_dir = dir.clone();
    let job = rune::task::spawn_reply("drag-cascade", state.wake.clone(), move || {
        list_cascade(&worker_dir, show_hidden)
    });
    let (entries, job) = match job {
        Ok(reply) => (CascadeEntries::Loading, Some(reply)),
        Err(error) => (CascadeEntries::Error(error.to_string()), None),
    };
    let key = format!("cascade/{}/panel", pending.level);
    state.drag.levels.push(CascadeLevel {
        dir: dir.clone(),
        anchor: pending.anchor,
        key,
        entries,
        job,
        born: Instant::now(),
    });
    state.drag.target = Some(dir);
    sync_hover(state);
    true
}

/// Lists one cascade directory off the UI thread: folders first, natural name order.
pub fn list_cascade(dir: &Path, show_hidden: bool) -> Result<Vec<FileEntry>, String> {
    let read_dir = std::fs::read_dir(dir).map_err(|error| error.to_string())?;
    let mut entries: Vec<FileEntry> = Vec::new();
    for item in read_dir {
        if entries.len() >= LIST_LIMIT {
            break;
        }
        let item = match item {
            Ok(item) => item,
            Err(_) => continue,
        };
        let path = item.path();
        let name = item.file_name();
        let hidden = cajonera_core::fs::is_hidden_name(&name);
        if hidden && !show_hidden {
            continue;
        }
        let kind = match item.file_type() {
            Ok(file_type) => cajonera_core::fs::kind_of(file_type),
            Err(_) => continue,
        };
        let mut entry = FileEntry {
            id: entries.len() as EntryId,
            path,
            name,
            kind,
            hidden,
            size: None,
            modified: None,
            mime: None,
            icon: String::new(),
            meta: MetaState::Pending,
        };
        let update = cajonera_core::fs::fill_entry(&entry);
        entry.size = update.size;
        entry.modified = update.modified;
        entry.mime = update.mime;
        entry.icon = update.icon.unwrap_or_default();
        entry.meta = update.meta;
        entries.push(entry);
    }
    entries.sort_by(|a, b| {
        b.kind
            .is_dir()
            .cmp(&a.kind.is_dir())
            .then_with(|| {
                cajonera_core::fs::natural_cmp_ci(
                    a.name.as_encoded_bytes(),
                    b.name.as_encoded_bytes(),
                )
            })
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_self_descendant_and_same_parent() {
        let target = Path::new("/tmp/work/target");
        assert!(can_drop_into(target, &[PathBuf::from("/tmp/other.txt")]));
        assert!(can_drop_into(
            target,
            &[PathBuf::from("/tmp/work/other.txt")]
        ));
        assert!(!can_drop_into(target, &[PathBuf::from("/tmp/work/target")]));
        assert!(!can_drop_into(target, &[PathBuf::from("/tmp/work")]));
        assert!(!can_drop_into(
            target,
            &[PathBuf::from("/tmp/work/target/a.txt")]
        ));
        assert!(!can_drop_into(target, &[]));
        assert!(!can_drop_into(
            Path::new("/tmp/other/folder"),
            &[
                PathBuf::from("/tmp/one.txt"),
                PathBuf::from("/tmp/other/folder/inside.txt")
            ]
        ));
    }

    #[test]
    fn preview_label_names_one_file_and_counts_many() {
        let one = FileDrag {
            sources: vec![PathBuf::from("/tmp/Invoice.pdf")],
            lead: PathBuf::from("/tmp/Invoice.pdf"),
        };
        assert_eq!(one.label(), "Invoice.pdf");
        let many = FileDrag {
            sources: vec![PathBuf::from("/tmp/a"), PathBuf::from("/tmp/b")],
            lead: PathBuf::from("/tmp/a"),
        };
        assert_eq!(many.label(), "2 items");
    }

    #[test]
    fn cascade_listing_puts_folders_first_and_skips_hidden() {
        let root =
            std::env::temp_dir().join(format!("cajonera-cascade-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Zeta")).unwrap();
        std::fs::create_dir_all(root.join("Alpha")).unwrap();
        std::fs::write(root.join("file10.txt"), b"x").unwrap();
        std::fs::write(root.join("file2.txt"), b"xx").unwrap();
        std::fs::write(root.join(".hidden"), b"x").unwrap();

        let entries = list_cascade(&root, false).unwrap();
        let names: Vec<String> = entries
            .iter()
            .map(|entry| entry.display_name().into_owned())
            .collect();
        assert_eq!(names, ["Alpha", "Zeta", "file2.txt", "file10.txt"]);
        assert!(entries[2].size == Some(2));
        assert!(entries[0].modified.is_some());

        let with_hidden = list_cascade(&root, true).unwrap();
        assert!(with_hidden.iter().any(|entry| entry.hidden));
        let _ = std::fs::remove_dir_all(&root);
    }
}
