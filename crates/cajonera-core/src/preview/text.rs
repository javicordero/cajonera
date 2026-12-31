//! Bounded reader for the files a preview shows as text.

use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use crate::ids::CancelToken;

use super::PreviewError;

/// Most of a text file shown: the rest is reported as cut.
pub const MAX_SHOWN_TEXT_BYTES: usize = 256 * 1024;

/// The start of a UTF-8 file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceText {
    /// What was read, without a byte order mark.
    pub text: Arc<str>,
    /// Whether the file goes on.
    pub truncated: bool,
}

impl SourceText {
    /// The part of it a text view shows, and whether that leaves something out.
    pub fn shown(&self) -> (&str, bool) {
        let end = self.text.floor_char_boundary(MAX_SHOWN_TEXT_BYTES);
        (&self.text[..end], self.truncated || end < self.text.len())
    }
}

/// Reads up to `limit` bytes of `path`. `None` when there is no text to show: an empty or
/// binary file, one in another encoding, or one that is only in the cloud, which is not read.
pub fn load_text(
    path: &Path,
    limit: usize,
    cancel: &CancelToken,
) -> Result<Option<SourceText>, PreviewError> {
    const CHUNK: u64 = 256 * 1024;
    let failed = |e: std::io::Error| PreviewError::Failed(e.to_string());
    let metadata = std::fs::symlink_metadata(path).map_err(failed)?;
    if !metadata.is_file() || crate::platform::is_online_only(&metadata) {
        return Ok(None);
    }
    let mut file = std::fs::File::open(path).map_err(failed)?;
    let mut bytes = Vec::new();
    while bytes.len() <= limit {
        if cancel.is_cancelled() {
            return Err(PreviewError::Cancelled);
        }
        let room = (limit + 1 - bytes.len()) as u64;
        let read = file
            .by_ref()
            .take(room.min(CHUNK))
            .read_to_end(&mut bytes)
            .map_err(failed)?;
        // A binary file of any size is known by its first part.
        if bytes[bytes.len() - read..].contains(&0) {
            return Ok(None);
        }
        if read == 0 {
            break;
        }
    }
    Ok(decode(bytes, limit))
}

fn decode(mut bytes: Vec<u8>, limit: usize) -> Option<SourceText> {
    let truncated = bytes.len() > limit;
    bytes.truncate(limit);
    if let Err(e) = std::str::from_utf8(&bytes) {
        // The limit can fall inside a character.
        if !truncated || e.error_len().is_some() {
            return None;
        }
        bytes.truncate(e.valid_up_to());
    }
    let text = String::from_utf8(bytes).ok()?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    (!text.is_empty()).then(|| SourceText {
        text: text.into(),
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_character_is_left_out_and_other_encodings_are_refused() {
        let read = |bytes: &[u8], limit| decode(bytes.to_vec(), limit);
        let cut = read("año".as_bytes(), 2).unwrap();
        assert_eq!((&*cut.text, cut.truncated), ("a", true));
        let whole = read("\u{feff}año".as_bytes(), 64).unwrap();
        assert_eq!((&*whole.text, whole.truncated), ("año", false));
        assert_eq!(read(b"caf\xe9", 64), None);
        assert_eq!(read(b"", 64), None);
    }

    #[test]
    fn reads_are_bounded_cancellable_and_refuse_binaries() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        let load = |limit| load_text(&path, limit, &CancelToken::default());
        std::fs::write(&path, "x".repeat(700_000)).unwrap();
        let read = load(600_000).unwrap().unwrap();
        assert_eq!((read.text.len(), read.truncated), (600_000, true));
        assert_eq!(read.shown().0.len(), MAX_SHOWN_TEXT_BYTES);
        let read = load(700_000).unwrap().unwrap();
        assert_eq!((read.text.len(), read.truncated), (700_000, false));
        assert!(read.shown().1, "the view still leaves something out");

        let cancel = CancelToken::default();
        cancel.cancel();
        assert_eq!(load_text(&path, 10, &cancel), Err(PreviewError::Cancelled));
        std::fs::write(&path, b"MZ\0\0").unwrap();
        assert_eq!(load(600_000), Ok(None));
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(load(10), Err(PreviewError::Failed(_))));
    }
}
