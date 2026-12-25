//! Offline-safe, bounded OpenGraph / favicon preview fetcher and local cache.
//!
//! All network and image work is designed to run strictly off the UI thread with
//! tight timeouts, strict byte caps, and a bounded cache directory under
//! `$XDG_CACHE_HOME/cajonera/bookmarks/`. Any network, timeout, HTML, or image
//! decode failure degrades cleanly to [`PreviewOutcome::Fallback`].

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use image::ImageFormat;
use resvg::{tiny_skia, usvg};
use sha2::{Digest, Sha256};

use crate::config::atomic_write;

use super::url::{resolve_relative_url, validate_url};

/// Maximum HTML bytes read when scanning for OpenGraph/favicon tags.
pub const MAX_HTML_BYTES: usize = 256 * 1024;
/// Maximum raw image bytes accepted from a remote preview or favicon.
pub const MAX_IMAGE_BYTES: usize = 2 * 1024 * 1024;
/// Default network timeout per HTTP request.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(4);
/// Maximum cached preview width in pixels.
pub const PREVIEW_MAX_WIDTH: u32 = 360;
/// Maximum cached preview height in pixels.
pub const PREVIEW_MAX_HEIGHT: u32 = 200;
/// Maximum number of cached preview PNG files kept on disk.
pub const MAX_CACHE_FILES: usize = 256;
/// Maximum total bytes kept in the bookmark preview cache directory.
pub const MAX_CACHE_BYTES: u64 = 32 * 1024 * 1024;

/// A bounded resource returned by a [`PreviewFetcher`].
#[derive(Clone, Debug)]
pub struct FetchedResource {
    pub bytes: Vec<u8>,
    pub content_type: Option<String>,
}

/// Errors that can occur while fetching a preview; all degrade to fallback.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PreviewError {
    #[error("offline or network error: {0}")]
    Network(String),
    #[error("response exceeded maximum size of {limit} bytes")]
    TooLarge { limit: usize },
    #[error("request timed out")]
    Timeout,
    #[error("invalid URL: {0}")]
    InvalidUrl(String),
}

/// Result of attempting to fetch and cache a bookmark preview image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewOutcome {
    /// A normalized PNG preview was cached at `<cache_dir>/<hash>.png`.
    Cached { hash: String, png_bytes: Vec<u8> },
    /// Fetch failed, timed out, was offline, or yielded no usable image; UI
    /// renders the clean fallback card.
    Fallback,
}

/// Pluggable HTTP fetcher so unit tests can exercise offline/timeout/size-cap
/// behavior without touching the real network.
pub trait PreviewFetcher: Send + Sync {
    fn fetch(
        &self,
        url: &str,
        max_bytes: usize,
        timeout: Duration,
    ) -> Result<FetchedResource, PreviewError>;
}

/// Default fetcher using the system `curl` binary with strict timeouts, redirect
/// limits, protocol allowlist (`http`/`https`), and byte caps.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemPreviewFetcher;

