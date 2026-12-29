//! Bounded archive tree inspection for `.zip`, `.tar`, `.tar.gz`/`.tgz`,
//! `.tar.xz`/`.txz`, `.tar.zst`/`.tzst`, and `.7z`.
//!
//! Every format is read in Rust, without extracting payloads and without a helper program,
//! so names keep their Unicode text whatever the system locale. ZIP and 7z only need their
//! index; a compressed TAR has to be decoded to reach each header, so that scan stops at a
//! deadline and returns the entries found until then.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::time::{Duration, Instant};

use flate2::read::MultiGzDecoder;
use lzma_rust2::XzReader;
use ruzstd::decoding::{FrameDecoder, StreamingDecoder};
use zip::ZipArchive;

use crate::ids::CancelToken;

use super::PreviewError;

/// Maximum number of tree rows returned for a single archive preview.
pub const MAX_ARCHIVE_ENTRIES: usize = 5_000;
/// Maximum raw entries scanned before stopping (so huge archives stay fast).
const MAX_SCAN_ENTRIES: usize = 20_000;
/// Longest time spent decoding a compressed TAR before showing what was found.
const SCAN_BUDGET: Duration = Duration::from_secs(8);
/// Largest dictionary an XZ or 7z decoder may allocate, in KiB (`xz -9` needs 64 MiB).
const MAX_DECODER_KIB: u32 = 128 * 1024;
/// Deepest folder level kept in the tree. Bounds the recursion over untrusted paths.
const MAX_DEPTH: usize = 64;

/// One flattened row of an archive's directory tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveTreeRow {
    /// Display name of this file or directory segment.
    pub name: String,
    /// Zero-based nesting depth in the archive tree.
    pub depth: u16,
    /// True if this row is a directory.
    pub is_dir: bool,
    /// Uncompressed size in bytes (0 for directories).
    pub size: u64,
}

/// Summary and flattened tree of a compressed archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveListing {
    /// Short format label (`"ZIP"`, `"TAR"`, `"TAR.GZ"`, `"TAR.XZ"`, `"TAR.ZST"`, `"7Z"`).
    pub format: &'static str,
    /// Total number of file entries discovered.
    pub file_count: u64,
    /// Total number of directory entries in the tree.
    pub dir_count: u64,
    /// Sum of uncompressed sizes of discovered files in bytes.
    pub total_uncompressed_bytes: u64,
    /// True when the listing is partial: over [`MAX_ARCHIVE_ENTRIES`], out of time, nested
    /// too deep, or cut short by damaged data.
    pub truncated: bool,
    /// Pre-sorted flattened tree rows ready for virtualized rendering.
    pub rows: Vec<ArchiveTreeRow>,
}

#[derive(Clone, Debug)]
struct RawEntry {
    path: String,
    is_dir: bool,
    size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArchiveFormat {
    Zip,
    Tar,
    TarGz,
    TarXz,
    TarZst,
    SevenZ,
}

impl ArchiveFormat {
    fn from_path(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?.to_ascii_lowercase();
        if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
            return Some(Self::TarGz);
        }
        if name.ends_with(".tar.xz") || name.ends_with(".txz") {
            return Some(Self::TarXz);
        }
        if name.ends_with(".tar.zst") || name.ends_with(".tzst") {
            return Some(Self::TarZst);
        }
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "zip" => Some(Self::Zip),
            "tar" => Some(Self::Tar),
            "7z" => Some(Self::SevenZ),
            _ => None,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Zip => "ZIP",
            Self::Tar => "TAR",
            Self::TarGz => "TAR.GZ",
            Self::TarXz => "TAR.XZ",
            Self::TarZst => "TAR.ZST",
            Self::SevenZ => "7Z",
        }
    }
}

/// Inspects `path` and returns a structured tree listing and summary.
pub fn inspect_archive(path: &Path, cancel: &CancelToken) -> Result<ArchiveListing, PreviewError> {
    if cancel.is_cancelled() {
        return Err(PreviewError::Cancelled);
    }
    let format = ArchiveFormat::from_path(path).ok_or(PreviewError::Unavailable)?;
    let (entries, scan_truncated) = match format {
        ArchiveFormat::Zip => read_zip_entries(path, cancel)?,
        ArchiveFormat::Tar => read_tar_stream(&mut open(path)?, &Scan::new(cancel))?,
        ArchiveFormat::TarGz => read_tar_stream(
            &mut Decoded(MultiGzDecoder::new(open(path)?)),
            &Scan::new(cancel),
        )?,
        ArchiveFormat::TarXz => read_tar_stream(
            &mut Decoded(XzReader::new_mem_limit(open(path)?, true, MAX_DECODER_KIB)),
            &Scan::new(cancel),
        )?,
        ArchiveFormat::TarZst => read_tar_stream(
            &mut Decoded(ZstdFrames::new(open(path)?)),
            &Scan::new(cancel),
        )?,
        ArchiveFormat::SevenZ => read_7z_entries(path)?,
    };
    if cancel.is_cancelled() {
        return Err(PreviewError::Cancelled);
    }
    Ok(build_archive_listing(
        format.label(),
        &entries,
        scan_truncated,
    ))
}

