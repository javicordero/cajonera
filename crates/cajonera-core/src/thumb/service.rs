//! Thumbnail service: queue + worker threads + disk cache + negative cache.

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::thread::{self, JoinHandle};

use crossbeam_channel::{Sender, bounded};
use parking_lot::Mutex;

use crate::events::{ThumbClass, ThumbKey};
use crate::ids::Generation;

use super::cache::{
    CacheLimits, DEFAULT_CACHE_BYTES, DEFAULT_CACHE_DECODED_BYTES, DEFAULT_CACHE_ENTRIES,
    ThumbCache,
};
use super::decode::{DecodeLimits, ThumbError, decode_png_rgba, render_thumbnail};
use super::document::DocumentKind;
use super::queue::{PushOutcome, ThumbQueue, ThumbRequest};
use super::video::{is_video_path, render_video_cached};

/// Injected by the window host; standalone core users can render locally.
pub type Renderer = fn(
    &std::path::Path,
    ThumbClass,
    &DecodeLimits,
    &dyn Fn() -> bool,
) -> Result<super::RenderedThumb, ThumbError>;

/// Service tunables. Maps from \`[thumbnails]\` in config.toml at startup.
#[derive(Clone, Debug)]
pub struct ThumbServiceConfig {
    pub workers: usize,
    pub renderer: Renderer,
    pub queue_capacity: usize,
    pub cache_bytes: u64,
    /// Cap on the RGBA bytes the cached PNGs decode to.
    pub cache_decoded_bytes: u64,
    /// Cap on the number of cached thumbnails.
    pub cache_entries: usize,
    pub limits: DecodeLimits,
    pub negative_capacity: usize,
}

/// Hard cap on decode workers: each one can hold a full decoded image, so the
/// configured count cannot multiply peak memory without bound.
pub const MAX_WORKERS: usize = 4;

impl Default for ThumbServiceConfig {
    fn default() -> Self {
        let workers = std::thread::available_parallelism()
            .map(|value| value.get() / 2)
            .unwrap_or(2)
            .clamp(1, MAX_WORKERS);
        Self {
            workers,
            renderer: render_thumbnail,
            queue_capacity: 256,
            cache_bytes: DEFAULT_CACHE_BYTES,
            cache_decoded_bytes: DEFAULT_CACHE_DECODED_BYTES,
            cache_entries: DEFAULT_CACHE_ENTRIES,
            limits: DecodeLimits::default(),
            negative_capacity: 4096,
        }
    }
}

/// Why the UI should show the MIME icon instead of a thumbnail.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThumbFallback {
    /// The format is not supported in v1 (or it is not a regular file).
    Unsupported,
    /// Decoding/rendering failed; remembered for the session.
    Failed,
    /// The image is over the size/dimension limits.
    TooLarge,
    /// The content is only in the cloud. Not remembered: downloading the file keeps its key.
    OnlineOnly,
    /// The source changed after the request; a new request with the new key is needed.
    Stale,
}

