//! MIME classification for files and byte slices.
//!
//! The pipeline is deliberately layered and every answer records where it came from:
//!
//! 1. extension guess (`mime_guess`) - cheap, available before the file is read;
//! 2. magic bytes (`infer`) - content-based, wins over the extension;
//! 3. shared-mime-info globs - the desktop's opinion, used when magic only found a
//!    generic container or when magic found nothing.
//!
//! Unknown files are reported as `application/octet-stream`. Nothing in this module
//! launches applications or touches the desktop: classification is pure data in,
//! data out, with a small cache keyed by path + mtime + size.
//!
//! `MimeSource` is the provenance of the final answer. Because that enum has no
//! "unknown" variant, the `application/octet-stream` fallback reports
//! `MimeSource::Extension`: it is the extension stage's `first_or_octet_stream`
//! answer.

pub mod shared_mime;

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use parking_lot::Mutex;

use crate::model::{MimeInfo, MimeSource};
use shared_mime::SharedMimeDb;

/// Fallback MIME type for files nothing could identify.
pub const OCTET_STREAM: &str = "application/octet-stream";

/// How many bytes are read for magic sniffing.
pub const SNIFF_LEN: usize = 8192;

/// Soft cap on cached classifications; the cache is cleared when it is exceeded.
const CACHE_CAP: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    path: PathBuf,
    modified: Option<SystemTime>,
    len: u64,
}

/// Stateful MIME classifier with an in-memory cache.
///
/// One instance is meant to be shared by all workers of a process; the cache is
/// behind a `parking_lot::Mutex` and classification itself does no locking beyond
/// the cache lookup/insert.
pub struct MimeClassifier {
    shared: Option<SharedMimeDb>,
    cache: Mutex<HashMap<CacheKey, MimeInfo>>,
}

impl std::fmt::Debug for MimeClassifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MimeClassifier")
            .field(
                "shared_mime_globs",
                &self.shared.as_ref().map_or(0, |db| db.len()),
            )
            .field("cached", &self.cache.lock().len())
            .finish()
    }
}

impl Default for MimeClassifier {
    fn default() -> Self {
        Self::new()
    }
}

impl MimeClassifier {
    /// Build a classifier that consults the shared-mime-info database found in the
    /// XDG data directories (when any is installed).
    pub fn new() -> Self {
        Self::with_shared_mime(SharedMimeDb::from_env())
    }

    /// Build a classifier with an explicit shared-mime-info database.
    pub fn with_shared_mime(shared: Option<SharedMimeDb>) -> Self {
        Self {
            shared,
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Classify a file by path: extension first, then magic bytes, then shared-mime-info.
    ///
    /// The answer is cached by path + mtime + size, so repeated listings are cheap and
    /// an edited file is re-classified. Unreadable files still get the extension guess.
    ///
    /// Does file I/O (metadata plus up to [`SNIFF_LEN`] bytes): call it from a worker.
    pub fn classify(&self, path: &Path) -> MimeInfo {
        let meta = std::fs::metadata(path).ok();
        let key = meta.as_ref().map(|m| CacheKey {
            path: path.to_path_buf(),
            modified: m.modified().ok(),
            len: m.len(),
        });

        let cached = key
            .as_ref()
            .and_then(|key| self.cache.lock().get(key).cloned());
        if let Some(hit) = cached {
            return hit;
        }

        // Sniffing would download it. Not cached: the key is the same once it is local.
        if meta.as_ref().is_some_and(crate::platform::is_online_only) {
            return self.classify_bytes(Some(path), &[]);
        }

        let extension = mime_guess::from_path(path).first_raw().map(str::to_owned);
        let head = read_head(path).unwrap_or_default();
        let magic = shared_extension(path, &head)
            .or_else(|| infer::get(&head).map(|kind| kind.mime_type()))
            .map(str::to_owned);
        let shared = self.shared_lookup(path);

        let info = resolve(extension.as_deref(), magic.as_deref(), shared.as_deref());
        self.store(key, info.clone());
        info
    }

    /// Classify a byte slice. `file_name` (if any) feeds the extension and the
    /// shared-mime-info glob lookup; `bytes` feed magic sniffing.
    pub fn classify_bytes(&self, file_name: Option<&Path>, bytes: &[u8]) -> MimeInfo {
        let extension = file_name
            .and_then(|p| mime_guess::from_path(p).first_raw())
            .map(str::to_owned);
        let magic = infer::get(bytes).map(|kind| kind.mime_type().to_owned());
        let shared = file_name.and_then(|p| self.shared_lookup(p));
        resolve(extension.as_deref(), magic.as_deref(), shared.as_deref())
    }

    /// Number of cached classifications (diagnostics and tests).
    pub fn cached_len(&self) -> usize {
        self.cache.lock().len()
    }

    /// Drop every cached classification.
    pub fn clear_cache(&self) {
        self.cache.lock().clear();
    }

    fn shared_lookup(&self, path: &Path) -> Option<String> {
        let name = path.file_name()?.to_str()?;
        self.shared.as_ref()?.lookup(name).map(str::to_owned)
    }

    fn store(&self, key: Option<CacheKey>, info: MimeInfo) {
        let Some(key) = key else { return };
        let mut cache = self.cache.lock();
        if cache.len() >= CACHE_CAP {
            cache.clear();
        }
        cache.insert(key, info);
    }
}

/// Extensions two unrelated formats use, told apart by content.
fn shared_extension(path: &Path, head: &[u8]) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        // TypeScript, or an MPEG transport stream: packets of 188 bytes that start with a
        // sync byte, or of 192 with a 4-byte prefix on camera cards.
        "ts" | "mts" | "cts" => {
            let sync = |at: usize| head.get(at) == Some(&0x47);
            Some(if (sync(0) && sync(188)) || (sync(4) && sync(196)) {
                "video/mp2t"
            } else {
                "text/typescript"
            })
        }
        // A Keynote presentation (zip) or a private key.
        "key" if head.starts_with(b"PK") => Some("application/vnd.apple.keynote"),
        "key" if head.starts_with(b"-----BEGIN") => Some("application/x-pem-key"),
        _ => None,
    }
}