fn open(path: &Path) -> Result<BufReader<File>, PreviewError> {
    File::open(path)
        .map(BufReader::new)
        .map_err(|e| PreviewError::Failed(e.to_string()))
}

fn read_zip_entries(
    path: &Path,
    cancel: &CancelToken,
) -> Result<(Vec<RawEntry>, bool), PreviewError> {
    let mut archive =
        ZipArchive::new(open(path)?).map_err(|e| PreviewError::Failed(e.to_string()))?;
    let total = archive.len();
    let cap = total.min(MAX_SCAN_ENTRIES);
    let mut entries = Vec::with_capacity(cap.min(MAX_ARCHIVE_ENTRIES));
    for i in 0..cap {
        if i % 256 == 0 && cancel.is_cancelled() {
            return Err(PreviewError::Cancelled);
        }
        let Ok(entry) = archive.by_index_raw(i) else {
            continue;
        };
        let Ok(name) = entry.name() else {
            continue;
        };
        let name = name.into_owned();
        let is_dir = entry.is_dir() || name.ends_with('/');
        entries.push(RawEntry {
            path: name,
            is_dir,
            size: if is_dir { 0 } else { entry.size() },
        });
    }
    Ok((entries, total > MAX_SCAN_ENTRIES))
}

fn read_7z_entries(path: &Path) -> Result<(Vec<RawEntry>, bool), PreviewError> {
    let archive = sevenz_rust2::Archive::read_with_memory_limit(
        &mut open(path)?,
        &sevenz_rust2::Password::empty(),
        MAX_DECODER_KIB as usize,
    )
    .map_err(|e| match e {
        sevenz_rust2::Error::Io(e, _) => PreviewError::Failed(e.to_string()),
        // Damaged, or with its names encrypted.
        _ => PreviewError::Unavailable,
    })?;
    let entries = archive
        .files
        .iter()
        .take(MAX_SCAN_ENTRIES)
        .map(|entry| RawEntry {
            path: entry.name().to_owned(),
            is_dir: entry.is_directory(),
            size: if entry.is_directory() {
                0
            } else {
                entry.size()
            },
        })
        .collect();
    Ok((entries, archive.files.len() > MAX_SCAN_ENTRIES))
}

// --- TAR, plain or compressed --------------------------------------------------------

/// What can end a TAR scan early.
struct Scan<'a> {
    cancel: &'a CancelToken,
    deadline: Instant,
}

impl<'a> Scan<'a> {
    fn new(cancel: &'a CancelToken) -> Self {
        Self {
            cancel,
            deadline: Instant::now() + SCAN_BUDGET,
        }
    }

    /// Whether there is time left, or the error of a superseded request.
    fn goes_on(&self) -> Result<bool, PreviewError> {
        if self.cancel.is_cancelled() {
            return Err(PreviewError::Cancelled);
        }
        Ok(Instant::now() < self.deadline)
    }
}

