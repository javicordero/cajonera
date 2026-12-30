//! One bounded preview read at a time; a new selection cancels and supersedes the previous job.
use crate::{
    i18n::{t, t_args},
    state::AppState,
    views::files::format_size,
};
use cajonera_core::{
    CancelToken, EntryKind, FileEntry, Generation, ThumbClass,
    preview::{
        ArchiveListing, FontSampleColors, FontSampleSize, FontSpecimen, MarkdownDoc, PreviewError,
        RichPreview, RichPreviewKind, RichPreviewOptions, load_rich_preview,
    },
};
use std::{
    io::Read,
    path::{Path, PathBuf},
};

const LIMIT: usize = 8192;

/// One rasterized specimen line converted to GPU-ready `rune::Pixels`.
#[derive(Clone)]
pub struct RenderedFontLine {
    pub kind: FontSampleSize,
    pub size_pt: u16,
    /// Drawn size, in points.
    pub width: f32,
    pub height: f32,
    pub pixels: rune::Pixels,
}

/// Font specimen metadata paired with ready-to-paint `rune::Pixels` strips.
#[derive(Clone)]
pub struct RenderedFontSpecimen {
    pub family: String,
    pub subfamily: Option<String>,
    pub format: &'static str,
    pub glyph_count: u16,
    pub lines: Vec<RenderedFontLine>,
}

impl From<FontSpecimen> for RenderedFontSpecimen {
    fn from(spec: FontSpecimen) -> Self {
        let lines = spec
            .lines
            .into_iter()
            .map(|line| RenderedFontLine {
                kind: line.kind,
                size_pt: line.size_pt,
                width: line.width as f32 / spec.scale,
                height: line.height as f32 / spec.scale,
                pixels: rune::Pixels::from_rgba(line.width, line.height, line.rgba),
            })
            .collect();
        Self {
            family: spec.family,
            subfamily: spec.subfamily,
            format: spec.format,
            glyph_count: spec.glyph_count,
            lines,
        }
    }
}

/// Loaded preview payload held in UI state.
#[derive(Clone)]
pub enum PreviewContent {
    Text(String),
    Markdown(MarkdownDoc),
    Archive(ArchiveListing),
    Font(RenderedFontSpecimen),
}

/// Worker result before GPU pixel wrapping.
enum WorkerOutcome {
    Text(Option<String>),
    Rich(Option<RichPreview>),
}

type WorkerResult = Result<WorkerOutcome, PreviewError>;

/// Resolved preview state for the currently selected file.
#[derive(Clone)]
pub enum PreviewOutcome {
    Ready(PreviewContent),
    TooLarge(u64),
    Unavailable,
    Error(String),
}

impl PreviewOutcome {
    fn from_worker(result: WorkerResult) -> Self {
        match result {
            Ok(WorkerOutcome::Text(Some(text))) => Self::Ready(PreviewContent::Text(text)),
            Ok(WorkerOutcome::Text(None)) | Ok(WorkerOutcome::Rich(None)) => Self::Unavailable,
            Ok(WorkerOutcome::Rich(Some(RichPreview::Markdown(doc)))) => {
                Self::Ready(PreviewContent::Markdown(doc))
            }
            Ok(WorkerOutcome::Rich(Some(RichPreview::Archive(listing)))) => {
                Self::Ready(PreviewContent::Archive(listing))
            }
            Ok(WorkerOutcome::Rich(Some(RichPreview::Font(specimen)))) => {
                Self::Ready(PreviewContent::Font(specimen.into()))
            }
            Err(PreviewError::TooLarge(size)) => Self::TooLarge(size),
            Err(PreviewError::Unavailable | PreviewError::Cancelled) => Self::Unavailable,
            Err(PreviewError::Failed(msg)) => Self::Error(msg),
        }
    }
}

/// How large Quick Look shows the content of a file: a place in [`Self::LEVELS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zoom(usize);

impl Zoom {
    const LEVELS: [f32; 12] = [
        0.5, 0.67, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0,
    ];

    pub fn factor(self) -> f32 {
        Self::LEVELS[self.0]
    }

