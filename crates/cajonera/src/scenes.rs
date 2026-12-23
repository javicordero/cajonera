//! Deterministic headless scenes for `--list-scenes` / `--snap --scene <name>`.
//!
//! Every scene owns its shell, workspace and listing data and marks startup Ready.
//! `app::setup` therefore starts no core threads and `poll` runs no deferred startup:
//! a snapshot never reads the user's config, session or filesystem, and needs no
//! network. Fixtures live under the OS temp directory only.
//!
//! Scene names (also printed by `--list-scenes`):
//! - `empty`       one pane, empty folder;
//! - `files`       one pane with a generated temp fixture (files, a folder, a hidden file);
//! - `large`       10.000 synthetic entries (virtualized views);
//! - `error`       one pane whose listing failed;
//! - `files-light` the `files` scene in the light theme.
//! - `drag-cascade` a real temp tree (`Clients/2025/Invoices` + a PDF at the
//!   root) with a live core, so a scripted headless drag can spring-load the
//!   cascade panels and drop the file three levels deep.

use std::path::{Path, PathBuf};

use cajonera_core::session::Workspace;
use cajonera_core::{EntryKind, FileEntry, FsError, ListingState, MetaState, ViewMode};

use crate::state::{AppState, Startup};
use crate::theme::{Appearance, ThemeMode};
use crate::views::files::FilesPane;
use crate::views::shell::ShellView;

/// A named scene: the CLI name and the function that builds its state.
pub type Scene = (&'static str, fn(&mut AppState));

/// Every scene, in `--list-scenes` order.
pub const ALL: &[Scene] = &[
    ("empty", empty),
    ("files", files),
    ("large", large),
    ("error", error),
    ("files-light", files_light),
    ("preferences", preferences),
    ("drag-cascade", drag_cascade),
    ("multipane-quad", multipane_quad),
    ("multipane-popover", multipane_popover),
    ("multipane-light", multipane_light),
];

/// A fresh, deterministic single-pane shell rooted at `root`.
fn reset(state: &mut AppState, root: &Path, appearance: Appearance) {
    // Scenes run before app::setup; pin English first so every label the scene
    // builds is deterministic regardless of the machine's locale.
    crate::i18n::set_language(crate::i18n::Locale::En);
    state.workspace = Workspace::new();
    state.workspace.open_tab(root, ViewMode::Details);
    state.home = Some(root.to_path_buf());
    state.shell = ShellView::launch_at(Some(root));
    state.theme_mode = match appearance {
        Appearance::Light => ThemeMode::Light,
        Appearance::Dark => ThemeMode::Dark,
    };
    state.startup = Startup::Ready;
    state.visible = Some(true);
}

/// Install `entries` as the active pane's listing and mount its file view.
fn mount(
    state: &mut AppState,
    entries: Vec<FileEntry>,
    listing: ListingState,
    error: Option<FsError>,
) {
    let Some(pane) = state.workspace.active_pane().map(|pane| pane.id) else {
        return;
    };
    let path = state
        .workspace
        .active_pane()
        .map(|pane| pane.nav.current.clone())
        .unwrap_or_default();
    if let Some(pane_state) = state.pane_mut(pane) {
        pane_state.dir.state = listing;
        pane_state.dir.error = error;
    }
    let appearance = state.appearance();
    let mut files = FilesPane::new(appearance);
    files.change_directory(path, entries);
    files.set_focused(true);
    state.files.insert(pane, files);
    state.refresh_pane_content(pane);
    state.sync_shell();
}

/// One synthetic entry; hidden is derived from the name.
fn entry(id: u32, path: PathBuf, kind: EntryKind, size: Option<u64>) -> FileEntry {
    let name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    let hidden = name.to_string_lossy().starts_with('.');
    let mime = mime_guess::from_path(&path)
        .first_raw()
        .map(|mime| cajonera_core::MimeInfo {
            mime: mime.into(),
            source: cajonera_core::MimeSource::Extension,
        });
    FileEntry {
        id,
        path,
        name,
        kind,
        hidden,
        size,
        modified: None,
        mime,
        icon: String::new(),
        meta: MetaState::Ready,
    }
}

/// Temp root used by scenes.
///
/// On Windows the user temp directory contains the account name, which must never
/// end up in a snapshot (paths are rendered in the breadcrumbs); the system temp
/// directory is neutral and equally disposable. Elsewhere `/tmp` is already neutral.
fn fixture_root() -> PathBuf {
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        let temp = PathBuf::from(root).join("Temp");
        if temp.is_dir() {
            return temp;
        }
    }
    std::env::temp_dir()
}

