//! View-only file kind classification for "Group by Kind" in Icons view.
//!
//! Pure data mapping: inspects an entry's MIME type (when classified) and file
//! name/extension without ever touching the filesystem.

use std::path::Path;

use cajonera_core::FileEntry;

use super::tr;
use crate::theme::{Color, Palette};

/// Virtual category bucket for loose files in Icons view.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum FileKind {
    /// Raster and vector images.
    Images,
    /// Video containers and streams.
    Videos,
    /// Audio tracks and sound files.
    Audio,
    /// Office documents, PDFs, ebooks and prose text.
    Documents,
    /// Compressed archives and package containers.
    Archives,
    /// Source code, scripts, markup and config files.
    Code,
    /// Everything that does not match a specific kind.
    Other,
}

impl FileKind {
    /// Display order of virtual category folders.
    pub const ALL: [Self; 7] = [
        Self::Images,
        Self::Videos,
        Self::Audio,
        Self::Documents,
        Self::Archives,
        Self::Code,
        Self::Other,
    ];

    /// Stable key segment for Rune element keys.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Images => "images",
            Self::Videos => "videos",
            Self::Audio => "audio",
            Self::Documents => "documents",
            Self::Archives => "archives",
            Self::Code => "code",
            Self::Other => "other",
        }
    }

    /// Translation catalog key for this category.
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Images => "view.kind.images",
            Self::Videos => "view.kind.videos",
            Self::Audio => "view.kind.audio",
            Self::Documents => "view.kind.documents",
            Self::Archives => "view.kind.archives",
            Self::Code => "view.kind.code",
            Self::Other => "view.kind.other",
        }
    }

    /// Fallback English label when the catalog is not loaded.
    const fn fallback_label(self) -> &'static str {
        match self {
            Self::Images => "Images",
            Self::Videos => "Videos",
            Self::Audio => "Audio",
            Self::Documents => "Documents",
            Self::Archives => "Archives",
            Self::Code => "Code",
            Self::Other => "Other",
        }
    }

    /// Localized display label for this category.
    pub fn label(self) -> String {
        tr(self.label_key(), self.fallback_label())
    }

    /// Theme-aware folder tint for both Dark and Light palettes.
    pub const fn tint(self, p: &Palette) -> Color {
        match self {
            Self::Images => p.info,
            Self::Videos => p.danger,
            Self::Audio => p.success,
            Self::Documents => p.accent,
            Self::Archives => p.warning,
            Self::Code => p.accent_hover,
            Self::Other => p.text_muted,
        }
    }
}

/// Classifies a [`FileEntry`] into a virtual [`FileKind`].
pub fn classify_entry(entry: &FileEntry) -> FileKind {
    let mime = entry.mime.as_ref().map(|m| m.mime.as_str());
    classify_mime_and_path(mime, &entry.path())
}

/// Classifies a file using its optional MIME type and path (name/extension).
///
/// Specific MIME types take precedence, while generic or missing MIME values
/// (`None`, `application/octet-stream`, `text/plain`) refine using `mime_guess`
/// and well-known file extensions/names so source files and un-sniffed entries
/// still land in the expected category.
pub fn classify_mime_and_path(mime: Option<&str>, path: &Path) -> FileKind {
    let normalized = mime
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(|m| m.split(';').next().unwrap_or(m).trim().to_ascii_lowercase());

    if let Some(ref m) = normalized {
        // `mime_guess` only knows `.ts` as video; a real stream is `video/mp2t`.
        if matches!(m.as_str(), "text/plain" | "video/vnd.dlna.mpeg-tts") && is_code_path(path) {
            return FileKind::Code;
        }
        if m != "application/octet-stream"
            && let Some(kind) = classify_mime(m)
        {
            return kind;
        }
    }

    if let Some(kind) = classify_path(path) {
        return kind;
    }

    if let Some(guessed) = mime_guess::from_path(path).first_raw()
        && let Some(kind) = classify_mime(&guessed.to_ascii_lowercase())
    {
        return kind;
    }

    FileKind::Other
}

fn classify_mime(mime: &str) -> Option<FileKind> {
    if mime.starts_with("image/") {
        return Some(FileKind::Images);
    }
    if mime.starts_with("video/") {
        return Some(FileKind::Videos);
    }
    if mime.starts_with("audio/") {
        return Some(FileKind::Audio);
    }
    if is_archive_mime(mime) {
        return Some(FileKind::Archives);
    }
    if is_code_mime(mime) {
        return Some(FileKind::Code);
    }
    if is_document_mime(mime) {
        return Some(FileKind::Documents);
    }
    None
}

