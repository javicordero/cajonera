//! One bounded preview read at a time; a new selection cancels and supersedes the previous job.
use crate::{
    highlight::{Language, Mark},
    i18n::{t, t_args},
    state::AppState,
    views::files::format_size,
};
use cajonera_core::{
    CancelToken, EntryKind, FileEntry, Generation, ThumbClass,
    preview::{
        ArchiveListing, FontSampleColors, FontSampleSize, FontSpecimen, JsonError, JsonNode,
        JsonTree, MarkdownDoc, PreviewError, RichPreview, RichPreviewKind, RichPreviewOptions,
        SourceText, Table, load_rich_preview,
    },
};
use std::{
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

/// Most text the Columns view shows: it lays it all out at once.
const COLUMN_TEXT: usize = 8192;
/// Places a tab takes in the text views.
pub const TAB: &str = "    ";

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

/// Part of a [`TextDoc`] that draws as one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextRow {
    pub range: Range<usize>,
    /// The line of the file, from 1, on the first row of each.
    pub line: Option<u32>,
}

/// Text ready to be shown, with its colours.
#[derive(Default)]
pub struct TextDoc {
    source: Option<SourceText>,
    /// Whether the file goes on past what is shown.
    pub truncated: bool,
    /// Code, configuration, logs and the text of data files have line numbers.
    pub numbered: bool,
    pub lines: usize,
    pub marks: Vec<Mark>,
    /// Where a JSON file fails.
    pub error: Option<JsonError>,
    /// The rows for the last width asked for, in characters.
    rows: parking_lot::Mutex<Option<(usize, Arc<[TextRow]>)>>,
}

impl TextDoc {
    pub fn new(source: SourceText, numbered: bool, marks: Vec<Mark>) -> Self {
        let (shown, truncated) = source.shown();
        Self {
            truncated,
            numbered,
            lines: shown.lines().count(),
            marks,
            source: Some(source),
            ..Self::default()
        }
    }

    /// Text without colours or line numbers.
    pub fn plain(text: &str) -> Self {
        let source = SourceText {
            text: text.into(),
            truncated: false,
        };
        Self::new(source, false, Vec::new())
    }

    /// Colours the text of `path`. Not for the UI thread.
    pub fn of_file(path: &Path, source: SourceText, cancel: &CancelToken) -> Self {
        let shown = source.shown().0;
        let language = Language::of(path, shown);
        let marks = language.map(|language| language.marks(shown, cancel));
        let data = matches!(
            RichPreviewKind::of(path),
            Some(RichPreviewKind::Table | RichPreviewKind::Json)
        );
        Self::new(
            source,
            language.is_some() || data,
            marks.unwrap_or_default(),
        )
    }

    /// What is shown of the file.
    pub fn text(&self) -> &str {
        self.source.as_ref().map_or("", |source| source.shown().0)
    }

    /// The text cut in rows of at most `columns` characters.
    pub fn rows(&self, columns: usize) -> Arc<[TextRow]> {
        let mut cached = self.rows.lock();
        if let Some((width, rows)) = &*cached
            && *width == columns
        {
            return rows.clone();
        }
        let rows: Arc<[TextRow]> = wrap(self.text(), columns).into();
        *cached = Some((columns, rows.clone()));
        rows
    }

    /// The colours inside `range`.
    pub fn marks_in(&self, range: &Range<usize>) -> &[Mark] {
        let first = self
            .marks
            .partition_point(|mark| mark.end as usize <= range.start);
        let count = self.marks[first..].partition_point(|mark| (mark.start as usize) < range.end);
        &self.marks[first..first + count]
    }
}

/// Parts of `text` that each draw as one line, which keeps every paint operation short even
/// for minified HTML and long URLs.
fn wrap(text: &str, columns: usize) -> Vec<TextRow> {
    let mut rows = Vec::new();
    let mut next = 0;
    for (full, number) in text.split_inclusive('\n').zip(1..) {
        let mut start = next;
        next += full.len();
        let line = full.strip_suffix('\n').unwrap_or(full);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let from = start;
        let mut used = 0;
        let mut first = Some(number);
        for (at, ch) in line.char_indices() {
            let cells = match ch {
                '\t' => TAB.len(),
                ch if ch as u32 >= 0x2e80 => 2,
                _ => 1,
            };
            if used + cells > columns && from + at > start {
                rows.push(TextRow {
                    range: start..from + at,
                    line: first.take(),
                });
                start = from + at;
                used = 0;
            }
            used += cells;
        }
        rows.push(TextRow {
            range: start..from + line.len(),
            line: first,
        });
    }
    rows
}

