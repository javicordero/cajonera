//! Categorized search result bucketing and keyboard navigation across headers.
//!
//! Pure UI-side projection over [`cajonera_core::SearchHit`] slices: groups hits
//! into fixed, localized categories using [`EntryKind`] + MIME (with extension
//! fallback when metadata is still pending), preserves per-group score ranking,
//! and maps keyboard navigation (`Up`/`Down`, `PageUp`/`PageDown`, `Home`/`End`,
//! `Enter`, `Ctrl+Enter`, `Esc`) across non-selectable category header rows.

use std::path::Path;

use cajonera_core::{EntryKind, SearchHit};
use rune::{Key, KeyEvent};

/// Display categories for grouped search results, in presentation order.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum SearchCategory {
    Folders,
    Images,
    Documents,
    Videos,
    Audio,
    Archives,
    Other,
}

impl SearchCategory {
    /// Categories in the exact order sections appear in the search results list.
    pub const ALL: [Self; 7] = [
        Self::Folders,
        Self::Images,
        Self::Documents,
        Self::Videos,
        Self::Audio,
        Self::Archives,
        Self::Other,
    ];

    /// Localization key for the section header label.
    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Folders => "search.category.folders",
            Self::Images => "search.category.images",
            Self::Documents => "search.category.documents",
            Self::Videos => "search.category.videos",
            Self::Audio => "search.category.audio",
            Self::Archives => "search.category.archives",
            Self::Other => "search.category.other",
        }
    }

    /// Stable element key for the section header row.
    pub const fn header_key(self) -> &'static str {
        match self {
            Self::Folders => "search/category/folders",
            Self::Images => "search/category/images",
            Self::Documents => "search/category/documents",
            Self::Videos => "search/category/videos",
            Self::Audio => "search/category/audio",
            Self::Archives => "search/category/archives",
            Self::Other => "search/category/other",
        }
    }

    const fn bucket_index(self) -> usize {
        self as usize
    }
}

/// One row in the virtualized categorized search results list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchRow {
    /// Non-interactive section header showing a category name and hit count.
    Header {
        category: SearchCategory,
        count: usize,
    },
    /// Selectable search hit referencing `SearchUi::hits[hit_index]`.
    Hit {
        hit_index: usize,
        category: SearchCategory,
    },
}

impl SearchRow {
    /// The underlying `SearchUi::hits` index when this row is a selectable hit.
    pub const fn hit_index(self) -> Option<usize> {
        match self {
            Self::Header { .. } => None,
            Self::Hit { hit_index, .. } => Some(hit_index),
        }
    }

    /// Whether this row can receive the keyboard cursor.
    pub const fn is_selectable(self) -> bool {
        matches!(self, Self::Hit { .. })
    }
}

/// Outcome of handling one key event in the categorized search results view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchKeyOutcome {
    /// Key is not handled by search result navigation.
    Ignored,
    /// Cursor moved to this visual row index in `SearchUi::rows` (always a `Hit`).
    Moved(usize),
    /// `Enter`: open the hit at `hit_index` (navigate folder or launch file).
    Open(usize),
    /// `Ctrl+Enter`: open the hit at `hit_index` in a new tab.
    OpenNewTab(usize),
    /// `Shift+Enter`: navigate to the hit's parent folder and select it.
    RevealParent(usize),
    /// `Esc`: cancel/exit search.
    Cancel,
}

/// Classify an entry using [`EntryKind`] + optional MIME type, falling back to
/// path extension when metadata is pending or generic.
pub fn classify(kind: EntryKind, mime: Option<&str>, path: &Path) -> SearchCategory {
    if kind.is_dir() {
        return SearchCategory::Folders;
    }
    if let Some(mime) = mime.map(str::trim).filter(|m| !m.is_empty())
        && mime != "application/octet-stream"
        && let Some(category) = classify_mime(mime)
    {
        return category;
    }
    if kind != EntryKind::File {
        return SearchCategory::Other;
    }
    if let Some(category) = classify_extension(path) {
        return category;
    }
    if let Some(guessed) = mime_guess::from_path(path).first()
        && let Some(category) = classify_mime(guessed.essence_str())
    {
        return category;
    }
    SearchCategory::Other
}

