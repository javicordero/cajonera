//! The order of the results, with what is opened most first.
//!
//! Scanning the index knows nothing about use. The few files and folders of the
//! [`UsageLog`] are looked up in it once ([`find_used`]), matched on their own in each
//! query and merged with the best matches of the scan, so use costs the scan nothing and
//! something used shows even when hundreds of names match better.
//!
//! The rules, which [`points`] holds:
//!
//! - Between matches of the same kind, used ones go first and by weight.
//! - A habit, meaning more than two recent uses, also passes the next better kind of match.
//! - Nothing passes an exact name, and letters scattered over a name never pass a name that
//!   contains what was typed.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use crate::search::matcher::{MatchTier, NameMatcher};
use crate::usage::{UsageLog, unix_now};

use super::scan::normalize_compare_key;
use super::segment::{Entry, Listing, Segment, path_key};
use super::{GlobalHit, SegmentQuery, Tier, compute_char_mask};

/// Something used, as the index has it. It stands alone, so using it reads no segment.
struct UsedEntry {
    /// Its segment and entry.
    id: (usize, u32),
    entry: Entry<'static>,
    listing: Listing,
    name: String,
    path: PathBuf,
    /// When it was looked up. It hardly changes while the search is open.
    weight: f64,
}

/// The used entries of one index and one log.
pub(super) struct UsedEntries {
    log: Arc<UsageLog>,
    /// Checksums of the segments, which identify their contents.
    segments: Vec<u64>,
    entries: Vec<UsedEntry>,
}

impl UsedEntries {
    pub fn find(segments: &[Arc<Segment>], log: &Arc<UsageLog>) -> Self {
        Self {
            log: Arc::clone(log),
            segments: segments.iter().map(|segment| segment.meta_sum()).collect(),
            entries: find_used(segments, log),
        }
    }

    pub fn is_for(&self, segments: &[Arc<Segment>], log: &Arc<UsageLog>) -> bool {
        let sums = segments.iter().map(|segment| segment.meta_sum());
        Arc::ptr_eq(&self.log, log) && self.segments.iter().copied().eq(sums)
    }

    pub fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.entries.iter().map(|used| &used.path)
    }
}

/// Look up the paths of `log`. What the index does not have, because it is gone or was
/// never indexed, is left out.
fn find_used(segments: &[Arc<Segment>], log: &UsageLog) -> Vec<UsedEntry> {
    let mut wanted: HashMap<u64, Vec<(u64, &str, f64)>> = HashMap::new();
    for (path, weight) in log.weights(unix_now()) {
        let name = path.file_name().and_then(|name| name.to_str());
        if let (Some(dir), Some(name)) = (path.parent(), name) {
            let mask = compute_char_mask(name.as_bytes());
            let names = wanted.entry(path_key(dir)).or_default();
            names.push((mask, name, weight));
        }
    }
    if wanted.is_empty() {
        return Vec::new();
    }
    // As in `path_key`: the same file can reach us with other letter case.
    let same = |a: &str, b: &str| match cfg!(windows) {
        true => a.eq_ignore_ascii_case(b),
        false => a == b,
    };
    let found = crate::batch::filter_map(segments, |index, segment| {
        let keys = segment.dir_keys();
        let mut found = Vec::new();
        for listing in segment.listings() {
            let Some(names) = wanted.get(&keys[listing.dir as usize].0) else {
                continue;
            };
            for (at, entry) in (listing.first_entry..).zip(segment.entries(listing)) {
                let known = names
                    .iter()
                    .find(|(mask, name, _)| *mask == entry.char_mask && same(name, entry.name()));
                if let Some((.., weight)) = known {
                    found.push(UsedEntry {
                        id: (index, at),
                        entry: entry.without_name(),
                        listing,
                        name: entry.name().to_owned(),
                        path: segment.path(listing, entry.name()),
                        weight: *weight,
                    });
                }
            }
        }
        Some(found)
    });
    found.into_iter().flatten().collect()
}

/// How a match counts before looking at anything else. A match of a better kind is worth
/// 1000 points more, use at most 1500, and the gaps keep what no use can pass.
fn points(score: u32, exact: bool, weight: f64) -> u32 {
    let kind = match score >> 24 {
        _ if exact => 6000,
        5.. => 6000,
        4 => 4000,
        3 => 3000,
        2 => 2000,
        _ => 0,
    };
    // One use is 750 points and two are 1000, which is not enough to pass a better kind.
    let habit = match weight > 0.0 {
        true => ((1500.0 * weight / (weight + 1.0)) as u32).max(1),
        false => 0,
    };
    kind + habit
}

/// Collects the results of one query, each with its [`points`].
struct Ranker<'a> {
    query: &'a SegmentQuery<'a>,
    text: &'a str,
    /// The folder on screen, as [`normalize_compare_key`] writes it.
    active: Option<&'a str>,
    matchers: Vec<NameMatcher>,
    /// Matches the whole text, which can be a name with spaces.
    whole: NameMatcher,
    ranked: Vec<(u32, GlobalHit)>,
}

