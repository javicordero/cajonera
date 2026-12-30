//! Archives read with several threads where their format allows it.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, sync_channel};
use std::thread::JoinHandle;

use flate2::read::MultiGzDecoder;
use lzma_rust2::{XzReader, XzReaderMt};
use structured_zstd::decoding::StreamingDecoder as ZstdReader;

use super::pool::{Pool, cpu_threads};
use super::{ArchiveError, ArchiveFormat, bsdtar, corrupt, io_error};

/// Memory for blocks being decoded at once.
const MEMORY: u64 = 1 << 30;
const BUFFER: usize = 128 * 1024;

/// How many threads can each hold `each` bytes.
fn threads_for(each: u64) -> u32 {
    let threads = cpu_threads() as u64;
    u32::try_from((MEMORY / each.max(1)).clamp(1, threads)).unwrap_or(1)
}

pub(super) fn open_file(path: &Path) -> Result<File, ArchiveError> {
    File::open(path).map_err(|error| io_error(path, error))
}

/// The contents of `archive` as a tar stream.
pub(super) fn open_tar(
    archive: &Path,
    format: ArchiveFormat,
) -> Result<Box<dyn Read>, ArchiveError> {
    if format.requires_bsdtar() {
        return Ok(Box::new(bsdtar::open_stream(archive)?));
    }
    let failed = |error| io_error(archive, error);
    let file = open_file(archive)?;
    let buffered = |file| BufReader::with_capacity(BUFFER, file);
    Ok(match format {
        ArchiveFormat::TarGz => {
            Box::new(Ahead::new(MultiGzDecoder::new(buffered(file))).map_err(failed)?)
        }
        ArchiveFormat::TarXz => {
            if let Some((blocks, largest)) = xz_blocks(&file)
                && blocks > 1
                && threads_for(largest.saturating_mul(2)) > 1
                && let Ok(reader) = XzReaderMt::new(
                    buffered(open_file(archive)?),
                    true,
                    threads_for(largest.saturating_mul(2)),
                )
            {
                Box::new(reader)
            } else {
                Box::new(Ahead::new(XzReader::new(buffered(file), true)).map_err(failed)?)
            }
        }
        ArchiveFormat::TarZst => {
            let frames =
                ZstdFrames::open(archive, file).map_err(|error| corrupt(archive, error))?;
            match frames {
                Ok(frames) => Box::new(frames),
                Err(file) => Box::new(Ahead::new(ZstdReader::new(buffered(file))).map_err(failed)?),
            }
        }
        _ => Box::new(buffered(file)),
    })
}

/// Reads in another thread, a little ahead of whoever uses the data.
struct Ahead {
    chunks: Option<Receiver<io::Result<Vec<u8>>>>,
    chunk: Vec<u8>,
    position: usize,
    thread: Option<JoinHandle<()>>,
}

impl Ahead {
    fn new(mut reader: impl Read + Send + 'static) -> io::Result<Self> {
        let (sender, chunks) = sync_channel(8);
        let thread = std::thread::Builder::new()
            .name("archive-reader".to_owned())
            .spawn(move || {
                loop {
                    let mut chunk = Vec::with_capacity(4 * BUFFER);
                    let result = reader
                        .by_ref()
                        .take(4 * BUFFER as u64)
                        .read_to_end(&mut chunk);
                    let end = chunk.is_empty() || result.is_err();
                    // What came before an error is good.
                    if (!chunk.is_empty() && sender.send(Ok(chunk)).is_err()) || end {
                        if let Err(error) = result {
                            let _ = sender.send(Err(error));
                        }
                        return;
                    }
                }
            })?;
        Ok(Self {
            chunks: Some(chunks),
            chunk: Vec::new(),
            position: 0,
            thread: Some(thread),
        })
    }
}

impl Read for Ahead {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.position == self.chunk.len()
            && let Some(chunks) = &self.chunks
        {
            match chunks.recv() {
                Ok(chunk) => self.chunk = chunk?,
                Err(_) => {
                    self.chunks = None;
                    self.chunk.clear();
                    let panicked = self
                        .thread
                        .take()
                        .is_some_and(|thread| thread.join().is_err());
                    if panicked {
                        return Err(io::Error::other("the reader stopped unexpectedly"));
                    }
                }
            }
            self.position = 0;
        }
        let n = (&self.chunk[self.position..]).read(buf)?;
        self.position += n;
        Ok(n)
    }
}