fn is_archive_mime(mime: &str) -> bool {
    matches!(
        mime,
        "application/zip"
            | "application/x-zip-compressed"
            | "application/x-tar"
            | "application/gzip"
            | "application/x-gzip"
            | "application/x-bzip2"
            | "application/x-bzip"
            | "application/x-xz"
            | "application/zstd"
            | "application/x-zstd"
            | "application/x-7z-compressed"
            | "application/vnd.rar"
            | "application/x-rar-compressed"
            | "application/x-rar"
            | "application/x-compress"
            | "application/x-lzip"
            | "application/x-lzma"
            | "application/x-lz4"
            | "application/x-cpio"
            | "application/x-iso9660-image"
            | "application/x-deb"
            | "application/vnd.debian.binary-package"
            | "application/x-rpm"
            | "application/java-archive"
            | "application/vnd.android.package-archive"
            | "application/vnd.ms-cab-compressed"
    ) || mime.ends_with("-archive")
        || mime.ends_with("-compressed")
}

fn is_code_mime(mime: &str) -> bool {
    matches!(
        mime,
        "text/javascript"
            | "application/javascript"
            | "application/x-javascript"
            | "text/typescript"
            | "application/typescript"
            | "application/json"
            | "application/ld+json"
            | "application/xml"
            | "text/xml"
            | "text/html"
            | "application/xhtml+xml"
            | "text/css"
            | "application/x-sh"
            | "application/x-shellscript"
            | "text/x-shellscript"
            | "application/x-python-code"
            | "application/x-httpd-php"
            | "application/x-ruby"
            | "application/x-perl"
            | "application/sql"
            | "application/toml"
            | "application/yaml"
            | "text/yaml"
            | "application/x-yaml"
            | "application/graphql"
    ) || (mime.starts_with("text/x-") && !matches!(mime, "text/x-log" | "text/x-nfo"))
}

fn is_document_mime(mime: &str) -> bool {
    matches!(
        mime,
        "application/pdf"
            | "application/rtf"
            | "text/rtf"
            | "application/msword"
            | "application/vnd.ms-excel"
            | "application/vnd.ms-powerpoint"
            | "application/epub+zip"
            | "application/x-mobipocket-ebook"
            | "text/plain"
            | "text/markdown"
            | "text/csv"
            | "text/tab-separated-values"
            | "text/richtext"
            | "text/org"
            | "text/troff"
            | "text/vcard"
            | "text/calendar"
    ) || mime.starts_with("application/vnd.openxmlformats-officedocument.")
        || mime.starts_with("application/vnd.oasis.opendocument.")
}

fn is_code_path(path: &Path) -> bool {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "makefile"
                | "gnumakefile"
                | "dockerfile"
                | "containerfile"
                | "justfile"
                | "cmakelists.txt"
                | "cargo.lock"
                | ".gitignore"
                | ".gitattributes"
                | ".editorconfig"
                | ".env"
        ) {
            return true;
        }
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "rs" | "py"
            | "pyi"
            | "js"
            | "mjs"
            | "cjs"
            | "ts"
            | "mts"
            | "cts"
            | "tsx"
            | "jsx"
            | "c"
            | "h"
            | "cc"
            | "cpp"
            | "cxx"
            | "hpp"
            | "hh"
            | "java"
            | "kt"
            | "kts"
            | "go"
            | "rb"
            | "php"
            | "sh"
            | "bash"
            | "zsh"
            | "fish"
            | "ps1"
            | "psm1"
            | "bat"
            | "cmd"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "sass"
            | "less"
            | "json"
            | "jsonc"
            | "json5"
            | "yaml"
            | "yml"
            | "toml"
            | "xml"
            | "sql"
            | "lua"
            | "zig"
            | "swift"
            | "cs"
            | "fs"
            | "fsx"
            | "ex"
            | "exs"
            | "erl"
            | "hs"
            | "ml"
            | "mli"
            | "dart"
            | "vue"
            | "svelte"
            | "nix"
            | "cmake"
            | "mk"
            | "gradle"
            | "proto"
            | "graphql"
            | "gql"
            | "tf"
            | "hcl"
            | "ini"
            | "cfg"
            | "conf"
            | "glsl"
            | "wgsl"
            | "hlsl"
            | "r"
            | "jl"
            | "scala"
            | "clj"
            | "cljs"
            | "el"
            | "vim"
    )
}

