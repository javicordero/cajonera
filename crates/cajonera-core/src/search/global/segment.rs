//! Immutable index segments: the on-disk format, its builder and its reader.
//!
//! A segment is one contiguous little-endian buffer, read in place whether it is a mapped
//! file or memory:
//!
//! ```text
//! header    magic, version, section lengths, two checksums
//! dirs      12 bytes each: parent, name offset, name length, depth
//! listings  24 bytes each: directory, first entry, first name byte, tier, stamp
//! dir names UTF-8, addressed by `dirs`
//! entries   12 bytes each: character mask, name length, flags
//! names     UTF-8, one after another in entry order
//! ```
//!
//! Directories form a tree inside their own segment. Scan workers fill segments in
//! parallel, so the parent of a directory is often listed in another one; each segment
//! repeats the few ancestors it needs, up to the root, instead of pointing outside. That
//! keeps segments independent: any of them can be replaced without touching the rest.
//!
//! Entries of one directory are contiguous (a *listing*). They need neither a parent nor
//! a name offset: both follow from the listing while scanning it in order. The stamp of a
//! listing tells whether its directory changed since it was read; see [`super::scan`].

use std::collections::HashMap;
use std::io;
use std::ops::{Deref, Range};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};

use cajonera_mmap::FileMap;

use crate::model::EntryKind;

use super::{CoarseCategory, GlobalFilter, Tier, classify_ext_fast, compute_char_mask};

/// Entries after which a segment is finished.
pub(super) const SEGMENT_ENTRIES: usize = 65_536;

const MAGIC: &[u8; 8] = b"CAJONSEG";
const VERSION: u32 = 2;
const HEADER: usize = 48;
/// The part of the header that `meta_sum` covers, next to the directory sections.
const HEADER_SUMMED: usize = 40;
const DIR: usize = 12;
const LISTING: usize = 24;
const ENTRY: usize = 12;
const NO_PARENT: u32 = u32::MAX;
/// Deeper trees are rejected, which bounds walking up. The scan stops well before.
const MAX_DEPTH: u16 = 64;

pub(super) fn invalid(reason: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("global index segment: {reason}"),
    )
}

/// One directory of the tree inside a segment.
#[derive(Clone, Copy)]
struct Dir {
    parent: u32,
    name_off: u32,
    name_len: u16,
    depth: u16,
}

impl Dir {
    fn decode(raw: &[u8; DIR]) -> Self {
        Self {
            parent: u32_at(raw, 0),
            name_off: u32_at(raw, 4),
            name_len: u16_at(raw, 8),
            depth: u16_at(raw, 10),
        }
    }

    fn name_range(self) -> Range<usize> {
        let start = self.name_off as usize;
        start..start + usize::from(self.name_len)
    }
}

#[derive(Clone, Copy)]
struct RawListing {
    dir: u32,
    first_entry: u32,
    first_name: u32,
    tier: u32,
    stamp: u64,
}

impl RawListing {
    fn decode(raw: &[u8; LISTING]) -> Self {
        Self {
            dir: u32_at(raw, 0),
            first_entry: u32_at(raw, 4),
            first_name: u32_at(raw, 8),
            tier: u32_at(raw, 12),
            stamp: u64_at(raw, 16),
        }
    }
}

/// The scanned contents of one directory.
#[derive(Clone, Copy)]
pub(super) struct Listing {
    pub dir: u32,
    pub depth: u16,
    pub tier: Tier,
    /// State of the directory when it was read; [`UNKNOWN`] if it cannot be compared.
    pub stamp: u64,
    pub first_entry: u32,
    pub entries: u32,
    first_name: u32,
    names_end: u32,
}

/// A stamp that never matches.
pub(super) const UNKNOWN: u64 = 0;

/// One file or folder name. `name` is empty if its bytes are damaged.
#[derive(Clone, Copy)]
pub(super) struct Entry<'a> {
    pub char_mask: u64,
    flags: u8,
    pub name: &'a [u8],
}

impl<'a> Entry<'a> {
    const KIND_MASK: u8 = 0b11;
    const HIDDEN: u8 = 1 << 2;
    const CATEGORY_SHIFT: u8 = 3;

