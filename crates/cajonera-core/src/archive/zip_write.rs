//! ZIP files written from entries compressed elsewhere.
//!
//! The `zip` crate compresses each entry in a single thread, however large it is. This writes
//! the same format around deflate chunks made by [`super::chunks`].

use std::collections::HashSet;
use std::io::{self, Seek, SeekFrom, Write};

use crc32fast::Hasher;

const STORED: u16 = 0;
const DEFLATED: u16 = 8;
/// Names are UTF-8.
const FLAGS: u16 = 1 << 11;
const LOCAL_HEADER: u32 = 0x0403_4B50;
const CENTRAL_HEADER: u32 = 0x0201_4B50;
const ZIP64_END: u32 = 0x0606_4B50;
const ZIP64_LOCATOR: u32 = 0x0706_4B50;
const END: u32 = 0x0605_4B50;
const ZIP64_FIELD: u16 = 1;
/// Entries from this size on are written as ZIP64; a bit below 4 GiB, because data that does
/// not compress grows slightly.
const LARGE: u64 = 0xF000_0000;

/// What is known about an entry before its contents.
#[derive(Clone, Debug, Default)]
pub(super) struct ZipEntry {
    /// With `/` between folders, and at the end of a folder's own name.
    pub name: String,
    /// DOS date and time.
    pub modified: (u16, u16),
    /// Unix type and permissions, where there are any.
    pub mode: Option<u32>,
    /// Size of the contents, which must be the one written in the end.
    pub size: u64,
}

struct Written {
    entry: ZipEntry,
    method: u16,
    crc: u32,
    packed: u64,
    offset: u64,
}

pub(super) struct ZipFile<W> {
    out: W,
    position: u64,
    entries: Vec<Written>,
    names: HashSet<String>,
    /// Sum and compressed length of the entry being written.
    open: Option<(Hasher, u64)>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_owned())
}

/// Little-endian fields one after another.
#[derive(Default)]
struct Fields(Vec<u8>);

impl Fields {
    fn u16(&mut self, value: u16) -> &mut Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    fn u32(&mut self, value: u32) -> &mut Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    fn u64(&mut self, value: u64) -> &mut Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    /// `value`, or the mark that says it is in the ZIP64 fields.
    fn short(&mut self, value: u64) -> &mut Self {
        self.u32(u32::try_from(value).unwrap_or(u32::MAX))
    }
}

impl Written {
    fn is_large(&self) -> bool {
        self.entry.size >= LARGE || self.packed >= LARGE
    }

    /// Version needed to read it: folders and deflate need 2.0, ZIP64 needs 4.5.
    fn version(&self, zip64: bool) -> u16 {
        if zip64 { 45 } else { 20 }
    }

    fn local_header(&self, large: bool) -> Vec<u8> {
        let mut fields = Fields::default();
        let (size, packed) = if large {
            (u64::MAX, u64::MAX)
        } else {
            (self.entry.size, self.packed)
        };
        fields
            .u32(LOCAL_HEADER)
            .u16(self.version(large))
            .u16(FLAGS)
            .u16(self.method)
            .u16(self.entry.modified.1)
            .u16(self.entry.modified.0)
            .u32(self.crc)
            .short(packed)
            .short(size)
            .u16(self.entry.name.len() as u16)
            .u16(if large { 20 } else { 0 });
        fields.0.extend_from_slice(self.entry.name.as_bytes());
        if large {
            fields
                .u16(ZIP64_FIELD)
                .u16(16)
                .u64(self.entry.size)
                .u64(self.packed);
        }
        fields.0
    }