/// Worker output for one request.
#[derive(Clone, Debug)]
pub enum ThumbOutcome {
    Ready {
        bytes: Vec<u8>,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        size: u32,
    },
    Fallback(ThumbFallback),
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct ThumbResult {
    pub key: ThumbKey,
    pub class: ThumbClass,
    pub generation: Generation,
    pub outcome: ThumbOutcome,
}

/// Bounded in-memory set of keys that failed this session, so a corrupt file is decoded
/// once per session and then falls back to its icon immediately.
pub struct NegativeCache {
    capacity: usize,
    state: Mutex<NegativeState>,
}

#[derive(Default)]
struct NegativeState {
    keys: HashSet<ThumbKey>,
    order: VecDeque<ThumbKey>,
}

impl NegativeCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            state: Mutex::new(NegativeState::default()),
        }
    }

    pub fn contains(&self, key: ThumbKey) -> bool {
        self.state.lock().keys.contains(&key)
    }

    pub fn insert(&self, key: ThumbKey) {
        let mut state = self.state.lock();
        if !state.keys.insert(key) {
            return;
        }
        state.order.push_back(key);
        while state.order.len() > self.capacity {
            if let Some(evicted) = state.order.pop_front() {
                state.keys.remove(&evicted);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.state.lock().keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&self) {
        let mut state = self.state.lock();
        state.keys.clear();
        state.order.clear();
    }
}

enum CacheWrite {
    Put(ThumbKey, Vec<u8>),
    #[cfg(test)]
    Flush(Sender<()>),
}

enum FastStep {
    Done(Option<(ThumbKey, ThumbOutcome)>),
    DeferVideo,
}

struct CacheWriter {
    tx: Sender<CacheWrite>,
    thread: JoinHandle<()>,
}

struct Workers {
    cache: Arc<ThumbCache>,
    negative: Arc<NegativeCache>,
    writer: OnceLock<Option<CacheWriter>>,
    results: Sender<ThumbResult>,
    limits: DecodeLimits,
    render: Renderer,
}

impl Workers {
    fn write(&self, key: ThumbKey, bytes: &[u8]) {
        let writer = self.writer.get_or_init(|| {
            let (tx, cache_rx) = bounded::<CacheWrite>(128);
            let cache_writer_store = Arc::clone(&self.cache);
            let thread = match thread::Builder::new()
                .name("cajonera-thumb-cache".to_owned())
                .spawn(move || {
                    while let Ok(job) = cache_rx.recv() {
                        match job {
                            CacheWrite::Put(key, bytes) => {
                                if let Err(error) = cache_writer_store.put(key, &bytes) {
                                    tracing::debug!(%error, "could not write thumbnail cache");
                                }
                            }
                            #[cfg(test)]
                            CacheWrite::Flush(ack) => {
                                let _ = ack.send(());
                            }
                        }
                    }
                }) {
                Ok(thread) => thread,
                Err(error) => {
                    tracing::warn!(%error, "thumbnail cache writer unavailable");
                    return None;
                }
            };
            Some(CacheWriter { tx, thread })
        });
        if let Some(writer) = writer {
            let _ = writer.tx.try_send(CacheWrite::Put(key, bytes.to_vec()));
        }
    }

    fn run(self: &Arc<Self>, queue: &ThumbQueue, video: Option<&Lane>) {
        while let Some(request) = queue.pop() {
            let qkey = request.queue_key();
            let resolved = if let Some(video) = video {
                match process_fast_request(&request, queue, self) {
                    FastStep::Done(result) => result,
                    FastStep::DeferVideo => {
                        if let Some(generation) = queue.finish_key(&qkey, true) {
                            video.push(
                                ThumbRequest {
                                    generation,
                                    ..request
                                },
                                self,
                                None,
                            );
                        }
                        continue;
                    }
                }
            } else {
                process_slow_request(&request, queue, self)
            };
            let generation = queue.finish_key(&qkey, resolved.is_some());
            if let (Some((key, outcome)), Some(generation)) = (resolved, generation) {
                let _ = self.results.try_send(ThumbResult {
                    key,
                    class: request.class,
                    generation,
                    outcome,
                });
            }
        }
    }
}

struct Lane {
    queue: Arc<ThumbQueue>,
    limit: usize,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

impl Lane {
    fn new(capacity: usize, limit: usize) -> Self {
        Self {
            queue: Arc::new(ThumbQueue::new(capacity)),
            limit,
            threads: Mutex::default(),
        }
    }

    fn push(
        &self,
        request: ThumbRequest,
        workers: &Arc<Workers>,
        video: Option<&Arc<Lane>>,
    ) -> PushOutcome {
        let outcome = self.queue.push(request);
        if outcome != PushOutcome::Queued {
            return outcome;
        }
        // Only accepted work grows a lane. Serialize concurrent video handoffs.
        let mut threads = self.threads.lock();
        if threads.len() < self.limit && threads.len() < self.queue.demand() {
            let prefix = if video.is_some() {
                "cajonera-thumb"
            } else {
                "cajonera-thumb-video"
            };
            let queue = self.queue.clone();
            let workers = workers.clone();
            let video = video.cloned();
            match thread::Builder::new()
                .name(format!("{prefix}-{}", threads.len()))
                .spawn(move || workers.run(&queue, video.as_deref()))
            {
                Ok(thread) => threads.push(thread),
                Err(error) => {
                    tracing::warn!(%error, "thumbnail worker unavailable");
                    if threads.is_empty() {
                        self.queue.close();
                        return PushOutcome::DroppedFull;
                    }
                }
            }
        }
        outcome
    }

    fn join(&self) {
        for thread in self.threads.lock().drain(..) {
            let _ = thread.join();
        }
    }
}

/// The fast lane grows on accepted requests. Only uncached videos start the slow lane.
pub struct ThumbService {
    fast: Lane,
    video: Arc<Lane>,
    workers: Option<Arc<Workers>>,
    cache: Arc<ThumbCache>,
    negative: Arc<NegativeCache>,
}

impl ThumbService {
    /// Prepares the worker queues. The cache directory is scanned and evicted to its cap first.
    pub fn start(
        cache_root: impl Into<PathBuf>,
        config: ThumbServiceConfig,
        results: Sender<ThumbResult>,
    ) -> Result<Self, ThumbError> {
        let cache = Arc::new(ThumbCache::with_limits(
            cache_root,
            CacheLimits {
                encoded_bytes: config.cache_bytes,
                decoded_bytes: config.cache_decoded_bytes,
                entries: config.cache_entries,
            },
        ));
        if let Err(error) = cache.scan() {
            tracing::warn!(%error, "thumbnail cache scan failed; starting empty");
        }
        let negative = Arc::new(NegativeCache::new(config.negative_capacity));
        let count = config.workers.clamp(1, MAX_WORKERS);
        Ok(Self {
            fast: Lane::new(config.queue_capacity, count),
            video: Arc::new(Lane::new(config.queue_capacity, count.div_ceil(2))),
            workers: Some(Arc::new(Workers {
                cache: cache.clone(),
                negative: negative.clone(),
                writer: OnceLock::new(),
                results,
                limits: config.limits,
                render: config.renderer,
            })),
            cache,
            negative,
        })
    }

    /// Enqueues work without waiting for decoding.
    pub fn request(&self, request: ThumbRequest) -> PushOutcome {
        let Some(workers) = &self.workers else {
            return PushOutcome::DroppedStale;
        };
        self.fast.push(request, workers, Some(&self.video))
    }

    /// Cancels one navigation generation (in-flight results are dropped by the caller).
    pub fn cancel_generation(&self, generation: Generation) {
        self.fast.queue.cancel_generation(generation);
        self.video.queue.cancel_generation(generation);
    }

    /// Cancels every generation older than `generation`: the usual call on navigation.
    pub fn cancel_before(&self, generation: Generation) {
        self.fast.queue.cancel_before(generation);
        self.video.queue.cancel_before(generation);
    }

    pub fn queue(&self) -> &ThumbQueue {
        &self.fast.queue
    }

    pub fn cache(&self) -> &ThumbCache {
        &self.cache
    }

    pub fn negative(&self) -> &NegativeCache {
        &self.negative
    }

    #[cfg(test)]
    fn flush_cache(&self) {
        if let Some(Some(writer)) = self
            .workers
            .as_ref()
            .and_then(|workers| workers.writer.get())
        {
            let (tx, rx) = bounded(1);
            if writer.tx.send(CacheWrite::Flush(tx)).is_ok() {
                let _ = rx.recv();
            }
        }
    }

    /// Stops the workers (dropping queued work) and joins them.
    pub fn shutdown(&mut self) {
        self.fast.queue.close();
        self.video.queue.close();
        self.fast.join();
        self.video.join();
        if let Some(workers) = self.workers.take().and_then(Arc::into_inner)
            && let Some(Some(writer)) = workers.writer.into_inner()
        {
            drop(writer.tx);
            let _ = writer.thread.join();
        }
    }
}

impl Drop for ThumbService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Fast-lane worker: handles metadata/cache lookup, images, documents, and cached video
/// hits; defers uncached videos to the dedicated video lane.
fn process_fast_request(request: &ThumbRequest, queue: &ThumbQueue, workers: &Workers) -> FastStep {
    let class = request.class;
    let generation = request.generation;

    if queue.is_cancelled(generation) {
        return FastStep::Done(None);
    }

    // stat/validate on the worker so slow FUSE/network mounts never stall the host thread.
    let metadata = match fs::metadata(&request.source) {
        Ok(metadata) => metadata,
        Err(error) => {
            let Some(key) = request.key else {
                return FastStep::Done(None);
            };
            // A missing file is not remembered: its disk may be unplugged, and it comes
            // back with the same key.
            if error.kind() == std::io::ErrorKind::PermissionDenied {
                workers.negative.insert(key);
            }
            return FastStep::Done(Some((key, ThumbOutcome::Fallback(ThumbFallback::Failed))));
        }
    };
    if !metadata.is_file() {
        let Some(key) = request.key else {
            return FastStep::Done(None);
        };
        workers.negative.insert(key);
        return FastStep::Done(Some((
            key,
            ThumbOutcome::Fallback(ThumbFallback::Unsupported),
        )));
    }
    let resolved_key = ThumbKey::of(&request.source, &metadata, class);
    let key = match request.key {
        Some(expected) if expected != resolved_key => {
            return FastStep::Done(Some((
                expected,
                ThumbOutcome::Fallback(ThumbFallback::Stale),
            )));
        }
        Some(expected) => expected,
        None => resolved_key,
    };
    let is_video = is_video_path(&request.source);
    let reads_partially =
        is_video || DocumentKind::of(&request.source).is_some_and(DocumentKind::reads_partially);
    if metadata.len() > workers.limits.max_source_bytes && !reads_partially {
        return FastStep::Done(Some((key, ThumbOutcome::Fallback(ThumbFallback::TooLarge))));
    }

    if workers.negative.contains(key) {
        return FastStep::Done(Some((key, ThumbOutcome::Fallback(ThumbFallback::Failed))));
    }

    if let Some(bytes) = workers.cache.get(key)
        && let Some((width, height, rgba)) = decode_png_rgba(&bytes, class)
    {
        let size = width.max(height);
        return FastStep::Done(Some((
            key,
            ThumbOutcome::Ready {
                bytes,
                width,
                height,
                rgba,
                size,
            },
        )));
    }

    if queue.is_cancelled(generation) {
        return FastStep::Done(None);
    }

    if is_video {
        // Check the OS shell thumbnail cache (non-blocking) before deferring to the
        // dedicated video pool, so cached videos appear immediately.
        if let Some(thumb) =
            render_video_cached(&request.source, class, &|| queue.is_cancelled(generation))
        {
            return FastStep::Done(finish_rendered(request, key, thumb, queue, workers));
        }
        return FastStep::DeferVideo;
    }

    FastStep::Done(render_and_finish(request, key, queue, workers))
}

/// Dedicated video-lane worker: runs full video extraction off the image/cache pool.
fn process_slow_request(
    request: &ThumbRequest,
    queue: &ThumbQueue,
    workers: &Workers,
) -> Option<(ThumbKey, ThumbOutcome)> {
    let class = request.class;
    let generation = request.generation;
    if queue.is_cancelled(generation) {
        return None;
    }
    let metadata = match fs::metadata(&request.source) {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => {
            let key = request.key?;
            return Some((key, ThumbOutcome::Fallback(ThumbFallback::Failed)));
        }
    };
    let resolved_key = ThumbKey::of(&request.source, &metadata, class);
    let key = match request.key {
        Some(expected) if expected != resolved_key => {
            return Some((expected, ThumbOutcome::Fallback(ThumbFallback::Stale)));
        }
        Some(expected) => expected,
        None => resolved_key,
    };
    if workers.negative.contains(key) {
        return Some((key, ThumbOutcome::Fallback(ThumbFallback::Failed)));
    }
    if let Some(bytes) = workers.cache.get(key)
        && let Some((width, height, rgba)) = decode_png_rgba(&bytes, class)
    {
        let size = width.max(height);
        return Some((
            key,
            ThumbOutcome::Ready {
                bytes,
                width,
                height,
                rgba,
                size,
            },
        ));
    }
    // After the cache: a thumbnail made while the file was local is still good.
    if crate::platform::is_online_only(&metadata) {
        return Some((key, ThumbOutcome::Fallback(ThumbFallback::OnlineOnly)));
    }
    if queue.is_cancelled(generation) {
        return None;
    }
    render_and_finish(request, key, queue, workers)
}

fn render_and_finish(
    request: &ThumbRequest,
    key: ThumbKey,
    queue: &ThumbQueue,
    workers: &Workers,
) -> Option<(ThumbKey, ThumbOutcome)> {
    let class = request.class;
    let generation = request.generation;
    match (workers.render)(&request.source, class, &workers.limits, &|| {
        queue.is_cancelled(generation)
    }) {
        Ok(thumb) => finish_rendered(request, key, thumb, queue, workers),
        Err(error) => match error {
            ThumbError::Cancelled => None,
            ThumbError::Stale => Some((key, ThumbOutcome::Fallback(ThumbFallback::Stale))),
            ThumbError::OnlineOnly => {
                Some((key, ThumbOutcome::Fallback(ThumbFallback::OnlineOnly)))
            }
            ThumbError::Unsupported => {
                remember_failure(request, key, workers);
                Some((key, ThumbOutcome::Fallback(ThumbFallback::Unsupported)))
            }
            ThumbError::DimensionsTooLarge | ThumbError::SourceTooLarge => {
                workers.negative.insert(key);
                Some((key, ThumbOutcome::Fallback(ThumbFallback::TooLarge)))
            }
            other => {
                remember_failure(request, key, workers);
                tracing::debug!(
                    path = %request.source.display(),
                    error = %other,
                    "thumbnail failed"
                );
                Some((key, ThumbOutcome::Fallback(ThumbFallback::Failed)))
            }
        },
    }
}

/// Remember that a file has no thumbnail, unless it went away while it was read: an
/// unplugged disk fails like a damaged file, and its files come back with the same key.
fn remember_failure(request: &ThumbRequest, key: ThumbKey, workers: &Workers) {
    if fs::metadata(&request.source)
        .is_ok_and(|metadata| ThumbKey::of(&request.source, &metadata, request.class) == key)
    {
        workers.negative.insert(key);
    }
}

fn finish_rendered(
    request: &ThumbRequest,
    key: ThumbKey,
    thumb: super::RenderedThumb,
    queue: &ThumbQueue,
    workers: &Workers,
) -> Option<(ThumbKey, ThumbOutcome)> {
    let class = request.class;
    let generation = request.generation;
    if queue.is_cancelled(generation) {
        return None;
    }
    // A file can be replaced while a slow decoder is running.
    if !fs::metadata(&request.source).is_ok_and(|metadata| {
        metadata.is_file() && ThumbKey::of(&request.source, &metadata, class) == key
    }) {
        return Some((key, ThumbOutcome::Fallback(ThumbFallback::Stale)));
    }
    let expected_rgba = (thumb.width as usize)
        .saturating_mul(thumb.height as usize)
        .saturating_mul(4);
    let (width, height, rgba) = if thumb.rgba.len() == expected_rgba && expected_rgba > 0 {
        (thumb.width, thumb.height, thumb.rgba)
    } else if let Some(decoded) = decode_png_rgba(&thumb.bytes, class) {
        decoded
    } else {
        return Some((key, ThumbOutcome::Fallback(ThumbFallback::Failed)));
    };
    // Write to the on-disk cache asynchronously so disk I/O and AV scanning never delay
    // delivery of the decoded pixels to the UI or stall the decode worker.
    workers.write(key, &thumb.bytes);
    let size = width.max(height);
    Some((
        key,
        ThumbOutcome::Ready {
            bytes: thumb.bytes,
            width,
            height,
            rgba,
            size,
        },
    ))
}

/// Check framing and dimensions cheaply. Rune still decodes the pixel data.
pub fn png_dimensions(bytes: &[u8], class: ThumbClass) -> Option<(u32, u32)> {
    const PNG_MAGIC: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.len() < 45
        || bytes[..8] != PNG_MAGIC
        || &bytes[8..16] != b"\0\0\0\rIHDR"
        || !bytes.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82")
    {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    (width > 0 && height > 0 && width.max(height) <= class.long_edge()).then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::ThumbClass;
    use crate::ids::Generation;
    use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;
    use std::path::Path;
    use std::time::Duration;
    use tempfile::tempdir;

    fn write_png(path: &Path, width: u32, height: u32) {
        let image = RgbaImage::from_fn(width, height, |x, y| {
            Rgba([(x % 256) as u8, (y % 256) as u8, 200, 255])
        });
        let mut cursor = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image)
            .write_to(&mut cursor, ImageFormat::Png)
            .unwrap();
        std::fs::write(path, cursor.into_inner()).unwrap();
    }

    fn request_for(path: &Path, generation: u64) -> ThumbRequest {
        let metadata = fs::metadata(path).unwrap();
        ThumbRequest::visible(
            ThumbKey::of(path, &metadata, ThumbClass::Px128),
            path.to_path_buf(),
            ThumbClass::Px128,
            Generation(generation),
        )
    }

    #[test]
    fn lanes_start_only_for_accepted_work_and_shutdown_disconnects_results() {
        let dir = tempdir().unwrap();
        let (tx, rx) = bounded(8);
        let mut service = ThumbService::start(
            dir.path().join("cache"),
            ThumbServiceConfig {
                workers: usize::MAX,
                renderer: |_, _, _, _| Err(ThumbError::Decode("test".into())),
                ..Default::default()
            },
            tx,
        )
        .unwrap();
        assert_eq!((service.fast.limit, service.video.limit), (4, 2));
        service.cancel_before(Generation(2));
        let path = dir.path().join("image.png");
        write_png(&path, 8, 8);
        assert_eq!(
            service.request(request_for(&path, 1)),
            PushOutcome::DroppedStale
        );
        assert!(service.fast.threads.lock().is_empty());
        assert!(service.video.threads.lock().is_empty());
        assert!(service.workers.as_ref().unwrap().writer.get().is_none());
        assert_eq!(service.request(request_for(&path, 2)), PushOutcome::Queued);
        assert_eq!(service.fast.threads.lock().len(), 1);
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(service.video.threads.lock().is_empty());
        let movie = dir.path().join("clip.mp4");
        fs::write(&movie, b"test").unwrap();
        assert_eq!(service.request(request_for(&movie, 2)), PushOutcome::Queued);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(
            result.outcome,
            ThumbOutcome::Fallback(ThumbFallback::Failed)
        ));
        assert_eq!(service.video.threads.lock().len(), 1);
        assert!(service.workers.as_ref().unwrap().writer.get().is_none());
        service.shutdown();
        assert!(matches!(
            rx.try_recv(),
            Err(crossbeam_channel::TryRecvError::Disconnected)
        ));
        assert_eq!(
            service.request(request_for(&path, 3)),
            PushOutcome::DroppedStale
        );
    }

    #[test]
    fn renders_then_serves_from_cache() {
        let dir = tempdir().unwrap();
        let cache_root = dir.path().join("cache");
        let source = dir.path().join("photo.png");
        write_png(&source, 64, 32);

        let (tx, rx) = crossbeam_channel::bounded(8);
        let mut service = ThumbService::start(
            &cache_root,
            ThumbServiceConfig {
                workers: 1,
                ..ThumbServiceConfig::default()
            },
            tx,
        )
        .unwrap();

        let request = request_for(&source, 1);
        assert_eq!(service.request(request.clone()), PushOutcome::Queued);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(service.video.threads.lock().is_empty());
        assert!(service.workers.as_ref().unwrap().writer.get().is_some());
        match result.outcome {
            ThumbOutcome::Ready {
                bytes,
                width,
                height,
                rgba,
                size,
            } => {
                assert_eq!(size, 64);
                assert_eq!((width, height), (64, 32));
                assert_eq!(rgba.len(), 64 * 32 * 4);
                assert!(!bytes.is_empty());
            }
            other => panic!("expected a thumbnail, got {other:?}"),
        }
        let key = request.key.unwrap();
        service.flush_cache();
        assert!(super::super::cache::cache_path(&cache_root, key).exists());

        // Second request hits the disk cache and produces the same ready event.
        assert_eq!(service.request(request.clone()), PushOutcome::Queued);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(result.outcome, ThumbOutcome::Ready { .. }));

        let cached = super::super::cache::cache_path(&cache_root, key);
        let original = fs::read(&cached).unwrap();
        fs::write(&cached, &original[..original.len() - 1]).unwrap();
        assert_eq!(service.request(request), PushOutcome::Queued);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(result.outcome, ThumbOutcome::Ready { .. }));
        service.flush_cache();
        assert_eq!(fs::read(cached).unwrap(), original);
        service.shutdown();
    }

    #[test]
    fn changed_during_render_is_neither_cached_nor_delivered() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("photo.png");
        write_png(&source, 64, 32);
        let (tx, rx) = crossbeam_channel::bounded(1);
        let mut service = ThumbService::start(
            dir.path().join("cache"),
            ThumbServiceConfig {
                workers: 1,
                renderer: |path, class, limits, cancelled| {
                    let thumb = render_thumbnail(path, class, limits, cancelled)?;
                    fs::write(path, b"changed").unwrap();
                    Ok(thumb)
                },
                ..ThumbServiceConfig::default()
            },
            tx,
        )
        .unwrap();
        let request = request_for(&source, 1);
        let key = request.key.unwrap();
        assert_eq!(service.request(request), PushOutcome::Queued);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(
            result.outcome,
            ThumbOutcome::Fallback(ThumbFallback::Stale)
        ));
        assert!(!service.cache().contains(key));
        service.shutdown();
    }

    /// `FILE_ATTRIBUTE_OFFLINE` can be set on an ordinary file: a stand-in for a placeholder.
    #[cfg(windows)]
    #[test]
    fn online_only_source_is_not_read_and_recovers_once_local() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("photo.png");
        write_png(&source, 64, 32);
        let attrib = |flag: &str| {
            let done = std::process::Command::new("attrib")
                .arg(flag)
                .arg(&source)
                .status()
                .unwrap();
            assert!(done.success());
        };
        let (tx, rx) = crossbeam_channel::bounded(8);
        let mut service = ThumbService::start(
            dir.path().join("cache"),
            ThumbServiceConfig {
                workers: 1,
                ..ThumbServiceConfig::default()
            },
            tx,
        )
        .unwrap();
        let request = request_for(&source, 1);

        attrib("+O");
        assert!(matches!(
            render_thumbnail(
                &source,
                ThumbClass::Px128,
                &DecodeLimits::default(),
                &|| false
            ),
            Err(ThumbError::OnlineOnly)
        ));
        assert_eq!(service.request(request.clone()), PushOutcome::Queued);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(
            result.outcome,
            ThumbOutcome::Fallback(ThumbFallback::OnlineOnly)
        ));
        assert!(!service.negative().contains(request.key.unwrap()));

        attrib("-O");
        assert_eq!(service.request(request), PushOutcome::Queued);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(result.outcome, ThumbOutcome::Ready { .. }));
        service.shutdown();
    }

    #[test]
    fn corrupt_source_falls_back_and_is_remembered() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("broken.png");
        std::fs::write(&source, b"not really a png").unwrap();

        let (tx, rx) = crossbeam_channel::bounded(8);
        let mut service = ThumbService::start(
            dir.path().join("cache"),
            ThumbServiceConfig {
                workers: 1,
                ..ThumbServiceConfig::default()
            },
            tx,
        )
        .unwrap();

        let request = request_for(&source, 1);
        service.request(request.clone());
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(
            result.outcome,
            ThumbOutcome::Fallback(ThumbFallback::Unsupported)
                | ThumbOutcome::Fallback(ThumbFallback::Failed)
        ));
        assert!(service.negative().contains(request.key.unwrap()));
        service.shutdown();
    }

    #[test]
    fn path_request_resolves_key_on_worker() {
        let dir = tempdir().unwrap();
        let cache_root = dir.path().join("cache");
        let source = dir.path().join("photo.png");
        write_png(&source, 32, 16);
        let expected_key =
            ThumbKey::of(&source, &fs::metadata(&source).unwrap(), ThumbClass::Px128);

        let (tx, rx) = crossbeam_channel::bounded(8);
        let mut service = ThumbService::start(
            &cache_root,
            ThumbServiceConfig {
                workers: 1,
                ..ThumbServiceConfig::default()
            },
            tx,
        )
        .unwrap();

        let request = ThumbRequest::visible_path(source, ThumbClass::Px128, Generation(5));
        assert_eq!(service.request(request), PushOutcome::Queued);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(result.key, expected_key);
        assert_eq!(result.generation, Generation(5));
        assert!(matches!(
            result.outcome,
            ThumbOutcome::Ready {
                width: 32,
                height: 16,
                ..
            }
        ));
        service.shutdown();
    }

    #[test]
    fn stale_generations_never_reach_the_queue() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("photo.png");
        write_png(&source, 8, 8);

        let (tx, _rx) = crossbeam_channel::bounded(1);
        let mut service = ThumbService::start(
            dir.path().join("cache"),
            ThumbServiceConfig {
                workers: 1,
                ..ThumbServiceConfig::default()
            },
            tx,
        )
        .unwrap();

        service.cancel_before(Generation(2));
        assert_eq!(
            service.request(request_for(&source, 1)),
            PushOutcome::DroppedStale
        );
        service.shutdown();
    }

    #[test]
    fn negative_cache_is_bounded() {
        let cache = NegativeCache::new(2);
        cache.insert(ThumbKey(1));
        cache.insert(ThumbKey(2));
        cache.insert(ThumbKey(3));
        assert_eq!(cache.len(), 2);
        assert!(!cache.contains(ThumbKey(1)));
        assert!(cache.contains(ThumbKey(3)));
    }

    #[test]
    fn missing_source_falls_back_and_works_when_it_returns() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("gone.png");
        write_png(&source, 8, 8);
        let request = request_for(&source, 1);
        let away = dir.path().join("unplugged.png");
        std::fs::rename(&source, &away).unwrap();

        let (tx, rx) = crossbeam_channel::bounded(8);
        let mut service = ThumbService::start(
            dir.path().join("cache"),
            ThumbServiceConfig {
                workers: 1,
                ..ThumbServiceConfig::default()
            },
            tx,
        )
        .unwrap();

        service.request(request.clone());
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(
            result.outcome,
            ThumbOutcome::Fallback(ThumbFallback::Failed)
        ));

        std::fs::rename(&away, &source).unwrap();
        assert_eq!(service.request(request), PushOutcome::Queued);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(result.outcome, ThumbOutcome::Ready { .. }));
        service.shutdown();
    }

    #[test]
    fn a_disk_that_leaves_while_reading_is_not_a_damaged_file() {
        fn unplugged(
            source: &Path,
            _: ThumbClass,
            _: &DecodeLimits,
            _: &dyn Fn() -> bool,
        ) -> Result<super::super::RenderedThumb, ThumbError> {
            std::fs::rename(source, source.with_extension("away")).unwrap();
            Err(ThumbError::Decode("unexpected end of file".into()))
        }
        let dir = tempdir().unwrap();
        let source = dir.path().join("photo.png");
        write_png(&source, 8, 8);
        let request = request_for(&source, 1);
        let (tx, rx) = crossbeam_channel::bounded(8);
        let mut service = ThumbService::start(
            dir.path().join("cache"),
            ThumbServiceConfig {
                workers: 1,
                renderer: unplugged,
                ..ThumbServiceConfig::default()
            },
            tx,
        )
        .unwrap();
        service.request(request);
        let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(
            result.outcome,
            ThumbOutcome::Fallback(ThumbFallback::Failed)
        ));
        assert!(service.negative().is_empty());
        service.shutdown();
    }
}