    fn pack(kind: EntryKind, hidden: bool, category: CoarseCategory) -> u8 {
        let kind = match kind {
            EntryKind::File => 0,
            EntryKind::Dir => 1,
            EntryKind::Symlink => 2,
            EntryKind::Other => 3,
        };
        kind | if hidden { Self::HIDDEN } else { 0 } | ((category as u8) << Self::CATEGORY_SHIFT)
    }

    #[inline]
    pub fn kind(self) -> EntryKind {
        match self.flags & Self::KIND_MASK {
            0 => EntryKind::File,
            1 => EntryKind::Dir,
            2 => EntryKind::Symlink,
            _ => EntryKind::Other,
        }
    }

    #[inline]
    pub fn is_hidden(self) -> bool {
        self.flags & Self::HIDDEN != 0
    }

    #[inline]
    fn category(self) -> CoarseCategory {
        CoarseCategory::from_bits(self.flags >> Self::CATEGORY_SHIFT)
    }

    #[inline]
    pub fn matches_filter(self, filter: GlobalFilter) -> bool {
        match filter {
            GlobalFilter::All => true,
            GlobalFilter::Folders => self.kind() == EntryKind::Dir,
            GlobalFilter::Files => self.kind() != EntryKind::Dir,
            GlobalFilter::Images => self.category() == CoarseCategory::Image,
            GlobalFilter::Documents => self.category() == CoarseCategory::Document,
            GlobalFilter::Videos => self.category() == CoarseCategory::Video,
            GlobalFilter::Audio => self.category() == CoarseCategory::Audio,
            GlobalFilter::Archives => self.category() == CoarseCategory::Archive,
        }
    }

    pub fn name(self) -> &'a str {
        std::str::from_utf8(self.name).unwrap_or("")
    }

    /// The rest of the entry, which does not borrow the segment.
    pub fn without_name(self) -> Entry<'static> {
        Entry {
            char_mask: self.char_mask,
            flags: self.flags,
            name: &[],
        }
    }
}

enum Bytes {
    Memory(Vec<u8>),
    Mapped(FileMap),
}

impl Deref for Bytes {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        match self {
            Self::Memory(bytes) => bytes,
            Self::Mapped(map) => map,
        }
    }
}

/// Byte ranges of the sections, checked against the length of the buffer.
#[derive(Clone)]
struct Layout {
    dirs: Range<usize>,
    listings: Range<usize>,
    dir_names: Range<usize>,
    entries: Range<usize>,
    names: Range<usize>,
}

impl Layout {
    fn parse(bytes: &[u8]) -> io::Result<Self> {
        let header = bytes
            .first_chunk::<HEADER>()
            .ok_or_else(|| invalid("truncated header"))?;
        if &header[..8] != MAGIC || u32_at(header, 8) != VERSION {
            return Err(invalid("unknown format"));
        }
        let mut end = HEADER as u64;
        let mut section = |count_at: usize, width: usize| -> Range<u64> {
            let start = end;
            // Two u32 factors cannot overflow, nor can five of these sums.
            end += u64::from(u32_at(header, count_at)) * width as u64;
            start..end
        };
        let ranges = [
            section(12, DIR),
            section(16, LISTING),
            section(24, 1),
            section(20, ENTRY),
            section(28, 1),
        ];
        if end != bytes.len() as u64 {
            return Err(invalid("unexpected length"));
        }
        let [dirs, listings, dir_names, entries, names] =
            ranges.map(|range| range.start as usize..range.end as usize);
        Ok(Self {
            dirs,
            listings,
            dir_names,
            entries,
            names,
        })
    }
}

/// An immutable, validated set of directory listings.
pub(super) struct Segment {
    bytes: Bytes,
    layout: Layout,
    /// Name of its file in the store, if it was saved.
    pub file: Option<String>,
}

impl Segment {
    pub fn from_memory(bytes: Vec<u8>) -> io::Result<Self> {
        Self::new(Bytes::Memory(bytes))
    }

    pub fn from_map(map: FileMap) -> io::Result<Self> {
        Self::new(Bytes::Mapped(map))
    }

