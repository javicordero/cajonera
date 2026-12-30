//! Pure sorting for the file views, run on a worker and returned as an order vector.
//!
//! The order is stable: the requested key is the primary order and the name comparison
//! is the tiebreak, so equal keys (and entries whose metadata is still pending) keep name
//! order. The comparator is a single pass, not a name sort followed by a key sort.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::time::{SystemTime, UNIX_EPOCH};

use bstr::BStr;

use crate::events::MetaUpdate;
use crate::model::{EntryId, EntryKind, FileEntry, SharedStr, SortBy, SortSpec};

use super::cancel::Task;

const NO_TIME_NS: i64 = i64::MIN;
const NO_MIME_IDX: u16 = u16::MAX;

fn pack_time_ns(t: Option<SystemTime>) -> i64 {
    let Some(t) = t else {
        return NO_TIME_NS;
    };
    let ns: i128 = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i128) * 1_000_000_000 + (d.subsec_nanos() as i128),
        Err(e) => {
            let d = e.duration();
            -((d.as_secs() as i128) * 1_000_000_000 + (d.subsec_nanos() as i128))
        }
    };
    ns.clamp((i64::MIN + 1) as i128, i64::MAX as i128) as i64
}

/// 32-byte Copy sort key referencing a flat name arena and deduplicated MIME table.
#[derive(Clone, Copy, Debug)]
struct SortRow {
    size_val: u64,
    modified_ns: i64,
    id: EntryId,
    name_off: u32,
    name_len: u16,
    mime_idx: u16,
    kind: EntryKind,
    has_size: bool,
}

/// Arena-backed sorting table for a directory listing.
///
/// Stores all entry names in a single contiguous byte buffer and deduplicates
/// MIME strings per listing, keeping per-entry memory to 32 bytes + raw name
/// bytes with zero per-entry heap allocations.
#[derive(Clone, Debug, Default)]
pub struct SortTable {
    rows: Vec<SortRow>,
    names: Vec<u8>,
    mimes: Vec<SharedStr>,
}

impl SortTable {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.rows.capacity()
    }

    pub fn shrink_to_fit(&mut self) {
        self.rows.shrink_to_fit();
        self.names.shrink_to_fit();
        self.mimes.shrink_to_fit();
    }

    fn intern_mime(&mut self, mime: Option<&SharedStr>) -> u16 {
        let Some(mime) = mime else {
            return NO_MIME_IDX;
        };
        if let Some(pos) = self.mimes.iter().position(|m| m == mime) {
            return pos as u16;
        }
        if self.mimes.len() >= NO_MIME_IDX as usize {
            return NO_MIME_IDX;
        }
        let idx = self.mimes.len() as u16;
        self.mimes.push(mime.clone());
        idx
    }

    pub fn push_entry(&mut self, entry: &FileEntry) {
        let bytes = entry.name.as_encoded_bytes();
        let name_len = bytes.len().min(u16::MAX as usize);
        let name_off = if self.names.len() + name_len <= u32::MAX as usize {
            let off = self.names.len() as u32;
            self.names.extend_from_slice(&bytes[..name_len]);
            off
        } else {
            0
        };
        let mime_idx = self.intern_mime(entry.mime.as_ref().map(|m| &m.mime));
        self.rows.push(SortRow {
            size_val: entry.size.unwrap_or(0),
            modified_ns: pack_time_ns(entry.modified),
            id: entry.id,
            name_off,
            name_len: if self.names.len() >= (name_off as usize) + name_len {
                name_len as u16
            } else {
                0
            },
            mime_idx,
            kind: entry.kind,
            has_size: entry.size.is_some(),
        });
    }

    pub fn extend_entries(&mut self, entries: &[FileEntry]) {
        self.rows.reserve(entries.len());
        let extra_bytes: usize = entries
            .iter()
            .map(|e| e.name.as_encoded_bytes().len().min(u16::MAX as usize))
            .sum();
        self.names.reserve(extra_bytes);
        for entry in entries {
            self.push_entry(entry);
        }
    }

    pub fn apply_meta(&mut self, update: &MetaUpdate) {
        let idx = update.id as usize;
        if let Some(row) = self.rows.get(idx)
            && row.id == update.id
        {
            let mime_idx = self.intern_mime(update.mime.as_ref().map(|m| &m.mime));
            let row = &mut self.rows[idx];
            row.has_size = update.size.is_some();
            row.size_val = update.size.unwrap_or(0);
            row.modified_ns = pack_time_ns(update.modified);
            row.mime_idx = mime_idx;
        }
    }

    #[inline]
    fn name_bytes(&self, row: &SortRow) -> &[u8] {
        let start = row.name_off as usize;
        let end = start + row.name_len as usize;
        &self.names[start..end]
    }

    #[inline]
    fn mime_str(&self, row: &SortRow) -> Option<&str> {
        if row.mime_idx == NO_MIME_IDX {
            None
        } else {
            self.mimes.get(row.mime_idx as usize).map(SharedStr::as_str)
        }
    }
}