    /// `steps` levels away, smaller when negative.
    pub fn step(self, steps: i32) -> Self {
        let last = Self::LEVELS.len() - 1;
        Self(self.0.saturating_add_signed(steps as isize).min(last))
    }
}

impl Default for Zoom {
    fn default() -> Self {
        Self(4)
    }
}

/// What a font sample was drawn for: a change in any of it draws the sample again.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct FontLook {
    ink: [u8; 4],
    width: u32,
    scale: f32,
}

impl FontLook {
    pub(crate) fn of(state: &AppState, scale: f32) -> Self {
        /// Resizing the panel draws again only once per step.
        const STEP: u32 = 40;
        let ink = state.appearance().palette().text_primary;
        let mut scale = scale;
        let width = if state.quick_preview.is_some() {
            // Larger letters, and fewer of them so that they fit.
            let zoom = state.preview_zoom.factor();
            scale *= zoom;
            (676.0 / zoom) as u32
        } else {
            let inner = (state.shell.inspector_width - 44.0).max(0.0) as u32;
            (inner / STEP * STEP).max(200)
        };
        Self {
            ink: [ink.r, ink.g, ink.b, 255],
            width,
            scale,
        }
    }

    pub(crate) fn options(self) -> RichPreviewOptions {
        RichPreviewOptions {
            font_colors: FontSampleColors { ink: self.ink },
            font_width: self.width,
            font_scale: self.scale,
        }
    }
}

#[derive(Clone, PartialEq)]
struct TargetKey {
    generation: Generation,
    path: PathBuf,
    font: Option<FontLook>,
}

#[derive(Default)]
pub struct Preview {
    target: Option<TargetKey>,
    pending: Option<rune::task::Reply<WorkerResult>>,
    result: Option<PreviewOutcome>,
    /// When true, Markdown previews show raw source text instead of formatted blocks.
    markdown_raw: bool,
    /// Panel-sized rendition requested for the inspector image: the inspector
    /// draws the file-view thumbnail across the panel width, so the rendition
    /// class comes from the panel width and scale (see poll).
    image_request: Option<(Generation, PathBuf, ThumbClass)>,
    cancel: Option<CancelToken>,
}

impl Drop for Preview {
    fn drop(&mut self) {
        if let Some(token) = self.cancel.take() {
            token.cancel();
        }
    }
}