    /// Check everything a query relies on: section lengths, the directory tree and the
    /// listing ranges. Entry data stays unread, so opening does not load it from disk;
    /// [`Self::verify_data`] checks it.
    fn new(bytes: Bytes) -> io::Result<Self> {
        let layout = Layout::parse(&bytes)?;
        let segment = Self {
            bytes,
            layout,
            file: None,
        };
        if segment.meta_sum() != checksum_of_meta(&segment.bytes, &segment.layout) {
            return Err(invalid("damaged directories"));
        }
        let dir_names = std::str::from_utf8(&segment.bytes[segment.layout.dir_names.clone()])
            .map_err(|_| invalid("directory name encoding"))?;
        for (index, raw) in segment.dirs().iter().enumerate() {
            let dir = Dir::decode(raw);
            // Parents precede their children, so walking up always ends.
            let depth = match dir.parent {
                NO_PARENT => 0,
                parent if (parent as usize) < index => segment.dir(parent).depth + 1,
                _ => return Err(invalid("directory parent")),
            };
            if dir.depth != depth
                || depth > MAX_DEPTH
                || dir.name_len == 0
                || dir_names.get(dir.name_range()).is_none()
            {
                return Err(invalid("directory out of range"));
            }
        }
        let (mut entry, mut name) = (0, 0);
        let (entries, names) = (segment.entry_count(), segment.layout.names.len());
        for raw in segment.raw_listings() {
            let next = RawListing::decode(raw);
            if next.dir as usize >= segment.dirs().len()
                || next.first_entry < entry
                || next.first_name < name
                || next.first_entry > entries
                || next.first_name as usize > names
                || Tier::from_bits(next.tier).is_none()
            {
                return Err(invalid("listing out of range"));
            }
            (entry, name) = (next.first_entry, next.first_name);
        }
        Ok(segment)
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Identifies the whole contents: it covers the header, which holds the data checksum.
    pub fn meta_sum(&self) -> u64 {
        u64_at(&self.bytes, HEADER_SUMMED)
    }

    /// Whether the entries and names of `bytes`, a whole segment, are the ones written.
    pub fn verify_data(bytes: &[u8]) -> bool {
        Layout::parse(bytes).is_ok_and(|layout| {
            checksum(&bytes[layout.entries.start..], DATA_SEED) == u64_at(bytes, 32)
        })
    }

    /// Whether a mapped file still has all its bytes.
    pub fn is_intact(&self) -> bool {
        match &self.bytes {
            Bytes::Memory(_) => true,
            Bytes::Mapped(map) => map.is_intact(),
        }
    }

    #[cfg(test)]
    pub fn is_mapped(&self) -> bool {
        matches!(self.bytes, Bytes::Mapped(_))
    }

    #[inline]
    pub fn entry_count(&self) -> u32 {
        (self.layout.entries.len() / ENTRY) as u32
    }

    fn dirs(&self) -> &[[u8; DIR]] {
        self.bytes[self.layout.dirs.clone()].as_chunks().0
    }

    fn raw_listings(&self) -> &[[u8; LISTING]] {
        self.bytes[self.layout.listings.clone()].as_chunks().0
    }

    pub fn listing_count(&self) -> usize {
        self.raw_listings().len()
    }

    pub fn listing(&self, index: usize) -> Listing {
        let listings = self.raw_listings();
        let raw = RawListing::decode(&listings[index]);
        let (end, names_end) = listings.get(index + 1).map_or(
            (self.entry_count(), self.layout.names.len() as u32),
            |next| (u32_at(next, 4), u32_at(next, 8)),
        );
        Listing {
            dir: raw.dir,
            depth: self.dir(raw.dir).depth,
            tier: Tier::from_bits(raw.tier).unwrap_or(Tier::Cold),
            stamp: raw.stamp,
            first_entry: raw.first_entry,
            entries: end - raw.first_entry,
            first_name: raw.first_name,
            names_end,
        }
    }

    pub fn listings(&self) -> impl Iterator<Item = Listing> {
        (0..self.listing_count()).map(|index| self.listing(index))
    }

    /// The entries of one listing, in order.
    #[inline]
    pub fn entries(&self, listing: Listing) -> impl Iterator<Item = Entry<'_>> {
        let first = listing.first_entry as usize;
        let entries: &[[u8; ENTRY]] = self.bytes[self.layout.entries.clone()].as_chunks().0;
        let names = &self.bytes[self.layout.names.clone()];
        let mut offset = listing.first_name as usize;
        entries[first..first + listing.entries as usize]
            .iter()
            .map(move |raw| {
                let start = offset;
                offset += usize::from(u16_at(raw, 8));
                Entry {
                    char_mask: u64_at(raw, 0),
                    flags: raw[10],
                    // Only damaged data can reach past the end.
                    name: names.get(start..offset).unwrap_or_default(),
                }
            })
    }

