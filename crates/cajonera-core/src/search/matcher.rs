//! Filename matching and ranking.
//!
//! Tiers, best first: exact > prefix > word boundary > substring > subsequence.
//! Matching is case-insensitive by default; with smart case enabled a query that
//! contains an uppercase character is matched case-sensitively instead. Case
//! folding is a simple Unicode lowercase (no locale-specific rules).
//!
//! Exact/prefix/substring/word-boundary tests are plain string operations so the
//! common path stays allocation-free for ASCII names. The fuzzy subsequence
//! fallback is delegated to `nucleo-matcher`, which also provides normalized
//! scoring.

use std::ffi::OsStr;

use nucleo_matcher::Utf32Str;
use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization};
use nucleo_matcher::{Config, Matcher};

/// Ranking tier of one candidate. Higher is better.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum MatchTier {
    Subsequence = 1,
    Substring = 2,
    WordBoundary = 3,
    Prefix = 4,
    Exact = 5,
}

impl MatchTier {
    const fn bits(self) -> u32 {
        self as u32
    }
}

/// Tier in the top byte, within-tier subscore below it.
const fn score_of(tier: MatchTier, sub: u32) -> u32 {
    (tier.bits() << 24) | (sub & 0x00FF_FFFF)
}

/// Within-tier subscore: shorter names and earlier matches rank higher.
const fn subscore(name_len: u32, position: u32) -> u32 {
    let len = if name_len > 0xFFFF { 0xFFFF } else { name_len };
    let pos = if position > 0xFF { 0xFF } else { position };
    ((0xFFFF - len) << 8) | (0xFF - pos)
}

/// Convenience wrapper for one-off matches. Reuse [`NameMatcher`] when matching
/// many names: it keeps the `nucleo` scratch memory and the parsed query.
pub fn match_score(name: &str, query: &str, smart_case: bool) -> Option<u32> {
    NameMatcher::new(query, smart_case).score(name)
}

/// One parsed query, reusable across a whole listing or a whole search walk.
pub struct NameMatcher {
    query: String,
    needle_lower: String,
    case_sensitive: bool,
    fuzzy: Atom,
    matcher: Matcher,
    utf32_buf: Vec<char>,
}

impl NameMatcher {
    pub fn new(query: &str, smart_case: bool) -> Self {
        let query = query.trim();
        let case_sensitive = smart_case && query.chars().any(char::is_uppercase);
        let mut config = Config::DEFAULT;
        config.ignore_case = !case_sensitive;
        let fuzzy = Atom::new(
            query,
            if case_sensitive {
                CaseMatching::Respect
            } else {
                CaseMatching::Ignore
            },
            Normalization::Smart,
            AtomKind::Fuzzy,
            false,
        );
        Self {
            query: query.to_owned(),
            needle_lower: query.to_lowercase(),
            case_sensitive,
            fuzzy,
            matcher: Matcher::new(config),
            utf32_buf: Vec::new(),
        }
    }

    pub fn query(&self) -> &str {
        &self.query
    }

    /// True when the query has no characters: nothing matches.
    pub fn is_empty(&self) -> bool {
        self.query.is_empty()
    }

    /// True when smart case decided this query is case-sensitive.
    pub fn is_case_sensitive(&self) -> bool {
        self.case_sensitive
    }

    /// Rank `name` against the query, or `None` when it does not match.
    pub fn score(&mut self, name: &str) -> Option<u32> {
        if self.query.is_empty() {
            return None;
        }
        // For ASCII both literal and fuzzy matches require the first byte.
        // Slice::contains uses a vectorized byte search on supported CPUs.
        let ascii = name.is_ascii();
        if ascii && self.query.is_ascii() {
            let first = self.query.as_bytes()[0];
            if name.len() < self.query.len()
                || (!name.as_bytes().contains(&first)
                    && (self.case_sensitive
                        || !first.is_ascii_alphabetic()
                        || !name.as_bytes().contains(&(first ^ 0x20))))
            {
                return None;
            }
        }
        // Fold the candidate at most once per attempt. ASCII keeps the
        // allocation-free fast path; a folded copy is only needed when
        // case-insensitive matching meets a non-ASCII name.
        let lower = (!self.case_sensitive && !ascii).then(|| name.to_lowercase());
        // The character count is only needed to build a score, so it is paid
        // once a tier matched instead of on every non-matching name.
        if self.eq_fold(name, lower.as_deref()) {
            return Some(score_of(MatchTier::Exact, subscore(char_len(name), 0)));
        }
        if self.starts_with_fold(name, lower.as_deref()) {
            return Some(score_of(MatchTier::Prefix, subscore(char_len(name), 0)));
        }
        if let Some(pos) = self.find_fold(name, lower.as_deref()) {
            let boundary = if is_word_boundary(name, pos) {
                Some(pos)
            } else {
                self.find_word_boundary(name, lower.as_deref())
            };
            let tier = if boundary.is_some() {
                MatchTier::WordBoundary
            } else {
                MatchTier::Substring
            };
            return Some(score_of(
                tier,
                subscore(char_len(name), u32::try_from(pos).unwrap_or(u32::MAX)),
            ));
        }
        // No literal subsequence: let nucleo decide and score the fuzzy match.
        let hay = Utf32Str::new(name, &mut self.utf32_buf);
        let score = self.fuzzy.score(hay, &mut self.matcher)?;
        Some(score_of(MatchTier::Subsequence, u32::from(score)))
    }

