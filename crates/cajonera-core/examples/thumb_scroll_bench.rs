//! Reproducible benchmark for thumbnail decoding, disk cache hits, fast-scroll
//! prioritization, and UI-thread PNG decode stall.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cajonera_core::thumb::{ThumbRequest, ThumbService, ThumbServiceConfig};
use cajonera_core::{Config, Generation, ThumbClass, ThumbKey};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use tempfile::tempdir;

fn make_noisy_rgb(width: u32, height: u32, seed: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, y| {
        let r = ((x.wrapping_mul(13) ^ y.wrapping_mul(7) ^ seed.wrapping_mul(31)) & 0xFF) as u8;
        let g = ((x.wrapping_mul(3).wrapping_add(y.wrapping_mul(17)) ^ seed) & 0xFF) as u8;
        let b = ((x.wrapping_add(y).wrapping_mul(5).wrapping_add(seed * 11)) & 0xFF) as u8;
        Rgb([r, g, b])
    })
}

fn write_jpeg(path: &Path, width: u32, height: u32, seed: u32) {
    let img = make_noisy_rgb(width, height, seed);
    let mut buf = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(img)
        .write_to(&mut buf, ImageFormat::Jpeg)
        .unwrap();
    fs::write(path, buf.into_inner()).unwrap();
}

/// Writes a valid JPEG with an EXIF APP1 segment specifying Orientation = 6 (90° CW).
fn write_exif_rotated_jpeg(path: &Path, width: u32, height: u32, seed: u32) {
    let img = make_noisy_rgb(width, height, seed);
    let mut buf = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(img)
        .write_to(&mut buf, ImageFormat::Jpeg)
        .unwrap();
    let jpeg = buf.into_inner();
    // Minimal TIFF EXIF block (little-endian) with 1 IFD0 tag: Orientation (0x0112) = 6
    let mut app1_payload = Vec::new();
    app1_payload.extend_from_slice(b"Exif\0\0");
    app1_payload.extend_from_slice(b"II"); // little-endian
    app1_payload.extend_from_slice(&42u16.to_le_bytes()); // TIFF magic
    app1_payload.extend_from_slice(&8u32.to_le_bytes()); // offset to IFD0
    app1_payload.extend_from_slice(&1u16.to_le_bytes()); // 1 entry
    app1_payload.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation tag
    app1_payload.extend_from_slice(&3u16.to_le_bytes()); // SHORT
    app1_payload.extend_from_slice(&1u32.to_le_bytes()); // count = 1
    app1_payload.extend_from_slice(&6u16.to_le_bytes()); // Rotate 90 CW
    app1_payload.extend_from_slice(&0u16.to_le_bytes()); // padding
    app1_payload.extend_from_slice(&0u32.to_le_bytes()); // next IFD = 0

    let mut out = Vec::with_capacity(jpeg.len() + app1_payload.len() + 4);
    out.extend_from_slice(&jpeg[..2]); // SOI
    out.extend_from_slice(&[0xFF, 0xE1]); // APP1
    let seg_len = (app1_payload.len() + 2) as u16;
    out.extend_from_slice(&seg_len.to_be_bytes());
    out.extend_from_slice(&app1_payload);
    out.extend_from_slice(&jpeg[2..]);
    fs::write(path, out).unwrap();
}

fn write_png(path: &Path, width: u32, height: u32, seed: u32) {
    let img = RgbaImage::from_fn(width, height, |x, y| {
        let r = ((x.wrapping_mul(11) ^ y.wrapping_mul(5) ^ seed) & 0xFF) as u8;
        let g = ((x.wrapping_add(y * 3).wrapping_add(seed * 7)) & 0xFF) as u8;
        let b = ((x ^ y).wrapping_add(seed * 13) & 0xFF) as u8;
        Rgba([r, g, b, 255])
    });
    let mut buf = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(img)
        .write_to(&mut buf, ImageFormat::Png)
        .unwrap();
    fs::write(path, buf.into_inner()).unwrap();
}