/// Recreate a named fixture directory under the neutral temp root.
fn fixture(tag: &str) -> PathBuf {
    let root = fixture_root().join(format!("cajonera-scene-{tag}"));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::create_dir_all(&root);
    root
}

fn empty(state: &mut AppState) {
    let root = fixture("empty");
    reset(state, &root, Appearance::Dark);
    mount(state, Vec::new(), ListingState::Complete, None);
}

fn files(state: &mut AppState) {
    files_with(state, Appearance::Dark);
}

fn files_with(state: &mut AppState, appearance: Appearance) {
    let root = fixture("files");
    let mut entries = Vec::new();
    let mut id = 0u32;

    let projects = root.join("projects");
    let _ = std::fs::create_dir_all(&projects);
    let readme = projects.join("readme.md");
    let _ = std::fs::write(&readme, b"# projects\n");
    entries.push(entry(id, projects, EntryKind::Dir, None));
    id += 1;

    for (name, size) in [
        ("notes.txt", 128u64),
        ("photo.png", 2048),
        ("archive.zip", 4096),
        ("README.md", 512),
    ] {
        let path = root.join(name);
        let _ = std::fs::write(&path, vec![b'x'; size as usize]);
        entries.push(entry(id, path, EntryKind::File, Some(size)));
        id += 1;
    }

    let hidden = root.join(".env");
    let _ = std::fs::write(&hidden, b"CAJONERA=1\n");
    entries.push(entry(id, hidden, EntryKind::File, Some(11)));

    reset(state, &root, appearance);
    mount(state, entries, ListingState::Complete, None);
}

fn large(state: &mut AppState) {
    let root = fixture("large");
    let entries: Vec<FileEntry> = (0..10_000u32)
        .map(|i| {
            let is_dir = i % 100 == 0;
            let name = if is_dir {
                format!("folder-{i:05}")
            } else {
                format!("file-{i:05}.dat")
            };
            entry(
                i,
                root.join(name),
                if is_dir {
                    EntryKind::Dir
                } else {
                    EntryKind::File
                },
                if is_dir {
                    None
                } else {
                    Some(u64::from(i % 4096) * 4)
                },
            )
        })
        .collect();
    reset(state, &root, Appearance::Dark);
    mount(state, entries, ListingState::Complete, None);
}

fn error(state: &mut AppState) {
    let root = fixture_root().join("cajonera-scene-error").join("missing");
    reset(state, &root, Appearance::Dark);
    mount(
        state,
        Vec::new(),
        ListingState::Failed,
        Some(FsError::NotFound { path: root }),
    );
}

fn preferences(state: &mut AppState) {
    files(state);
    crate::views::shell::preferences::open(state, true);
}

fn files_light(state: &mut AppState) {
    files_with(state, Appearance::Light);
}

