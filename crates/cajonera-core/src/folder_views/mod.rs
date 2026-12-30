//! Folders that remember how they are shown.
//!
//! - [`FolderLook`]: view mode, sort, icon size and grouping of one folder.
//! - [`FolderViewLibrary`]: the saved folders, bounded, and the rule that picks what a
//!   folder shows: its own view, then the view of the nearest folder above that applies
//!   to the ones inside, then the normal view.
//! - [`FolderViewStore`]: `folder-views.json` in the state directory, written atomically.
//! - [`FolderViewSaver`]: the thread that writes it, so the UI never waits for the disk.
//!
//! Nothing is ever written inside the user's folders.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};

use crate::config::atomic_write;
use crate::config::favorites::normalize_absolute;
use crate::model::{SortSpec, ViewMode};

/// Folders kept at most. Past this, the one saved longest ago is dropped.
pub const MAX_FOLDER_VIEWS: usize = 1000;

/// A valid file is far smaller than this; anything larger is not read into memory.
const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;

const SCHEMA: u32 = 1;

/// How one folder is shown.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct FolderLook {
    pub mode: ViewMode,
    pub sort: SortSpec,
    /// Icon side in points, for the Icons view.
    pub icon_size: u16,
    /// Details and list row heights, grid and photo gaps in logical pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing: Option<[u8; 4]>,
    pub group_by_kind: bool,
}

/// One saved folder.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SavedFolder {
    /// Normalized absolute path.
    pub path: String,
    /// `None` keeps the normal view here, even inside a folder that applies its own.
    pub view: Option<FolderLook>,
    /// Also used by the folders inside, at any depth, that have nothing closer.
    pub apply_below: bool,
}

/// Where the view of a folder comes from.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum ViewOrigin {
    /// Nothing saved applies: the normal view.
    #[default]
    Normal,
    /// Saved for this folder.
    Own,
    /// Saved for this folder above it.
    Inherited(PathBuf),
}

/// What the library says about one folder. No `look` means the normal view.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ResolvedView {
    pub origin: ViewOrigin,
    pub look: Option<FolderLook>,
}

/// Saved folders, from the one saved longest ago to the latest.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FolderViewLibrary {
    folders: Vec<SavedFolder>,
    /// Comparison key of a path -> position in `folders`.
    index: HashMap<String, usize>,
}

impl FolderViewLibrary {
    fn from_folders(folders: Vec<SavedFolder>) -> Self {
        let mut library = Self {
            folders,
            index: HashMap::new(),
        };
        library.reindex();
        library
    }

    /// Rebuild the index after any change: the last entry for a path wins and the oldest
    /// ones past the limit go.
    fn reindex(&mut self) {
        let mut seen = HashSet::new();
        let mut folders: Vec<SavedFolder> = std::mem::take(&mut self.folders)
            .into_iter()
            .rev()
            .filter(|folder| seen.insert(fold(&folder.path)))
            .take(MAX_FOLDER_VIEWS)
            .collect();
        folders.reverse();
        self.index = folders
            .iter()
            .enumerate()
            .map(|(at, folder)| (fold(&folder.path), at))
            .collect();
        self.folders = folders;
    }

    pub fn len(&self) -> usize {
        self.folders.len()
    }

    pub fn is_empty(&self) -> bool {
        self.folders.is_empty()
    }

    fn get(&self, normalized: &Path) -> Option<&SavedFolder> {
        self.index
            .get(&fold(normalized.to_str()?))
            .map(|at| &self.folders[*at])
    }

    /// What is saved for exactly this folder.
    pub fn own(&self, path: &Path) -> Option<&SavedFolder> {
        self.get(&normalize(path)?)
    }

    /// The nearest folder above `path` that applies its view to the ones inside.
    pub fn above(&self, path: &Path) -> Option<&SavedFolder> {
        if self.is_empty() {
            return None;
        }
        normalize(path)?
            .ancestors()
            .skip(1)
            .find_map(|dir| self.get(dir).filter(|folder| folder.apply_below))
    }

