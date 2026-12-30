//! Pure sorting for the file views, run on a worker and returned as an order vector.
//!
//! The order is stable: the requested key is the primary order and the name comparison
//! is the tiebreak, so equal keys (and entries whose metadata is still pending) keep name
//! order. The comparator is a single pass, not a name sort followed by a key sort.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bstr::BStr;

use crate::events::MetaUpdate;
use crate::model::{EntryId, EntryKind, FileEntry, SharedStr, SortBy, SortSpec};

use super::cancel::Task;

/// Compact sorting projection of a [`FileEntry`].
///
/// Keeps only the fields read during sorting (`id`, `name`, `kind`, `size`,
/// `modified`, `mime`) in a tightly packed layout (`Box<OsStr>` + sentinel-packed
/// size/timestamp) so [`crate::core`] minimizes memory on 100k+ entry listings.
#[derive(Clone, Debug)]
pub struct SortEntry {
    pub id: EntryId,
    pub name: Box<OsStr>,
    pub kind: EntryKind,
    has_size: bool,
    size_val: u64,
    /// Nanoseconds from `UNIX_EPOCH` (`i64::MIN` = unknown, `modified_nanos` holds subsec).
    modified_secs: i64,
    modified_nanos: u32,
    pub mime: Option<SharedStr>,
}

const NO_TIME_NANOS: u32 = u32::MAX;

fn pack_time(t: Option<SystemTime>) -> (i64, u32) {
    let Some(t) = t else {
        return (0, NO_TIME_NANOS);
    };
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i64, d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            (-(d.as_secs() as i64) - i64::from(d.subsec_nanos() > 0), {
                let n = d.subsec_nanos();
                if n == 0 { 0 } else { 1_000_000_000 - n }
            })
        }
    }
}

fn unpack_time(secs: i64, nanos: u32) -> Option<SystemTime> {
    if nanos == NO_TIME_NANOS {
        return None;
    }
    if secs >= 0 {
        UNIX_EPOCH.checked_add(Duration::new(secs as u64, nanos))
    } else {
        let back_secs = secs.unsigned_abs();
        if nanos == 0 {
            UNIX_EPOCH.checked_sub(Duration::new(back_secs, 0))
        } else {
            UNIX_EPOCH.checked_sub(Duration::new(back_secs - 1, 1_000_000_000 - nanos))
        }
    }
}

impl SortEntry {
    pub fn from_entry(entry: &FileEntry) -> Self {
        let (modified_secs, modified_nanos) = pack_time(entry.modified);
        Self {
            id: entry.id,
            name: entry.name.as_os_str().into(),
            kind: entry.kind,
            has_size: entry.size.is_some(),
            size_val: entry.size.unwrap_or(0),
            modified_secs,
            modified_nanos,
            mime: entry.mime.as_ref().map(|m| m.mime.clone()),
        }
    }

    pub fn apply_meta(&mut self, update: &MetaUpdate) {
        self.has_size = update.size.is_some();
        self.size_val = update.size.unwrap_or(0);
        let (secs, nanos) = pack_time(update.modified);
        self.modified_secs = secs;
        self.modified_nanos = nanos;
        self.mime = update.mime.as_ref().map(|m| m.mime.clone());
    }
}

trait SortKey: Sync {
    fn id(&self) -> EntryId;
    fn name(&self) -> &OsStr;
    fn kind(&self) -> EntryKind;
    fn size(&self) -> Option<u64>;
    fn modified(&self) -> Option<SystemTime>;
    fn mime(&self) -> Option<&str>;
}

impl SortKey for FileEntry {
    fn id(&self) -> EntryId {
        self.id
    }
    fn name(&self) -> &OsStr {
        &self.name
    }
    fn kind(&self) -> EntryKind {
        self.kind
    }
    fn size(&self) -> Option<u64> {
        self.size
    }
    fn modified(&self) -> Option<SystemTime> {
        self.modified
    }
    fn mime(&self) -> Option<&str> {
        self.mime.as_ref().map(|mime| mime.mime.as_str())
    }
}