fn multipane_setup(
    state: &mut AppState,
    appearance: Appearance,
    preset: cajonera_core::session::LayoutPreset,
    popover_open: bool,
) {
    use cajonera_core::SplitAxis;
    use cajonera_core::config::{ConfigFile, SavedLayout, SavedLayoutNode};

    let root = fixture("multipane");
    let folders = [
        (
            "src",
            &[("main.rs", 2400u64), ("app.rs", 4120), ("state.rs", 9800)][..],
        ),
        (
            "docs",
            &[
                ("architecture.md", 6200),
                ("design.md", 5400),
                ("shortcuts.md", 1900),
            ][..],
        ),
        ("assets", &[("icon.png", 18432), ("logo.svg", 3100)][..]),
        (
            "releases",
            &[("cajonera-0.2.0.tar.gz", 8_420_000), ("SHA256SUMS", 256)][..],
        ),
    ];
    let mut dirs = Vec::new();
    for (name, items) in folders {
        let dir = root.join(name);
        let _ = std::fs::create_dir_all(&dir);
        let mut entries = Vec::new();
        for (i, (file, size)) in items.iter().enumerate() {
            let p = dir.join(file);
            let _ = std::fs::write(&p, b"sample");
            entries.push(entry(i as u32, p, EntryKind::File, Some(*size)));
        }
        dirs.push((dir, entries));
    }

    reset(state, &dirs[0].0, appearance);
    state.home = Some(root.clone());
    let mut cfg = ConfigFile::from_source(root.join("config.toml"), "");
    cfg.config_mut().layouts = vec![
        SavedLayout {
            name: "Dev Workspace".into(),
            root: SavedLayoutNode::Split {
                axis: SplitAxis::Horizontal,
                ratio: 0.5,
                first: Box::new(SavedLayoutNode::Leaf {
                    path: dirs[0].0.clone(),
                }),
                second: Box::new(SavedLayoutNode::Split {
                    axis: SplitAxis::Vertical,
                    ratio: 0.5,
                    first: Box::new(SavedLayoutNode::Leaf {
                        path: dirs[1].0.clone(),
                    }),
                    second: Box::new(SavedLayoutNode::Leaf {
                        path: dirs[2].0.clone(),
                    }),
                }),
            },
        },
        SavedLayout {
            name: "Release Grid".into(),
            root: SavedLayoutNode::Split {
                axis: SplitAxis::Vertical,
                ratio: 0.5,
                first: Box::new(SavedLayoutNode::Split {
                    axis: SplitAxis::Horizontal,
                    ratio: 0.5,
                    first: Box::new(SavedLayoutNode::Leaf {
                        path: dirs[0].0.clone(),
                    }),
                    second: Box::new(SavedLayoutNode::Leaf {
                        path: dirs[1].0.clone(),
                    }),
                }),
                second: Box::new(SavedLayoutNode::Split {
                    axis: SplitAxis::Horizontal,
                    ratio: 0.5,
                    first: Box::new(SavedLayoutNode::Leaf {
                        path: dirs[2].0.clone(),
                    }),
                    second: Box::new(SavedLayoutNode::Leaf {
                        path: dirs[3].0.clone(),
                    }),
                }),
            },
        },
    ];
    state.config = Some(cfg);
    state
        .workspace
        .apply_preset_active(preset, &root, ViewMode::Details);

    let leaves = state.visible_panes();
    for (idx, pane_id) in leaves.iter().enumerate() {
        let (ref dir, ref entries) = dirs[idx % dirs.len()];
        if let Some(pane) = state.pane_mut(*pane_id) {
            pane.nav.current = dir.clone();
            pane.dir.path = dir.clone();
            pane.dir.state = ListingState::Complete;
        }
        let mut files = FilesPane::new(appearance);
        files.change_directory(dir.clone(), entries.clone());
        files.set_focused(idx == 0);
        state.files.insert(*pane_id, files);
        state.refresh_pane_content(*pane_id);
    }
    state.workspace.focus_pane_index(0);
    state.shell.overlays.layouts_open = popover_open;
    state.sync_shell();
}

fn multipane_quad(state: &mut AppState) {
    multipane_setup(
        state,
        Appearance::Dark,
        cajonera_core::session::LayoutPreset::QuadGrid,
        false,
    );
}

fn multipane_popover(state: &mut AppState) {
    multipane_setup(
        state,
        Appearance::Dark,
        cajonera_core::session::LayoutPreset::ThreePanes,
        true,
    );
}