trait TarReader: Read {
    /// Skips `count` bytes. False when the scan has to stop there.
    fn skip_bytes(&mut self, count: u64, scan: &Scan<'_>) -> Result<bool, PreviewError>;
}

impl TarReader for BufReader<File> {
    fn skip_bytes(&mut self, count: u64, _scan: &Scan<'_>) -> Result<bool, PreviewError> {
        Ok(i64::try_from(count).is_ok_and(|count| self.seek_relative(count).is_ok()))
    }
}

/// A decompressed stream, which can only move forward by decoding.
struct Decoded<R>(R);

impl<R: Read> Read for Decoded<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl<R: Read> TarReader for Decoded<R> {
    fn skip_bytes(&mut self, count: u64, scan: &Scan<'_>) -> Result<bool, PreviewError> {
        let mut buf = [0u8; 16 * 1024];
        let mut remaining = count;
        while remaining > 0 {
            if !scan.goes_on()? {
                return Ok(false);
            }
            let step = remaining.min(buf.len() as u64) as usize;
            match self.0.read(&mut buf[..step]) {
                Ok(0) | Err(_) => return Ok(false),
                Ok(n) => remaining -= n as u64,
            }
        }
        Ok(true)
    }
}

/// Zstandard frames read as one stream. Parallel compressors write several, with skippable
/// ones between them, and the decoder stops after each.
struct ZstdFrames<R: BufRead> {
    source: Option<R>,
    frame: Option<StreamingDecoder<R, FrameDecoder>>,
}

impl<R: BufRead> ZstdFrames<R> {
    fn new(source: R) -> Self {
        Self {
            source: Some(source),
            frame: None,
        }
    }
}

impl<R: BufRead> Read for ZstdFrames<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if let Some(frame) = &mut self.frame {
                let n = frame.read(buf)?;
                if n > 0 || buf.is_empty() {
                    return Ok(n);
                }
                self.source = self.frame.take().map(StreamingDecoder::into_inner);
            }
            let Some(mut source) = self.source.take() else {
                return Ok(0);
            };
            let head = source.fill_buf()?;
            if head.is_empty() {
                return Ok(0);
            }
            if let [0x50..=0x5F, 0x2A, 0x4D, 0x18, a, b, c, d, ..] = *head {
                source.consume(8);
                let length = u64::from(u32::from_le_bytes([a, b, c, d]));
                io::copy(&mut source.by_ref().take(length), &mut io::sink())?;
                self.source = Some(source);
                continue;
            }
            self.frame = Some(StreamingDecoder::new(source).map_err(io::Error::other)?);
        }
    }
}

fn read_tar_stream<R: TarReader>(
    reader: &mut R,
    scan: &Scan<'_>,
) -> Result<(Vec<RawEntry>, bool), PreviewError> {
    /// Largest extended header read into memory.
    const MAX_EXTENDED: u64 = 64 * 1024;

    let mut entries = Vec::new();
    let mut header = [0u8; 512];
    let mut gnu_long_name: Option<String> = None;
    let mut pax_path: Option<String> = None;
    let mut pax_size: Option<u64> = None;

    loop {
        if !scan.goes_on()? {
            return Ok((entries, true));
        }
        match read_exact_or_eof(reader, &mut header) {
            Ok(false) => break,
            Ok(true) => {}
            // Damaged or half-downloaded: what was read is still worth showing.
            Err(_) if !entries.is_empty() => return Ok((entries, true)),
            Err(e) => return Err(PreviewError::Failed(e.to_string())),
        }
        // Zero blocks mark the end of the archive.
        if header.iter().all(|&b| b == 0) {
            break;
        }
        if !tar_checksum_matches(&header) {
            if entries.is_empty() {
                return Err(PreviewError::Unavailable);
            }
            return Ok((entries, true));
        }
        let header_size = parse_tar_size(&header[124..136]).unwrap_or(0);
        let typeflag = header[156];

        // GNU long name ('L') and PAX records ('x') describe the entry that follows.
        if matches!(typeflag, b'L' | b'x') && header_size <= MAX_EXTENDED {
            let mut data = vec![0u8; header_size as usize];
            if reader.read_exact(&mut data).is_err()
                || !reader.skip_bytes(tar_padding(header_size), scan)?
            {
                return Ok((entries, true));
            }
            if typeflag == b'L' {
                gnu_long_name = Some(
                    String::from_utf8_lossy(&data)
                        .trim_end_matches('\0')
                        .to_owned(),
                );
            } else {
                parse_pax_records(&data, &mut pax_path, &mut pax_size);
            }
            continue;
        }

        // Oversized headers, global PAX ('g') and GNU long link targets ('K') are skipped.
        if !matches!(typeflag, b'g' | b'K' | b'L' | b'x') {
            // Over 8 GiB the real size, which is also how far the payload goes, is the PAX one.
            let size = pax_size.take().unwrap_or(header_size);
            let path = pax_path
                .take()
                .or_else(|| gnu_long_name.take())
                .unwrap_or_else(|| tar_header_path(&header));
            gnu_long_name = None;
            let is_dir = typeflag == b'5' || path.ends_with('/');
            if entries.len() >= MAX_SCAN_ENTRIES {
                return Ok((entries, true));
            }
            if !path.is_empty() {
                entries.push(RawEntry {
                    path,
                    is_dir,
                    size: if is_dir { 0 } else { size },
                });
            }
            if !reader.skip_bytes(size.saturating_add(tar_padding(size)), scan)? {
                return Ok((entries, true));
            }
        } else if !reader.skip_bytes(header_size.saturating_add(tar_padding(header_size)), scan)? {
            return Ok((entries, true));
        }
    }

    Ok((entries, false))
}