fn classify_mime(mime: &str) -> Option<SearchCategory> {
    if mime == "inode/directory" {
        return Some(SearchCategory::Folders);
    }
    if mime.starts_with("image/") {
        return Some(SearchCategory::Images);
    }
    if mime.starts_with("video/") {
        return Some(SearchCategory::Videos);
    }
    if mime.starts_with("audio/") {
        return Some(SearchCategory::Audio);
    }
    if is_archive_mime(mime) {
        return Some(SearchCategory::Archives);
    }
    if is_document_mime(mime) {
        return Some(SearchCategory::Documents);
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
            | "application/x-xz"
            | "application/zstd"
            | "application/x-zstd"
            | "application/x-7z-compressed"
            | "application/vnd.rar"
            | "application/x-rar-compressed"
            | "application/x-compressed-tar"
            | "application/x-archive"
            | "application/x-cpio"
            | "application/x-lzip"
            | "application/x-lzma"
            | "application/x-lz4"
            | "application/java-archive"
            | "application/x-iso9660-image"
            | "application/vnd.debian.binary-package"
            | "application/x-rpm"
            | "application/vnd.ms-cab-compressed"
    )
}

fn is_document_mime(mime: &str) -> bool {
    mime.starts_with("text/")
        || mime.starts_with("application/vnd.openxmlformats-officedocument.")
        || mime.starts_with("application/vnd.oasis.opendocument.")
        || matches!(
            mime,
            "application/pdf"
                | "application/rtf"
                | "application/msword"
                | "application/vnd.ms-excel"
                | "application/vnd.ms-powerpoint"
                | "application/epub+zip"
                | "application/postscript"
                | "application/json"
                | "application/xml"
                | "application/toml"
                | "application/yaml"
                | "application/x-yaml"
                | "application/javascript"
                | "application/typescript"
                | "application/x-sh"
                | "application/xhtml+xml"
        )
}

fn classify_extension(path: &Path) -> Option<SearchCategory> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "ico" | "tif" | "tiff"
        | "avif" | "heic" | "heif" | "jxl" | "psd" | "raw" | "cr2" | "cr3" | "crw" | "nef"
        | "nrw" | "arw" | "sr2" | "srf" | "srw" | "orf" | "rw2" | "raf" | "pef" | "3fr" | "iiq"
        | "rwl" | "x3f" | "erf" | "mrw" | "kdc" | "dcr" | "mos" | "hif" | "jxr" | "dds"
        | "svgz" | "psb" | "dng" => Some(SearchCategory::Images),
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "wmv" | "flv" | "m4v" | "mpg" | "mpeg" | "3gp"
        | "ogv" | "3g2" | "vob" | "asf" | "m2v" | "mts" | "m2ts" | "ogm" | "rm" | "rmvb"
        | "mxf" => Some(SearchCategory::Videos),
        "mp3" | "flac" | "wav" | "ogg" | "oga" | "opus" | "m4a" | "aac" | "wma" | "aiff"
        | "aif" | "mid" | "midi" | "alac" => Some(SearchCategory::Audio),
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "tbz2" | "xz" | "txz" | "zst" | "tzst" | "7z"
        | "rar" | "lz" | "lzma" | "lz4" | "cab" | "iso" | "deb" | "rpm" | "apk" | "jar" | "war" => {
            Some(SearchCategory::Archives)
        }
        "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "markdown" | "rst" | "org"
        | "tex" | "csv" | "tsv" | "xls" | "xlsx" | "ods" | "ppt" | "pptx" | "odp" | "epub"
        | "html" | "htm" | "xml" | "json" | "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf"
        | "log" | "rs" | "py" | "js" | "jsx" | "ts" | "tsx" | "c" | "h" | "cpp" | "hpp" | "cc"
        | "java" | "kt" | "go" | "rb" | "php" | "sh" | "bash" | "zsh" | "ps1" | "sql" | "css"
        | "scss" | "less" => Some(SearchCategory::Documents),
        _ => None,
    }
}