impl PreviewFetcher for SystemPreviewFetcher {
    fn fetch(
        &self,
        url: &str,
        max_bytes: usize,
        timeout: Duration,
    ) -> Result<FetchedResource, PreviewError> {
        let validated =
            validate_url(url).map_err(|err| PreviewError::InvalidUrl(err.to_string()))?;
        let secs = timeout.as_secs().max(1).to_string();
        let connect_secs = timeout.as_secs().clamp(1, 3).to_string();
        let max_size_str = max_bytes.to_string();

        let mut args = vec![
            "--silent".to_owned(),
            "--show-error".to_owned(),
            "--fail".to_owned(),
            "--location".to_owned(),
            "--max-redirs".to_owned(),
            "3".to_owned(),
            "--connect-timeout".to_owned(),
            connect_secs,
            "--max-time".to_owned(),
            secs,
            "--proto".to_owned(),
            "=http,https".to_owned(),
            "--proto-redir".to_owned(),
            "=http,https".to_owned(),
            "--user-agent".to_owned(),
            "Cajonera/0.2".to_owned(),
        ];
        let is_html_cap = max_bytes == MAX_HTML_BYTES;
        if !is_html_cap {
            args.push("--max-filesize".to_owned());
            args.push(max_size_str);
        }
        args.push("--".to_owned());
        args.push(validated);

        let mut command = Command::new("curl");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| PreviewError::Network(err.to_string()))?;

        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| PreviewError::Network("missing stdout pipe".into()))?;
        let mut buf = Vec::new();
        let cap = if is_html_cap {
            max_bytes as u64
        } else {
            max_bytes.saturating_add(1) as u64
        };
        stdout
            .by_ref()
            .take(cap)
            .read_to_end(&mut buf)
            .map_err(|err| PreviewError::Network(err.to_string()))?;

        if !is_html_cap && buf.len() > max_bytes {
            let _ = child.kill();
            let _ = child.wait();
            return Err(PreviewError::TooLarge { limit: max_bytes });
        }
        if is_html_cap && buf.len() >= max_bytes {
            let _ = child.kill();
        }

        let status = child
            .wait()
            .map_err(|err| PreviewError::Network(err.to_string()))?;
        if !is_html_cap && !status.success() {
            return Err(PreviewError::Network(format!(
                "curl exited with status {status}"
            )));
        }
        if is_html_cap && buf.is_empty() {
            return Err(PreviewError::Network(format!(
                "curl exited with status {status}"
            )));
        }

        Ok(FetchedResource {
            bytes: buf,
            content_type: None,
        })
    }
}

/// Bounded on-disk preview image cache (`$XDG_CACHE_HOME/cajonera/bookmarks/`).
#[derive(Clone, Debug)]
pub struct BookmarkPreviewCache {
    dir: PathBuf,
    max_files: usize,
    max_bytes: u64,
    timeout: Duration,
}

impl BookmarkPreviewCache {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            max_files: MAX_CACHE_FILES,
            max_bytes: MAX_CACHE_BYTES,
            timeout: DEFAULT_TIMEOUT,
        }
    }

    pub fn with_limits(mut self, max_files: usize, max_bytes: u64) -> Self {
        self.max_files = max_files;
        self.max_bytes = max_bytes;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Path of a cached preview PNG by its hex hash.
    pub fn preview_path(&self, hash: &str) -> Option<PathBuf> {
        if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(self.dir.join(format!("{hash}.png")))
    }

    /// Read an already-cached preview PNG from disk, if present.
    pub fn read_cached(&self, hash: &str) -> Option<Vec<u8>> {
        let path = self.preview_path(hash)?;
        fs::read(path).ok()
    }

    /// Fetch OpenGraph / favicon preview for `page_url`, normalize it to a
    /// bounded PNG, write it atomically into the cache, and enforce cache size
    /// limits. Always degrades cleanly to [`PreviewOutcome::Fallback`].
    pub fn fetch_and_cache(&self, page_url: &str, fetcher: &dyn PreviewFetcher) -> PreviewOutcome {
        let Ok(validated_url) = validate_url(page_url) else {
            return PreviewOutcome::Fallback;
        };

        let mut candidates = Vec::new();
        if let Ok(page) = fetcher.fetch(&validated_url, MAX_HTML_BYTES, self.timeout)
            && page.bytes.len() <= MAX_HTML_BYTES
        {
            let html = String::from_utf8_lossy(&page.bytes);
            candidates.extend(extract_preview_candidates(&html, &validated_url));
        }
        if let Some(favicon) = resolve_relative_url(&validated_url, "/favicon.ico")
            && !candidates.contains(&favicon)
        {
            candidates.push(favicon);
        }

        for candidate in candidates.into_iter().take(3) {
            let Ok(resource) = fetcher.fetch(&candidate, MAX_IMAGE_BYTES, self.timeout) else {
                continue;
            };
            if resource.bytes.is_empty() || resource.bytes.len() > MAX_IMAGE_BYTES {
                continue;
            }
            let Some(png_bytes) = normalize_preview_image(&resource.bytes) else {
                continue;
            };
            let hash = sha256_hex(&png_bytes);
            if let Some(path) = self.preview_path(&hash)
                && atomic_write(&path, &png_bytes).is_ok()
            {
                let _ = self.enforce_limits();
                return PreviewOutcome::Cached { hash, png_bytes };
            }
        }

        PreviewOutcome::Fallback
    }

    /// Evict oldest cached PNG files until both file-count and total-byte caps
    /// are satisfied.
    pub fn enforce_limits(&self) -> std::io::Result<()> {
        let entries = match fs::read_dir(&self.dir) {
            Ok(iter) => iter,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err),
        };

        let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
        let mut total_bytes: u64 = 0;

        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("png") {
                continue;
            }
            if let Ok(meta) = entry.metadata()
                && meta.is_file()
            {
                let len = meta.len();
                let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                total_bytes = total_bytes.saturating_add(len);
                files.push((path, len, modified));
            }
        }

        if files.len() <= self.max_files && total_bytes <= self.max_bytes {
            return Ok(());
        }

        // Oldest modified first.
        files.sort_by_key(|(_, _, modified)| *modified);
        let mut remaining_files = files.len();
        for (path, len, _) in files {
            if remaining_files <= self.max_files && total_bytes <= self.max_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                remaining_files = remaining_files.saturating_sub(1);
                total_bytes = total_bytes.saturating_sub(len);
            }
        }

        Ok(())
    }
}

