//! Minimal shared-mime-info lookup.
//!
//! The full database has XML magic rules and icons; Cajonera only needs the
//! filename globs to put a desktop name on files whose magic bytes are absent or
//! generic. We read `mime/globs2` (and the older `mime/globs`) from the XDG data
//! directories, keep the highest weight per pattern and match case-insensitively
//! with `*`, `?` and `[...]` support.
//!
//! A future upgrade can swap this for the `xdg-mime` crate (not currently in the
//! workspace dependency set); the public surface (`lookup`) is what the classifier
//! consumes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One filename glob from the shared MIME database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glob {
    /// Priority; higher wins.
    pub weight: i32,
    /// MIME type the glob maps to.
    pub mime: String,
    /// Pattern such as `*.tar.gz` or `Makefile`.
    pub pattern: String,
    /// The globs2 `cs` flag: match the pattern case-sensitively.
    pub case_sensitive: bool,
}

/// The filename-glob subset of the shared MIME database.
#[derive(Clone, Debug, Default)]
pub struct SharedMimeDb {
    globs: Vec<Glob>,
}

impl SharedMimeDb {
    /// Load every `mime/globs2`/`mime/globs` from the XDG data directories.
    ///
    /// Returns `None` when no database file exists or nothing parsed (for example on
    /// Windows), so callers can treat the stage as optional. Blocking file I/O: build
    /// it on a worker.
    pub fn from_env() -> Option<Self> {
        let dirs = xdg_data_dirs();
        let db = Self::from_dirs(dirs);
        if db.is_empty() { None } else { Some(db) }
    }

    /// Load the database from an explicit list of XDG data roots, in priority order.
    pub fn from_dirs<I, P>(dirs: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let files = dirs
            .into_iter()
            .flat_map(|dir| {
                let mime = dir.as_ref().join("mime");
                [mime.join("globs2"), mime.join("globs")]
            })
            .collect::<Vec<_>>();
        Self::from_files(files)
    }

    /// Load the database from explicit files, in priority order.
    pub fn from_files<I, P>(files: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let mut merged: Vec<Glob> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();

        for file in files {
            // Lossy on purpose: one stray byte must not discard every glob.
            let Ok(bytes) = std::fs::read(file.as_ref()) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            for glob in parse(&text) {
                match index.get(&glob.pattern) {
                    Some(&at) => {
                        // A later file is lower priority: only a higher weight replaces.
                        if glob.weight > merged[at].weight {
                            merged[at] = glob;
                        }
                    }
                    None => {
                        index.insert(glob.pattern.clone(), merged.len());
                        merged.push(glob);
                    }
                }
            }
        }

        // Stable sort by weight: equal weights keep data-home-first order.
        merged.sort_by_key(|glob| std::cmp::Reverse(glob.weight));
        Self { globs: merged }
    }

    /// Build a database from globs text (tests and fixtures).
    pub fn from_text(text: &str) -> Self {
        let mut globs = parse(text);
        globs.sort_by_key(|glob| std::cmp::Reverse(glob.weight));
        Self { globs }
    }

    /// Number of loaded globs.
    pub fn len(&self) -> usize {
        self.globs.len()
    }

    /// Whether the database is empty.
    pub fn is_empty(&self) -> bool {
        self.globs.is_empty()
    }

    /// The MIME type for a file name, using the highest-weight matching glob.
    pub fn lookup(&self, file_name: &str) -> Option<&str> {
        self.globs
            .iter()
            .find(|glob| glob_matches_with(&glob.pattern, file_name, glob.case_sensitive))
            .map(|glob| glob.mime.as_str())
    }

    /// All globs, highest weight first.
    pub fn globs(&self) -> &[Glob] {
        &self.globs
    }
}

fn xdg_data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    match std::env::var_os("XDG_DATA_HOME") {
        Some(home) if !home.is_empty() => dirs.push(PathBuf::from(home)),
        _ => {
            if let Some(home) = std::env::var_os("HOME") {
                dirs.push(PathBuf::from(home).join(".local").join("share"));
            }
        }
    }
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    dirs.extend(
        data_dirs
            .split(':')
            .filter(|part| !part.is_empty())
            .map(PathBuf::from),
    );
    dirs
}