    /// Match an OS string, borrowing when it is valid UTF-8 and falling back to
    /// a lossy view only for non-UTF-8 names.
    pub fn score_os(&mut self, name: &OsStr) -> Option<u32> {
        match name.to_str() {
            Some(name) => self.score(name),
            None => self.score(&name.to_string_lossy()),
        }
    }

    fn eq_fold(&self, name: &str, lower: Option<&str>) -> bool {
        if self.case_sensitive {
            name == self.query
        } else if let Some(lower) = lower {
            lower == self.needle_lower
        } else {
            name.eq_ignore_ascii_case(&self.query)
        }
    }

    fn starts_with_fold(&self, name: &str, lower: Option<&str>) -> bool {
        if self.case_sensitive {
            name.starts_with(&self.query)
        } else if let Some(lower) = lower {
            lower.starts_with(&self.needle_lower)
        } else {
            name.get(..self.query.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&self.query))
        }
    }

    fn find_fold(&self, name: &str, lower: Option<&str>) -> Option<usize> {
        find(
            name,
            &self.query,
            &self.needle_lower,
            self.case_sensitive,
            lower,
        )
    }

    /// First occurrence that starts a word, if any.
    ///
    /// Case folding can change byte offsets (e.g. `İ` expands to `i` plus a
    /// combining dot), so a non-boundary offset advances to the next original
    /// char instead of aborting the scan.
    fn find_word_boundary(&self, name: &str, lower: Option<&str>) -> Option<usize> {
        let mut offset = 0;
        let mut lower = lower;
        while offset < name.len() {
            let rest = &name[offset..];
            let rel = find(
                rest,
                &self.query,
                &self.needle_lower,
                self.case_sensitive,
                lower,
            )?;
            let pos = offset + rel;
            if name.is_char_boundary(pos) && is_word_boundary(name, pos) {
                return Some(pos);
            }
            offset = next_char_boundary(name, pos)?;
            // The folded copy was made for the whole name; it no longer lines
            // up with `rest` after advancing.
            lower = None;
        }
        None
    }
}

/// Character count capped at `u16::MAX`, as used by the within-tier subscore.
fn char_len(name: &str) -> u32 {
    name.chars().count().min(0xFFFF) as u32
}

/// Byte offset just past the char containing `pos`.
fn next_char_boundary(name: &str, pos: usize) -> Option<usize> {
    let mut pos = pos.min(name.len());
    while pos < name.len() && !name.is_char_boundary(pos) {
        pos += 1;
    }
    let current = name[pos..].chars().next()?;
    Some(pos + current.len_utf8())
}

/// Case-aware substring search. ASCII stays byte-wise and allocation-free;
/// non-ASCII falls back to a lowercased copy.
fn find(
    hay: &str,
    needle: &str,
    needle_lower: &str,
    case_sensitive: bool,
    lower: Option<&str>,
) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if case_sensitive {
        if hay.is_ascii() && needle.is_ascii() {
            find_bytes(hay.as_bytes(), needle.as_bytes(), false)
        } else {
            hay.find(needle)
        }
    } else if let Some(lower) = lower {
        lower.find(needle_lower)
    } else if hay.is_ascii() && needle.is_ascii() {
        find_bytes(hay.as_bytes(), needle.as_bytes(), true)
    } else {
        hay.to_lowercase().find(needle_lower)
    }
}

fn find_bytes(hay: &[u8], needle: &[u8], ignore_case: bool) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|window| {
        if ignore_case {
            window[0].eq_ignore_ascii_case(&needle[0])
                && window[1..].eq_ignore_ascii_case(&needle[1..])
        } else {
            window == needle
        }
    })
}