    /// The view of `path`: its own, then the nearest inherited one, then the normal view.
    /// Works on the paths alone and never touches the disk.
    pub fn resolve(&self, path: &Path) -> ResolvedView {
        if let Some(own) = self.own(path) {
            return ResolvedView {
                origin: ViewOrigin::Own,
                look: own.view,
            };
        }
        match self.above(path) {
            Some(above) => ResolvedView {
                origin: ViewOrigin::Inherited(PathBuf::from(&above.path)),
                look: above.view,
            },
            None => ResolvedView::default(),
        }
    }

    /// Save the view of one folder. Returns `false`, changing nothing, for a path that
    /// cannot be stored: a relative one or one that is not valid Unicode.
    pub fn set(&mut self, path: &Path, view: Option<FolderLook>, apply_below: bool) -> bool {
        let Some(path) = normalize(path).and_then(|path| path.to_str().map(str::to_owned)) else {
            return false;
        };
        self.folders.push(SavedFolder {
            path,
            view,
            apply_below,
        });
        self.reindex();
        true
    }

    /// Forget one folder. Returns whether it was saved.
    pub fn remove(&mut self, path: &Path) -> bool {
        let Some(at) =
            normalize(path).and_then(|path| self.index.get(&fold(path.to_str()?)).copied())
        else {
            return false;
        };
        self.folders.remove(at);
        self.reindex();
        true
    }

    /// Forget every folder. Returns whether there was any.
    pub fn clear(&mut self) -> bool {
        let any = !self.is_empty();
        *self = Self::default();
        any
    }

    /// Follow folders that were renamed or moved, together with the saved folders inside
    /// them. A moved folder replaces what was saved for its new path. Returns whether
    /// anything changed.
    pub fn relocate(&mut self, moves: &[(PathBuf, PathBuf)]) -> bool {
        if self.is_empty() {
            return false;
        }
        let targets: HashMap<String, PathBuf> = moves
            .iter()
            .filter_map(|(from, to)| {
                let from = normalize(from)?;
                Some((fold(from.to_str()?), normalize(to)?))
            })
            .collect();
        let mut kept = Vec::new();
        let mut moved = Vec::new();
        for folder in &self.folders {
            let path = Path::new(&folder.path);
            let target = path.ancestors().find_map(|dir| {
                let to = targets.get(&fold(dir.to_str()?))?;
                let rest = path.strip_prefix(dir).ok()?;
                // Joining an empty rest would leave a trailing separator.
                let to = if rest.as_os_str().is_empty() {
                    to.clone()
                } else {
                    to.join(rest)
                };
                to.to_str().map(str::to_owned)
            });
            match target {
                Some(path) => moved.push(SavedFolder {
                    path,
                    ..folder.clone()
                }),
                None => kept.push(folder.clone()),
            }
        }
        if moved.is_empty() {
            return false;
        }
        kept.extend(moved);
        self.folders = kept;
        self.reindex();
        true
    }
}

/// Absolute path without `.`, `..` or a verbatim prefix, so one folder has one spelling.
fn normalize(path: &Path) -> Option<PathBuf> {
    #[cfg(windows)]
    if let Some(rest) = path.to_str().and_then(|raw| raw.strip_prefix(r"\\?\")) {
        let plain = match rest.strip_prefix(r"UNC\") {
            Some(share) => format!(r"\\{share}"),
            None => rest.to_owned(),
        };
        if let Some(normalized) = normalize_absolute(Path::new(&plain)) {
            return Some(normalized);
        }
    }
    normalize_absolute(path)
}

/// Comparison key: Windows paths ignore case.
fn fold(path: &str) -> String {
    if cfg!(windows) {
        path.to_lowercase()
    } else {
        path.to_owned()
    }
}

/// The library read at launch.
#[derive(Clone, Debug, Default)]
pub struct LoadedFolderViews {
    pub library: FolderViewLibrary,
    /// The file could not be used. Whatever could be read of it is in `library`.
    pub damaged: bool,
}

#[derive(Serialize)]
struct FileOut<'a> {
    schema: u32,
    folders: &'a [SavedFolder],
}

#[derive(Deserialize)]
struct FileIn {
    schema: u32,
    /// Decoded one by one, so one bad entry does not take the others with it.
    folders: Vec<serde_json::Value>,
}

/// `folder-views.json`.
#[derive(Clone, Debug)]
pub struct FolderViewStore {
    path: PathBuf,
}