/// Natural, case-insensitive comparison of two names with a case-sensitive tiebreak.
pub fn name_cmp(a: &OsStr, b: &OsStr) -> Ordering {
    name_cmp_bytes(a.as_encoded_bytes(), b.as_encoded_bytes())
}

#[inline]
fn name_cmp_bytes(a: &[u8], b: &[u8]) -> Ordering {
    let a = BStr::new(a);
    let b = BStr::new(b);
    natural_cmp_ci(a, b).then_with(|| a.cmp(b))
}

/// Natural order over bytes: digit runs compare numerically (`file2` < `file10`).
///
/// Only ASCII case is folded; non-ASCII bytes compare by value, so ordering is
/// locale-neutral in v1 and never needs a Unicode collation table.
pub fn natural_cmp_ci(a: &[u8], b: &[u8]) -> Ordering {
    let mut i = 0;
    let mut j = 0;
    while i < a.len() && j < b.len() {
        let (left, right) = (a[i], b[j]);
        if left.is_ascii_digit() && right.is_ascii_digit() {
            let (digits_left, len_left) = digit_run(&a[i..]);
            let (digits_right, len_right) = digit_run(&b[j..]);
            let ordering = digits_left
                .len()
                .cmp(&digits_right.len())
                .then_with(|| digits_left.cmp(digits_right));
            if ordering != Ordering::Equal {
                return ordering;
            }
            i += len_left;
            j += len_right;
        } else {
            let ordering = left.to_ascii_lowercase().cmp(&right.to_ascii_lowercase());
            if ordering != Ordering::Equal {
                return ordering;
            }
            i += 1;
            j += 1;
        }
    }
    (a.len() - i).cmp(&(b.len() - j))
}

/// Plain case-insensitive lexicographic name order with a case-sensitive tiebreak
/// (no digit grouping). Used when [`SortSpec::natural`] is false.
pub fn plain_name_cmp(a: &OsStr, b: &OsStr) -> Ordering {
    plain_name_cmp_bytes(a.as_encoded_bytes(), b.as_encoded_bytes())
}

#[inline]
fn plain_name_cmp_bytes(a: &[u8], b: &[u8]) -> Ordering {
    let a = BStr::new(a);
    let b = BStr::new(b);
    cmp_ignore_ascii_case(a, b).then_with(|| a.cmp(b))
}

fn cmp_ignore_ascii_case(a: &[u8], b: &[u8]) -> Ordering {
    a.iter()
        .map(u8::to_ascii_lowercase)
        .cmp(b.iter().map(u8::to_ascii_lowercase))
}

/// Name order used for `SortBy::Name` and as the stable tiebreak of every key.
#[inline]
fn name_bytes_cmp(a: &[u8], b: &[u8], natural: bool) -> Ordering {
    if natural {
        name_cmp_bytes(a, b)
    } else {
        plain_name_cmp_bytes(a, b)
    }
}

/// Leading zeros stripped plus the full run length (so callers can advance).
fn digit_run(bytes: &[u8]) -> (&[u8], usize) {
    let len = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let digits = &bytes[..len];
    let significant: &[u8] = digits
        .iter()
        .position(|&byte| byte != b'0')
        .map_or(&[], |start| &digits[start..]);
    (significant, len)
}

/// Stable order of entry ids for `spec`. Pure: the caller runs it off the UI thread.
pub fn sort_order(entries: &[FileEntry], spec: SortSpec) -> Vec<EntryId> {
    sort_indices(entries.len(), |a, b| {
        compare_entries(&entries[a], &entries[b], spec)
    })
    .into_iter()
    .map(|index| entries[index].id)
    .collect()
}

/// [`sort_order`] with generation/cancellation checks around the sort.
/// Returns `None` when the task went stale.
pub fn sort_order_checked(
    entries: &[FileEntry],
    spec: SortSpec,
    task: &Task,
) -> Option<Vec<EntryId>> {
    if !task.is_current() {
        return None;
    }
    let order = sort_indices(entries.len(), |a, b| {
        compare_entries(&entries[a], &entries[b], spec)
    });
    if !task.is_current() {
        return None;
    }
    Some(order.into_iter().map(|index| entries[index].id).collect())
}