/// Group `hits` into non-empty category sections, preserving descending score
/// ranking within each category (with arrival order as tiebreaker).
pub fn build_categorized_rows<'a>(
    hits: &'a [SearchHit],
    mime_for: impl Fn(&'a SearchHit) -> Option<&'a str>,
) -> Vec<SearchRow> {
    if hits.is_empty() {
        return Vec::new();
    }
    let mut buckets: [Vec<(usize, u32)>; SearchCategory::ALL.len()] = Default::default();
    for (hit_index, hit) in hits.iter().enumerate() {
        let category = classify(hit.kind, mime_for(hit), &hit.path);
        buckets[category.bucket_index()].push((hit_index, hit.score));
    }
    let non_empty_categories = buckets.iter().filter(|b| !b.is_empty()).count();
    let mut rows = Vec::with_capacity(hits.len() + non_empty_categories);
    for category in SearchCategory::ALL {
        let bucket = &mut buckets[category.bucket_index()];
        if bucket.is_empty() {
            continue;
        }
        bucket.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        rows.push(SearchRow::Header {
            category,
            count: bucket.len(),
        });
        for &(hit_index, _) in bucket.iter() {
            rows.push(SearchRow::Hit {
                hit_index,
                category,
            });
        }
    }
    rows
}

/// First selectable hit row in `rows`.
pub fn first_hit_row(rows: &[SearchRow]) -> Option<usize> {
    rows.iter().position(|row| row.is_selectable())
}

/// Last selectable hit row in `rows`.
pub fn last_hit_row(rows: &[SearchRow]) -> Option<usize> {
    rows.iter().rposition(|row| row.is_selectable())
}

/// Visual row index in `rows` whose hit matches `path`.
pub fn row_index_for_path(rows: &[SearchRow], hits: &[SearchHit], path: &Path) -> Option<usize> {
    rows.iter().position(|row| match row {
        SearchRow::Hit { hit_index, .. } => hits.get(*hit_index).is_some_and(|h| h.path == path),
        SearchRow::Header { .. } => false,
    })
}

/// Move the cursor by `delta` selectable hits, seamlessly skipping category headers.
///
/// Always returns a `SearchRow::Hit` row index when at least one hit exists, and
/// clamps to the first/last selectable hit.
pub fn step_hit_row(rows: &[SearchRow], current_row: Option<usize>, delta: isize) -> Option<usize> {
    let selectable: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter_map(|(idx, row)| row.is_selectable().then_some(idx))
        .collect();
    if selectable.is_empty() {
        return None;
    }
    let last_ord = (selectable.len() - 1) as isize;
    let target_ord = match current_row {
        None if delta < 0 => last_ord,
        None => 0,
        Some(row) => {
            let current_ord = match selectable.binary_search(&row) {
                Ok(ord) => ord as isize,
                Err(insert_at) => {
                    // If a caller ever passed a header index, snap to the nearest
                    // selectable hit in the requested direction.
                    if delta < 0 {
                        (insert_at as isize - 1).max(0)
                    } else {
                        (insert_at as isize).min(last_ord)
                    }
                }
            };
            (current_ord + delta).clamp(0, last_ord)
        }
    };
    Some(selectable[target_ord as usize])
}

