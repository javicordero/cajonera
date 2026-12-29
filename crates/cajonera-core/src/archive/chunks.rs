//! Compression of one stream in chunks, each in its own thread.
//!
//! Deflate chunks share a window with the previous one and end on a byte boundary, so together
//! they are a single ordinary stream. Zstandard chunks are complete frames, which readers join.

use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crc32fast::Hasher;
use flate2::{Compress, Compression, FlushCompress, Status};
use structured_zstd::encoding::{CompressionLevel as ZstdLevel, FrameCompressor};

use super::CompressionLevel;
use super::pool::{Pool, cpu_threads};

/// Deflate looks back this far.
const WINDOW: usize = 32 * 1024;
/// What a deflate thread takes at once.
pub(super) const DEFLATE_CHUNK: usize = 512 * 1024;

pub(super) fn deflate_level(level: CompressionLevel) -> u32 {
    match level {
        CompressionLevel::Fast => 1,
        CompressionLevel::Normal => 6,
        CompressionLevel::Maximum => 9,
    }
}

pub(super) struct Chunk {
    pub data: Vec<u8>,
    /// The end of the data before this chunk.
    pub before: Vec<u8>,
    pub last: bool,
}

impl Chunk {
    /// The part of `data` that the next chunk can refer to.
    pub(super) fn window(data: &[u8]) -> Vec<u8> {
        data[data.len().saturating_sub(WINDOW)..].to_vec()
    }
}

/// Raw deflate, reusing its tables between chunks.
pub(super) struct Deflater(Compress);

impl Deflater {
    pub(super) fn new(level: CompressionLevel) -> Self {
        Self(Compress::new(Compression::new(deflate_level(level)), false))
    }

    pub(super) fn chunk(&mut self, chunk: &Chunk) -> io::Result<Vec<u8>> {
        self.0.reset();
        if !chunk.before.is_empty() {
            self.0.set_dictionary(&chunk.before)?;
        }
        let flush = if chunk.last {
            FlushCompress::Finish
        } else {
            FlushCompress::Sync
        };
        let mut out = Vec::with_capacity(chunk.data.len() / 2 + 64);
        loop {
            let used = usize::try_from(self.0.total_in()).unwrap_or(usize::MAX);
            let status = self.0.compress_vec(&chunk.data[used..], &mut out, flush)?;
            let done = if chunk.last {
                status == Status::StreamEnd
            } else {
                // Room left over: everything is out, including the flush.
                self.0.total_in() == chunk.data.len() as u64 && out.len() < out.capacity()
            };
            if done {
                return Ok(out);
            }
            out.reserve(chunk.data.len() / 4 + 64);
        }
    }
}

struct Packed {
    bytes: Vec<u8>,
    crc: Hasher,
}

/// Compresses everything written to it into `out`.
pub(super) struct ChunkWriter<W> {
    out: W,
    pool: Pool<Chunk, io::Result<Packed>>,
    size: usize,
    data: Vec<u8>,
    before: Vec<u8>,
    format: Format,
    level: CompressionLevel,
    crc: Hasher,
    length: u64,
    started: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Format {
    Gzip,
    Zstd,
}

/// The uncompressed bytes of a Zstandard frame. Several times what the encoder looks back, so
/// starting over costs little.
fn zstd_frame(level: CompressionLevel) -> usize {
    match level {
        CompressionLevel::Fast => 4 << 20,
        CompressionLevel::Normal => 8 << 20,
        CompressionLevel::Maximum => 32 << 20,
    }
}

impl<W: Write> ChunkWriter<W> {
    /// `done` counts the bytes already compressed.
    pub(super) fn gzip(out: W, level: CompressionLevel, done: Arc<AtomicU64>) -> Self {
        let work = move || {
            let mut deflater = Deflater::new(level);
            let done = Arc::clone(&done);
            let work = move |chunk: Chunk| {
                let bytes = deflater.chunk(&chunk)?;
                let mut crc = Hasher::new();
                crc.update(&chunk.data);
                done.fetch_add(chunk.data.len() as u64, Ordering::Relaxed);
                Ok(Packed { bytes, crc })
            };
            Box::new(work) as Box<dyn FnMut(Chunk) -> io::Result<Packed>>
        };
        Self::new(out, Format::Gzip, level, DEFLATE_CHUNK, work)
    }

    pub(super) fn zstd(out: W, level: CompressionLevel, done: Arc<AtomicU64>) -> Self {
        let work = move || {
            let mut encoder: FrameCompressor = FrameCompressor::new(match level {
                CompressionLevel::Fast => ZstdLevel::Fastest,
                CompressionLevel::Normal => ZstdLevel::Default,
                CompressionLevel::Maximum => ZstdLevel::Best,
            });
            encoder.set_content_checksum(true);
            let done = Arc::clone(&done);
            let work = move |chunk: Chunk| {
                let bytes = encoder.compress_independent_frame(&chunk.data);
                done.fetch_add(chunk.data.len() as u64, Ordering::Relaxed);
                Ok(Packed {
                    bytes,
                    crc: Hasher::new(),
                })
            };
            Box::new(work) as Box<dyn FnMut(Chunk) -> io::Result<Packed>>
        };
        Self::new(out, Format::Zstd, level, zstd_frame(level), work)
    }