/// Like [`sort_order_checked`], but operates on a compact arena-backed [`SortTable`].
pub fn sort_table_checked(table: &SortTable, spec: SortSpec, task: &Task) -> Option<Vec<EntryId>> {
    if !task.is_current() {
        return None;
    }
    let order = sort_indices(table.rows.len(), |a, b| compare_rows(table, a, b, spec));
    if !task.is_current() {
        return None;
    }
    Some(
        order
            .into_iter()
            .map(|index| table.rows[index].id)
            .collect(),
    )
}

/// Stable sorted indices for `spec`.
///
/// One pass instead of "sort by name, then stable-sort by key": the key comparator falls
/// back to name order, which is exactly the result of the two-pass stable sort, with half
/// the comparisons. Entries with pending metadata sort last in both directions.
fn sort_indices<F>(len: usize, cmp_pair: F) -> Vec<usize>
where
    F: Fn(usize, usize) -> Ordering + Sync,
{
    let mut indices: Vec<usize> = (0..len).collect();
    if len <= 1 {
        return indices;
    }
    // NTFS ($I30) and sorted listings frequently arrive already in name order.
    // Checking order first avoids sorting 100k+ entries when nothing needs to move.
    if len >= 4096
        && cmp_pair(len - 2, len - 1) != Ordering::Greater
        && cmp_pair(0, 1) != Ordering::Greater
    {
        use rayon::prelude::*;
        let check_sorted = || {
            (0..len - 1)
                .into_par_iter()
                .all(|i| cmp_pair(i, i + 1) != Ordering::Greater)
        };
        let already_sorted = if let Some(pool) = crate::batch::pool() {
            pool.install(check_sorted)
        } else {
            check_sorted()
        };
        if already_sorted {
            return indices;
        }
    }
    let cmp = |&a: &usize, &b: &usize| cmp_pair(a, b);
    if len >= 4096 {
        use rayon::prelude::*;
        if let Some(pool) = crate::batch::pool() {
            pool.install(|| indices.par_sort_by(cmp));
        } else {
            indices.par_sort_by(cmp);
        }
    } else {
        indices.sort_by(cmp);
    }
    indices
}

fn compare_entries(a: &FileEntry, b: &FileEntry, spec: SortSpec) -> Ordering {
    let primary = {
        if spec.dirs_first {
            let ordering = b.kind.is_dir().cmp(&a.kind.is_dir());
            if ordering != Ordering::Equal {
                return ordering;
            }
        }
        match spec.by {
            SortBy::Name => {
                let ordering = name_bytes_cmp(
                    a.name.as_encoded_bytes(),
                    b.name.as_encoded_bytes(),
                    spec.natural,
                );
                if spec.reverse {
                    ordering.reverse()
                } else {
                    ordering
                }
            }
            SortBy::Size => compare_optional(a.size, b.size, spec.reverse),
            SortBy::Modified => compare_optional(a.modified, b.modified, spec.reverse),
            SortBy::Type => compare_optional(
                a.mime.as_ref().map(|m| m.mime.as_str()),
                b.mime.as_ref().map(|m| m.mime.as_str()),
                spec.reverse,
            ),
        }
    };
    primary.then_with(|| {
        name_bytes_cmp(
            a.name.as_encoded_bytes(),
            b.name.as_encoded_bytes(),
            spec.natural,
        )
    })
}