    /// The listing and entry of a match found by [`Self::entries`].
    pub fn locate(&self, entry: u32) -> Option<(Listing, Entry<'_>)> {
        // Empty listings share their start with the next one; the last start wins.
        let next = self
            .raw_listings()
            .partition_point(|raw| u32_at(raw, 4) <= entry);
        let listing = self.listing(next.checked_sub(1)?);
        let position = (entry - listing.first_entry) as usize;
        let found = self.entries(listing).nth(position)?;
        Some((listing, found))
    }

    fn dir(&self, index: u32) -> Dir {
        Dir::decode(&self.dirs()[index as usize])
    }

    fn dir_name(&self, dir: Dir) -> &str {
        let names = &self.bytes[self.layout.dir_names.clone()];
        std::str::from_utf8(&names[dir.name_range()]).unwrap_or("")
    }

    /// Append the path of a directory to `out`, with `separator` between names.
    pub fn push_dir_path(&self, dir: u32, separator: char, out: &mut String) {
        let dir = self.dir(dir);
        if dir.parent != NO_PARENT {
            self.push_dir_path(dir.parent, separator, out);
            push_name(self.dir_name(dir), separator, out);
        } else if separator == MAIN_SEPARATOR {
            out.push_str(self.dir_name(dir));
        } else {
            out.extend(self.dir_name(dir).chars().map(|c| match c {
                '\\' => separator,
                c => c,
            }));
        }
    }

    pub fn dir_path(&self, dir: u32) -> PathBuf {
        let mut out = String::with_capacity(128);
        self.push_dir_path(dir, MAIN_SEPARATOR, &mut out);
        PathBuf::from(out)
    }

    /// The [`path_key`] of every directory and its parent, both by index.
    pub fn dir_keys(&self) -> Vec<(u64, Option<u32>)> {
        let mut keys: Vec<(u64, Option<u32>)> = Vec::with_capacity(self.dirs().len());
        for raw in self.dirs() {
            let dir = Dir::decode(raw);
            keys.push(match dir.parent {
                NO_PARENT => (path_key(Path::new(self.dir_name(dir))), None),
                parent => (
                    child_key(keys[parent as usize].0, self.dir_name(dir)),
                    Some(parent),
                ),
            });
        }
        keys
    }

    pub fn path(&self, listing: Listing, name: &str) -> PathBuf {
        let mut out = String::with_capacity(128);
        self.push_dir_path(listing.dir, MAIN_SEPARATOR, &mut out);
        push_name(name, MAIN_SEPARATOR, &mut out);
        PathBuf::from(out)
    }
}

/// Append one path component. A root such as `C:\` or `/` already ends in a separator.
pub(super) fn push_name(name: &str, separator: char, out: &mut String) {
    if !out.ends_with(separator) && !out.ends_with('/') {
        out.push(separator);
    }
    out.push_str(name);
}

/// Identifies a path, so directories can be compared without building every path.
pub(super) fn path_key(path: &Path) -> u64 {
    path.components().fold(KEY_SEED, |key, part| {
        child_key(key, &part.as_os_str().to_string_lossy())
    })
}

/// The key of `name` inside the directory with key `parent`.
fn child_key(parent: u64, name: &str) -> u64 {
    // Like `normalize_compare_key`: the same folder can reach us with other letter case.
    let fold = |byte: u8| match cfg!(windows) {
        true => byte.to_ascii_lowercase(),
        false => byte,
    };
    let key = name.bytes().fold(parent ^ 0xff, |key, byte| {
        (key ^ u64::from(fold(byte))).wrapping_mul(0x0000_0100_0000_01b3)
    });
    key ^ (key >> 29)
}