impl SortKey for SortEntry {
    fn id(&self) -> EntryId {
        self.id
    }
    fn name(&self) -> &OsStr {
        &self.name
    }
    fn kind(&self) -> EntryKind {
        self.kind
    }
    fn size(&self) -> Option<u64> {
        self.has_size.then_some(self.size_val)
    }
    fn modified(&self) -> Option<SystemTime> {
        unpack_time(self.modified_secs, self.modified_nanos)
    }
    fn mime(&self) -> Option<&str> {
        self.mime.as_deref()
    }
}

/// Natural, case-insensitive comparison of two names with a case-sensitive tiebreak.
pub fn name_cmp(a: &OsStr, b: &OsStr) -> Ordering {
    let a = BStr::new(a.as_encoded_bytes());
    let b = BStr::new(b.as_encoded_bytes());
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
    let a = BStr::new(a.as_encoded_bytes());
    let b = BStr::new(b.as_encoded_bytes());
    cmp_ignore_ascii_case(a, b).then_with(|| a.cmp(b))
}

fn cmp_ignore_ascii_case(a: &[u8], b: &[u8]) -> Ordering {
    a.iter()
        .map(u8::to_ascii_lowercase)
        .cmp(b.iter().map(u8::to_ascii_lowercase))
}

/// Name order used for `SortBy::Name` and as the stable tiebreak of every key.
fn name_key_cmp<E: SortKey>(a: &E, b: &E, natural: bool) -> Ordering {
    if natural {
        name_cmp(a.name(), b.name())
    } else {
        plain_name_cmp(a.name(), b.name())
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
    sort_indices(entries, spec)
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
    sort_keys_checked(entries, spec, task)
}

/// Like [`sort_order_checked`], but operates on compact [`SortEntry`] keys.
pub fn sort_entries_checked(
    entries: &[SortEntry],
    spec: SortSpec,
    task: &Task,
) -> Option<Vec<EntryId>> {
    sort_keys_checked(entries, spec, task)
}

fn sort_keys_checked<E: SortKey>(
    entries: &[E],
    spec: SortSpec,
    task: &Task,
) -> Option<Vec<EntryId>> {
    if !task.is_current() {
        return None;
    }
    let order = sort_indices(entries, spec);
    if !task.is_current() {
        return None;
    }
    Some(order.into_iter().map(|index| entries[index].id()).collect())
}

/// Stable sorted indices for `spec`.
///
/// One pass instead of "sort by name, then stable-sort by key": the key comparator falls
/// back to name order, which is exactly the result of the two-pass stable sort, with half
/// the comparisons. Entries with pending metadata sort last in both directions.
fn sort_indices<E: SortKey>(entries: &[E], spec: SortSpec) -> Vec<usize> {
    let len = entries.len();
    let mut indices: Vec<usize> = (0..len).collect();
    if len <= 1 {
        return indices;
    }
    let cmp_entries =
        |a: &E, b: &E| compare(a, b, spec).then_with(|| name_key_cmp(a, b, spec.natural));
    // NTFS ($I30) and sorted listings frequently arrive already in name order.
    // Checking order first avoids sorting 100k+ entries when nothing needs to move.
    if len >= 4096
        && cmp_entries(&entries[len - 2], &entries[len - 1]) != Ordering::Greater
        && cmp_entries(&entries[0], &entries[1]) != Ordering::Greater
    {
        use rayon::prelude::*;
        let check_sorted = || {
            (0..len - 1)
                .into_par_iter()
                .all(|i| cmp_entries(&entries[i], &entries[i + 1]) != Ordering::Greater)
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
    let cmp = |&a: &usize, &b: &usize| cmp_entries(&entries[a], &entries[b]);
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

fn compare<E: SortKey>(a: &E, b: &E, spec: SortSpec) -> Ordering {
    if spec.dirs_first {
        // Directories first, regardless of direction.
        let ordering = b.kind().is_dir().cmp(&a.kind().is_dir());
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    match spec.by {
        SortBy::Name => {
            let ordering = name_key_cmp(a, b, spec.natural);
            if spec.reverse {
                ordering.reverse()
            } else {
                ordering
            }
        }
        SortBy::Size => compare_optional(a.size(), b.size(), spec.reverse),
        SortBy::Modified => compare_optional(a.modified(), b.modified(), spec.reverse),
        SortBy::Type => compare_optional(a.mime(), b.mime(), spec.reverse),
    }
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