/// Which values of a JSON tree are open, and the one the keys act on.
#[derive(Default)]
pub struct TreeView {
    nodes: Arc<[JsonNode]>,
    open: Vec<bool>,
    /// The values in sight, from top to bottom.
    rows: Rc<[u32]>,
    /// A place in `rows`.
    cursor: Option<usize>,
}

impl TreeView {
    fn new(nodes: Arc<[JsonNode]>) -> Self {
        /// Levels open by themselves as long as the tree stays around this long.
        const ROWS: usize = 200;
        let mut levels: Vec<usize> = Vec::new();
        for node in &*nodes {
            let depth = usize::from(node.depth);
            if levels.len() <= depth {
                levels.resize(depth + 1, 0);
            }
            levels[depth] += 1;
        }
        let mut rows = 0;
        let fitting = levels
            .iter()
            .take_while(|count| {
                rows += **count;
                rows <= ROWS
            })
            .count();
        // The values of the root always show.
        let depth = fitting.max(2) - 1;
        let open = nodes
            .iter()
            .map(|node| usize::from(node.depth) < depth)
            .collect();
        let mut tree = Self {
            nodes,
            open,
            ..Self::default()
        };
        tree.lay_out();
        tree
    }

    fn lay_out(&mut self) {
        let mut rows = Vec::new();
        let mut at = 0;
        while let Some(node) = self.nodes.get(at) {
            rows.push(at as u32);
            at = if self.open[at] {
                at + 1
            } else {
                node.next as usize
            };
        }
        self.rows = rows.into();
    }

    pub fn rows(&self) -> &Rc<[u32]> {
        &self.rows
    }

    pub fn cursor(&self) -> Option<usize> {
        self.cursor
    }

    /// Whether the value in a row shows what it holds; `None` when it holds nothing.
    pub fn is_open(&self, row: usize) -> Option<bool> {
        let at = *self.rows.get(row)? as usize;
        (self.nodes[at].children > 0).then_some(self.open[at])
    }

    /// Opens or closes the value in a row, which becomes the current one.
    pub fn toggle(&mut self, row: usize) {
        if row >= self.rows.len() {
            return;
        }
        self.cursor = Some(row);
        if let Some(open) = self.is_open(row) {
            self.open[self.rows[row] as usize] = !open;
            self.lay_out();
        }
    }

    /// Moves the current row; false for a key the tree does not use.
    pub fn key(&mut self, key: &rune::Key) -> bool {
        use rune::Key;
        const PAGE: usize = 12;
        let last = self.rows.len().saturating_sub(1);
        // The first key shows where the tree is.
        let at = self.cursor.unwrap_or(0).min(last);
        let next = match key {
            Key::Up if self.cursor.is_some() => at.saturating_sub(1),
            Key::Down if self.cursor.is_some() => at + 1,
            Key::Up | Key::Down | Key::Home => 0,
            Key::End => last,
            Key::PageUp => at.saturating_sub(PAGE),
            Key::PageDown => at + PAGE,
            Key::Right => match self.is_open(at) {
                Some(false) => {
                    self.toggle(at);
                    at
                }
                Some(true) => at + 1,
                None => at,
            },
            Key::Left if self.is_open(at) == Some(true) => {
                self.toggle(at);
                at
            }
            Key::Left => {
                let depth = |row: usize| self.nodes[self.rows[row] as usize].depth;
                (0..at)
                    .rev()
                    .find(|row| depth(*row) < depth(at))
                    .unwrap_or(at)
            }
            _ => return false,
        };
        self.cursor = Some(next.min(last));
        true
    }
}

/// Loaded preview payload held in UI state.
#[derive(Clone)]
pub enum PreviewContent {
    Text(Arc<TextDoc>),
    Markdown(MarkdownDoc),
    Archive(ArchiveListing),
    Font(RenderedFontSpecimen),
    /// A table and the text it comes from.
    Table(Arc<Table>, Arc<TextDoc>),
    /// JSON values and the text they come from.
    Json(JsonTree, Arc<TextDoc>),
}

