//! Rich preview models and bounded off-thread loaders for Markdown documents, delimited
//! tables, JSON trees, compressed archive trees, and font specimens.
//!
//! Every loader is pure core logic (no Rune, GPU, or window dependency), checks
//! [`CancelToken`] cooperatively, skips online-only cloud placeholders, and bounds
//! file reads, entry counts, and rendered dimensions so untrusted files never
//! stall or exhaust memory.

pub mod archive;
pub mod font;
pub mod json;
pub mod markdown;
pub mod table;
pub mod text;

use std::path::Path;

use crate::ids::CancelToken;
use crate::thumb::DocumentKind;

pub use archive::{ArchiveListing, ArchiveTreeRow, MAX_ARCHIVE_ENTRIES, inspect_archive};
pub use font::{
    FontSampleColors, FontSampleSize, FontSpecimen, FontSpecimenLine, MAX_FONT_BYTES,
    render_font_specimen,
};
pub use json::{
    JsonError, JsonKind, JsonLabel, JsonNode, JsonOutcome, JsonTree, MAX_JSON_VALUES, parse_json,
};
pub use markdown::{
    InlineSpan, InlineStyle, MAX_MARKDOWN_BYTES, MAX_SHOWN_MARKDOWN_BYTES, MarkdownBlock,
    MarkdownDoc, StyledText, TableAlign, load_markdown, parse_markdown,
};
pub use table::{MAX_DATA_BYTES, MAX_SHOWN_COLUMNS, Table, parse_table};
pub use text::{MAX_SHOWN_TEXT_BYTES, SourceText, load_text};

/// Rich preview category inferred from a file's extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RichPreviewKind {
    /// `.md`, `.markdown`
    Markdown,
    /// `.zip`, `.tar`, `.tar.gz`, `.tgz`, `.tar.xz`, `.txz`, `.tar.zst`, `.tzst`, `.7z`
    Archive,
    /// `.ttf`, `.otf`, `.ttc`, `.woff`, `.woff2`
    Font,
    /// `.csv`, `.tsv`, `.tab`
    Table,
    /// `.json` and the formats that are JSON under another name
    Json,
}

impl RichPreviewKind {
    /// Classifies `path` by extension.
    ///
    /// Comic archives (`.cbz`, `.cbr`, `.cbt`, `.cb7`) and EPUB books return `None`
    /// so they keep their cover-art preview via [`DocumentKind`].
    pub fn of(path: &Path) -> Option<Self> {
        if matches!(
            DocumentKind::of(path),
            Some(DocumentKind::Comic | DocumentKind::Book)
        ) {
            return None;
        }
        let name = path.file_name()?.to_str()?.to_ascii_lowercase();
        if name.ends_with(".tar.gz") || name.ends_with(".tar.xz") || name.ends_with(".tar.zst") {
            return Some(Self::Archive);
        }
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "md" | "markdown" => Some(Self::Markdown),
            "zip" | "tar" | "tgz" | "txz" | "tzst" | "7z" => Some(Self::Archive),
            "ttf" | "otf" | "ttc" | "woff" | "woff2" => Some(Self::Font),
            "csv" | "tsv" | "tab" => Some(Self::Table),
            "json" | "geojson" | "har" | "ipynb" | "webmanifest" => Some(Self::Json),
            _ => None,
        }
    }
}

/// Errors returned by rich preview loaders.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PreviewError {
    /// The file exceeds the safe preview byte cap.
    #[error("file too large ({0} bytes)")]
    TooLarge(u64),
    /// The file is not readable as the expected format or is an online-only placeholder.
    #[error("preview unavailable")]
    Unavailable,
    /// The preview request was superseded or cancelled.
    #[error("preview cancelled")]
    Cancelled,
    /// An I/O or format decoding failure.
    #[error("{0}")]
    Failed(String),
}

/// A loaded rich preview payload ready for the UI to display.
#[derive(Clone, Debug)]
pub enum RichPreview {
    /// Parsed Markdown document (plus raw text for toggling).
    Markdown(MarkdownDoc),
    /// Structured archive tree listing and summary.
    Archive(ArchiveListing),
    /// Off-thread rendered font specimen with metadata.
    Font(FontSpecimen),
    /// Rows and columns of a delimited file.
    Table(Table),
    /// Values of a JSON document.
    Json(JsonTree),
    /// A table or JSON file that could not be read as one, and where JSON fails.
    Text(SourceText, Option<JsonError>),
}

/// Options controlling how a rich preview is generated.
#[derive(Clone, Copy, Debug)]
pub struct RichPreviewOptions {
    /// Colors used when rasterizing font specimen images.
    pub font_colors: FontSampleColors,
    /// Widest a font sample may be, in points.
    pub font_width: u32,
    /// Physical pixels per point of the font samples.
    pub font_scale: f32,
}

impl Default for RichPreviewOptions {
    fn default() -> Self {
        Self {
            font_colors: FontSampleColors::dark(),
            font_width: 640,
            font_scale: 1.0,
        }
    }
}