impl Drop for Ahead {
    fn drop(&mut self) {
        // The thread ends when nobody receives. Waiting for it closes the file.
        self.chunks = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn varint(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..63).step_by(7) {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        value |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// How many blocks a file with one xz stream has and the uncompressed size of the largest.
fn xz_blocks(mut file: &File) -> Option<(u64, u64)> {
    const INDEX_MAX: u64 = 16 << 20;
    let mut read = || -> io::Result<Option<(u64, u64)>> {
        let mut footer = [0u8; 12];
        let end = file.seek(SeekFrom::End(-12))?;
        file.read_exact(&mut footer)?;
        let size = u32::from_le_bytes([footer[4], footer[5], footer[6], footer[7]]);
        let size = (u64::from(size) + 1) * 4;
        if &footer[10..] != b"YZ" || size > INDEX_MAX || size > end {
            return Ok(None);
        }
        file.seek(SeekFrom::Start(end - size))?;
        let mut index = vec![0; size as usize];
        file.read_exact(&mut index)?;
        let mut rest = &index[1..];
        let blocks = || {
            let count = varint(&mut rest)?;
            let mut largest = 0;
            for _ in 0..count {
                varint(&mut rest)?;
                largest = largest.max(varint(&mut rest)?);
            }
            Some((count, largest))
        };
        Ok({ blocks }())
    };
    let blocks = read().ok().flatten();
    file.rewind().ok()?;
    blocks
}

struct ZstdFrame {
    start: u64,
    /// Compressed, headers included.
    len: usize,
    size: usize,
}

/// Decodes the frames of a Zstandard file at the same time.
struct ZstdFrames {
    file: File,
    next: u64,
    pool: Pool<ZstdFrame, io::Result<Vec<u8>>>,
    chunk: Vec<u8>,
    position: usize,
    /// Reads from the first frame that is too large, or of unknown size.
    rest: Option<ZstdReader<BufReader<File>, structured_zstd::decoding::FrameDecoder>>,
}

const ZSTD_MAGIC: u32 = 0xFD2F_B528;
/// Larger frames are decoded as they are read.
const ZSTD_FRAME_MAX: u64 = 64 << 20;

/// The frame at `start`, if it is short and says its size.
fn zstd_frame(file: &mut File, start: u64) -> io::Result<Option<ZstdFrame>> {
    let mut header = [0u8; 14];
    file.seek(SeekFrom::Start(start))?;
    let mut read = 0;
    while read < header.len() {
        match file.read(&mut header[read..])? {
            0 => break,
            n => read += n,
        }
    }
    let magic = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    if read < header.len() || magic != ZSTD_MAGIC {
        return Ok(None);
    }
    let descriptor = header[4];
    let single_segment = descriptor & 0x20 != 0;
    let window = usize::from(!single_segment);
    let dictionary = [0, 1, 2, 4][usize::from(descriptor & 3)];
    let size_len = match (descriptor >> 6, single_segment) {
        (0, false) => return Ok(None),
        (0, true) => 1,
        (1, _) => 2,
        (2, _) => 4,
        _ => 8,
    };
    let at = 5 + window + dictionary;
    let Some(field) = header.get(at..at + size_len) else {
        return Ok(None);
    };
    let mut size = [0u8; 8];
    size[..size_len].copy_from_slice(field);
    let size = u64::from_le_bytes(size) + if size_len == 2 { 256 } else { 0 };
    if size > ZSTD_FRAME_MAX {
        return Ok(None);
    }
    let mut end = start + (at + size_len) as u64;
    loop {
        let mut block = [0u8; 3];
        file.seek(SeekFrom::Start(end))?;
        file.read_exact(&mut block)?;
        let block = u32::from_le_bytes([block[0], block[1], block[2], 0]);
        // A run is stored as the byte it repeats.
        let stored = if block >> 1 & 3 == 1 { 1 } else { block >> 3 };
        end += 3 + u64::from(stored);
        if end - start > 2 * ZSTD_FRAME_MAX {
            return Ok(None);
        }
        if block & 1 == 1 {
            break;
        }
    }
    if descriptor & 4 != 0 {
        end += 4;
    }
    Ok(Some(ZstdFrame {
        start,
        len: (end - start) as usize,
        size: size as usize,
    }))
}

impl ZstdFrames {
    /// Gives the file back if it does not start with at least two short frames.
    fn open(path: &Path, mut file: File) -> io::Result<Result<Self, File>> {
        let several = match zstd_frame(&mut file, 0) {
            Ok(Some(first)) => zstd_frame(&mut file, first.len as u64)
                .ok()
                .flatten()
                .is_some(),
            _ => false,
        };
        if !several {
            file.rewind()?;
            return Ok(Err(file));
        }
        let path: Arc<PathBuf> = Arc::new(path.to_path_buf());
        let work = move || {
            let path = Arc::clone(&path);
            let mut file = None;
            let work = move |frame: ZstdFrame| {
                let file = match &mut file {
                    Some(file) => file,
                    none => none.insert(File::open(&*path)?),
                };
                file.seek(SeekFrom::Start(frame.start))?;
                let mut packed = vec![0; frame.len];
                file.read_exact(&mut packed)?;
                let mut data = Vec::with_capacity(frame.size);
                ZstdReader::new(&packed[..])
                    .take(frame.size as u64 + 1)
                    .read_to_end(&mut data)?;
                if data.len() != frame.size {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "a zstd frame does not have the size it announces",
                    ));
                }
                Ok(data)
            };
            Box::new(work) as Box<dyn FnMut(ZstdFrame) -> io::Result<Vec<u8>>>
        };
        Ok(Ok(Self {
            file,
            next: 0,
            pool: Pool::new(cpu_threads(), MEMORY / 4, work),
            chunk: Vec::new(),
            position: 0,
            rest: None,
        }))
    }

    fn submit(&mut self) -> io::Result<()> {
        while self.rest.is_none() && !self.pool.is_full() {
            // Damage is found again, and reported in its place, when the rest is read.
            match zstd_frame(&mut self.file, self.next).ok().flatten() {
                Some(frame) => {
                    self.next += frame.len as u64;
                    self.pool.submit((frame.len + frame.size) as u64, frame)?;
                }
                None => {
                    let mut file = self.file.try_clone()?;
                    file.seek(SeekFrom::Start(self.next))?;
                    self.rest = Some(ZstdReader::new(BufReader::with_capacity(BUFFER, file)));
                }
            }
        }
        Ok(())
    }
}

impl Read for ZstdFrames {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.position == self.chunk.len() {
            self.submit()?;
            match self.pool.wait(|| {}) {
                Some(chunk) => {
                    self.chunk = chunk??;
                    self.position = 0;
                }
                None => {
                    return match &mut self.rest {
                        Some(rest) => rest.read(buf),
                        None => Ok(0),
                    };
                }
            }
        }
        let n = (&self.chunk[self.position..]).read(buf)?;
        self.position += n;
        Ok(n)
    }
}