const KEY_SEED: u64 = 0xcbf2_9ce4_8422_2325;

/// Collects listings into the next segment. Its buffers are reused between segments.
#[derive(Default)]
pub(super) struct SegmentBuilder {
    dirs: Vec<u8>,
    listings: Vec<u8>,
    dir_names: Vec<u8>,
    entries: Vec<u8>,
    names: Vec<u8>,
    /// Directories already in `dirs`, as listed or as an ancestor.
    known: HashMap<PathBuf, u32>,
}

impl SegmentBuilder {
    pub fn entry_count(&self) -> usize {
        self.entries.len() / ENTRY
    }

    pub fn is_empty(&self) -> bool {
        self.listings.is_empty()
    }

    /// Start the listing of `path`, which is `depth` levels below its root and had `stamp`
    /// just before it was read. The entries added next belong to it.
    pub fn begin(&mut self, path: &Path, depth: u16, tier: Tier, stamp: u64) -> Option<()> {
        let listing = RawListing {
            dir: self.intern(path, depth)?,
            first_entry: u32::try_from(self.entry_count()).ok()?,
            first_name: u32::try_from(self.names.len()).ok()?,
            tier: tier as u32,
            stamp,
        };
        for value in [
            listing.dir,
            listing.first_entry,
            listing.first_name,
            listing.tier,
        ] {
            self.listings.extend_from_slice(&value.to_le_bytes());
        }
        self.listings.extend_from_slice(&stamp.to_le_bytes());
        Some(())
    }

    /// Set the stamp of the last listing.
    pub fn set_stamp(&mut self, value: u64) {
        let end = self.listings.len();
        if let Some(stamp) = self.listings.get_mut(end.saturating_sub(8)..) {
            stamp.copy_from_slice(&value.to_le_bytes()[..stamp.len()]);
        }
    }

    /// Add a listing of another segment, with a new `stamp`.
    pub fn copy(&mut self, from: &Segment, listing: Listing, stamp: u64) -> Option<()> {
        let names = from.bytes[from.layout.names.clone()]
            .get(listing.first_name as usize..listing.names_end as usize)?;
        // Offsets are 32-bit, as in `add`.
        u32::try_from(self.names.len() + names.len()).ok()?;
        self.begin(
            &from.dir_path(listing.dir),
            listing.depth,
            listing.tier,
            stamp,
        )?;
        let first = from.layout.entries.start + listing.first_entry as usize * ENTRY;
        self.entries
            .extend_from_slice(&from.bytes[first..first + listing.entries as usize * ENTRY]);
        self.names.extend_from_slice(names);
        Some(())
    }

    /// Add `path` and any missing ancestor to the tree.
    fn intern(&mut self, path: &Path, depth: u16) -> Option<u32> {
        if let Some(&known) = self.known.get(path) {
            return Some(known);
        }
        let (parent, name) = match depth.checked_sub(1) {
            Some(above) => (
                self.intern(path.parent()?, above)?,
                path.file_name()?.to_string_lossy(),
            ),
            None => (NO_PARENT, path.to_string_lossy()),
        };
        let index = u32::try_from(self.dirs.len() / DIR).ok()?;
        let name_off = u32::try_from(self.dir_names.len()).ok()?;
        let name_len = u16::try_from(name.len()).ok()?;
        self.dir_names.extend_from_slice(name.as_bytes());
        self.dirs.extend_from_slice(&parent.to_le_bytes());
        self.dirs.extend_from_slice(&name_off.to_le_bytes());
        self.dirs.extend_from_slice(&name_len.to_le_bytes());
        self.dirs.extend_from_slice(&depth.to_le_bytes());
        self.known.insert(path.to_path_buf(), index);
        Some(index)
    }