fn multipane_light(state: &mut AppState) {
    multipane_setup(
        state,
        Appearance::Light,
        cajonera_core::session::LayoutPreset::ThreePanes,
        true,
    );
}

/// The tree from the reference video: `Clients/2025/Invoices` on disk (so the
/// cascade panels list real folders) plus `Invoice December.pdf` at the root.
/// A live core runs the drop's move; unlike the other scenes this one touches
/// only its own temp fixture.
fn drag_cascade(state: &mut AppState) {
    struct NoopWake;
    impl cajonera_core::Wake for NoopWake {
        fn wake(&self) {}
    }

    let root = fixture("drag-cascade");
    let invoices = root.join("Clients").join("2025").join("Invoices");
    let _ = std::fs::create_dir_all(&invoices);
    let _ = std::fs::write(invoices.join("Invoice November.pdf"), b"november");
    let _ = std::fs::write(invoices.join("Invoice October.pdf"), b"october");
    let source = root.join("Invoice December.pdf");
    let _ = std::fs::write(&source, b"december");

    reset(state, &root, Appearance::Dark);
    mount(
        state,
        vec![
            entry(0, root.join("Clients"), EntryKind::Dir, None),
            entry(1, source, EntryKind::File, Some(8)),
        ],
        ListingState::Complete,
        None,
    );
    state.core = cajonera_core::CoreHandle::start(
        cajonera_core::Config::default(),
        std::sync::Arc::new(NoopWake),
    )
    .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `large` scene (10.000 entries) must stay virtualized and reach rest:
    /// one frame mounts a bounded window, `poll` has nothing to do, and Rune stops
    /// requesting frames within a few passes. This is the guard for `--snap --settle`
    /// on `large`: unbounded per-frame row building or a poll that always reports a
    /// change would show up here as a row-count explosion or a never-idle runtime.
    #[test]
    fn large_scene_is_virtualized_and_reaches_rest() {
        use crate::views::files::FilesHost;
        use rune::{Env, Runtime, Tx};

        fn app_view(state: &AppState, _cx: &mut rune::Cx<AppState>) -> rune::El {
            crate::views::shell::view(state, &state.shell)
        }

        fn on_big_stack(f: impl FnOnce() + Send + 'static) {
            // Windows debug builds overflow the 1 MiB main-thread stack during
            // headless layout (every scene, not just large).
            std::thread::Builder::new()
                .name("scene-large".into())
                .stack_size(16 * 1024 * 1024)
                .spawn(f)
                .expect("spawn scene thread")
                .join()
                .expect("scene thread panicked");
        }

        on_big_stack(|| {
            let mut state = AppState::default();
            large(&mut state);
            let mut rt = Runtime::new(state, app_view, (1180.0, 760.0), Env::new(true, 1.0));
            let mut tx = Tx::default();
            let mut frames = 0;
            for i in 0..30 {
                assert!(
                    !crate::poll::poll(&mut rt.state, i as f64 / 60.0, &mut tx),
                    "poll must have no work in a scene frame {i}"
                );
                let animating = rt.frame(0.0);
                let files = rt
                    .state
                    .files_pane()
                    .expect("the scene mounts its file view");
                assert!(
                    files.files().visible.end <= 100,
                    "only the visible window is mounted, got {:?}",
                    files.files().visible
                );
                let rows = rt.elements().iter().filter(|e| e.role == "row").count();
                assert!(
                    rows < 200,
                    "10.000 entries must not build every row ({rows} rows)"
                );
                frames += 1;
                if !animating {
                    break;
                }
            }
            assert!(
                frames < 30,
                "the scene still requests frames after {frames}"
            );
        });
    }

    #[test]
    fn scene_names_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for (name, _) in ALL {
            assert!(seen.insert(*name), "duplicate scene {name}");
        }
        assert_eq!(ALL.first().map(|(name, _)| *name), Some("empty"));
    }
}