impl Ranker<'_> {
    fn add(
        &mut self,
        entry: Entry,
        listing: Listing,
        name: &str,
        weight: f64,
        path: impl FnOnce() -> PathBuf,
    ) {
        let query = self.query;
        let (score, exact, path) = if query.is_path_query {
            let path = path();
            let slashed = path.to_string_lossy().replace('\\', "/");
            let score = query.score(&mut self.matchers, name, || &slashed);
            let exact = ends_with_path(&slashed, self.text, query.smart_case);
            (score, exact, path)
        } else {
            let score = query.score(&mut self.matchers, name, || "");
            if score.is_none() {
                return;
            }
            let whole = self.whole.score(name);
            let exact = whole.is_some_and(|score| score >> 24 == MatchTier::Exact as u32);
            (score, exact, path())
        };
        let Some(score) = score else { return };
        let points = points(score, exact, weight);
        let mut score = place_score(score, listing);
        // Proximity boost if inside the active folder.
        if let Some(active) = self.active
            && normalize_compare_key(&path).starts_with(active)
        {
            score = score.saturating_add(4_000);
        }
        let hit = GlobalHit {
            path,
            name: name.into(),
            kind: entry.kind(),
            score,
        };
        self.ranked.push((points, hit));
    }

    fn finish(mut self) -> Vec<GlobalHit> {
        self.ranked
            .sort_unstable_by(|(a_points, a), (b_points, b)| {
                (b_points, b.score)
                    .cmp(&(a_points, a.score))
                    .then_with(|| a.path.as_os_str().len().cmp(&b.path.as_os_str().len()))
                    .then_with(|| a.path.cmp(&b.path))
            });
        self.ranked.truncate(self.query.limit);
        self.ranked.into_iter().map(|(_, hit)| hit).collect()
    }
}

impl SegmentQuery<'_> {
    /// Merge the `best` entries of the scan with the used ones that match `text`, which is
    /// what the tokens of this query come from.
    pub(super) fn rank(
        &self,
        text: &str,
        active: Option<&str>,
        segments: &[Arc<Segment>],
        best: impl Iterator<Item = (usize, u32)>,
        used: Option<&UsedEntries>,
    ) -> Vec<GlobalHit> {
        let mut ranker = Ranker {
            query: self,
            text,
            active,
            matchers: self.matchers(),
            whole: NameMatcher::new(text, self.smart_case),
            ranked: Vec::with_capacity(self.limit * 2),
        };
        let mut known = HashSet::new();
        for used in used.map_or(&[][..], |used| &used.entries) {
            if self.admits(used.entry) {
                known.insert(used.id);
                ranker.add(used.entry, used.listing, &used.name, used.weight, || {
                    used.path.clone()
                });
            }
        }
        for (index, at) in best.filter(|id| !known.contains(id)) {
            let segment = &segments[index];
            if let Some((listing, entry)) = segment.locate(at) {
                let name = entry.name();
                ranker.add(entry, listing, name, 0.0, || segment.path(listing, name));
            }
        }
        ranker.finish()
    }

    /// With nothing typed: what is used, by weight, except the folder on screen. The second
    /// value counts all of it.
    pub(super) fn most_used(
        &self,
        used: &UsedEntries,
        active: Option<&str>,
    ) -> (Vec<GlobalHit>, u64) {
        let elsewhere =
            |path: &PathBuf| active.is_none_or(|active| normalize_compare_key(path) != active);
        let mut used: Vec<&UsedEntry> = used
            .entries
            .iter()
            .filter(|used| self.admits(used.entry) && elsewhere(&used.path))
            .collect();
        used.sort_unstable_by(|a, b| {
            let weight = b.weight.total_cmp(&a.weight);
            weight.then_with(|| a.path.cmp(&b.path))
        });
        let total = used.len() as u64;
        used.truncate(self.limit);
        let hit = |used: &UsedEntry| GlobalHit {
            path: used.path.clone(),
            name: used.name.as_str().into(),
            kind: used.entry.kind(),
            score: 0,
        };
        (used.into_iter().map(hit).collect(), total)
    }
}

/// Personal folders and shallow places win between otherwise equal matches.
#[inline]
pub(super) fn place_score(score: u32, listing: Listing) -> u32 {
    let bonus = if listing.tier == Tier::Cold { 0 } else { 2_048 };
    let penalty = u32::from(listing.depth.min(32)) * 32;
    score.saturating_add(bonus).saturating_sub(penalty)
}

/// Whether `text` is all of `path` or its last names, written in full.
fn ends_with_path(path: &str, text: &str, smart_case: bool) -> bool {
    let case_sensitive = smart_case && text.chars().any(char::is_uppercase);
    let rest = if case_sensitive {
        path.strip_suffix(text).map(str::to_owned)
    } else {
        let lower = path.to_lowercase();
        lower.strip_suffix(&text.to_lowercase()).map(str::to_owned)
    };
    rest.is_some_and(|rest| rest.is_empty() || rest.ends_with('/') || text.starts_with('/'))
}