/// Parse `globs2` (`weight:mime:pattern[:flags]`) or legacy `globs` (`mime:pattern`).
///
/// Malformed lines are skipped. The optional globs2 flags (`cs`) are split off the
/// pattern; unknown suffixes stay part of the pattern (a filename may contain `:`).
pub fn parse(text: &str) -> Vec<Glob> {
    let mut globs = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.splitn(3, ':');
        let first = fields.next().unwrap_or_default();
        match first.parse::<i32>() {
            Ok(weight) => {
                let (Some(mime), Some(field)) = (fields.next(), fields.next()) else {
                    continue;
                };
                let (pattern, case_sensitive) = split_flags(field);
                if mime.is_empty() || pattern.is_empty() {
                    continue;
                }
                globs.push(Glob {
                    weight,
                    mime: mime.to_owned(),
                    pattern: pattern.to_owned(),
                    case_sensitive,
                });
            }
            Err(_) => {
                // Legacy globs file: mime:pattern, default weight.
                let Some(pattern) = fields.next() else {
                    continue;
                };
                if first.is_empty() || pattern.is_empty() {
                    continue;
                }
                globs.push(Glob {
                    weight: 50,
                    mime: first.to_owned(),
                    pattern: pattern.to_owned(),
                    case_sensitive: false,
                });
            }
        }
    }
    globs
}

/// Split the globs2 flags suffix (`:cs`) from a pattern field.
///
/// Only the flags defined by the shared-mime-info spec are recognized, so a
/// pattern that legitimately contains `:` is left untouched.
fn split_flags(field: &str) -> (&str, bool) {
    if let Some((pattern, flags)) = field.rsplit_once(':') {
        let mut case_sensitive = false;
        let mut known = !flags.is_empty();
        for flag in flags.split(',') {
            match flag {
                "cs" => case_sensitive = true,
                _ => {
                    known = false;
                    break;
                }
            }
        }
        if known {
            return (pattern, case_sensitive);
        }
    }
    (field, false)
}

/// Match one shared-mime-info glob against a file name (case-insensitive).
///
/// Supported syntax: `*` (any run), `?` (one character) and `[...]` classes with
/// ranges and `!`/`^` negation. Other characters match literally.
pub fn glob_matches(pattern: &str, name: &str) -> bool {
    glob_matches_with(pattern, name, false)
}

/// Like [`glob_matches`], but honoring the globs2 `cs` (case-sensitive) flag.
pub fn glob_matches_with(pattern: &str, name: &str, case_sensitive: bool) -> bool {
    let pattern: Vec<char> = if case_sensitive {
        pattern.chars().collect()
    } else {
        pattern.chars().flat_map(char::to_lowercase).collect()
    };
    let name: Vec<char> = if case_sensitive {
        name.chars().collect()
    } else {
        name.chars().flat_map(char::to_lowercase).collect()
    };
    wildcard_match(&pattern, &name)
}

/// Iterative wildcard match with backtracking on `*`.
///
/// Linear in memory and O(pattern * name) in the worst case: a pathological
/// pattern full of stars cannot cause exponential recursion.
fn wildcard_match(pattern: &[char], name: &[char]) -> bool {
    let mut p = 0;
    let mut n = 0;
    // Last star seen and the name position it currently absorbs.
    let mut star: Option<(usize, usize)> = None;

    while n < name.len() {
        if pattern.get(p) == Some(&'*') {
            star = Some((p + 1, n));
            p += 1;
            continue;
        }
        if let Some(consumed) = match_one(pattern, p, name[n]) {
            p += consumed;
            n += 1;
            continue;
        }
        match star {
            Some((star_p, star_n)) => {
                // Let the star absorb one more character and retry.
                p = star_p;
                n = star_n + 1;
                star = Some((star_p, star_n + 1));
            }
            None => return false,
        }
    }
    while pattern.get(p) == Some(&'*') {
        p += 1;
    }
    p == pattern.len()
}

/// How many pattern characters match `ch` at `p`, or `None` when they do not.
fn match_one(pattern: &[char], p: usize, ch: char) -> Option<usize> {
    match pattern.get(p)? {
        '?' => Some(1),
        '[' => match match_class(&pattern[p..], Some(ch)) {
            Some((true, len)) => Some(len),
            Some((false, _)) => None,
            // Unterminated class: treat '[' literally.
            None => (ch == '[').then_some(1),
        },
        literal if *literal == ch => Some(1),
        _ => None,
    }
}