    fn central_header(&self) -> Vec<u8> {
        let mut zip64 = Fields::default();
        for value in [self.entry.size, self.packed, self.offset] {
            if value >= u64::from(u32::MAX) {
                zip64.u64(value);
            }
        }
        let extra = zip64.0;
        let is_dir = self.entry.name.ends_with('/');
        let dos = if is_dir { 0x10 } else { 0x20 };
        // Unix, or else DOS: says how to read the attributes.
        let system = if self.entry.mode.is_some() { 3 } else { 0 };
        let mut fields = Fields::default();
        fields
            .u32(CENTRAL_HEADER)
            .u16(system << 8 | 45)
            .u16(self.version(!extra.is_empty() || self.is_large()))
            .u16(FLAGS)
            .u16(self.method)
            .u16(self.entry.modified.1)
            .u16(self.entry.modified.0)
            .u32(self.crc)
            .short(self.packed)
            .short(self.entry.size)
            .u16(self.entry.name.len() as u16)
            .u16(if extra.is_empty() {
                0
            } else {
                extra.len() as u16 + 4
            })
            .u16(0) // comment
            .u16(0) // disk
            .u16(0) // internal attributes
            .u32(self.entry.mode.unwrap_or(0) << 16 | dos)
            .short(self.offset);
        fields.0.extend_from_slice(self.entry.name.as_bytes());
        if !extra.is_empty() {
            fields.u16(ZIP64_FIELD).u16(extra.len() as u16);
            fields.0.extend_from_slice(&extra);
        }
        fields.0
    }
}