impl FolderViewStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// Read the file. A missing one is an empty library. A damaged one is set aside as
    /// `.bak` and never prevents the launch.
    pub fn load(&self) -> LoadedFolderViews {
        let raw = match self.read() {
            Ok(Some(raw)) => raw,
            Ok(None) => return LoadedFolderViews::default(),
            Err(error) => return self.damaged(&error.to_string(), Vec::new()),
        };
        let file = match serde_json::from_slice::<FileIn>(&raw) {
            Ok(file) if file.schema == SCHEMA => file,
            Ok(file) => {
                return self.damaged(&format!("unsupported schema {}", file.schema), Vec::new());
            }
            Err(error) => return self.damaged(&error.to_string(), Vec::new()),
        };
        let total = file.folders.len();
        let folders: Vec<SavedFolder> = file
            .folders
            .into_iter()
            .filter_map(|value| serde_json::from_value::<SavedFolder>(value).ok())
            .filter_map(|folder| {
                let path = normalize(Path::new(&folder.path))?.to_str()?.to_owned();
                Some(SavedFolder { path, ..folder })
            })
            .collect();
        if folders.len() < total {
            let lost = total - folders.len();
            return self.damaged(&format!("{lost} unreadable entries"), folders);
        }
        LoadedFolderViews {
            library: FolderViewLibrary::from_folders(folders),
            damaged: false,
        }
    }

    fn read(&self) -> io::Result<Option<Vec<u8>>> {
        let size = match fs::metadata(&self.path) {
            Ok(meta) => meta.len(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if size > MAX_FILE_BYTES {
            return Err(io::Error::other("the file is too large"));
        }
        fs::read(&self.path).map(Some)
    }

    fn damaged(&self, reason: &str, folders: Vec<SavedFolder>) -> LoadedFolderViews {
        tracing::warn!(path = %self.path.display(), reason, "could not read the folder views");
        // Set it aside once: the next save must not destroy it, and the next launch must
        // not report it again.
        if let Err(error) = fs::rename(&self.path, self.path.with_extension("json.bak")) {
            tracing::warn!(%error, "could not set the damaged folder views aside");
        }
        let library = FolderViewLibrary::from_folders(folders);
        if !library.is_empty()
            && let Err(error) = self.save(&library)
        {
            tracing::warn!(error, "could not save the recovered folder views");
        }
        LoadedFolderViews {
            library,
            damaged: true,
        }
    }

    /// Write the library atomically.
    pub fn save(&self, library: &FolderViewLibrary) -> Result<(), String> {
        let mut bytes = serde_json::to_vec_pretty(&FileOut {
            schema: SCHEMA,
            folders: &library.folders,
        })
        .map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        atomic_write(&self.path, &bytes)
            .map_err(|error| format!("{}: {error}", self.path.display()))
    }
}

/// Writes the library on its own thread. Dropping it waits for the last write.
pub struct FolderViewSaver {
    queue: Option<mpsc::Sender<FolderViewLibrary>>,
    errors: mpsc::Receiver<String>,
    thread: Option<JoinHandle<()>>,
}

impl FolderViewSaver {
    /// `wake` runs after a failed write, so the UI picks the error up.
    pub fn start(store: FolderViewStore, wake: impl Fn() + Send + 'static) -> Option<Self> {
        let (queue, jobs) = mpsc::channel::<FolderViewLibrary>();
        let (report, errors) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("cajonera-folder-views".to_owned())
            .spawn(move || {
                while let Ok(mut library) = jobs.recv() {
                    // Only the latest one matters.
                    while let Ok(newer) = jobs.try_recv() {
                        library = newer;
                    }
                    if let Err(error) = store.save(&library)
                        && report.send(error).is_ok()
                    {
                        wake();
                    }
                }
            })
            .ok()?;
        Some(Self {
            queue: Some(queue),
            errors,
            thread: Some(thread),
        })
    }

    pub fn save(&self, library: &FolderViewLibrary) {
        if let Some(queue) = &self.queue {
            let _ = queue.send(library.clone());
        }
    }

    /// The reason of a write that failed since the last call.
    pub fn take_error(&self) -> Option<String> {
        self.errors.try_iter().last()
    }
}

impl Drop for FolderViewSaver {
    fn drop(&mut self) {
        self.queue = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests;