/// How many threads can decode a 7z file.
///
/// Its LZMA2 data can be split where the encoder started over. Each of those parts is held in
/// memory, and some encoders never start over.
pub(super) fn seven_z_threads(archive: &sevenz_rust2::Archive, mut file: &File) -> u32 {
    use sevenz_rust2::EncoderMethod;
    let encrypted = archive.blocks.iter().any(|block| {
        block
            .coders
            .iter()
            .any(|coder| coder.encoder_method_id() == EncoderMethod::ID_AES256_SHA256)
    });
    if encrypted {
        return 1;
    }
    let map = &archive.stream_map;
    let mut largest = 1;
    for (block, first) in archive
        .blocks
        .iter()
        .zip(map.block_first_pack_stream_index())
    {
        let lzma2 = block
            .coders
            .iter()
            .any(|coder| coder.encoder_method_id() == EncoderMethod::ID_LZMA2);
        if !lzma2 {
            continue;
        }
        let whole = block.get_unpack_size().saturating_mul(2);
        // Nothing to look for: even in one piece it is small.
        if threads_for(whole) as usize >= cpu_threads() {
            largest = largest.max(whole);
            continue;
        }
        let Some(offset) = map.pack_stream_offsets().get(*first) else {
            return 1;
        };
        let start = sevenz_rust2::SIGNATURE_HEADER_SIZE + archive.pack_pos() + offset;
        match largest_lzma2_part(&mut file, start) {
            Ok(Some(part)) => largest = largest.max(part),
            _ => return 1,
        }
    }
    threads_for(largest)
}