impl PreviewContent {
    /// The preview of a file with this text, for scenes and tests.
    pub(crate) fn of_text(path: &Path, text: &str) -> Option<Self> {
        let cancel = CancelToken::default();
        let source = SourceText {
            text: text.into(),
            truncated: false,
        };
        let outcome = if RichPreviewKind::of(path).is_some() {
            let rich = cajonera_core::preview::preview_data(path, source, &cancel).ok()?;
            WorkerOutcome::of(rich, path, &cancel)
        } else {
            WorkerOutcome::Text(Some(TextDoc::of_file(path, source, &cancel)))
        };
        match PreviewOutcome::from_worker(Ok(outcome)) {
            PreviewOutcome::Ready(content) => Some(content),
            _ => None,
        }
    }

    /// Whether it can be shown both ways: as it reads and as the text of the file.
    pub fn has_source(&self) -> bool {
        matches!(self, Self::Markdown(_) | Self::Table(..) | Self::Json(..))
    }
}

/// Worker result before GPU pixel wrapping.
enum WorkerOutcome {
    Text(Option<TextDoc>),
    Rich(Option<RichPreview>),
    Table(Table, TextDoc),
    Json(JsonTree, TextDoc),
}

impl WorkerOutcome {
    /// Adds the text of the files that can be shown as text.
    fn of(rich: RichPreview, path: &Path, cancel: &CancelToken) -> Self {
        let doc = |source: &SourceText| TextDoc::of_file(path, source.clone(), cancel);
        match rich {
            RichPreview::Table(table) => {
                let text = doc(&table.source);
                Self::Table(table, text)
            }
            RichPreview::Json(tree) => {
                let text = doc(&tree.source);
                Self::Json(tree, text)
            }
            RichPreview::Text(source, error) => Self::Text(Some(TextDoc {
                error,
                ..doc(&source)
            })),
            other => Self::Rich(Some(other)),
        }
    }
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
            Ok(WorkerOutcome::Text(Some(text))) => Self::Ready(PreviewContent::Text(text.into())),
            Ok(WorkerOutcome::Table(table, text)) => {
                Self::Ready(PreviewContent::Table(table.into(), text.into()))
            }
            Ok(WorkerOutcome::Json(tree, text)) => {
                Self::Ready(PreviewContent::Json(tree, text.into()))
            }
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
            // `WorkerOutcome::of` turns these into the outcomes above, with their text.
            Ok(WorkerOutcome::Rich(Some(
                RichPreview::Table(_) | RichPreview::Json(_) | RichPreview::Text(..),
            ))) => Self::Unavailable,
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
    /// Whether files that can be shown both ways are shown as the text they are.
    source: bool,
    /// The rows of a JSON tree.
    pub tree: TreeView,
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

/// Reads and lays out a file for its preview. Not for the UI thread.
fn load(path: &Path, options: &RichPreviewOptions, cancel: &CancelToken) -> WorkerResult {
    if RichPreviewKind::of(path).is_none() {
        #[cfg(target_os = "linux")]
        let source = crate::preview_worker::text(path, cancel).map_err(PreviewError::Failed)?;
        #[cfg(not(target_os = "linux"))]
        let source = cajonera_core::preview::load_text(
            path,
            cajonera_core::preview::MAX_SHOWN_TEXT_BYTES,
            cancel,
        )?;
        let doc = source.map(|source| TextDoc::of_file(path, source, cancel));
        return Ok(WorkerOutcome::Text(doc));
    }
    Ok(match load_rich_preview(path, options, cancel)? {
        Some(rich) => WorkerOutcome::of(rich, path, cancel),
        None => WorkerOutcome::Rich(None),
    })
}

impl Preview {
    #[cfg(test)]
    pub(crate) fn with_text(path: PathBuf, text: String) -> Self {
        let doc = TextDoc::plain(&text);
        Self::with_content(path, PreviewContent::Text(doc.into()))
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
        let mut preview = Self::default();
        preview.target = Some(TargetKey {
            generation,
            path,
            font,
        });
        preview.show(PreviewOutcome::Ready(content));
        preview
    }

    fn show(&mut self, outcome: PreviewOutcome) {
        self.tree = match &outcome {
            PreviewOutcome::Ready(PreviewContent::Json(tree, _)) => {
                TreeView::new(tree.nodes.clone())
            }
            _ => TreeView::default(),
        };
        self.result = Some(outcome);
    }