/// Decode an image (PNG, JPEG, WebP, GIF, ICO, BMP, or SVG) and resize it
/// into a bounded PNG thumbnail suitable for bookmark cards.
pub fn normalize_preview_image(raw: &[u8]) -> Option<Vec<u8>> {
    if let Ok(img) = image::load_from_memory(raw)
        && img.width() > 0
        && img.height() > 0
    {
        let resized = if img.width() > PREVIEW_MAX_WIDTH || img.height() > PREVIEW_MAX_HEIGHT {
            img.thumbnail(PREVIEW_MAX_WIDTH, PREVIEW_MAX_HEIGHT)
        } else {
            img
        };
        let mut out = std::io::Cursor::new(Vec::new());
        resized.write_to(&mut out, ImageFormat::Png).ok()?;
        return Some(out.into_inner());
    }

    render_svg_preview(raw)
}

fn render_svg_preview(raw: &[u8]) -> Option<Vec<u8>> {
    let options = usvg::Options::default();
    let resolvers = usvg::Resolvers {
        image_href: usvg::ImageHrefResolver {
            resolve_data: usvg::ImageHrefResolver::default_data_resolver(),
            resolve_string: Box::new(|_href, _options, _resolvers| None),
        },
        ..usvg::Resolvers::default()
    };
    let tree = usvg::Tree::from_data(raw, &options, &resolvers).ok()?;
    let size = tree.size();
    let (width, height) = (size.width(), size.height());
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let scale = (PREVIEW_MAX_WIDTH as f32 / width).min(PREVIEW_MAX_HEIGHT as f32 / height);
    let target_w = ((width * scale).round() as u32).clamp(1, PREVIEW_MAX_WIDTH);
    let target_h = ((height * scale).round() as u32).clamp(1, PREVIEW_MAX_HEIGHT);

    let mut pixmap = tiny_skia::Pixmap::new(target_w, target_h)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(target_w as f32 / width, target_h as f32 / height),
        &mut pixmap.as_mut(),
    );
    let img = image::RgbaImage::from_raw(target_w, target_h, pixmap.data().to_vec())?;
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut out, ImageFormat::Png)
        .ok()?;
    Some(out.into_inner())
}