/// Bytes that fill the last 512-byte block of a payload.
const fn tar_padding(size: u64) -> u64 {
    (512 - size % 512) % 512
}

/// The header's own checksum, which tells a TAR from a renamed file.
fn tar_checksum_matches(header: &[u8; 512]) -> bool {
    let sum: u64 = header
        .iter()
        .enumerate()
        .map(|(i, &b)| u64::from(if (148..156).contains(&i) { b' ' } else { b }))
        .sum();
    parse_tar_size(&header[148..156]) == Some(sum)
}

fn read_exact_or_eof(reader: &mut impl Read, buf: &mut [u8]) -> io::Result<bool> {
    let mut read_total = 0;
    while read_total < buf.len() {
        let n = reader.read(&mut buf[read_total..])?;
        if n == 0 {
            return Ok(false);
        }
        read_total += n;
    }
    Ok(true)
}

fn parse_tar_size(field: &[u8]) -> Option<u64> {
    // GNU/PAX base-256 binary encoding when high bit is set.
    if field.first().is_some_and(|&b| b & 0x80 != 0) {
        let mut val = u64::from(field[0] & 0x7F);
        for &b in &field[1..] {
            val = val.checked_shl(8)?.checked_add(u64::from(b))?;
        }
        return Some(val);
    }
    let s = std::str::from_utf8(field)
        .ok()?
        .trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
    if s.is_empty() {
        return Some(0);
    }
    u64::from_str_radix(s, 8).ok()
}

fn tar_header_path(header: &[u8; 512]) -> String {
    let cstr = |slice: &[u8]| -> String {
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        String::from_utf8_lossy(&slice[..end]).into_owned()
    };
    let name = cstr(&header[0..100]);
    let prefix = if &header[257..263] == b"ustar\0" || &header[257..263] == b"ustar " {
        cstr(&header[345..500])
    } else {
        String::new()
    };
    if prefix.is_empty() {
        name
    } else {
        format!("{prefix}/{name}")
    }
}

fn parse_pax_records(data: &[u8], out_path: &mut Option<String>, out_size: &mut Option<u64>) {
    let text = String::from_utf8_lossy(data);
    for line in text.lines() {
        let Some((_, kv)) = line.split_once(' ') else {
            continue;
        };
        if let Some(val) = kv.strip_prefix("path=") {
            *out_path = Some(val.to_owned());
        } else if let Some(val) = kv.strip_prefix("size=")
            && let Ok(parsed) = val.parse::<u64>()
        {
            *out_size = Some(parsed);
        }
    }
}

// --- Tree construction & flattening --------------------------------------------------

#[derive(Default)]
struct TreeNode {
    is_dir: bool,
    size: u64,
    children: BTreeMap<(bool, String, String), TreeNode>,
}

fn build_archive_listing(
    format: &'static str,
    entries: &[RawEntry],
    scan_truncated: bool,
) -> ArchiveListing {
    let mut root = TreeNode {
        is_dir: true,
        size: 0,
        children: BTreeMap::new(),
    };
    let mut truncated = scan_truncated;
    let mut file_count = 0u64;
    let mut total_uncompressed_bytes = 0u64;

    for entry in entries {
        let normalized = entry.path.replace('\\', "/");
        let mut components: Vec<&str> = normalized
            .split('/')
            .filter(|part| !part.is_empty() && *part != "." && *part != "..")
            .collect();
        if components.is_empty() {
            continue;
        }
        let too_deep = components.len() > MAX_DEPTH;
        truncated |= too_deep;
        components.truncate(MAX_DEPTH);
        if !entry.is_dir {
            file_count += 1;
            total_uncompressed_bytes = total_uncompressed_bytes.saturating_add(entry.size);
        }
        let mut cursor = &mut root;
        for (idx, part) in components.iter().enumerate() {
            let is_last = idx + 1 == components.len();
            let node_is_dir = !is_last || entry.is_dir || too_deep;
            let key = (!node_is_dir, part.to_ascii_lowercase(), (*part).to_owned());
            cursor = cursor.children.entry(key).or_insert_with(|| TreeNode {
                is_dir: node_is_dir,
                size: 0,
                children: BTreeMap::new(),
            });
            if node_is_dir {
                cursor.is_dir = true;
            } else {
                cursor.size = entry.size;
            }
        }
    }

    let mut rows = Vec::new();
    let mut dir_count = 0u64;
    flatten_tree(&root, 0, &mut rows, &mut dir_count, &mut truncated);

    ArchiveListing {
        format,
        file_count,
        dir_count,
        total_uncompressed_bytes,
        truncated,
        rows,
    }
}