    /// Whether Markdown, tables and JSON are shown as the text of the file.
    pub fn shows_source(&self) -> bool {
        self.source
    }

    pub fn toggle_source(&mut self) {
        self.source = !self.source;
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
            Some(PreviewOutcome::Ready(
                PreviewContent::Text(doc)
                | PreviewContent::Table(_, doc)
                | PreviewContent::Json(_, doc),
            )) => {
                let text = doc.text();
                let end = text.floor_char_boundary(COLUMN_TEXT);
                if doc.truncated || end < text.len() {
                    format!("{}\n…", &text[..end])
                } else {
                    text.to_owned()
                }
            }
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
        self.tree = TreeView::default();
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
        .filter(|_| state.active_archive().is_none() && state.active_secret().is_none())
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
            state.preview.show(outcome);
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
        load(&path, &options, &cancel)
    }) {
        Ok(task) => state.preview.pending = Some(task),
        Err(error) => state.preview.result = Some(PreviewOutcome::Error(error.to_string())),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Key;

    #[test]
    fn long_markup_wraps_and_blank_lines_stay() {
        let text = "abc\r\n\n<em>café</em>\n";
        let rows = wrap(text, 4);
        assert_eq!(rows[1].range, 5..5);
        let lines: Vec<_> = rows.iter().map(|row| row.line).collect();
        assert_eq!(lines, [Some(1), Some(2), Some(3), None, None, None]);
        let drawn: String = rows.iter().map(|row| &text[row.range.clone()]).collect();
        assert_eq!(drawn, "abc<em>café</em>");
    }

    #[test]
    fn a_row_gets_the_colours_that_reach_into_it() {
        let mark = |start, end| Mark {
            start,
            end,
            ink: crate::highlight::Ink::Text,
        };
        let mut doc = TextDoc::plain("0123456789");
        doc.marks = vec![mark(0, 2), mark(3, 7), mark(8, 9)];
        assert_eq!(doc.marks_in(&(2..5)), [mark(3, 7)]);
        assert_eq!(doc.marks_in(&(5..10)), [mark(3, 7), mark(8, 9)]);
        assert_eq!(doc.marks_in(&(7..8)), []);
    }

    fn tree(text: &str) -> TreeView {
        let source = SourceText {
            text: text.into(),
            truncated: false,
        };
        match cajonera_core::preview::parse_json(&source, &CancelToken::default()) {
            Ok(cajonera_core::preview::JsonOutcome::Tree(tree)) => TreeView::new(tree.nodes),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_keys_walk_and_fold_the_tree() {
        // Rows: root, a, a.0, a.1, b.
        let mut tree = tree(r#"{"a": [1, 2], "b": 3}"#);
        let mut press = |key: Key| {
            assert!(tree.key(&key), "{key:?}");
            (tree.cursor().unwrap(), tree.rows().len())
        };
        assert_eq!(press(Key::Down), (0, 5), "the first key shows the cursor");
        assert_eq!(press(Key::Down), (1, 5));
        assert_eq!(press(Key::Right), (2, 5), "into an open value");
        assert_eq!(press(Key::Left), (1, 5), "back to what holds it");
        assert_eq!(press(Key::Left), (1, 3), "closed");
        assert_eq!(press(Key::Down), (2, 3));
        assert_eq!(press(Key::Down), (2, 3), "the end");
        assert_eq!(press(Key::Up), (1, 3));
        assert_eq!(press(Key::Right), (1, 5), "open again");
        assert_eq!(press(Key::End), (4, 5));
        assert_eq!(press(Key::PageUp), (0, 5));
        assert!(!tree.key(&Key::Enter));
        assert!(!tree.key(&Key::Escape));
    }

    #[test]
    fn a_large_tree_starts_with_its_first_level() {
        let row = format!("[{}0]", "0,".repeat(99));
        let large = tree(&format!("[{}]", [row.as_str(); 10].join(",")));
        assert_eq!(large.rows().len(), 11);
        assert_eq!(large.is_open(0), Some(true));
        assert_eq!(large.is_open(1), Some(false));
        let wide = tree(&format!("[{}0]", "0,".repeat(999)));
        assert_eq!(wide.rows().len(), 1001, "the root is always open");
        assert_eq!(tree("3").rows().len(), 1);
    }
}