/// True when a match starting at `pos` begins a word: start of the name, after a
/// non-alphanumeric separator, or a camelCase hump.
fn is_word_boundary(name: &str, pos: usize) -> bool {
    if pos == 0 {
        return true;
    }
    if !name.is_char_boundary(pos) {
        return false;
    }
    let prev = name[..pos].chars().next_back();
    let current = name[pos..].chars().next();
    match (prev, current) {
        (Some(prev), Some(current)) => {
            !prev.is_alphanumeric() || (prev.is_lowercase() && current.is_uppercase())
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranked(query: &str, names: &[&str]) -> Vec<String> {
        let mut matcher = NameMatcher::new(query, true);
        let mut scored: Vec<(u32, String)> = names
            .iter()
            .filter_map(|name| matcher.score(name).map(|score| (score, (*name).to_owned())))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        scored.into_iter().map(|(_, name)| name).collect()
    }

    #[test]
    fn tiers_rank_exact_prefix_word_substring_subsequence() {
        let order = ranked("note", &["n_o_t_e", "footnote", "my-note", "notes", "note"]);
        assert_eq!(order, ["note", "notes", "my-note", "footnote", "n_o_t_e"]);
    }

    #[test]
    fn exact_beats_prefix_and_word_beats_substring() {
        let exact = match_score("readme", "readme", true).unwrap();
        let prefix = match_score("readme-old", "readme", true).unwrap();
        let word = match_score("my-readme", "readme", true).unwrap();
        let substring = match_score("xreadmex", "readme", true).unwrap();
        let subsequence = match_score("r_e_a_d_m_e", "readme", true).unwrap();
        assert!(exact > prefix);
        assert!(prefix > word);
        assert!(word > substring);
        assert!(substring > subsequence);
    }

    #[test]
    fn smart_case_is_insensitive_until_the_query_has_uppercase() {
        assert!(match_score("README", "read", true).is_some());
        assert!(match_score("README", "Read", true).is_none());
        assert!(match_score("README", "Read", false).is_some());
        assert!(match_score("readme", "READ", true).is_none());
    }

    #[test]
    fn unicode_names_match_after_case_folding() {
        assert!(match_score("Документы", "докум", true).is_some());
        assert!(match_score("Ärger", "ärg", true).is_some());
        assert!(match_score("Ñandú.txt", "ñand", true).is_some());
        assert!(match_score("ñandú.txt", "ÑAND", true).is_none());
        assert!(match_score("文件管理器", "管理", true).is_some());
    }

    #[test]
    fn word_boundaries_include_separators_and_camel_case() {
        assert!(is_word_boundary("my-note", 3));
        assert!(is_word_boundary("my_note", 3));
        assert!(is_word_boundary("MyNote", 2));
        assert!(!is_word_boundary("footnote", 4));
        assert!(is_word_boundary("note", 0));
    }

    #[test]
    fn unicode_case_expansion_is_safe() {
        assert!(match_score("İstanbul", "stanbul", true).is_some());
        assert!(match_score("İstanbul", "istanbul", true).is_some());
    }

    #[test]
    fn empty_query_matches_nothing() {
        assert_eq!(match_score("anything", "", true), None);
        assert_eq!(match_score("anything", "   ", true), None);
    }

    #[test]
    fn shorter_names_rank_higher_within_a_tier() {
        let short = match_score("note.txt", "note", true).unwrap();
        let long = match_score("note-with-a-long-suffix.txt", "note", true).unwrap();
        assert!(short > long);
    }

    #[test]
    fn multibyte_prefix_and_substring_match() {
        let prefix = match_score("äöü.txt", "äö", true).unwrap();
        assert_eq!(prefix >> 24, MatchTier::Prefix as u32);
        let substring = match_score("xäöü", "äö", true).unwrap();
        assert_eq!(substring >> 24, MatchTier::Substring as u32);
        let cjk = match_score("文件管理器", "文件", true).unwrap();
        assert_eq!(cjk >> 24, MatchTier::Prefix as u32);
    }

    #[test]
    fn query_longer_than_the_name_does_not_match() {
        assert_eq!(match_score("ab", "abcdef", true), None);
        assert_eq!(match_score("ä", "äöü", true), None);
    }

    #[test]
    fn very_long_names_cap_the_subscore_without_overflow() {
        let name = "a".repeat(70_000);
        let score = match_score(&name, "a", true).unwrap();
        assert_eq!(score >> 24, MatchTier::Prefix as u32);
    }

    use proptest::prelude::*;

    proptest! {
        /// Arbitrary Unicode names and queries must never panic, whatever the
        /// case folding does to byte offsets.
        #[test]
        fn scoring_arbitrary_unicode_never_panics(
            name in "\\PC{0,40}",
            query in "\\PC{0,10}",
            smart_case in any::<bool>(),
        ) {
            let _ = match_score(&name, &query, smart_case);
        }
    }
}