    pub fn add(&mut self, name: &str, kind: EntryKind, hidden: bool) {
        let Ok(len) = u16::try_from(name.len()) else {
            return;
        };
        // Offsets are 32-bit. One directory would need tens of millions of names.
        if self.names.len() + name.len() > u32::MAX as usize {
            return;
        }
        let category = match kind {
            EntryKind::Dir => CoarseCategory::Folder,
            EntryKind::File => classify_ext_fast(name.as_bytes()),
            _ => CoarseCategory::Other,
        };
        self.names.extend_from_slice(name.as_bytes());
        self.entries
            .extend_from_slice(&compute_char_mask(name.as_bytes()).to_le_bytes());
        self.entries.extend_from_slice(&len.to_le_bytes());
        self.entries
            .extend_from_slice(&[Entry::pack(kind, hidden, category), 0]);
    }

    /// The finished segment. The builder is empty again afterwards.
    pub fn finish(&mut self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            HEADER
                + self.dirs.len()
                + self.listings.len()
                + self.dir_names.len()
                + self.entries.len()
                + self.names.len(),
        );
        out.extend_from_slice(MAGIC);
        for value in [
            VERSION as usize,
            self.dirs.len() / DIR,
            self.listings.len() / LISTING,
            self.entries.len() / ENTRY,
            self.dir_names.len(),
            self.names.len(),
        ] {
            // `begin` and `add` keep every section within 32-bit offsets.
            out.extend_from_slice(&(value as u32).to_le_bytes());
        }
        out.resize(HEADER, 0);
        for section in [
            &mut self.dirs,
            &mut self.listings,
            &mut self.dir_names,
            &mut self.entries,
            &mut self.names,
        ] {
            out.extend_from_slice(section);
            section.clear();
        }
        self.known.clear();
        if let Ok(layout) = Layout::parse(&out) {
            let data = checksum(&out[layout.entries.start..], DATA_SEED);
            out[32..HEADER_SUMMED].copy_from_slice(&data.to_le_bytes());
            let meta = checksum_of_meta(&out, &layout);
            out[HEADER_SUMMED..HEADER].copy_from_slice(&meta.to_le_bytes());
        }
        out
    }
}

const META_SEED: u64 = 0x6d65_7461;
const DATA_SEED: u64 = 0x6461_7461;

fn checksum_of_meta(bytes: &[u8], layout: &Layout) -> u64 {
    let header = checksum(&bytes[..HEADER_SUMMED], META_SEED);
    checksum(&bytes[HEADER..layout.entries.start], header)
}

/// Detects accidental damage at several GiB/s. It is no defense against forged files; a
/// segment that passes is still read with bounds checks everywhere.
fn checksum(bytes: &[u8], seed: u64) -> u64 {
    const MULTIPLIER: u64 = 0x9e37_79b9_7f4a_7c15;
    // Every step is reversible, so any single changed word changes the result.
    let step = |sum: u64, word: u64| (sum.rotate_left(29) ^ word).wrapping_mul(MULTIPLIER);
    let (words, tail) = bytes.as_chunks::<8>();
    let mut sum = words
        .iter()
        .fold(seed, |sum, word| step(sum, u64::from_le_bytes(*word)));
    let mut last = [0; 8];
    last[..tail.len()].copy_from_slice(tail);
    sum = step(step(sum, u64::from_le_bytes(last)), bytes.len() as u64);
    sum ^ (sum >> 32)
}

#[inline]
fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

#[inline]
fn u32_at(bytes: &[u8], at: usize) -> u32 {
    let mut raw = [0; 4];
    raw.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(raw)
}

