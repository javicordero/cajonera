//! Rich preview models and bounded off-thread loaders for Markdown documents,
//! compressed archive trees, and font specimens.
//!
//! Every loader is pure core logic (no Rune, GPU, or window dependency), checks
//! [`CancelToken`] cooperatively, skips online-only cloud placeholders, and bounds
//! file reads, entry counts, and rendered dimensions so untrusted files never
//! stall or exhaust memory.

pub mod archive;
pub mod font;
pub mod markdown;

use std::path::Path;

use crate::ids::CancelToken;
use crate::thumb::DocumentKind;

pub use archive::{ArchiveListing, ArchiveTreeRow, MAX_ARCHIVE_ENTRIES, inspect_archive};
pub use font::{
    FontSampleColors, FontSampleSize, FontSpecimen, FontSpecimenLine, MAX_FONT_BYTES,
    render_font_specimen,
};
pub use markdown::{
    InlineSpan, InlineStyle, MAX_MARKDOWN_BYTES, MAX_SHOWN_MARKDOWN_BYTES, MarkdownBlock,
    MarkdownDoc, StyledText, TableAlign, load_markdown, parse_markdown,
};

/// Rich preview category inferred from a file's extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RichPreviewKind {
    /// `.md`, `.markdown`
    Markdown,
    /// `.zip`, `.tar`, `.tar.gz`, `.tgz`, `.tar.xz`, `.txz`, `.tar.zst`, `.tzst`, `.7z`
    Archive,
    /// `.ttf`, `.otf`, `.ttc`, `.woff`, `.woff2`
    Font,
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
    }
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
        assert_eq!(RichPreviewKind::of(Path::new("plain.txt")), None);
    }
}