/// Map one keyboard event in the categorized search results list to a navigation
/// or activation outcome, skipping all category headers.
pub fn handle_search_key(
    rows: &[SearchRow],
    current_row: Option<usize>,
    ev: &KeyEvent,
    page: usize,
) -> SearchKeyOutcome {
    match &ev.key {
        Key::Escape => SearchKeyOutcome::Cancel,
        Key::Up => step_hit_row(rows, current_row, -1)
            .map(SearchKeyOutcome::Moved)
            .unwrap_or(SearchKeyOutcome::Ignored),
        Key::Down => step_hit_row(rows, current_row, 1)
            .map(SearchKeyOutcome::Moved)
            .unwrap_or(SearchKeyOutcome::Ignored),
        Key::PageUp => step_hit_row(rows, current_row, -(page.max(1) as isize))
            .map(SearchKeyOutcome::Moved)
            .unwrap_or(SearchKeyOutcome::Ignored),
        Key::PageDown => step_hit_row(rows, current_row, page.max(1) as isize)
            .map(SearchKeyOutcome::Moved)
            .unwrap_or(SearchKeyOutcome::Ignored),
        Key::Home => first_hit_row(rows)
            .map(SearchKeyOutcome::Moved)
            .unwrap_or(SearchKeyOutcome::Ignored),
        Key::End => last_hit_row(rows)
            .map(SearchKeyOutcome::Moved)
            .unwrap_or(SearchKeyOutcome::Ignored),
        Key::Enter if !ev.mods.alt => {
            let target_row = current_row
                .filter(|&r| rows.get(r).is_some_and(|row| row.is_selectable()))
                .or_else(|| first_hit_row(rows));
            let Some(hit_index) = target_row.and_then(|r| rows.get(r)?.hit_index()) else {
                return SearchKeyOutcome::Ignored;
            };
            if ev.mods.ctrl || ev.mods.cmd {
                SearchKeyOutcome::OpenNewTab(hit_index)
            } else if ev.mods.shift {
                SearchKeyOutcome::RevealParent(hit_index)
            } else {
                SearchKeyOutcome::Open(hit_index)
            }
        }
        _ => SearchKeyOutcome::Ignored,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use rune::Mods;

    use super::*;

    fn hit(path: &str, kind: EntryKind, score: u32) -> SearchHit {
        let path = PathBuf::from(path);
        let name = path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        SearchHit {
            metadata: None,
            hidden: false,
            path,
            name,
            kind,
            score,
        }
    }

    fn key(k: Key, mods: Mods) -> KeyEvent {
        KeyEvent { key: k, mods }
    }

    #[test]
    fn classifies_by_entry_kind_mime_and_extension_fallback() {
        assert_eq!(
            classify(EntryKind::Dir, None, Path::new("/tmp/photos")),
            SearchCategory::Folders
        );
        assert_eq!(
            classify(EntryKind::File, Some("image/webp"), Path::new("/tmp/blob")),
            SearchCategory::Images
        );
        assert_eq!(
            classify(
                EntryKind::File,
                Some("application/pdf"),
                Path::new("/tmp/spec")
            ),
            SearchCategory::Documents
        );
        assert_eq!(
            classify(EntryKind::File, Some("video/mp4"), Path::new("/tmp/clip")),
            SearchCategory::Videos
        );
        assert_eq!(
            classify(EntryKind::File, Some("audio/flac"), Path::new("/tmp/track")),
            SearchCategory::Audio
        );
        assert_eq!(
            classify(
                EntryKind::File,
                Some("application/x-7z-compressed"),
                Path::new("/tmp/pack")
            ),
            SearchCategory::Archives
        );
        // Extension fallback when MIME metadata is still pending or generic.
        assert_eq!(
            classify(EntryKind::File, None, Path::new("/tmp/photo.HEIC")),
            SearchCategory::Images
        );
        assert_eq!(
            classify(
                EntryKind::File,
                Some("application/octet-stream"),
                Path::new("/tmp/notes.md")
            ),
            SearchCategory::Documents
        );
        assert_eq!(
            classify(EntryKind::File, None, Path::new("/tmp/movie.mkv")),
            SearchCategory::Videos
        );
        assert_eq!(
            classify(EntryKind::File, None, Path::new("/tmp/song.opus")),
            SearchCategory::Audio
        );
        assert_eq!(
            classify(EntryKind::File, None, Path::new("/tmp/backup.tar.zst")),
            SearchCategory::Archives
        );
        assert_eq!(
            classify(EntryKind::File, None, Path::new("/tmp/unknown.bin")),
            SearchCategory::Other
        );
        assert_eq!(
            classify(EntryKind::Symlink, None, Path::new("/tmp/link")),
            SearchCategory::Other
        );
    }

    #[test]
    fn bucketing_groups_categories_in_order_and_preserves_per_group_ranking() {
        let hits = vec![
            hit("/root/other.bin", EntryKind::File, 90),
            hit("/root/low.png", EntryKind::File, 10),
            hit("/root/docs", EntryKind::Dir, 50),
            hit("/root/high.png", EntryKind::File, 80),
            hit("/root/mid.png", EntryKind::File, 80),
            hit("/root/readme.md", EntryKind::File, 40),
            hit("/root/clip.mp4", EntryKind::File, 30),
            hit("/root/song.mp3", EntryKind::File, 20),
            hit("/root/bundle.zip", EntryKind::File, 70),
        ];

        let rows = build_categorized_rows(&hits, |_| None);

        assert_eq!(
            rows,
            vec![
                SearchRow::Header {
                    category: SearchCategory::Folders,
                    count: 1
                },
                SearchRow::Hit {
                    hit_index: 2,
                    category: SearchCategory::Folders
                },
                SearchRow::Header {
                    category: SearchCategory::Images,
                    count: 3
                },
                SearchRow::Hit {
                    hit_index: 3,
                    category: SearchCategory::Images
                },
                SearchRow::Hit {
                    hit_index: 4,
                    category: SearchCategory::Images
                },
                SearchRow::Hit {
                    hit_index: 1,
                    category: SearchCategory::Images
                },
                SearchRow::Header {
                    category: SearchCategory::Documents,
                    count: 1
                },
                SearchRow::Hit {
                    hit_index: 5,
                    category: SearchCategory::Documents
                },
                SearchRow::Header {
                    category: SearchCategory::Videos,
                    count: 1
                },
                SearchRow::Hit {
                    hit_index: 6,
                    category: SearchCategory::Videos
                },
                SearchRow::Header {
                    category: SearchCategory::Audio,
                    count: 1
                },
                SearchRow::Hit {
                    hit_index: 7,
                    category: SearchCategory::Audio
                },
                SearchRow::Header {
                    category: SearchCategory::Archives,
                    count: 1
                },
                SearchRow::Hit {
                    hit_index: 8,
                    category: SearchCategory::Archives
                },
                SearchRow::Header {
                    category: SearchCategory::Other,
                    count: 1
                },
                SearchRow::Hit {
                    hit_index: 0,
                    category: SearchCategory::Other
                },
            ]
        );
    }

    #[test]
    fn empty_categories_are_omitted() {
        let hits = vec![
            hit("/root/a.png", EntryKind::File, 10),
            hit("/root/b.zip", EntryKind::File, 20),
        ];
        let rows = build_categorized_rows(&hits, |_| None);
        let headers: Vec<(SearchCategory, usize)> = rows
            .iter()
            .filter_map(|row| match *row {
                SearchRow::Header { category, count } => Some((category, count)),
                SearchRow::Hit { .. } => None,
            })
            .collect();
        assert_eq!(
            headers,
            vec![(SearchCategory::Images, 1), (SearchCategory::Archives, 1)]
        );
    }

    #[test]
    fn keyboard_navigation_skips_category_headers() {
        let hits = vec![
            hit("/root/folder", EntryKind::Dir, 10),
            hit("/root/img1.png", EntryKind::File, 20),
            hit("/root/img2.png", EntryKind::File, 10),
            hit("/root/doc.pdf", EntryKind::File, 15),
        ];
        // Rows:
        // 0: Header(Folders, 1)
        // 1: Hit(0: folder)
        // 2: Header(Images, 2)
        // 3: Hit(1: img1.png)
        // 4: Hit(2: img2.png)
        // 5: Header(Documents, 1)
        // 6: Hit(3: doc.pdf)
        let rows = build_categorized_rows(&hits, |_| None);
        assert_eq!(first_hit_row(&rows), Some(1));
        assert_eq!(last_hit_row(&rows), Some(6));

        // Down from None lands on row 1 (skipping header at row 0).
        assert_eq!(
            handle_search_key(&rows, None, &key(Key::Down, Mods::NONE), 2),
            SearchKeyOutcome::Moved(1)
        );
        // Down from row 1 skips header at row 2 and lands on row 3.
        assert_eq!(
            handle_search_key(&rows, Some(1), &key(Key::Down, Mods::NONE), 2),
            SearchKeyOutcome::Moved(3)
        );
        // Down from row 3 lands on row 4.
        assert_eq!(
            handle_search_key(&rows, Some(3), &key(Key::Down, Mods::NONE), 2),
            SearchKeyOutcome::Moved(4)
        );
        // Down from row 4 skips header at row 5 and lands on row 6.
        assert_eq!(
            handle_search_key(&rows, Some(4), &key(Key::Down, Mods::NONE), 2),
            SearchKeyOutcome::Moved(6)
        );
        // Down at last row clamps on row 6.
        assert_eq!(
            handle_search_key(&rows, Some(6), &key(Key::Down, Mods::NONE), 2),
            SearchKeyOutcome::Moved(6)
        );
        // Up from row 6 skips header at row 5 and lands on row 4.
        assert_eq!(
            handle_search_key(&rows, Some(6), &key(Key::Up, Mods::NONE), 2),
            SearchKeyOutcome::Moved(4)
        );
        // Up from row 3 skips header at row 2 and lands on row 1.
        assert_eq!(
            handle_search_key(&rows, Some(3), &key(Key::Up, Mods::NONE), 2),
            SearchKeyOutcome::Moved(1)
        );
        // Up from row 1 clamps on row 1 (never lands on row 0 header).
        assert_eq!(
            handle_search_key(&rows, Some(1), &key(Key::Up, Mods::NONE), 2),
            SearchKeyOutcome::Moved(1)
        );
        // Up from None lands on last hit (row 6).
        assert_eq!(
            handle_search_key(&rows, None, &key(Key::Up, Mods::NONE), 2),
            SearchKeyOutcome::Moved(6)
        );
        // PageDown (page=2) from row 1 (hit 0) -> hit 2 (row 4).
        assert_eq!(
            handle_search_key(&rows, Some(1), &key(Key::PageDown, Mods::NONE), 2),
            SearchKeyOutcome::Moved(4)
        );
        // PageUp (page=2) from row 6 (hit 3) -> hit 1 (row 3).
        assert_eq!(
            handle_search_key(&rows, Some(6), &key(Key::PageUp, Mods::NONE), 2),
            SearchKeyOutcome::Moved(3)
        );
        // Home lands on row 1 (not header 0); End lands on row 6.
        assert_eq!(
            handle_search_key(&rows, Some(4), &key(Key::Home, Mods::NONE), 2),
            SearchKeyOutcome::Moved(1)
        );
        assert_eq!(
            handle_search_key(&rows, Some(1), &key(Key::End, Mods::NONE), 2),
            SearchKeyOutcome::Moved(6)
        );
        // Enter, Ctrl+Enter, Shift+Enter, Escape.
        assert_eq!(
            handle_search_key(&rows, Some(3), &key(Key::Enter, Mods::NONE), 2),
            SearchKeyOutcome::Open(1)
        );
        assert_eq!(
            handle_search_key(&rows, Some(3), &key(Key::Enter, Mods::CTRL), 2),
            SearchKeyOutcome::OpenNewTab(1)
        );
        assert_eq!(
            handle_search_key(&rows, Some(3), &key(Key::Enter, Mods::SHIFT), 2),
            SearchKeyOutcome::RevealParent(1)
        );
        assert_eq!(
            handle_search_key(&rows, Some(3), &key(Key::Escape, Mods::NONE), 2),
            SearchKeyOutcome::Cancel
        );
    }
}