/// Match `[`...`]` at the start of `pattern` against `ch`.
///
/// Returns the match result and the class length in characters, or `None` when the
/// class is unterminated.
fn match_class(pattern: &[char], ch: Option<char>) -> Option<(bool, usize)> {
    debug_assert_eq!(pattern.first(), Some(&'['));
    let mut index = 1;
    let negated = matches!(pattern.get(index), Some('!' | '^'));
    if negated {
        index += 1;
    }
    let mut matched = false;
    let mut first = true;
    while index < pattern.len() {
        let current = pattern[index];
        if current == ']' && !first {
            let result = if negated { !matched } else { matched };
            return Some((ch.is_some_and(|_| result), index + 1));
        }
        first = false;
        // Range like a-z (but a trailing '-' is literal).
        if index + 2 < pattern.len() && pattern[index + 1] == '-' && pattern[index + 2] != ']' {
            if let Some(ch) = ch
                && pattern[index] <= ch
                && ch <= pattern[index + 2]
            {
                matched = true;
            }
            index += 3;
            continue;
        }
        if ch == Some(current) {
            matched = true;
        }
        index += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn parse_and_match_never_panic(text in ".*", pattern in ".*", name in ".*") {
            let _ = parse(&text);
            let _ = glob_matches(&pattern, &name);
        }
    }

    #[test]
    fn parses_globs2_lines() {
        let globs = parse(
            "# comment\n\n50:application/pdf:*.pdf\n80:image/png:*.png\n50:application/x-desktop:*.desktop\n",
        );
        assert_eq!(globs.len(), 3);
        assert_eq!(
            globs[0],
            Glob {
                weight: 50,
                mime: "application/pdf".to_owned(),
                pattern: "*.pdf".to_owned(),
                case_sensitive: false,
            }
        );
    }

    #[test]
    fn splits_the_case_sensitive_flag_but_keeps_unknown_suffixes() {
        let globs = parse("50:image/png:*.PNG:cs\n50:application/x-colon:*.tar:gz\n");
        assert_eq!(globs[0].pattern, "*.PNG");
        assert!(globs[0].case_sensitive);
        // "gz" is not a known flag: the colon stays part of the pattern.
        assert_eq!(globs[1].pattern, "*.tar:gz");
        assert!(!globs[1].case_sensitive);
    }

    #[test]
    fn case_sensitive_globs_respect_the_flag() {
        let db = SharedMimeDb::from_text("50:image/png:*.PNG:cs\n60:image/jpeg:*.JPG\n");
        assert_eq!(db.lookup("photo.PNG"), Some("image/png"));
        assert_eq!(db.lookup("photo.png"), None);
        // Without the flag matching stays case-insensitive.
        assert_eq!(db.lookup("photo.jpg"), Some("image/jpeg"));
    }

    #[test]
    fn parses_legacy_globs() {
        let globs = parse("text/plain:*.txt\n");
        assert_eq!(globs[0].weight, 50);
        assert_eq!(globs[0].mime, "text/plain");
    }

    #[test]
    fn ignores_malformed_lines() {
        assert!(parse("not-a-glob\n50:only-two\n:*.x\n50::*.y\n").is_empty());
    }

    #[test]
    fn highest_weight_wins() {
        let db = SharedMimeDb::from_text("50:application/x-a:*.foo\n80:application/x-b:*.foo\n");
        assert_eq!(db.lookup("thing.foo"), Some("application/x-b"));
    }

    #[test]
    fn matches_multi_dot_suffixes() {
        let db = SharedMimeDb::from_text("50:application/x-tar:*.tar.gz\n");
        assert_eq!(db.lookup("archive.tar.gz"), Some("application/x-tar"));
        assert_eq!(db.lookup("archive.gz"), None);
    }

    #[test]
    fn matches_literal_names_and_case_insensitively() {
        let db =
            SharedMimeDb::from_text("50:application/x-makefile:Makefile\n60:image/png:*.PNG\n");
        assert_eq!(db.lookup("Makefile"), Some("application/x-makefile"));
        assert_eq!(db.lookup("photo.png"), Some("image/png"));
    }

    #[test]
    fn wildcard_and_question_mark() {
        assert!(glob_matches("*.txt", "a.txt"));
        assert!(glob_matches("file?.log", "file1.log"));
        assert!(!glob_matches("file?.log", "file10.log"));
        assert!(glob_matches("*", "anything"));
        assert!(!glob_matches("*.txt", "a.md"));
    }

    #[test]
    fn pathological_star_patterns_terminate() {
        // Exponential backtracking would make this unusable; O(n*m) stays instant.
        let pattern = "*a*a*a*a*a*a*a*a*a*a*b";
        let name = "a".repeat(64);
        assert!(!glob_matches(pattern, &name));
        assert!(glob_matches("*a*a*a*b", &format!("{}b", "a".repeat(30))));
    }

    #[test]
    fn character_classes() {
        assert!(glob_matches("file[0-9].txt", "file7.txt"));
        assert!(!glob_matches("file[0-9].txt", "filex.txt"));
        assert!(glob_matches("file[!0-9].txt", "filex.txt"));
        assert!(glob_matches("[abc]*", "banana"));
        // Unterminated class is literal.
        assert!(glob_matches("[abc", "[abc"));
    }

    #[test]
    fn higher_priority_file_wins_on_equal_weight() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home/mime");
        let system = dir.path().join("system/mime");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&system).unwrap();
        std::fs::write(home.join("globs2"), "50:application/x-home:*.foo\n").unwrap();
        std::fs::write(system.join("globs2"), "50:application/x-system:*.foo\n").unwrap();

        let db = SharedMimeDb::from_dirs([dir.path().join("home"), dir.path().join("system")]);
        assert_eq!(db.lookup("x.foo"), Some("application/x-home"));
    }
}
