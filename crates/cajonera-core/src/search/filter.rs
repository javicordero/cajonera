//! In-listing filter: rank the entries of one snapshot, no IO.
//!
//! The pane calls this once per keystroke over its current listing. Results are
//! indices into the input slice (the UI keeps its own row model) ordered by
//! descending score with the original order as tiebreaker, so re-filtering the
//! same snapshot is stable.

use crate::model::FileEntry;

use super::matcher::NameMatcher;

/// One ranked match: an index into the filtered slice plus its score.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FilterHit {
    pub index: usize,
    pub score: u32,
}

/// Rank `items` against `matcher`, optionally keeping only the best `limit`.
pub fn rank_matches<'a, I, S>(
    items: I,
    matcher: &mut NameMatcher,
    limit: Option<usize>,
) -> Vec<FilterHit>
where
    I: IntoIterator<Item = &'a S>,
    S: AsRef<str> + ?Sized + 'a,
{
    let mut hits: Vec<FilterHit> = items
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| {
            matcher
                .score(item.as_ref())
                .map(|score| FilterHit { index, score })
        })
        .collect();
    keep_best(&mut hits, limit);
    sort_hits(&mut hits);
    hits
}

/// Rank `entries` by name, optionally keeping only the best `limit`.
///
/// Names are matched in place: valid UTF-8 is borrowed from the `OsString`
/// (no copy, no allocation per keystroke) and only a non-UTF-8 name pays for a
/// lossy view.
pub fn filter_entries(
    entries: &[FileEntry],
    matcher: &mut NameMatcher,
    limit: Option<usize>,
) -> Vec<FilterHit> {
    let mut hits: Vec<FilterHit> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            matcher
                .score_os(&entry.name)
                .map(|score| FilterHit { index, score })
        })
        .collect();
    keep_best(&mut hits, limit);
    sort_hits(&mut hits);
    hits
}

/// Total order used for ranking: higher score first, input order as tiebreaker.
fn cmp_hits(a: &FilterHit, b: &FilterHit) -> std::cmp::Ordering {
    b.score.cmp(&a.score).then_with(|| a.index.cmp(&b.index))
}

/// Drop everything but the best `limit` hits before the final sort.
///
/// Partitioning first keeps a 100k-entry listing with a small limit at O(n)
/// instead of sorting every hit just to throw most of them away.
fn keep_best(hits: &mut Vec<FilterHit>, limit: Option<usize>) {
    let Some(limit) = limit else { return };
    if hits.len() <= limit {
        return;
    }
    if limit == 0 {
        hits.clear();
        return;
    }
    hits.select_nth_unstable_by(limit, cmp_hits);
    hits.truncate(limit);
}

fn sort_hits(hits: &mut [FilterHit]) {
    hits.sort_by(cmp_hits);
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use crate::model::{EntryKind, FileEntry, MetaState};

    use super::*;

    fn entry(id: u32, name: &str) -> FileEntry {
        FileEntry {
            id,
            path: PathBuf::from(name),
            name: OsString::from(name),
            kind: EntryKind::File,
            hidden: false,
            readonly: false,
            size: None,
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: MetaState::Ready,
        }
    }

    #[test]
    fn ranks_names_and_reports_original_indices() {
        let entries = vec![
            entry(0, "footnote.txt"),
            entry(1, "note.txt"),
            entry(2, "my-note.txt"),
            entry(3, "unrelated.rs"),
        ];
        let mut matcher = NameMatcher::new("note", true);
        let hits = filter_entries(&entries, &mut matcher, None);
        let indices: Vec<usize> = hits.iter().map(|hit| hit.index).collect();
        assert_eq!(indices, [1, 2, 0]);
    }

    #[test]
    fn limit_keeps_the_best_hits() {
        let entries = vec![entry(0, "note-a"), entry(1, "note"), entry(2, "note-b")];
        let mut matcher = NameMatcher::new("note", true);
        let hits = filter_entries(&entries, &mut matcher, Some(2));
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].index, 1);
    }

    #[test]
    fn generic_items_rank_like_entries() {
        let names = ["zzz", "alpha", "alphabet"];
        let mut matcher = NameMatcher::new("alpha", true);
        let hits = rank_matches(names, &mut matcher, None);
        assert_eq!(hits[0].index, 1);
        assert_eq!(hits[1].index, 2);
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn equal_scores_keep_the_input_order() {
        let entries = vec![entry(0, "note-a"), entry(1, "note-b"), entry(2, "note-c")];
        let mut matcher = NameMatcher::new("note", true);
        let hits = filter_entries(&entries, &mut matcher, None);
        let indices: Vec<usize> = hits.iter().map(|hit| hit.index).collect();
        assert_eq!(indices, [0, 1, 2]);
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_names_do_not_panic() {
        use std::os::unix::ffi::OsStrExt;

        let mut weird = entry(0, "placeholder");
        weird.name = OsString::from(std::ffi::OsStr::from_bytes(b"caf\xe9.txt"));
        let mut matcher = NameMatcher::new("caf", true);
        let hits = filter_entries(&[weird], &mut matcher, None);
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn empty_query_yields_no_hits() {
        let entries = vec![entry(0, "anything")];
        let mut matcher = NameMatcher::new("", true);
        assert!(filter_entries(&entries, &mut matcher, None).is_empty());
    }

    #[test]
    fn limit_zero_yields_no_hits() {
        let entries = vec![entry(0, "note")];
        let mut matcher = NameMatcher::new("note", true);
        assert!(filter_entries(&entries, &mut matcher, Some(0)).is_empty());
    }

    #[test]
    fn limit_above_the_number_of_matches_keeps_all() {
        let entries = vec![entry(0, "note-a"), entry(1, "note-b")];
        let mut matcher = NameMatcher::new("note", true);
        let hits = filter_entries(&entries, &mut matcher, Some(50));
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn partition_limit_keeps_the_best_hits_ranked() {
        let entries = vec![
            entry(0, "footnote"),
            entry(1, "note"),
            entry(2, "my-note"),
            entry(3, "notes"),
            entry(4, "unrelated"),
        ];
        let mut matcher = NameMatcher::new("note", true);
        let hits = filter_entries(&entries, &mut matcher, Some(3));
        let indices: Vec<usize> = hits.iter().map(|hit| hit.index).collect();
        assert_eq!(indices, [1, 3, 2]);
        assert!(hits.windows(2).all(|pair| pair[0].score >= pair[1].score));
    }

    use proptest::prelude::*;

    proptest! {
        /// Whatever the input, a limited ranking stays within the limit and
        /// keeps a total order (score desc, input index asc).
        #[test]
        fn limited_rankings_are_bounded_and_ordered(
            names in prop::collection::vec("[a-zA-Z0-9._-]{0,16}", 0..40),
            limit in 0usize..16,
        ) {
            let mut matcher = NameMatcher::new("a", false);
            let hits = rank_matches(names.iter().map(String::as_str), &mut matcher, Some(limit));
            let ordered = hits.windows(2).all(|pair| {
                pair[0].score > pair[1].score
                    || (pair[0].score == pair[1].score && pair[0].index < pair[1].index)
            });
            prop_assert!(hits.len() <= limit);
            prop_assert!(ordered);
        }
    }
}