fn main() {
    let dir = tempdir().unwrap();
    let photos_dir = dir.path().join("downloads");
    fs::create_dir_all(&photos_dir).unwrap();

    println!("Generating 60 realistic Downloads-like images (1920x1080 - 3000x2000)...");
    let gen_start = Instant::now();
    let mut paths: Vec<PathBuf> = Vec::new();
    for i in 0..60u32 {
        let path = match i % 4 {
            0 | 1 => {
                let p = photos_dir.join(format!("photo_{i:03}.jpg"));
                write_jpeg(&p, 3000, 2000, i + 1);
                p
            }
            2 => {
                let p = photos_dir.join(format!("camera_rot_{i:03}.jpg"));
                write_exif_rotated_jpeg(&p, 3000, 2000, i + 100);
                p
            }
            _ => {
                let p = photos_dir.join(format!("screenshot_{i:03}.png"));
                write_png(&p, 1920, 1080, i + 200);
                p
            }
        };
        paths.push(path);
    }
    println!(
        "Generated 60 images in {:.1} ms",
        gen_start.elapsed().as_secs_f64() * 1000.0
    );

    let default_cfg = Config::default();
    println!(
        "Config::default().thumbnail_threads = {} (available parallelism = {})",
        default_cfg.thumbnail_threads,
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
    );

    // ---- 1. Cold decode (60 images at Px128) ----
    let cache_dir = dir.path().join("cache_cold");
    let (tx, rx) = crossbeam_channel::bounded(256);
    let mut service = ThumbService::start(
        &cache_dir,
        ThumbServiceConfig {
            workers: default_cfg.thumbnail_threads,
            ..ThumbServiceConfig::default()
        },
        tx,
    )
    .unwrap();

    let mut requests = Vec::new();
    for (idx, path) in paths.iter().enumerate() {
        let meta = fs::metadata(path).unwrap();
        let key = ThumbKey::of(path, &meta, ThumbClass::Px128);
        requests.push(ThumbRequest::visible(
            key,
            path.clone(),
            ThumbClass::Px128,
            Generation((idx + 1) as u64),
        ));
    }

    let cold_start = Instant::now();
    for req in &requests {
        service.request(req.clone());
    }
    let mut received_rgba: Vec<(u32, u32, Vec<u8>)> = Vec::with_capacity(60);
    for _ in 0..60 {
        let res = rx.recv_timeout(Duration::from_secs(30)).unwrap();
        if let cajonera_core::thumb::ThumbOutcome::Ready {
            width,
            height,
            rgba,
            ..
        } = res.outcome
        {
            received_rgba.push((width, height, rgba));
        }
    }
    let cold_ms = cold_start.elapsed().as_secs_f64() * 1000.0;
    println!(
        "[1] Cold decode (60 images, Px128, {} workers): total {:.1} ms ({:.2} ms/img), got {}",
        default_cfg.thumbnail_threads,
        cold_ms,
        cold_ms / 60.0,
        received_rgba.len()
    );

    // ---- 2. Warm disk-cache read (60 images at Px128, including worker RGBA decode) ----
    let warm_start = Instant::now();
    for (idx, req) in requests.iter().enumerate() {
        let mut r = req.clone();
        r.generation = Generation((1000 + idx) as u64);
        service.request(r);
    }
    for _ in 0..60 {
        let _ = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    }
    let warm_ms = warm_start.elapsed().as_secs_f64() * 1000.0;
    println!(
        "[2] Warm disk cache + worker RGBA decode (60 images, Px128): total {:.1} ms ({:.2} ms/img)",
        warm_ms,
        warm_ms / 60.0
    );

    // ---- 3. UI-thread cost for 48 ready thumbnails (optimized: RGBA already decoded on worker) ----
    let ui_start = Instant::now();
    let mut total_rgba_bytes = 0usize;
    for (w, h, rgba) in received_rgba.iter().take(48) {
        assert_eq!(rgba.len(), (*w as usize) * (*h as usize) * 4);
        total_rgba_bytes += rgba.len();
    }
    let ui_ms = ui_start.elapsed().as_secs_f64() * 1000.0;
    println!(
        "[3] UI-thread work for 48 Px128 thumbs (RGBA ready, 0 PNG decodes): {:.3} ms ({} KiB RGBA)",
        ui_ms,
        total_rgba_bytes / 1024
    );

    service.shutdown();

    // ---- 4. Fast scroll responsiveness (cold cache, 5 pages x 12 = 60 images; user stops at page 5) ----
    let cache_dir2 = dir.path().join("cache_scroll");
    let (tx2, rx2) = crossbeam_channel::bounded(256);
    let mut service2 = ThumbService::start(
        &cache_dir2,
        ThumbServiceConfig {
            workers: default_cfg.thumbnail_threads,
            ..ThumbServiceConfig::default()
        },
        tx2,
    )
    .unwrap();

    let scroll_start = Instant::now();
    // User scrolls rapidly through pages 1..4 (indices 0..48), then stops on page 5 (indices 48..60).
    for (idx, req) in requests.iter().take(48).enumerate() {
        let mut r = req.clone();
        r.generation = Generation((2000 + idx) as u64);
        service2.request(r);
    }
    // Viewport jumps to page 5: cancel stale off-screen generations and push page 5.
    service2.cancel_before(Generation(2048));
    for (idx, req) in requests.iter().enumerate().skip(48) {
        let mut r = req.clone();
        r.generation = Generation((2000 + idx) as u64);
        service2.request(r);
    }
    let mut page5_done = 0usize;
    let mut offscreen_done_before_page5 = 0usize;
    let mut first_page5_ms = None;
    let mut all_page5_ms = 0.0;
    while page5_done < 12 {
        let res = rx2.recv_timeout(Duration::from_secs(30)).unwrap();
        let idx = (res.generation.0 - 2000) as usize;
        if idx >= 48 {
            if first_page5_ms.is_none() {
                first_page5_ms = Some(scroll_start.elapsed().as_secs_f64() * 1000.0);
            }
            page5_done += 1;
            if page5_done == 12 {
                all_page5_ms = scroll_start.elapsed().as_secs_f64() * 1000.0;
            }
        } else {
            offscreen_done_before_page5 += 1;
        }
    }
    println!(
        "[4] Fast scroll to page 5 (12 visible after 48 scrolled-past, LIFO + cancel_before): first visible {:.1} ms, all 12 visible {:.1} ms, wasted off-screen decoded before finish: {}/48",
        first_page5_ms.unwrap_or(0.0),
        all_page5_ms,
        offscreen_done_before_page5
    );
    service2.shutdown();
}