    fn new(
        out: W,
        format: Format,
        level: CompressionLevel,
        size: usize,
        work: impl Fn() -> Box<dyn FnMut(Chunk) -> io::Result<Packed>> + Send + Sync + 'static,
    ) -> Self {
        let threads = cpu_threads();
        Self {
            out,
            pool: Pool::new(threads, (threads * 2 * size) as u64, work),
            size,
            data: Vec::with_capacity(size),
            before: Vec::new(),
            format,
            level,
            crc: Hasher::new(),
            length: 0,
            started: false,
        }
    }

    fn take(&mut self, packed: io::Result<io::Result<Packed>>) -> io::Result<()> {
        let packed = packed??;
        if self.format == Format::Gzip && !std::mem::replace(&mut self.started, true) {
            let effort = match self.level {
                CompressionLevel::Fast => 4,
                CompressionLevel::Normal => 0,
                CompressionLevel::Maximum => 2,
            };
            self.out
                .write_all(&[0x1F, 0x8B, 8, 0, 0, 0, 0, 0, effort, 255])?;
        }
        self.out.write_all(&packed.bytes)?;
        self.crc.combine(&packed.crc);
        Ok(())
    }

    fn send(&mut self, last: bool) -> io::Result<()> {
        while let Some(packed) = self.pool.ready() {
            self.take(packed)?;
        }
        while self.pool.is_full() {
            if let Some(packed) = self.pool.wait(|| {}) {
                self.take(packed)?;
            }
        }
        let data = std::mem::replace(&mut self.data, Vec::with_capacity(self.size));
        self.length += data.len() as u64;
        let mut before = Vec::new();
        if self.format == Format::Gzip {
            before = std::mem::replace(&mut self.before, Chunk::window(&data));
        }
        self.pool
            .submit(data.len() as u64, Chunk { data, before, last })
    }

    pub(super) fn finish(mut self) -> io::Result<W> {
        // Deflate marks its last chunk, even if it is empty; an empty frame is only needed
        // when there is nothing else.
        if self.format == Format::Gzip || !self.data.is_empty() || self.length == 0 {
            self.send(true)?;
        }
        while let Some(packed) = self.pool.wait(|| {}) {
            self.take(packed)?;
        }
        if self.format == Format::Gzip {
            let crc = self.crc.clone().finalize();
            self.out.write_all(&crc.to_le_bytes())?;
            // The length modulo 2³², as the format defines it.
            self.out.write_all(&(self.length as u32).to_le_bytes())?;
        }
        Ok(self.out)
    }
}

impl<W: Write> Write for ChunkWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let taken = buf.len().min(self.size - self.data.len());
        self.data.extend_from_slice(&buf[..taken]);
        if self.data.len() == self.size {
            self.send(false)?;
        }
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    fn sample(len: usize) -> Vec<u8> {
        let mut seed = 7u32;
        (0..len)
            .map(|index| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                if index / 1000 % 3 == 0 {
                    (seed >> 16) as u8
                } else {
                    b'a' + (index % 17) as u8
                }
            })
            .collect()
    }

    #[test]
    fn chunks_join_into_ordinary_streams() {
        // Around the limits of a chunk, where the last one is empty or a single byte.
        for len in [
            0,
            1,
            DEFLATE_CHUNK,
            DEFLATE_CHUNK + 1,
            3 * DEFLATE_CHUNK,
            9 << 20,
        ] {
            let data = sample(len);
            for level in [CompressionLevel::Fast, CompressionLevel::Normal] {
                let done = Arc::new(AtomicU64::new(0));
                let mut gz = ChunkWriter::gzip(Vec::new(), level, Arc::clone(&done));
                gz.write_all(&data).unwrap();
                let gz = gz.finish().unwrap();
                let mut out = Vec::new();
                // Reads a single gzip member and checks its sum and length.
                let mut reader = flate2::read::GzDecoder::new(&gz[..]);
                reader.read_to_end(&mut out).unwrap();
                assert!(out == data, "gzip {len}");
                assert!(reader.into_inner().is_empty());
                assert_eq!(done.load(Ordering::Relaxed), len as u64);

                let mut zst = ChunkWriter::zstd(Vec::new(), level, Arc::default());
                zst.write_all(&data).unwrap();
                let zst = zst.finish().unwrap();
                out.clear();
                structured_zstd::decoding::StreamingDecoder::new(&zst[..])
                    .read_to_end(&mut out)
                    .unwrap();
                assert!(out == data, "zstd {len}");
            }
        }
    }
}