fn classify_path(path: &Path) -> Option<FileKind> {
    if is_code_path(path) {
        return Some(FileKind::Code);
    }
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tif" | "tiff"
        | "avif" | "heic" | "heif" | "jxl" | "psd" | "xcf" | "raw" | "cr2" | "cr3" | "crw"
        | "nef" | "nrw" | "arw" | "sr2" | "srf" | "srw" | "orf" | "rw2" | "raf" | "pef" | "3fr"
        | "iiq" | "rwl" | "x3f" | "erf" | "mrw" | "kdc" | "dcr" | "mos" | "hif" | "jxr" | "dds"
        | "svgz" | "psb" | "dng" => Some(FileKind::Images),
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "wmv" | "flv" | "m4v" | "mpg" | "mpeg" | "3gp"
        | "ogv" | "3g2" | "vob" | "asf" | "m2v" | "m2ts" | "ogm" | "rm" | "rmvb" | "mxf" => {
            Some(FileKind::Videos)
        }
        "mp3" | "flac" | "wav" | "ogg" | "oga" | "opus" | "aac" | "m4a" | "wma" | "aiff"
        | "aif" | "mid" | "midi" | "alac" | "ape" | "wv" | "m4b" => Some(FileKind::Audio),
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "tbz2" | "xz" | "txz" | "zst" | "tzst" | "7z"
        | "rar" | "cab" | "iso" | "dmg" | "deb" | "rpm" | "apk" | "jar" | "war" | "ear" | "lz"
        | "lzma" | "lz4" | "arj" | "lzh" | "pkg" => Some(FileKind::Archives),
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp"
        | "rtf" | "txt" | "md" | "markdown" | "rst" | "adoc" | "org" | "csv" | "tsv" | "epub"
        | "mobi" | "azw3" | "djvu" | "tex" | "pages" | "numbers" | "key" | "log" => {
            Some(FileKind::Documents)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cajonera_core::{EntryKind, MetaState, MimeInfo, MimeSource};
    use std::path::PathBuf;

    fn file(name: &str, mime: Option<&str>) -> FileEntry {
        FileEntry {
            id: 0,
            parent: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/{name}"))),
            ))
            .0,
            name: cajonera_core::FileEntry::split_path(std::path::Path::new(
                &(PathBuf::from(format!("/tmp/{name}"))),
            ))
            .1,
            kind: EntryKind::File,
            hidden: false,
            readonly: false,
            size: Some(128),
            modified: None,
            mime: mime.map(|m| MimeInfo {
                mime: m.into(),
                source: MimeSource::Extension,
            }),
            icon: Default::default(),
            meta: MetaState::Ready,
            extra: None,
        }
    }

    #[test]
    fn classifies_images_videos_and_audio_by_mime() {
        assert_eq!(
            classify_entry(&file("photo.png", Some("image/png"))),
            FileKind::Images
        );
        assert_eq!(
            classify_entry(&file("vector.svg", Some("image/svg+xml"))),
            FileKind::Images
        );
        assert_eq!(
            classify_entry(&file("clip.mp4", Some("video/mp4"))),
            FileKind::Videos
        );
        assert_eq!(
            classify_entry(&file("movie.mkv", Some("video/x-matroska"))),
            FileKind::Videos
        );
        assert_eq!(
            classify_entry(&file("song.flac", Some("audio/flac"))),
            FileKind::Audio
        );
        assert_eq!(
            classify_entry(&file("voice.opus", Some("audio/opus"))),
            FileKind::Audio
        );
    }

    #[test]
    fn classifies_documents_archives_code_and_other() {
        assert_eq!(
            classify_entry(&file("report.pdf", Some("application/pdf"))),
            FileKind::Documents
        );
        assert_eq!(
            classify_entry(&file(
                "letter.docx",
                Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
            )),
            FileKind::Documents
        );
        assert_eq!(
            classify_entry(&file("notes.md", Some("text/markdown"))),
            FileKind::Documents
        );
        assert_eq!(
            classify_entry(&file("backup.tar.gz", Some("application/gzip"))),
            FileKind::Archives
        );
        assert_eq!(
            classify_entry(&file("bundle.7z", Some("application/x-7z-compressed"))),
            FileKind::Archives
        );
        assert_eq!(
            classify_entry(&file("main.rs", Some("text/x-rust"))),
            FileKind::Code
        );
        assert_eq!(
            classify_entry(&file("config.json", Some("application/json"))),
            FileKind::Code
        );
        assert_eq!(
            classify_entry(&file("program.bin", Some("application/octet-stream"))),
            FileKind::Other
        );
    }

    #[test]
    fn falls_back_to_extension_when_mime_is_missing_or_generic() {
        assert_eq!(classify_entry(&file("main.rs", None)), FileKind::Code);
        assert_eq!(
            classify_entry(&file("app.ts", Some("text/plain"))),
            FileKind::Code
        );
        assert_eq!(
            classify_entry(&file("Makefile", Some("text/plain"))),
            FileKind::Code
        );
        assert_eq!(
            classify_entry(&file("Cargo.toml", Some("application/octet-stream"))),
            FileKind::Code
        );
        assert_eq!(classify_entry(&file("photo.webp", None)), FileKind::Images);
        assert_eq!(classify_entry(&file("track.mp3", None)), FileKind::Audio);
        assert_eq!(classify_entry(&file("film.webm", None)), FileKind::Videos);
        assert_eq!(classify_entry(&file("pack.zst", None)), FileKind::Archives);
        assert_eq!(
            classify_entry(&file("readme.txt", None)),
            FileKind::Documents
        );
        assert_eq!(classify_entry(&file("mystery.zzz", None)), FileKind::Other);
    }

    #[test]
    fn mime_beats_misleading_extension_for_magic_sniffs() {
        // Magic bytes detected a PNG even though the filename ends in .txt.
        assert_eq!(
            classify_entry(&file("actually-a-png.txt", Some("image/png"))),
            FileKind::Images
        );
        // MIME parameters (e.g. charset) are stripped cleanly.
        assert_eq!(
            classify_entry(&file("script.js", Some("text/javascript; charset=utf-8"))),
            FileKind::Code
        );
    }
}