/// Extract prioritized preview image URLs (`og:image`, `twitter:image`, apple
/// touch icon, favicon) from an HTML document.
pub fn extract_preview_candidates(html: &str, page_url: &str) -> Vec<String> {
    let mut og_images = Vec::new();
    let mut twitter_images = Vec::new();
    let mut icons = Vec::new();

    // Only scan the first 128 KiB (metadata lives in <head>).
    let head = &html[..html.len().min(128 * 1024)];
    let mut rest = head;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let Some(gt) = rest.find('>') else {
            break;
        };
        let tag = &rest[..gt];
        rest = &rest[gt + 1..];

        let tag_trim = tag.trim_start();
        let tag_lower = tag_trim.to_ascii_lowercase();
        if tag_lower.starts_with("meta")
            && tag_trim
                .as_bytes()
                .get(4)
                .is_some_and(|b| b.is_ascii_whitespace())
        {
            let prop = html_attr(tag_trim, "property")
                .or_else(|| html_attr(tag_trim, "name"))
                .map(|v| v.to_ascii_lowercase());
            if let Some(prop) = prop
                && let Some(content) = html_attr(tag_trim, "content")
                && let Some(resolved) = resolve_relative_url(page_url, &content)
            {
                if prop == "og:image" || prop == "og:image:secure_url" {
                    push_unique(&mut og_images, resolved);
                } else if prop == "twitter:image" || prop == "twitter:image:src" {
                    push_unique(&mut twitter_images, resolved);
                }
            }
        } else if tag_lower.starts_with("link")
            && tag_trim
                .as_bytes()
                .get(4)
                .is_some_and(|b| b.is_ascii_whitespace())
            && let Some(rel) = html_attr(tag_trim, "rel")
        {
            let rel_lower = rel.to_ascii_lowercase();
            if (rel_lower.contains("icon") || rel_lower.contains("apple-touch-icon"))
                && let Some(href) = html_attr(tag_trim, "href")
                && let Some(resolved) = resolve_relative_url(page_url, &href)
            {
                push_unique(&mut icons, resolved);
            }
        }
    }

    let mut out = Vec::new();
    for url in og_images.into_iter().chain(twitter_images).chain(icons) {
        push_unique(&mut out, url);
    }
    out
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !list.contains(&item) {
        list.push(item);
    }
}