pub(crate) fn read_text(path: &Path) -> Result<Option<String>, String> {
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
            target: Some(TargetKey {
                generation: Generation(0),
                path,
                font: None,
            }),
            result: Some(PreviewOutcome::Ready(PreviewContent::Text(text))),
            pending: None,
            markdown_raw: false,
            image_request: None,
            cancel: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_content(path: PathBuf, content: PreviewContent) -> Self {
        Self::seed_rich(Generation(0), path, None, content)
    }

    pub(crate) fn seed_rich(
        generation: Generation,
        path: PathBuf,
        font: Option<FontLook>,
        content: PreviewContent,
    ) -> Self {
        Self {
            target: Some(TargetKey {
                generation,
                path,
                font,
            }),
            result: Some(PreviewOutcome::Ready(content)),
            pending: None,
            markdown_raw: false,
            image_request: None,
            cancel: None,
        }
    }

    /// Whether Markdown previews currently show raw plain text instead of formatted blocks.
    pub fn markdown_raw(&self) -> bool {
        self.markdown_raw
    }

    /// Toggles between rendered Markdown and raw plain-text source.
    pub fn toggle_markdown_raw(&mut self) {
        self.markdown_raw = !self.markdown_raw;
    }

    /// Returns the loaded outcome for `entry`, or `None` if it is still loading or for another file.
    pub fn outcome_for(&self, entry: &FileEntry) -> Option<&PreviewOutcome> {
        if self.target.as_ref()?.path != entry.path() {
            return None;
        }
        self.result.as_ref()
    }

    /// Whether a preview request is currently in flight for `entry`.
    pub fn is_loading(&self, entry: &FileEntry) -> bool {
        self.target.as_ref().is_some_and(|t| t.path == entry.path()) && self.result.is_none()
    }

    /// Plain-text fallback representation (used by Columns view and plain-text files).
    pub fn text_for(&self, entry: &FileEntry) -> Option<String> {
        if self.target.as_ref()?.path != entry.path() {
            return None;
        }
        Some(match &self.result {
            Some(PreviewOutcome::Ready(PreviewContent::Text(text))) => text.clone(),
            Some(PreviewOutcome::Ready(PreviewContent::Markdown(doc))) => doc.raw.clone(),
            Some(PreviewOutcome::Ready(_)) => return None,
            Some(PreviewOutcome::TooLarge(size)) => {
                t_args("preview.too_large", &[("size", format_size(Some(*size)))])
            }
            Some(PreviewOutcome::Unavailable) => t("preview.unavailable"),
            Some(PreviewOutcome::Error(error)) => {
                t_args("preview.error", &[("error", error.clone())])
            }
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

    fn clear_active(&mut self) {
        if let Some(token) = self.cancel.take() {
            token.cancel();
        }
        self.target = None;
        self.pending = None;
        self.result = None;
    }
}

pub fn poll(state: &mut AppState, visible: bool, scale: f32) -> bool {
    if let Some(path) = &state.quick_preview
        && state
            .selected_entry()
            .is_none_or(|e| e.path() != *path || e.kind != EntryKind::File)
    {
        state.quick_preview = None;
        return true;
    }
    if state.quick_preview.is_none()
        && !state.shell.inspector_open
        && crate::columns::preview_width(state).is_none()
    {
        let had = state.preview.target.is_some() || state.preview.pending.is_some();
        state.preview.clear_active();
        state.preview.image_request = None;
        return had;
    }
    if !visible {
        return false;
    }
    let look = FontLook::of(state, scale);
    let current = state
        .selected_entry()
        .filter(|_| state.active_archive().is_none())
        .filter(|e| {
            e.kind == EntryKind::File
                && (RichPreviewKind::of(&e.path()).is_some()
                    || !crate::views::files::has_thumbnail(e))
        });
    let generation = state.workspace.active_pane().map(|p| p.dir.generation);
    let desired = current.zip(generation).map(|(entry, generation)| {
        let font =
            (RichPreviewKind::of(&entry.path()) == Some(RichPreviewKind::Font)).then_some(look);
        TargetKey {
            generation,
            path: entry.path(),
            font,
        }
    });

    let same = desired == state.preview.target;
    if !same && state.preview.pending.is_some() {
        // Cancel the superseded job immediately so rapid file switching never stalls.
        if let Some(token) = state.preview.cancel.take() {
            token.cancel();
        }
        state.preview.pending = None;
        state.preview.target = None;
    }

    if let Some(task) = &mut state.preview.pending {
        let Some(result) = task.take() else {
            return false;
        };
        state.preview.pending = None;
        if same {
            let outcome = match result {
                Ok(worker_result) => PreviewOutcome::from_worker(worker_result),
                Err(error) => PreviewOutcome::Error(error.to_string()),
            };
            state.preview.result = Some(outcome);
            return true;
        }
    } else if same {
        return false;
    }

    let Some(target) = desired else {
        state.preview.clear_active();
        return true;
    };

    let path = target.path.clone();
    let rich_kind = RichPreviewKind::of(&path);
    let options = look.options();

    // The same file at another size keeps showing what it has until the new one is ready.
    let same_file =
        state.preview.target.as_ref().is_some_and(|shown| {
            shown.generation == target.generation && shown.path == target.path
        });
    state.preview.target = Some(target);
    if !same_file {
        state.preview.result = None;
    }
    let cancel = CancelToken::default();
    state.preview.cancel = Some(cancel.clone());

    match rune::task::spawn_reply("file-preview", state.wake.clone(), move || {
        if rich_kind.is_some() {
            load_rich_preview(&path, &options, &cancel).map(WorkerOutcome::Rich)
        } else {
            #[cfg(target_os = "linux")]
            let text_res = crate::preview_worker::text(&path, &cancel);
            #[cfg(not(target_os = "linux"))]
            let text_res = read_text(&path);
            text_res
                .map(WorkerOutcome::Text)
                .map_err(PreviewError::Failed)
        }
    }) {
        Ok(task) => state.preview.pending = Some(task),
        Err(error) => state.preview.result = Some(PreviewOutcome::Error(error.to_string())),
    }
    true
}