/// Memory for the largest part of an LZMA2 stream that can be decoded alone. `None` if it is
/// too much for two threads.
fn largest_lzma2_part(file: &mut &File, start: u64) -> io::Result<Option<u64>> {
    let (mut at, mut part, mut largest) = (start, 0u64, 0u64);
    loop {
        let mut header = [0u8; 5];
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut header[..1])?;
        let control = header[0];
        if control == 0 {
            return Ok(Some(largest));
        }
        file.read_exact(&mut header[1..])?;
        let number = |high: u8, low: u8| u64::from(u16::from_be_bytes([high, low])) + 1;
        let (packed, unpacked) = if control >= 0x80 {
            let properties = if control >= 0xC0 { 1 } else { 0 };
            let high = u64::from(control & 0x1F) << 16;
            (
                5 + properties + number(header[3], header[4]),
                high + number(header[1], header[2]),
            )
        } else {
            let size = number(header[1], header[2]);
            (3 + size, size)
        };
        if control >= 0xE0 || control == 1 {
            part = 0;
        }
        part += packed + unpacked;
        largest = largest.max(part);
        if threads_for(largest) < 2 {
            return Ok(None);
        }
        at += packed;
    }
}

/// A file with a position of its own, so that each thread can read a clone without
/// contending on a shared OS file-object lock.
pub(super) enum FileView {
    /// Memory-mapped read-only view (zero syscalls, completely lock-free across threads).
    Mapped {
        map: Arc<cajonera_mmap::FileMap>,
        position: u64,
    },
    /// Buffered positional reader fallback when mapping is unavailable.
    File {
        file: Arc<File>,
        len: u64,
        position: u64,
        buffer: Vec<u8>,
        buffer_start: u64,
    },
}

impl FileView {
    const BUFFER: usize = 32 * 1024;

    /// Open `path` as a memory-mapped view when possible (lock-free on Windows where
    /// `FileMap::open` denies concurrent writers), falling back to a positional `File`.
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        #[cfg(windows)]
        if let Ok(map) = cajonera_mmap::FileMap::open(path) {
            return Ok(Self::Mapped {
                map: Arc::new(map),
                position: 0,
            });
        }
        Self::new(File::open(path)?)
    }

    pub(super) fn mapped_arc(&self) -> Option<Arc<cajonera_mmap::FileMap>> {
        match self {
            Self::Mapped { map, .. } => Some(Arc::clone(map)),
            Self::File { .. } => None,
        }
    }

    pub(super) fn new(file: File) -> io::Result<Self> {
        let len = file.metadata()?.len();
        Ok(Self::File {
            file: Arc::new(file),
            len,
            position: 0,
            buffer: Vec::new(),
            buffer_start: 0,
        })
    }

    fn read_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
        #[cfg(windows)]
        return std::os::windows::fs::FileExt::seek_read(file, buf, at);
        #[cfg(unix)]
        return std::os::unix::fs::FileExt::read_at(file, buf, at);
    }
}

impl Clone for FileView {
    fn clone(&self) -> Self {
        match self {
            Self::Mapped { map, position } => Self::Mapped {
                map: Arc::clone(map),
                position: *position,
            },
            Self::File {
                file,
                len,
                position,
                ..
            } => Self::File {
                file: Arc::clone(file),
                len: *len,
                position: *position,
                buffer: Vec::new(),
                buffer_start: 0,
            },
        }
    }
}

impl Read for FileView {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Mapped { map, position } => {
                let bytes: &[u8] = map;
                let pos = (*position).min(bytes.len() as u64) as usize;
                let avail = &bytes[pos..];
                let n = avail.len().min(buf.len());
                buf[..n].copy_from_slice(&avail[..n]);
                *position += n as u64;
                Ok(n)
            }
            Self::File {
                file,
                position,
                buffer,
                buffer_start,
                ..
            } => {
                let buffered = position
                    .checked_sub(*buffer_start)
                    .and_then(|at| usize::try_from(at).ok())
                    .filter(|&at| at < buffer.len());
                let n = if let Some(at) = buffered {
                    (&buffer[at..]).read(buf)?
                } else if buf.len() >= Self::BUFFER {
                    Self::read_at(file, buf, *position)?
                } else {
                    let mut tmp = std::mem::take(buffer);
                    tmp.resize(Self::BUFFER, 0);
                    let n = Self::read_at(file, &mut tmp, *position)?;
                    tmp.truncate(n);
                    *buffer = tmp;
                    *buffer_start = *position;
                    (&buffer[..]).read(buf)?
                };
                *position += n as u64;
                Ok(n)
            }
        }
    }
}

impl Seek for FileView {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let (len, position) = match self {
            Self::Mapped { map, position } => (map.len() as u64, position),
            Self::File { len, position, .. } => (*len, position),
        };
        let next = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => len.checked_add_signed(by),
            SeekFrom::Current(by) => position.checked_add_signed(by),
        };
        *position = next.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(*position)
    }
}