impl<W: Write + Seek> ZipFile<W> {
    pub(super) fn new(out: W) -> Self {
        Self {
            out,
            position: 0,
            entries: Vec::new(),
            names: HashSet::new(),
            open: None,
        }
    }

    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.out.write_all(bytes)?;
        self.position += bytes.len() as u64;
        Ok(())
    }

    fn begin(&mut self, entry: ZipEntry, method: u16) -> io::Result<()> {
        if entry.name.len() > usize::from(u16::MAX) {
            return Err(invalid("the name is too long for a ZIP file"));
        }
        if !self.names.insert(entry.name.clone()) {
            return Err(invalid("two of the files have the same name"));
        }
        self.entries.push(Written {
            entry,
            method,
            crc: 0,
            packed: 0,
            offset: self.position,
        });
        Ok(())
    }

    /// Add an entry whose contents are all there.
    pub(super) fn add(
        &mut self,
        entry: ZipEntry,
        deflated: bool,
        crc: &Hasher,
        bytes: &[u8],
    ) -> io::Result<()> {
        self.begin(entry, if deflated { DEFLATED } else { STORED })?;
        if let Some(written) = self.entries.last_mut() {
            written.crc = crc.clone().finalize();
            written.packed = bytes.len() as u64;
            let header = written.local_header(written.is_large());
            self.put(&header)?;
        }
        self.put(bytes)
    }

    /// Start an entry that comes in several deflate chunks.
    pub(super) fn start(&mut self, entry: ZipEntry) -> io::Result<()> {
        self.begin(entry, DEFLATED)?;
        self.open = Some((Hasher::new(), 0));
        let header = self
            .entries
            .last()
            .map(|written| written.local_header(written.is_large()))
            .unwrap_or_default();
        self.put(&header)
    }

    pub(super) fn chunk(&mut self, crc: &Hasher, bytes: &[u8]) -> io::Result<()> {
        if let Some((sum, packed)) = &mut self.open {
            sum.combine(crc);
            *packed += bytes.len() as u64;
        }
        self.put(bytes)
    }

    /// Finish the entry begun with [`Self::start`]: its header is only complete now.
    pub(super) fn end(&mut self) -> io::Result<()> {
        if let Some((sum, packed)) = self.open.take()
            && let Some(written) = self.entries.last_mut()
        {
            let large = written.is_large();
            written.crc = sum.finalize();
            written.packed = packed;
            if written.is_large() != large {
                return Err(invalid("the compressed data is too large"));
            }
            let header = written.local_header(large);
            self.out.seek(SeekFrom::Start(written.offset))?;
            self.out.write_all(&header)?;
            self.out.seek(SeekFrom::Start(self.position))?;
        }
        Ok(())
    }

    pub(super) fn finish(mut self) -> io::Result<W> {
        let start = self.position;
        for written in std::mem::take(&mut self.entries) {
            self.names.remove(&written.entry.name);
            let header = written.central_header();
            self.put(&header)?;
            self.entries.push(written);
        }
        let size = self.position - start;
        let count = self.entries.len() as u64;
        let mut fields = Fields::default();
        if count >= u64::from(u16::MAX) || self.position >= u64::from(u32::MAX) {
            fields
                .u32(ZIP64_END)
                .u64(44)
                .u16(45)
                .u16(45)
                .u32(0)
                .u32(0)
                .u64(count)
                .u64(count)
                .u64(size)
                .u64(start)
                .u32(ZIP64_LOCATOR)
                .u32(0)
                .u64(self.position)
                .u32(1);
        }
        let short_count = u16::try_from(count).unwrap_or(u16::MAX);
        fields
            .u32(END)
            .u16(0)
            .u16(0)
            .u16(short_count)
            .u16(short_count)
            .short(size)
            .short(start)
            .u16(0);
        self.put(&fields.0)?;
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use zip::ZipArchive;

    use super::*;

    fn entry(name: &str, size: u64) -> ZipEntry {
        ZipEntry {
            name: name.to_owned(),
            size,
            ..ZipEntry::default()
        }
    }

    #[test]
    fn more_entries_than_a_plain_zip_can_count() {
        let mut zip = ZipFile::new(Cursor::new(Vec::new()));
        for index in 0..70_000 {
            zip.add(entry(&format!("{index}"), 0), false, &Hasher::new(), &[])
                .unwrap();
        }
        let bytes = zip.finish().unwrap();
        assert_eq!(ZipArchive::new(bytes).unwrap().len(), 70_000);
    }

    /// Only stores where the last write ended and the bytes that are not zeros.
    #[derive(Default)]
    struct Sparse {
        blocks: std::collections::BTreeMap<u64, u8>,
        position: u64,
        length: u64,
    }

    impl Write for Sparse {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            for &byte in buf {
                if byte != 0 {
                    self.blocks.insert(self.position, byte);
                } else if !self.blocks.is_empty() {
                    self.blocks.remove(&self.position);
                }
                self.position += 1;
            }
            self.length = self.length.max(self.position);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Seek for Sparse {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.position = match to {
                SeekFrom::Start(at) => at,
                SeekFrom::End(by) => self.length.saturating_add_signed(by),
                SeekFrom::Current(by) => self.position.saturating_add_signed(by),
            };
            Ok(self.position)
        }
    }

    impl Read for Sparse {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let left = self.length.saturating_sub(self.position);
            let len = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            buf[..len].fill(0);
            for (&at, &byte) in self.blocks.range(self.position..self.position + len as u64) {
                buf[(at - self.position) as usize] = byte;
            }
            self.position += len as u64;
            Ok(len)
        }
    }

    #[test]
    fn sizes_and_offsets_beyond_four_gigabytes() {
        const FIVE_GB: u64 = 5 << 30;
        let mut zip = ZipFile::new(Sparse::default());
        zip.start(entry("large.bin", FIVE_GB)).unwrap();
        zip.chunk(&Hasher::new(), b"start").unwrap();
        // Pretend the chunks add up to more than fits in 32 bits.
        zip.position += FIVE_GB;
        zip.out.position += FIVE_GB;
        if let Some((_, packed)) = &mut zip.open {
            *packed += FIVE_GB;
        }
        zip.end().unwrap();
        let mut crc = Hasher::new();
        crc.update(b"small");
        zip.add(entry("small.txt", 5), false, &crc, b"small")
            .unwrap();
        let mut archive = ZipArchive::new(zip.finish().unwrap()).unwrap();
        let large = archive.by_index_raw(0).unwrap();
        assert_eq!(
            (large.size(), large.compressed_size()),
            (FIVE_GB, FIVE_GB + 5)
        );
        drop(large);
        let mut text = String::new();
        archive
            .by_index(1)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "small");
    }

    #[test]
    fn repeated_names_are_refused() {
        let mut zip = ZipFile::new(Cursor::new(Vec::new()));
        zip.add(entry("a", 0), false, &Hasher::new(), &[]).unwrap();
        assert!(zip.add(entry("a", 0), false, &Hasher::new(), &[]).is_err());
    }
}
