//! One bounded read at a time; a new selection supersedes the previous result.
use crate::{
    i18n::{t, t_args},
    state::AppState,
};
use cajonera_core::{EntryKind, FileEntry, Generation, ThumbClass};
use std::{
    io::Read,
    path::{Path, PathBuf},
};

const LIMIT: usize = 8192;
type Content = Result<Option<String>, String>;

#[derive(Default)]
pub struct Preview {
    target: Option<(Generation, PathBuf)>,
    pending: Option<rune::task::Reply<Content>>,
    result: Option<Content>,
    /// Panel-sized rendition requested for the inspector image: the inspector
    /// draws the file-view thumbnail across the panel width, so the rendition
    /// class comes from the panel width and scale (see poll).
    image_request: Option<(Generation, PathBuf, ThumbClass)>,
    #[cfg(target_os = "linux")]
    cancel: Option<cajonera_core::CancelToken>,
}

#[cfg(target_os = "linux")]
impl Drop for Preview {
    fn drop(&mut self) {
        if let Some(token) = self.cancel.take() {
            token.cancel();
        }
    }
}

pub(crate) fn read_text(path: &Path) -> Content {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let metadata = std::fs::symlink_metadata(path)?;
        if metadata.is_file() && !cajonera_core::platform::is_online_only(&metadata) {
            std::fs::File::open(path)?
                .take((LIMIT + 1) as u64)
                .read_to_end(&mut bytes)?;
        }
        Ok(bytes)
    };
    let mut bytes = read().map_err(|e| e.to_string())?;
    if bytes.is_empty() || bytes.contains(&0) {
        return Ok(None);
    }
    let truncated = bytes.len() > LIMIT;
    bytes.truncate(LIMIT);
    if let Err(e) = std::str::from_utf8(&bytes) {
        if truncated && e.error_len().is_none() {
            bytes.truncate(e.valid_up_to());
        } else {
            return Ok(None);
        }
    }
    let mut text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    if truncated {
        text.push_str("\n…");
    }
    Ok(Some(text))
}

impl Preview {
    #[cfg(test)]
    pub(crate) fn with_text(path: PathBuf, text: String) -> Self {
        Self {
            target: Some((Generation(0), path)),
            result: Some(Ok(Some(text))),
            pending: None,
            image_request: None,
            #[cfg(target_os = "linux")]
            cancel: None,
        }
    }

    pub fn text_for(&self, entry: &FileEntry) -> Option<String> {
        if self.target.as_ref()?.1 != entry.path {
            return None;
        }
        Some(match &self.result {
            Some(Ok(Some(text))) => text.clone(),
            Some(Ok(None)) => t("preview.unavailable"),
            Some(Err(error)) => t_args("preview.error", &[("error", error.clone())]),
            None => t("common.loading"),
        })
    }

    /// The panel-sized rendition already requested for the inspector, if any.
    pub fn image_request(&self) -> Option<(Generation, PathBuf, ThumbClass)> {
        self.image_request.clone()
    }

    /// Remembers a panel-sized rendition request so poll does not re-issue it
    /// every frame while it is pending or already cached.
    pub fn note_image_request(&mut self, generation: Generation, path: PathBuf, class: ThumbClass) {
        self.image_request = Some((generation, path, class));
    }
}

pub fn poll(state: &mut AppState, visible: bool) -> bool {
    if let Some(path) = &state.quick_preview
        && state
            .selected_entry()
            .is_none_or(|e| e.path != *path || e.kind != EntryKind::File)
    {
        state.quick_preview = None;
        return true;
    }
    if state.quick_preview.is_none()
        && !state.shell.inspector_open
        && crate::columns::preview_width(state).is_none()
    {
        state.preview = Preview::default();
        return false;
    }
    if !visible {
        return false;
    }
    let current = state
        .selected_entry()
        .filter(|e| e.kind == EntryKind::File && !crate::views::files::has_thumbnail(e));
    let generation = state.workspace.active_pane().map(|p| p.dir.generation);
    let same = match (current, &state.preview.target) {
        (Some(entry), Some((g, path))) => Some(*g) == generation && entry.path == *path,
        (None, None) => true,
        _ => false,
    };
    let target = if same {
        None
    } else {
        current.zip(generation).map(|(e, g)| (g, e.path.clone()))
    };
    #[cfg(target_os = "linux")]
    if !same && state.preview.pending.is_some() {
        if let Some(token) = state.preview.cancel.take() {
            token.cancel();
        }
        state.preview.target = None;
    }
    if let Some(task) = &mut state.preview.pending {
        let Some(result) = task.take() else {
            return false;
        };
        state.preview.pending = None;
        if same {
            state.preview.result = Some(result.unwrap_or_else(|e| Err(e.to_string())));
            return true;
        }
    } else if same {
        return false;
    }
    let Some((generation, path)) = target else {
        state.preview = Preview::default();
        return true;
    };
    state.preview.target = Some((generation, path.clone()));
    state.preview.result = None;
    #[cfg(target_os = "linux")]
    let cancel = {
        let token = cajonera_core::CancelToken::default();
        state.preview.cancel = Some(token.clone());
        token
    };
    match rune::task::spawn_reply("file-preview", state.wake.clone(), move || {
        #[cfg(target_os = "linux")]
        {
            crate::preview_worker::text(&path, &cancel)
        }
        #[cfg(not(target_os = "linux"))]
        {
            read_text(&path)
        }
    }) {
        Ok(task) => state.preview.pending = Some(task),
        Err(error) => state.preview.result = Some(Err(error.to_string())),
    }
    true
}