fn compare_rows(table: &SortTable, ia: usize, ib: usize, spec: SortSpec) -> Ordering {
    let a = &table.rows[ia];
    let b = &table.rows[ib];
    if spec.dirs_first {
        let ordering = b.kind.is_dir().cmp(&a.kind.is_dir());
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    let primary = match spec.by {
        SortBy::Name => {
            let ordering = name_bytes_cmp(table.name_bytes(a), table.name_bytes(b), spec.natural);
            if spec.reverse {
                ordering.reverse()
            } else {
                ordering
            }
        }
        SortBy::Size => compare_optional(
            a.has_size.then_some(a.size_val),
            b.has_size.then_some(b.size_val),
            spec.reverse,
        ),
        SortBy::Modified => compare_optional(
            (a.modified_ns != NO_TIME_NS).then_some(a.modified_ns),
            (b.modified_ns != NO_TIME_NS).then_some(b.modified_ns),
            spec.reverse,
        ),
        SortBy::Type => compare_optional(table.mime_str(a), table.mime_str(b), spec.reverse),
    };
    primary.then_with(|| name_bytes_cmp(table.name_bytes(a), table.name_bytes(b), spec.natural))
}

/// `None` (pending metadata) always sorts last, in both directions; the stable name
/// pre-pass keeps those entries in name order.
fn compare_optional<T: Ord>(a: Option<T>, b: Option<T>, reverse: bool) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => {
            if reverse {
                b.cmp(&a)
            } else {
                a.cmp(&b)
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fs::cancel::TaskGuard;
    use crate::ids::Generation;
    use crate::model::{EntryKind, MetaState, MimeInfo, MimeSource};
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    fn entry(
        id: EntryId,
        name: &str,
        kind: EntryKind,
        size: Option<u64>,
        modified: Option<u64>,
        mime: Option<&str>,
    ) -> FileEntry {
        FileEntry {
            id,
            path: PathBuf::from(name),
            name: OsString::from(name),
            kind,
            hidden: false,
            readonly: false,
            size,
            modified: modified.map(|secs| SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
            mime: mime.map(|mime| MimeInfo {
                mime: mime.into(),
                source: MimeSource::Extension,
            }),
            icon: Default::default(),
            meta: if size.is_some() || kind == EntryKind::Dir {
                MetaState::Ready
            } else {
                MetaState::Pending
            },
        }
    }

    fn names<'a>(entries: &'a [FileEntry], order: &[EntryId]) -> Vec<&'a str> {
        order
            .iter()
            .map(|id| entries[*id as usize].name.to_str().unwrap())
            .collect()
    }

    fn spec(by: SortBy, dirs_first: bool, reverse: bool) -> SortSpec {
        SortSpec {
            by,
            dirs_first,
            natural: true,
            reverse,
        }
    }

    #[test]
    fn natural_order_compares_numbers() {
        assert_eq!(natural_cmp_ci(b"file2", b"file10"), Ordering::Less);
        assert_eq!(natural_cmp_ci(b"File2", b"file10"), Ordering::Less);
        assert_eq!(natural_cmp_ci(b"a010", b"a9"), Ordering::Greater);
        assert_eq!(natural_cmp_ci(b"a1", b"a01"), Ordering::Equal);
        // Invalid UTF-8 bytes compare losslessly.
        assert_eq!(natural_cmp_ci(b"a\xFF2", b"a\xFF10"), Ordering::Less);
    }

    #[test]
    fn natural_flag_controls_digit_grouping() {
        let entries = vec![
            entry(0, "file10.txt", EntryKind::File, Some(1), None, None),
            entry(1, "file2.txt", EntryKind::File, Some(1), None, None),
        ];

        let natural = sort_order(&entries, spec(SortBy::Name, false, false));
        assert_eq!(names(&entries, &natural), ["file2.txt", "file10.txt"]);

        let plain = sort_order(
            &entries,
            SortSpec {
                natural: false,
                ..spec(SortBy::Name, false, false)
            },
        );
        assert_eq!(names(&entries, &plain), ["file10.txt", "file2.txt"]);
    }

    #[test]
    fn name_cmp_breaks_case_ties() {
        assert_eq!(name_cmp(OsStr::new("A"), OsStr::new("a")), Ordering::Less);
        assert_eq!(
            name_cmp(OsStr::new("file2"), OsStr::new("file10")),
            Ordering::Less
        );
    }

    #[test]
    fn non_ascii_case_and_accents_compare_by_bytes() {
        // Only ASCII case is folded: non-ASCII names order by their UTF-8 bytes, the
        // documented locale-neutral behavior in v1.
        assert_eq!(natural_cmp_ci(b"z", "ñ".as_bytes()), Ordering::Less);
        assert_eq!(
            name_cmp(OsStr::new("Árbol"), OsStr::new("árbol")),
            Ordering::Less
        );
        assert_eq!(name_cmp(OsStr::new("A"), OsStr::new("Ä")), Ordering::Less);
        assert_eq!(
            name_cmp(OsStr::new("ñ"), OsStr::new("n")),
            Ordering::Greater
        );
    }

    #[test]
    fn sort_is_deterministic_with_accents_and_mixed_case() {
        let entries = vec![
            entry(0, "ñandú.txt", EntryKind::File, Some(1), None, None),
            entry(1, "Nube.txt", EntryKind::File, Some(1), None, None),
            entry(2, "nube.txt", EntryKind::File, Some(1), None, None),
            entry(3, "Árbol.txt", EntryKind::File, Some(1), None, None),
            entry(4, "árbol.txt", EntryKind::File, Some(1), None, None),
        ];
        let order = sort_order(&entries, spec(SortBy::Name, false, false));
        assert_eq!(
            names(&entries, &order),
            [
                "Nube.txt",
                "nube.txt",
                "Árbol.txt",
                "árbol.txt",
                "ñandú.txt"
            ]
        );
    }

    #[test]
    fn dirs_first_then_direction() {
        let entries = vec![
            entry(0, "zdir", EntryKind::Dir, None, None, None),
            entry(1, "adir", EntryKind::Dir, None, None, None),
            entry(2, "zfile", EntryKind::File, Some(1), None, None),
            entry(3, "afile", EntryKind::File, Some(1), None, None),
        ];

        let ascending = sort_order(&entries, spec(SortBy::Name, true, false));
        assert_eq!(
            names(&entries, &ascending),
            ["adir", "zdir", "afile", "zfile"]
        );

        let descending = sort_order(&entries, spec(SortBy::Name, true, true));
        assert_eq!(
            names(&entries, &descending),
            ["zdir", "adir", "zfile", "afile"]
        );
    }

    #[test]
    fn size_sort_keeps_pending_entries_last() {
        let entries = vec![
            entry(0, "b.txt", EntryKind::File, Some(5), None, None),
            entry(1, "a.txt", EntryKind::File, Some(10), None, None),
            entry(2, "d.txt", EntryKind::File, Some(5), None, None),
            entry(3, "c.txt", EntryKind::File, None, None, None),
            entry(4, "e.txt", EntryKind::File, None, None, None),
        ];

        let ascending = sort_order(&entries, spec(SortBy::Size, false, false));
        assert_eq!(
            names(&entries, &ascending),
            ["b.txt", "d.txt", "a.txt", "c.txt", "e.txt"]
        );

        // Reverse orders sizes but pending entries stay at the end, in name order.
        let descending = sort_order(&entries, spec(SortBy::Size, false, true));
        assert_eq!(
            names(&entries, &descending),
            ["a.txt", "b.txt", "d.txt", "c.txt", "e.txt"]
        );
    }

    #[test]
    fn reverse_keeps_name_order_for_equal_keys() {
        let entries = vec![
            entry(0, "b", EntryKind::File, Some(5), None, None),
            entry(1, "a", EntryKind::File, Some(5), None, None),
            entry(2, "c", EntryKind::File, Some(9), None, None),
        ];
        let order = sort_order(&entries, spec(SortBy::Size, false, true));
        // Descending sizes, but equal keys keep the stable name order (a before b).
        assert_eq!(names(&entries, &order), ["c", "a", "b"]);
    }

    #[test]
    fn modified_sort_tolerates_missing_dates() {
        let entries = vec![
            entry(0, "old", EntryKind::File, Some(1), Some(10), None),
            entry(1, "new", EntryKind::File, Some(1), Some(20), None),
            entry(2, "unknown", EntryKind::File, Some(1), None, None),
        ];
        let order = sort_order(&entries, spec(SortBy::Modified, false, false));
        assert_eq!(names(&entries, &order), ["old", "new", "unknown"]);
        let order = sort_order(&entries, spec(SortBy::Modified, false, true));
        assert_eq!(names(&entries, &order), ["new", "old", "unknown"]);
    }

    #[test]
    fn type_sort_groups_by_mime() {
        let entries = vec![
            entry(
                0,
                "a.txt",
                EntryKind::File,
                Some(1),
                None,
                Some("text/plain"),
            ),
            entry(
                1,
                "b.png",
                EntryKind::File,
                Some(1),
                None,
                Some("image/png"),
            ),
            entry(2, "c.bin", EntryKind::File, None, None, None),
            entry(
                3,
                "d.png",
                EntryKind::File,
                Some(1),
                None,
                Some("image/png"),
            ),
        ];
        let order = sort_order(&entries, spec(SortBy::Type, false, false));
        assert_eq!(
            names(&entries, &order),
            ["b.png", "d.png", "a.txt", "c.bin"]
        );
    }

    #[test]
    fn checked_sort_stops_when_cancelled() {
        let entries = vec![entry(0, "a", EntryKind::File, Some(1), None, None)];
        let guard = TaskGuard::new();
        let task = guard.begin(Generation(1));
        assert!(sort_order_checked(&entries, SortSpec::default(), &task).is_some());

        guard.cancel();
        assert!(sort_order_checked(&entries, SortSpec::default(), &task).is_none());

        // A newer generation also makes the running sort stale.
        let guard = TaskGuard::new();
        let task = guard.begin(Generation(1));
        assert!(sort_order_checked(&entries, SortSpec::default(), &task).is_some());
        guard.supersede(Generation(2));
        assert!(sort_order_checked(&entries, SortSpec::default(), &task).is_none());
    }
}