fn read_head(path: &Path) -> Option<Vec<u8>> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = [0u8; SNIFF_LEN];
    let read = file.read(&mut buf).ok()?;
    Some(buf[..read].to_vec())
}

/// Types that only say "some container" and are worth refining with shared-mime-info.
fn is_generic_container(mime: &str) -> bool {
    matches!(
        mime,
        "application/zip" | "application/x-tar" | "application/gzip"
    )
}

/// Combine the three stages into one answer with provenance.
///
/// Precedence: specific magic > shared-mime-info > generic magic > extension >
/// `application/octet-stream`. Shared-mime-info outranks *generic* magic because the
/// desktop database knows the difference between a `.docx` and a plain zip.
pub fn resolve(
    extension: Option<&str>,
    magic: Option<&str>,
    shared_mime: Option<&str>,
) -> MimeInfo {
    let answer = |mime: &str, source| MimeInfo {
        mime: crate::model::SharedStr::new(mime),
        source,
    };

    match magic {
        Some(magic) if !is_generic_container(magic) => answer(magic, MimeSource::Magic),
        Some(magic) => match shared_mime {
            Some(shared) => answer(shared, MimeSource::SharedMimeInfo),
            None => answer(magic, MimeSource::Magic),
        },
        None => match shared_mime {
            Some(shared) => answer(shared, MimeSource::SharedMimeInfo),
            None => answer(extension.unwrap_or(OCTET_STREAM), MimeSource::Extension),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mime::shared_mime::SharedMimeDb;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0];
    const ZIP: &[u8] = b"PK\x03\x04rest-of-a-zip-file";

    fn classifier_with(globs: &str) -> MimeClassifier {
        MimeClassifier::with_shared_mime(Some(SharedMimeDb::from_text(globs)))
    }

    #[test]
    fn unknown_bytes_are_octet_stream() {
        let info = resolve(None, None, None);
        assert_eq!(info.mime, OCTET_STREAM);
        assert_eq!(info.source, MimeSource::Extension);
    }

    #[test]
    fn magic_beats_extension() {
        let info = resolve(Some("text/plain"), Some("image/png"), None);
        assert_eq!(info.mime, "image/png");
        assert_eq!(info.source, MimeSource::Magic);
    }

    #[test]
    fn shared_mime_beats_extension() {
        let info = resolve(Some("text/plain"), None, Some("application/x-desktop"));
        assert_eq!(info.mime, "application/x-desktop");
        assert_eq!(info.source, MimeSource::SharedMimeInfo);
    }

    #[test]
    fn shared_mime_refines_generic_magic() {
        let info = resolve(None, Some("application/zip"), Some("application/vnd.docx"));
        assert_eq!(info.mime, "application/vnd.docx");
        assert_eq!(info.source, MimeSource::SharedMimeInfo);

        let info = resolve(None, Some("application/zip"), None);
        assert_eq!(info.mime, "application/zip");
        assert_eq!(info.source, MimeSource::Magic);
    }

    #[test]
    fn shared_extensions_are_told_apart_by_content() {
        let mut stream = vec![0; 400];
        stream[0] = 0x47;
        stream[188] = 0x47;
        let mut camera = vec![0; 400];
        camera[4] = 0x47;
        camera[196] = 0x47;
        let dir = tempfile::tempdir().unwrap();
        // The desktop database only knows one meaning per extension.
        let classifier = classifier_with("50:video/mp2t:*.ts\n50:application/pgp-keys:*.key\n");
        for (name, bytes, mime) in [
            ("main.ts", &b"const a = 1;"[..], "text/typescript"),
            ("empty.ts", b"", "text/typescript"),
            ("tv.ts", &stream, "video/mp2t"),
            ("card.MTS", &camera, "video/mp2t"),
            (
                "slides.key",
                b"PK\x03\x04rest",
                "application/vnd.apple.keynote",
            ),
            (
                "server.key",
                b"-----BEGIN PRIVATE KEY-----",
                "application/x-pem-key",
            ),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(classifier.classify(&path).mime, mime, "{name}");
        }
    }

    /// `FILE_ATTRIBUTE_OFFLINE` can be set on an ordinary file: a stand-in for a placeholder.
    #[cfg(windows)]
    #[test]
    fn online_only_files_are_classified_by_name_until_local() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("actually-a-png.txt");
        std::fs::write(&png, PNG).unwrap();
        let attrib = |flag: &str| {
            let done = std::process::Command::new("attrib")
                .arg(flag)
                .arg(&png)
                .status()
                .unwrap();
            assert!(done.success());
        };
        let classifier = MimeClassifier::with_shared_mime(None);
        attrib("+O");
        assert_eq!(classifier.classify(&png).mime, "text/plain");
        attrib("-O");
        assert_eq!(classifier.classify(&png).mime, "image/png");
    }

    #[test]
    fn classify_path_uses_magic_then_extension() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("actually-a-png.txt");
        std::fs::write(&png, PNG).unwrap();
        let md = dir.path().join("notes.md");
        std::fs::write(&md, b"# hello").unwrap();
        let unknown = dir.path().join("blob.zzz-unknown");
        std::fs::write(&unknown, b"plain words").unwrap();

        let classifier = MimeClassifier::with_shared_mime(None);
        assert_eq!(classifier.classify(&png).mime, "image/png");
        assert_eq!(classifier.classify(&png).source, MimeSource::Magic);
        assert_eq!(classifier.classify(&md).mime, "text/markdown");
        assert_eq!(classifier.classify(&md).source, MimeSource::Extension);
        let info = classifier.classify(&unknown);
        assert_eq!(info.mime, OCTET_STREAM);
    }

    #[test]
    fn classification_is_cached_per_path_and_mtime() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.png");
        std::fs::write(&file, PNG).unwrap();

        let classifier = MimeClassifier::with_shared_mime(None);
        assert_eq!(classifier.cached_len(), 0);
        let first = classifier.classify(&file);
        assert_eq!(first.mime, "image/png");
        assert_eq!(classifier.cached_len(), 1);

        // Same path, same metadata: served from the cache (still a PNG).
        let second = classifier.classify(&file);
        assert_eq!(second.mime, "image/png");
        assert_eq!(classifier.cached_len(), 1);

        classifier.clear_cache();
        assert_eq!(classifier.cached_len(), 0);
    }

    #[test]
    fn shared_mime_globs_feed_the_pipeline() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("project.cajonera");
        std::fs::write(&file, b"not magic").unwrap();

        let classifier = classifier_with("50:application/x-cajonera:*.cajonera\n");
        let info = classifier.classify(&file);
        assert_eq!(info.mime, "application/x-cajonera");
        assert_eq!(info.source, MimeSource::SharedMimeInfo);
    }

    #[test]
    fn classify_bytes_works_without_a_file() {
        let classifier = MimeClassifier::with_shared_mime(None);
        let info = classifier.classify_bytes(Some(Path::new("shot.png")), PNG);
        assert_eq!(info.mime, "image/png");
        assert_eq!(info.source, MimeSource::Magic);
    }

    #[test]
    fn docx_style_refinement_from_bytes() {
        let classifier = classifier_with(
            "50:application/vnd.openxmlformats-officedocument.wordprocessingml.document:*.docx\n",
        );
        let info = classifier.classify_bytes(Some(Path::new("letter.docx")), ZIP);
        assert_eq!(
            info.mime,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        );
        assert_eq!(info.source, MimeSource::SharedMimeInfo);
    }

    #[test]
    fn writes_are_seen_by_the_cache_key() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.bin");
        std::fs::write(&file, b"first").unwrap();
        let classifier = MimeClassifier::with_shared_mime(None);
        let before = classifier.classify(&file);

        // Different contents and length => different cache key => classified again.
        std::fs::write(&file, PNG).unwrap();
        let after = classifier.classify(&file);
        assert_eq!(after.mime, "image/png");
        assert_eq!(after.source, MimeSource::Magic);
        assert_ne!(before.mime, after.mime);
    }
}