fn flatten_tree(
    node: &TreeNode,
    depth: u16,
    out: &mut Vec<ArchiveTreeRow>,
    dir_count: &mut u64,
    truncated: &mut bool,
) {
    for ((_, _, name), child) in &node.children {
        if child.is_dir {
            *dir_count += 1;
        }
        if out.len() < MAX_ARCHIVE_ENTRIES {
            out.push(ArchiveTreeRow {
                name: name.clone(),
                depth,
                is_dir: child.is_dir,
                size: if child.is_dir { 0 } else { child.size },
            });
        } else {
            *truncated = true;
        }
        flatten_tree(child, depth + 1, out, dir_count, truncated);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::io::Write;

    fn write_zip(path: &Path, files: &[(&str, &[u8])]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, bytes) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    fn fix_checksum(header: &mut [u8]) {
        header[148..156].copy_from_slice(b"        ");
        let sum: u32 = header.iter().map(|&b| u32::from(b)).sum();
        header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    }

    fn make_tar_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, data) in files {
            let mut header = [0u8; 512];
            let name_bytes = name.as_bytes();
            header[..name_bytes.len()].copy_from_slice(name_bytes);
            header[100..107].copy_from_slice(b"0000644");
            let size_octal = format!("{:011o}", data.len());
            header[124..135].copy_from_slice(size_octal.as_bytes());
            header[156] = if name.ends_with('/') { b'5' } else { b'0' };
            header[257..263].copy_from_slice(b"ustar\0");
            fix_checksum(&mut header);
            out.extend_from_slice(&header);
            out.extend_from_slice(data);
            let rem = data.len() % 512;
            if rem != 0 {
                out.resize(out.len() + (512 - rem), 0);
            }
        }
        out.resize(out.len() + 1024, 0);
        out
    }

    #[test]
    fn inspects_zip_into_sorted_tree_with_synthesized_folders() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.zip");
        write_zip(
            &path,
            &[
                ("README.md", b"hello"),
                ("src/main.rs", b"fn main() {}"),
                ("src/lib.rs", b"pub fn x() {}"),
                ("assets/logo.png", &[1, 2, 3, 4]),
            ],
        );
        let listing = inspect_archive(&path, &CancelToken::default()).unwrap();
        assert_eq!(listing.format, "ZIP");
        assert_eq!(listing.file_count, 4);
        assert_eq!(listing.dir_count, 2);
        assert_eq!(listing.total_uncompressed_bytes, 5 + 12 + 13 + 4);
        assert!(!listing.truncated);
        // Directories first, sorted alphabetically.
        let names: Vec<(&str, u16, bool)> = listing
            .rows
            .iter()
            .map(|r| (r.name.as_str(), r.depth, r.is_dir))
            .collect();
        assert_eq!(
            names,
            vec![
                ("assets", 0, true),
                ("logo.png", 1, false),
                ("src", 0, true),
                ("lib.rs", 1, false),
                ("main.rs", 1, false),
                ("README.md", 0, false),
            ]
        );
    }

    #[test]
    fn inspects_tar_and_tar_gz_archives() {
        let dir = tempfile::tempdir().unwrap();
        let tar_bytes = make_tar_bytes(&[("docs/", b""), ("docs/guide.md", b"# Guide\n")]);

        let tar_path = dir.path().join("bundle.tar");
        std::fs::write(&tar_path, &tar_bytes).unwrap();
        let tar_listing = inspect_archive(&tar_path, &CancelToken::default()).unwrap();
        assert_eq!(tar_listing.format, "TAR");
        assert_eq!(tar_listing.file_count, 1);
        assert_eq!(tar_listing.dir_count, 1);
        assert_eq!(tar_listing.total_uncompressed_bytes, 8);

        let gz_path = dir.path().join("bundle.tar.gz");
        let mut encoder = GzEncoder::new(File::create(&gz_path).unwrap(), Compression::fast());
        encoder.write_all(&tar_bytes).unwrap();
        encoder.finish().unwrap();
        let gz_listing = inspect_archive(&gz_path, &CancelToken::default()).unwrap();
        assert_eq!(gz_listing.format, "TAR.GZ");
        assert_eq!(gz_listing.file_count, 1);
        assert_eq!(gz_listing.dir_count, 1);
        assert_eq!(gz_listing.total_uncompressed_bytes, 8);
    }

    fn xz(data: &[u8]) -> Vec<u8> {
        let mut writer =
            lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
        writer.write_all(data).unwrap();
        writer.finish().unwrap()
    }

    /// Two frames with a skippable one between them, as parallel compressors write.
    fn zst(data: &[u8]) -> Vec<u8> {
        use ruzstd::encoding::{CompressionLevel, compress_to_vec};
        let (first, second) = data.split_at(700);
        let mut out = compress_to_vec(first, CompressionLevel::Fastest);
        out.extend([0x50, 0x2A, 0x4D, 0x18, 3, 0, 0, 0, 9, 9, 9]);
        out.extend(compress_to_vec(second, CompressionLevel::Fastest));
        out
    }

    fn seven_z(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = sevenz_rust2::ArchiveWriter::new(io::Cursor::new(Vec::new())).unwrap();
        for (name, data) in files {
            writer
                .push_archive_entry(sevenz_rust2::ArchiveEntry::new_file(name), Some(*data))
                .unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn reads_xz_zst_and_7z_with_unicode_names() {
        let files: [(&str, &[u8]); 2] = [("a b.txt", b"hola"), ("año/niño 日本.txt", b"hola")];
        let tar = make_tar_bytes(&files);
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes, format) in [
            ("names.tar.xz", xz(&tar), "TAR.XZ"),
            ("names.tar.zst", zst(&tar), "TAR.ZST"),
            ("names.7z", seven_z(&files), "7Z"),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            let listing = inspect_archive(&path, &CancelToken::default()).unwrap();
            assert_eq!(listing.format, format);
            let names: Vec<_> = listing.rows.iter().map(|row| row.name.as_str()).collect();
            assert_eq!(names, ["año", "niño 日本.txt", "a b.txt"], "{name}");
            assert_eq!(listing.total_uncompressed_bytes, 8, "{name}");
            assert!(!listing.truncated, "{name}");
        }
    }

    #[test]
    fn a_cut_off_archive_shows_what_it_has_and_junk_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let tar = make_tar_bytes(&[("one.txt", b"1"), ("two.txt", b"2")]);
        let path = dir.path().join("cut.tar");
        std::fs::write(&path, [&tar[..1024], &[7; 512][..]].concat()).unwrap();
        let listing = inspect_archive(&path, &CancelToken::default()).unwrap();
        assert_eq!((listing.file_count, listing.truncated), (1, true));

        for name in [
            "a.zip",
            "a.tar",
            "a.tar.gz",
            "a.tar.xz",
            "a.tar.zst",
            "a.7z",
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, [b'x'; 2048]).unwrap();
            assert!(
                inspect_archive(&path, &CancelToken::default()).is_err(),
                "{name}"
            );
        }
    }

    #[test]
    fn a_very_deep_path_is_cut_instead_of_overflowing_the_stack() {
        let deep = RawEntry {
            path: "a/".repeat(100_000) + "end.txt",
            is_dir: false,
            size: 1,
        };
        let listing = build_archive_listing("TAR", &[deep], false);
        assert_eq!(listing.rows.len(), MAX_DEPTH);
        assert!(listing.truncated);
    }

    #[test]
    fn a_pax_size_moves_the_scan_past_the_whole_payload() {
        let mut tar = make_tar_bytes(&[("pax", b"12 size=600\n"), ("big.bin", &[1; 600])]);
        tar.truncate(tar.len() - 1024);
        tar[156] = b'x';
        // The entry's own size field is too small for the real one.
        let entry = &mut tar[1024..1536];
        entry[124..135].copy_from_slice(b"00000000000");
        fix_checksum(&mut tar[..512]);
        fix_checksum(&mut tar[1024..1536]);
        tar.extend(make_tar_bytes(&[("after.txt", b"ok")]));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pax.tar");
        std::fs::write(&path, tar).unwrap();
        let listing = inspect_archive(&path, &CancelToken::default()).unwrap();
        assert_eq!(listing.file_count, 2);
        assert_eq!(listing.total_uncompressed_bytes, 602);
        assert!(!listing.truncated);
    }
}