/// Loads the rich preview for `path` if its extension matches a supported rich format.
pub fn load_rich_preview(
    path: &Path,
    options: &RichPreviewOptions,
    cancel: &CancelToken,
) -> Result<Option<RichPreview>, PreviewError> {
    if cancel.is_cancelled() {
        return Err(PreviewError::Cancelled);
    }
    let Some(kind) = RichPreviewKind::of(path) else {
        return Ok(None);
    };
    let meta = std::fs::symlink_metadata(path).map_err(|e| PreviewError::Failed(e.to_string()))?;
    if !meta.is_file() || crate::platform::is_online_only(&meta) {
        return Ok(None);
    }
    match kind {
        RichPreviewKind::Markdown => {
            load_markdown(path, cancel).map(|doc| Some(RichPreview::Markdown(doc)))
        }
        RichPreviewKind::Archive => {
            inspect_archive(path, cancel).map(|listing| Some(RichPreview::Archive(listing)))
        }
        RichPreviewKind::Font => render_font_specimen(
            path,
            options.font_width,
            options.font_scale,
            options.font_colors,
            cancel,
        )
        .map(|specimen| Some(RichPreview::Font(specimen))),
        RichPreviewKind::Table | RichPreviewKind::Json => {
            let Some(source) = load_text(path, MAX_DATA_BYTES, cancel)? else {
                return Ok(None);
            };
            preview_data(path, source, cancel).map(Some)
        }
    }
}

/// Reads the text of `path` as the table or JSON its name says, or leaves it as text.
pub fn preview_data(
    path: &Path,
    source: SourceText,
    cancel: &CancelToken,
) -> Result<RichPreview, PreviewError> {
    let mut error = None;
    match RichPreviewKind::of(path) {
        Some(RichPreviewKind::Table) => {
            if let Some(table) = parse_table(&source, path, cancel)? {
                return Ok(RichPreview::Table(table));
            }
        }
        Some(RichPreviewKind::Json) if !source.truncated => match parse_json(&source, cancel)? {
            JsonOutcome::Tree(tree) => return Ok(RichPreview::Json(tree)),
            JsonOutcome::Invalid(at) => error = Some(at),
            JsonOutcome::TooDeep => {}
        },
        _ => {}
    }
    Ok(RichPreview::Text(source, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn classifies_rich_preview_extensions_and_preserves_comics() {
        assert_eq!(
            RichPreviewKind::of(Path::new("README.md")),
            Some(RichPreviewKind::Markdown)
        );
        assert_eq!(
            RichPreviewKind::of(Path::new("notes.MARKDOWN")),
            Some(RichPreviewKind::Markdown)
        );
        for name in [
            "a.zip",
            "a.tar",
            "a.tar.gz",
            "a.tgz",
            "a.tar.xz",
            "a.txz",
            "a.tar.zst",
            "a.tzst",
            "a.7z",
        ] {
            assert_eq!(
                RichPreviewKind::of(Path::new(name)),
                Some(RichPreviewKind::Archive),
                "{name}"
            );
        }
        for name in ["a.ttf", "a.otf", "a.ttc", "a.woff", "a.woff2"] {
            assert_eq!(
                RichPreviewKind::of(Path::new(name)),
                Some(RichPreviewKind::Font),
                "{name}"
            );
        }
        // Comics and EPUB books must keep their cover-art preview.
        for name in [
            "comic.cbz",
            "comic.cbr",
            "comic.cbt",
            "comic.cb7",
            "book.epub",
        ] {
            assert_eq!(RichPreviewKind::of(Path::new(name)), None, "{name}");
        }
        for (name, kind) in [
            ("a.csv", RichPreviewKind::Table),
            ("a.TSV", RichPreviewKind::Table),
            ("package.json", RichPreviewKind::Json),
            ("map.geojson", RichPreviewKind::Json),
        ] {
            assert_eq!(RichPreviewKind::of(Path::new(name)), Some(kind), "{name}");
        }
        assert_eq!(RichPreviewKind::of(Path::new("plain.txt")), None);
    }

    #[test]
    fn data_files_fall_back_to_their_text() {
        let dir = tempfile::tempdir().unwrap();
        let load = |name: &str, content: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, content).unwrap();
            load_rich_preview(
                &path,
                &RichPreviewOptions::default(),
                &CancelToken::default(),
            )
            .unwrap()
        };
        assert!(matches!(
            load("a.csv", b"a,b\n1,2\n"),
            Some(RichPreview::Table(_))
        ));
        assert!(matches!(
            load("b.csv", b"no table here"),
            Some(RichPreview::Text(_, None))
        ));
        assert!(matches!(
            load("a.json", b"\xef\xbb\xbf{\"a\": 1}"),
            Some(RichPreview::Json(_))
        ));
        let Some(RichPreview::Text(source, Some(at))) = load("b.json", b"{\n\"a\": }") else {
            panic!("broken JSON is shown as text");
        };
        assert_eq!((at.line, at.column), (2, 6));
        assert_eq!(&*source.text, "{\n\"a\": }");
        assert!(matches!(
            load("deep.json", "[".repeat(100_000).as_bytes()),
            Some(RichPreview::Text(_, None))
        ));
        // Cut at the limit it cannot be a tree, and that is not an error of the file.
        let large = format!("[{}0]", "0,".repeat(MAX_DATA_BYTES / 2));
        let Some(RichPreview::Text(source, None)) = load("large.json", large.as_bytes()) else {
            panic!("a large JSON is shown as text");
        };
        assert!(source.truncated);
        assert!(load("binary.csv", b"a,b\0").is_none());
        assert!(load("empty.json", b"").is_none());
    }
}