/// Minimal, allocation-light HTML attribute extractor for `<meta>` / `<link>` tags.
fn html_attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle = format!("{name}=");
    let mut search_from = 0;
    while let Some(pos) = lower[search_from..].find(&needle) {
        let abs = search_from + pos;
        let boundary_ok = abs == 0
            || lower.as_bytes()[abs - 1].is_ascii_whitespace()
            || lower.as_bytes()[abs - 1] == b'/';
        search_from = abs + needle.len();
        if !boundary_ok {
            continue;
        }
        let val_start = &tag[search_from..].trim_start();
        let raw = if let Some(after_q) = val_start.strip_prefix('"') {
            after_q.split('"').next()?
        } else if let Some(after_q) = val_start.strip_prefix('\'') {
            after_q.split('\'').next()?
        } else {
            val_start
                .split(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
                .next()?
        };
        let cleaned = raw.trim().replace("&amp;", "&");
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    None
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct MockFetcher {
        responses: HashMap<String, Result<FetchedResource, PreviewError>>,
    }

    impl PreviewFetcher for MockFetcher {
        fn fetch(
            &self,
            url: &str,
            max_bytes: usize,
            _timeout: Duration,
        ) -> Result<FetchedResource, PreviewError> {
            match self.responses.get(url) {
                Some(Ok(res)) if res.bytes.len() > max_bytes => {
                    Err(PreviewError::TooLarge { limit: max_bytes })
                }
                Some(Ok(res)) => Ok(res.clone()),
                Some(Err(err)) => Err(err.clone()),
                None => Err(PreviewError::Network("offline".into())),
            }
        }
    }

    fn tiny_png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([100, 120, 240, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn extracts_og_twitter_and_favicon_in_priority_order() {
        let html = r#"
            <html><head>
                <link rel="icon" href="/favicon.png" />
                <meta name="twitter:image" content="https://cdn.example.com/tw.jpg">
                <meta property="og:image" content="/og-cover.png?v=1&amp;w=800">
            </head></html>
        "#;
        let urls = extract_preview_candidates(html, "https://example.com/article");
        assert_eq!(
            urls,
            vec![
                "https://example.com/og-cover.png?v=1&w=800",
                "https://cdn.example.com/tw.jpg",
                "https://example.com/favicon.png",
            ]
        );
    }

    #[test]
    fn offline_fetcher_degrades_gracefully_to_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let cache = BookmarkPreviewCache::new(dir.path());
        let offline = MockFetcher {
            responses: HashMap::new(),
        };
        let outcome = cache.fetch_and_cache("https://example.com", &offline);
        assert_eq!(outcome, PreviewOutcome::Fallback);
    }

    #[test]
    fn fetches_normalizes_and_caches_og_image() {
        let dir = tempfile::tempdir().unwrap();
        let cache = BookmarkPreviewCache::new(dir.path());
        let mut responses = HashMap::new();
        responses.insert(
            "https://example.com/post".into(),
            Ok(FetchedResource {
                bytes: b"<head><meta property=\"og:image\" content=\"/hero.png\"></head>".to_vec(),
                content_type: Some("text/html".into()),
            }),
        );
        responses.insert(
            "https://example.com/hero.png".into(),
            Ok(FetchedResource {
                bytes: tiny_png(),
                content_type: Some("image/png".into()),
            }),
        );
        let fetcher = MockFetcher { responses };

        let outcome = cache.fetch_and_cache("https://example.com/post", &fetcher);
        match outcome {
            PreviewOutcome::Cached { hash, png_bytes } => {
                assert_eq!(hash.len(), 64);
                assert!(!png_bytes.is_empty());
                assert_eq!(
                    cache.read_cached(&hash).as_deref(),
                    Some(png_bytes.as_slice())
                );
            }
            PreviewOutcome::Fallback => panic!("expected cached preview"),
        }
    }

    #[test]
    fn corrupt_image_bytes_fall_back_cleanly() {
        let dir = tempfile::tempdir().unwrap();
        let cache = BookmarkPreviewCache::new(dir.path());
        let mut responses = HashMap::new();
        responses.insert(
            "https://example.com".into(),
            Ok(FetchedResource {
                bytes: b"<head><meta property=\"og:image\" content=\"/bad.png\"></head>".to_vec(),
                content_type: None,
            }),
        );
        responses.insert(
            "https://example.com/bad.png".into(),
            Ok(FetchedResource {
                bytes: b"not an image at all".to_vec(),
                content_type: None,
            }),
        );
        let fetcher = MockFetcher { responses };
        assert_eq!(
            cache.fetch_and_cache("https://example.com", &fetcher),
            PreviewOutcome::Fallback
        );
    }

    #[test]
    fn svg_favicon_normalizes_to_png_preview() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><rect width="32" height="32" fill="#B9A5FF"/></svg>"##;
        let png = normalize_preview_image(svg).expect("SVG should render to PNG");
        let decoded = image::load_from_memory(&png).unwrap();
        assert!(decoded.width() > 0 && decoded.height() > 0);
    }

    #[test]
    fn cache_evicts_oldest_files_when_limit_exceeded() {
        let dir = tempfile::tempdir().unwrap();
        let cache = BookmarkPreviewCache::new(dir.path()).with_limits(2, 1024 * 1024);
        fs::create_dir_all(dir.path()).unwrap();
        for name in ["aaaa.png", "bbbb.png", "cccc.png"] {
            fs::write(dir.path().join(name), b"pngdata").unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        cache.enforce_limits().unwrap();
        let remaining: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(remaining.len(), 2);
        assert!(!remaining.contains(&"aaaa.png".to_owned()));
    }
}