#[inline]
fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut raw = [0; 8];
    raw.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let mut builder = SegmentBuilder::default();
        let root = Path::new(if cfg!(windows) { "C:\\" } else { "/" });
        builder.begin(root, 0, Tier::Cold, 7).unwrap();
        builder.add("home", EntryKind::Dir, false);
        builder
            .begin(&root.join("empty"), 1, Tier::Normal, UNKNOWN)
            .unwrap();
        // Listed here although its ancestors were not: the segment adds them itself.
        builder
            .begin(&root.join("home/ana/Música"), 3, Tier::Hot, u64::MAX)
            .unwrap();
        builder.add("canción.flac", EntryKind::File, false);
        builder.add(".oculto", EntryKind::File, true);
        builder.finish()
    }

    #[test]
    fn keeps_names_flags_and_paths_across_unlisted_ancestors() {
        let segment = Segment::from_memory(sample()).unwrap();
        assert!(Segment::verify_data(&segment.bytes));
        assert_eq!((segment.listing_count(), segment.entry_count()), (3, 3));

        let (listing, entry) = segment.locate(1).unwrap();
        assert_eq!((listing.tier, listing.depth), (Tier::Hot, 3));
        assert_eq!(entry.kind(), EntryKind::File);
        assert!(entry.matches_filter(GlobalFilter::Audio));
        let expected: PathBuf = if cfg!(windows) {
            "C:\\home\\ana\\Música\\canción.flac".into()
        } else {
            "/home/ana/Música/canción.flac".into()
        };
        assert_eq!(segment.path(listing, entry.name()), expected);
        let mut slashed = String::new();
        segment.push_dir_path(listing.dir, '/', &mut slashed);
        assert!(slashed.ends_with("/home/ana/Música"), "{slashed}");

        let (_, hidden) = segment.locate(2).unwrap();
        assert!(hidden.is_hidden());
        assert_eq!(hidden.name(), ".oculto");
        assert_eq!(segment.locate(0).unwrap().1.name(), "home");
        assert!(segment.locate(3).is_none());

        for (dir, (key, _)) in segment.dir_keys().into_iter().enumerate() {
            assert_eq!(key, path_key(&segment.dir_path(dir as u32)));
        }
        // Copying every listing, in another order, loses nothing.
        let mut builder = SegmentBuilder::default();
        for index in (0..3).rev() {
            let listing = segment.listing(index);
            builder
                .copy(&segment, listing, listing.stamp.wrapping_add(1))
                .unwrap();
        }
        let copy = Segment::from_memory(builder.finish()).unwrap();
        let (listing, entry) = copy.locate(0).unwrap();
        assert_eq!(copy.path(listing, entry.name()), expected);
        assert_eq!((listing.stamp, listing.tier), (0, Tier::Hot));
        assert_eq!(copy.locate(2).unwrap().1.name(), "home");
    }

    #[test]
    fn every_truncation_and_changed_byte_is_noticed_without_a_panic() {
        let valid = sample();
        for end in 0..valid.len() {
            assert!(
                Segment::from_memory(valid[..end].to_vec()).is_err(),
                "{end}"
            );
        }
        assert!(Segment::from_memory([valid.as_slice(), &[0]].concat()).is_err());
        for at in 0..valid.len() {
            for flip in [0x01, 0x80, 0xff] {
                let mut bad = valid.clone();
                bad[at] ^= flip;
                let data_ok = Segment::verify_data(&bad);
                match Segment::from_memory(bad) {
                    Err(_) => {}
                    Ok(segment) => {
                        // Only entry data can pass the first check, and reading it is safe.
                        assert!(!data_ok, "{at}");
                        for listing in segment.listings() {
                            segment.entries(listing).for_each(|e| {
                                segment.path(listing, e.name());
                            });
                        }
                    }
                }
            }
        }
    }

    /// Contents that pass the checksums but point outside their sections.
    #[test]
    fn rejects_offsets_out_of_range_even_with_valid_checksums() {
        let valid = sample();
        let layout = Layout::parse(&valid).unwrap();
        let (dirs, listings) = (layout.dirs.start, layout.listings.start);
        let resealed = |at: usize, value: u32| {
            let mut bad = valid.clone();
            bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
            let sum = checksum_of_meta(&bad, &layout);
            bad[HEADER_SUMMED..HEADER].copy_from_slice(&sum.to_le_bytes());
            Segment::from_memory(bad)
        };
        assert!(resealed(dirs, NO_PARENT).is_ok());
        // Its own parent, a later parent, a far name, a name that splits a character.
        for (at, value) in [
            (dirs, 0),
            (dirs + DIR, 9),
            (dirs + 4, u32::MAX),
            (dirs + 8, 0),
            (dirs + 4 * DIR + 8, 0x0003_0002),
            (listings, 99),
            (listings + 4, u32::MAX),
            (listings + 8, u32::MAX),
            (listings + 12, 7),
            (listings + 2 * LISTING + 4, 0),
        ] {
            assert!(resealed(at, value).is_err(), "{at} {value}");
        }
    }
}
