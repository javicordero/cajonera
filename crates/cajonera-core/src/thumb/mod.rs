//! Thumbnail pipeline (architecture §9, features §2.4).
//!
//! Flow: the app turns a visible row into a [\`ThumbRequest\`] (key + source + class +
//! navigation generation) and calls [\`ThumbService::request\`]. The bounded
//! [\`ThumbQueue\`] deduplicates by key and serves visible rows before background work;
//! clients can cancel stale generations with [`ThumbService::cancel_before`].
//! Worker threads then stat/validate the source, consult the [\`ThumbCache\`] on disk,
//! decode with hard limits, apply EXIF orientation, resize with \`fast_image_resize\`
//! (never upscaling), encode PNG, write the cache atomically and send a [\`ThumbResult\`].
//!
//! Failures are typed and remembered in a per-session [\`NegativeCache\`]; the UI shows
//! the MIME icon for any [\`ThumbOutcome::Fallback\`]. Nothing here touches the GPU:
//! uploading the bytes is Rune's ImageCache in the app crate.
//!
//! The cache root is always passed in (the app builds
//! \`$XDG_CACHE_HOME/cajonera/thumbnails\` with [\`CACHE_DIR_NAME\`]); this module never
//! reads environment variables.

mod cache;
mod child;
mod decode;
mod document;
mod key;
mod queue;
mod service;
mod video;

pub use crate::events::{ThumbClass, ThumbKey};
pub use cache::{
    CACHE_DIR_NAME, CacheLimits, CacheStats, DEFAULT_CACHE_BYTES, DEFAULT_CACHE_DECODED_BYTES,
    DEFAULT_CACHE_ENTRIES, ThumbCache, cache_path,
};
pub use decode::{
    DEFAULT_MAX_DIMENSION, DEFAULT_MAX_PIXELS, DEFAULT_MAX_SOURCE_BYTES, DecodeLimits,
    RenderedThumb, ThumbError, probe_image_dimensions, probe_image_dimensions_batch,
    rasterize_bundled_svg, rasterize_theme_svg, render_backdrop, render_thumbnail,
};
pub use document::DocumentKind;
pub use key::CODEC_VERSION;
pub use queue::{PushOutcome, ThumbPriority, ThumbQueue, ThumbRequest};
pub use service::{
    MAX_WORKERS, NegativeCache, Renderer, ThumbFallback, ThumbOutcome, ThumbResult, ThumbService,
    ThumbServiceConfig, png_dimensions,
};
pub use video::is_video_path;

/// Whether the service can show the content of `path`: images by MIME type, videos and
/// documents by extension.
pub fn has_thumbnail(path: &std::path::Path, mime: Option<&str>) -> bool {
    is_video_path(path)
        || DocumentKind::of(path).is_some()
        || mime.is_some_and(|mime| mime.starts_with("image/"))
}
