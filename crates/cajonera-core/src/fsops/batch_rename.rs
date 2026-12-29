//! Pure, testable batch rename engine: template expansion, find/replace, case
//! transformation, live preview and conflict/name validation.
//!
//! This module does not mutate the filesystem. Previewing works purely in memory from
//! entry metadata and known sibling names so the UI thread never blocks on IO.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::model::FileEntry;

use super::create::{NameError, validate_name};

/// Case transformation applied to the generated name (or stem when extension is excluded).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CaseTransform {
    #[default]
    Unchanged,
    Lowercase,
    Uppercase,
    TitleCase,
}

/// Complete specification of a batch rename transformation.
///
/// Stages run in order:
/// 1. **Template** expansion (`{name}`, `{ext}`, `{orig}`, `{n}`, `{n:W}`, `{date}`, `{time}`, `{parent}`).
/// 2. **Find & Replace** (literal text, case-sensitive or insensitive, stem-only or full name).
/// 3. **Case transformation** (unchanged, lowercase, uppercase, title case).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BatchRenameSpec {
    /// Template string. Empty or `"{orig}"` preserves the original name as the starting point.
    pub template: String,
    /// Starting value for `{n}` / `{n:W}` counters.
    pub counter_start: i64,
    /// Step added to the counter for each subsequent entry.
    pub counter_step: i64,
    /// Default zero-padding width for `{n}` when no explicit `:W` width is given.
    pub counter_padding: usize,
    /// Literal text to search for (empty disables find & replace).
    pub find: String,
    /// Replacement text for each match of `find`.
    pub replace: String,
    /// Whether `find` matches case-sensitively.
    pub case_sensitive: bool,
    /// Whether find/replace and case transformation also affect the file extension.
    pub include_extension: bool,
    /// Case transformation applied after find & replace.
    pub case_transform: CaseTransform,
}

impl Default for BatchRenameSpec {
    fn default() -> Self {
        Self {
            template: "{orig}".to_owned(),
            counter_start: 1,
            counter_step: 1,
            counter_padding: 1,
            find: String::new(),
            replace: String::new(),
            case_sensitive: false,
            include_extension: false,
            case_transform: CaseTransform::Unchanged,
        }
    }
}

/// One input item to the batch rename engine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BatchRenameEntry {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub is_dir: bool,
}

impl BatchRenameEntry {
    /// Build from an already-loaded [`FileEntry`] without touching the filesystem.
    pub fn from_file_entry(entry: &FileEntry) -> Self {
        Self {
            path: entry.path.clone(),
            modified: entry.modified,
            is_dir: entry.kind.is_dir(),
        }
    }
}

/// Names already taken in each folder of a batch.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SiblingNames(HashMap<PathBuf, HashSet<String>>);

impl SiblingNames {
    pub fn add(&mut self, folder: &Path, name: &OsStr) {
        let name = normalize_name(&name.to_string_lossy(), CASE_INSENSITIVE);
        match self.0.get_mut(folder) {
            Some(names) => {
                names.insert(name);
            }
            None => {
                self.0.insert(folder.to_path_buf(), HashSet::from([name]));
            }
        }
    }

    /// Read the folders from disk: a listing leaves hidden entries out, and the results of a
    /// search know nothing about their neighbours. Blocks; keep it off the UI thread. A folder
    /// that cannot be read adds nothing: the operation checks every name again.
    pub fn read(folders: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut names = Self::default();
        for folder in folders {
            for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
                names.add(&folder, &entry.file_name());
            }
        }
        names
    }

    /// Add what `other` knows.
    pub fn merge(&mut self, other: Self) {
        for (folder, names) in other.0 {
            self.0.entry(folder).or_default().extend(names);
        }
    }

    fn has(&self, folder: &Path, normalized: &str) -> bool {
        self.0
            .get(folder)
            .is_some_and(|names| names.contains(normalized))
    }
}

/// Whether two names that differ only in case are the same entry here.
const CASE_INSENSITIVE: bool = cfg!(any(windows, target_os = "macos"));

/// Validation status of one entry in a [`BatchRenamePreview`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BatchRenameStatus {
    /// Resulting name is identical to the original name.
    Unchanged,
    /// Valid, changed, and conflict-free.
    Ready,
    /// Resulting name violates platform filename rules (§4.2).
    InvalidName(NameError),
    /// Two or more items in this batch map to the same destination path.
    CollisionInBatch,
    /// Destination path already exists on disk and is not being renamed away in this batch.
    CollisionOnDisk,
    /// The entry is inside another folder of the batch, whose new name would change its path.
    InsideRenamed,
}

impl BatchRenameStatus {
    pub fn is_error(&self) -> bool {
        matches!(
            self,
            Self::InvalidName(_)
                | Self::CollisionInBatch
                | Self::CollisionOnDisk
                | Self::InsideRenamed
        )
    }

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }
}

/// One row of the live batch rename preview.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BatchRenameItem {
    pub source: PathBuf,
    pub original_name: String,
    pub new_name: String,
    pub target: PathBuf,
    pub status: BatchRenameStatus,
}

/// Result of previewing a [`BatchRenameSpec`] over a list of entries.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BatchRenamePreview {
    pub items: Vec<BatchRenameItem>,
}

impl BatchRenamePreview {
    /// Number of entries whose name will change (valid and ready).
    pub fn changed_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| item.status.is_ready())
            .count()
    }

    /// Number of entries with validation or collision errors.
    pub fn error_count(&self) -> usize {
        self.items
            .iter()
            .filter(|item| item.status.is_error())
            .count()
    }

    /// Whether the batch is safe and non-empty to apply.
    pub fn can_apply(&self) -> bool {
        self.error_count() == 0 && self.changed_count() > 0
    }

    /// `(source, target)` pairs for every ready item in order.
    pub fn pairs(&self) -> Vec<(PathBuf, PathBuf)> {
        self.items
            .iter()
            .filter(|item| item.status.is_ready())
            .map(|item| (item.source.clone(), item.target.clone()))
            .collect()
    }
}

/// Compute a live preview purely in memory, with dates in the local timezone.
pub fn preview_batch_rename(
    entries: &[BatchRenameEntry],
    siblings: &SiblingNames,
    spec: &BatchRenameSpec,
) -> BatchRenamePreview {
    preview_batch_rename_in_tz(entries, siblings, spec, &TimeZone::system())
}

fn preview_batch_rename_in_tz(
    entries: &[BatchRenameEntry],
    siblings: &SiblingNames,
    spec: &BatchRenameSpec,
    tz: &TimeZone,
) -> BatchRenamePreview {
    let case_insensitive_fs = CASE_INSENSITIVE;

    // Step 1: compute raw target names and check basic name validity.
    let mut items: Vec<BatchRenameItem> = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let original_name = entry
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parent = entry.path.parent().unwrap_or_else(|| Path::new("."));
        let new_name = transform_name(entry, &original_name, index, spec, tz);
        let target = parent.join(&new_name);

        let status = if new_name == original_name {
            BatchRenameStatus::Unchanged
        } else if let Err(err) = validate_name(OsStr::new(&new_name)) {
            BatchRenameStatus::InvalidName(err)
        } else {
            BatchRenameStatus::Ready
        };

        items.push(BatchRenameItem {
            source: entry.path.clone(),
            original_name,
            new_name,
            target,
            status,
        });
    }

    // Step 2: detect in-batch collisions (including an unchanged entry colliding with a
    // renamed entry that targets its name).
    let mut target_counts: HashMap<PathKey, usize> = HashMap::new();
    for item in &items {
        if !matches!(item.status, BatchRenameStatus::InvalidName(_)) {
            let key = path_key(&item.target, case_insensitive_fs);
            *target_counts.entry(key).or_insert(0) += 1;
        }
    }
    for item in &mut items {
        if matches!(item.status, BatchRenameStatus::InvalidName(_)) {
            continue;
        }
        let key = path_key(&item.target, case_insensitive_fs);
        if target_counts.get(&key).copied().unwrap_or(0) > 1 {
            item.status = BatchRenameStatus::CollisionInBatch;
        }
    }

    // Step 3: build the set of source paths that are actively moving away (or being renamed
    // in place) so swaps (`a -> b`, `b -> a`) and chains (`a -> b`, `b -> c`) are not flagged
    // as collisions on disk.
    let moving_sources: HashSet<PathKey> = items
        .iter()
        .filter(|item| matches!(item.status, BatchRenameStatus::Ready))
        .map(|item| path_key(&item.source, case_insensitive_fs))
        .collect();

    // Step 4: detect collisions against existing files on disk outside the moving set.
    for item in &mut items {
        if !matches!(item.status, BatchRenameStatus::Ready) {
            continue;
        }
        let parent = item
            .source
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let norm_new = normalize_name(&item.new_name, case_insensitive_fs);
        let norm_orig = normalize_name(&item.original_name, case_insensitive_fs);

        // Case-only rename of the entry itself (`foo.txt` -> `FOO.txt`) is valid.
        if case_insensitive_fs && norm_new == norm_orig {
            continue;
        }

        if siblings.has(&parent, &norm_new) {
            let target_key = path_key(&item.target, case_insensitive_fs);
            if !moving_sources.contains(&target_key) {
                item.status = BatchRenameStatus::CollisionOnDisk;
            }
        }
    }

    // Step 5: search results can hold a folder and something inside it. The folder must keep
    // its name for that path to stay valid.
    let folders: HashSet<&Path> = entries
        .iter()
        .filter(|entry| entry.is_dir)
        .map(|entry| entry.path.as_path())
        .collect();
    if !folders.is_empty() {
        for (item, entry) in items.iter_mut().zip(entries) {
            let inside = entry
                .path
                .ancestors()
                .skip(1)
                .any(|dir| folders.contains(dir));
            if inside && item.status.is_ready() {
                item.status = BatchRenameStatus::InsideRenamed;
            }
        }
    }

    BatchRenamePreview { items }
}

/// Split a filename into `(stem, ext)` where `ext` does not include the leading dot.
///
/// Directories and dotfiles without a second dot (like `.bashrc`) have an empty extension.
fn split_stem_ext(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    match name.rfind('.') {
        // Leading dot only (e.g. `.gitignore`) has no extension.
        Some(0) | None => (name, ""),
        Some(dot) => (&name[..dot], &name[dot + 1..]),
    }
}

fn transform_name(
    entry: &BatchRenameEntry,
    original_name: &str,
    index: usize,
    spec: &BatchRenameSpec,
    tz: &TimeZone,
) -> String {
    let (orig_stem, orig_ext) = split_stem_ext(original_name, entry.is_dir);

    // Stage 1: template expansion.
    let template = if spec.template.is_empty() {
        "{orig}"
    } else {
        spec.template.as_str()
    };
    let mut current = expand_template(
        template,
        entry,
        original_name,
        orig_stem,
        orig_ext,
        index,
        spec,
        tz,
    );

    // Stage 2: find & replace.
    if !spec.find.is_empty() {
        if spec.include_extension || entry.is_dir {
            current = replace_literal(&current, &spec.find, &spec.replace, spec.case_sensitive);
        } else {
            let (stem, ext) = split_stem_ext(&current, false);
            let new_stem = replace_literal(stem, &spec.find, &spec.replace, spec.case_sensitive);
            current = join_stem_ext(&new_stem, ext);
        }
    }

    // Stage 3: case transformation.
    if spec.case_transform != CaseTransform::Unchanged {
        if spec.include_extension || entry.is_dir {
            current = apply_case(&current, spec.case_transform);
        } else {
            let (stem, ext) = split_stem_ext(&current, false);
            let new_stem = apply_case(stem, spec.case_transform);
            current = join_stem_ext(&new_stem, ext);
        }
    }

    current
}

fn join_stem_ext(stem: &str, ext: &str) -> String {
    if ext.is_empty() {
        stem.to_owned()
    } else {
        format!("{stem}.{ext}")
    }
}

#[allow(clippy::too_many_arguments)]
fn expand_template(
    template: &str,
    entry: &BatchRenameEntry,
    orig: &str,
    stem: &str,
    ext: &str,
    index: usize,
    spec: &BatchRenameSpec,
    tz: &TimeZone,
) -> String {
    let mut out = String::with_capacity(template.len() + orig.len());
    let bytes = template.as_bytes();
    let mut i = 0;

    let counter_val = spec
        .counter_start
        .saturating_add((index as i64).saturating_mul(spec.counter_step));

    let parent_name = entry
        .path
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut date_cache: Option<String> = None;
    let mut time_cache: Option<String> = None;

    while i < bytes.len() {
        if bytes[i] == b'{' {
            // Escaped `{{` -> `{`.
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                out.push('{');
                i += 2;
                continue;
            }
            if let Some(rel_end) = template[i + 1..].find('}') {
                let token = &template[i + 1..i + 1 + rel_end];
                if let Some(expanded) = resolve_token(
                    token,
                    orig,
                    stem,
                    ext,
                    counter_val,
                    spec.counter_padding,
                    &parent_name,
                    entry.modified,
                    tz,
                    &mut date_cache,
                    &mut time_cache,
                ) {
                    if token == "ext" && expanded.is_empty() && out.ends_with('.') {
                        // `{name}.{ext}` must not leave a dot behind an entry without one.
                        out.pop();
                    }
                    out.push_str(&expanded);
                    i += rel_end + 2;
                    continue;
                }
            }
        } else if bytes[i] == b'}' && i + 1 < bytes.len() && bytes[i + 1] == b'}' {
            out.push('}');
            i += 2;
            continue;
        }

        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

#[allow(clippy::too_many_arguments)]
fn resolve_token(
    token: &str,
    orig: &str,
    stem: &str,
    ext: &str,
    counter_val: i64,
    default_padding: usize,
    parent_name: &str,
    modified: Option<SystemTime>,
    tz: &TimeZone,
    date_cache: &mut Option<String>,
    time_cache: &mut Option<String>,
) -> Option<String> {
    match token {
        "name" => Some(stem.to_owned()),
        "ext" => Some(ext.to_owned()),
        "orig" => Some(orig.to_owned()),
        "parent" => Some(parent_name.to_owned()),
        "n" => Some(format_counter(counter_val, default_padding)),
        "date" => {
            if date_cache.is_none() {
                *date_cache = Some(format_modified(modified, tz, "%Y-%m-%d"));
            }
            date_cache.clone()
        }
        "time" => {
            if time_cache.is_none() {
                *time_cache = Some(format_modified(modified, tz, "%H-%M-%S"));
            }
            time_cache.clone()
        }
        other => {
            let width_str = other.strip_prefix("n:")?;
            let width: usize = width_str.parse().ok()?;
            let width = width.clamp(1, 16);
            Some(format_counter(counter_val, width))
        }
    }
}

fn format_counter(value: i64, padding: usize) -> String {
    let width = padding.clamp(1, 16);
    if value < 0 {
        let mag = value.unsigned_abs();
        format!("-{mag:0width$}")
    } else {
        format!("{value:0width$}")
    }
}

fn format_modified(modified: Option<SystemTime>, tz: &TimeZone, fmt: &str) -> String {
    let Some(time) = modified else {
        return String::new();
    };
    let Ok(ts) = Timestamp::try_from(time) else {
        return String::new();
    };
    ts.to_zoned_datetime(tz.clone()).strftime(fmt).to_string()
}

fn replace_literal(input: &str, find: &str, replace: &str, case_sensitive: bool) -> String {
    if find.is_empty() {
        return input.to_owned();
    }
    if case_sensitive {
        return input.replace(find, replace);
    }

    // Unicode-aware case-insensitive literal replacement.
    let needle: Vec<char> = find.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return input.to_owned();
    }

    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;

    while i < chars.len() {
        if let Some(matched_chars) = match_case_insensitive_at(&chars[i..], &needle) {
            out.push_str(replace);
            i += matched_chars;
        } else {
            out.push(chars[i].1);
            i += 1;
        }
    }
    out
}

fn match_case_insensitive_at(slice: &[(usize, char)], needle: &[char]) -> Option<usize> {
    let mut needle_idx = 0;
    let mut consumed = 0;
    for &(_, ch) in slice {
        consumed += 1;
        for lower in ch.to_lowercase() {
            if needle_idx >= needle.len() || lower != needle[needle_idx] {
                return None;
            }
            needle_idx += 1;
        }
        if needle_idx == needle.len() {
            return Some(consumed);
        }
    }
    None
}

fn apply_case(input: &str, transform: CaseTransform) -> String {
    match transform {
        CaseTransform::Unchanged => input.to_owned(),
        CaseTransform::Lowercase => input.to_lowercase(),
        CaseTransform::Uppercase => input.to_uppercase(),
        CaseTransform::TitleCase => {
            let mut out = String::with_capacity(input.len());
            let mut start_of_word = true;
            for ch in input.chars() {
                if ch.is_alphanumeric() {
                    if start_of_word {
                        for upper in ch.to_uppercase() {
                            out.push(upper);
                        }
                        start_of_word = false;
                    } else {
                        for lower in ch.to_lowercase() {
                            out.push(lower);
                        }
                    }
                } else {
                    out.push(ch);
                    start_of_word = true;
                }
            }
            out
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
struct PathKey {
    parent: PathBuf,
    name: String,
}

fn path_key(path: &Path, case_insensitive: bool) -> PathKey {
    let parent = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let raw_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    PathKey {
        parent,
        name: normalize_name(&raw_name, case_insensitive),
    }
}

fn normalize_name(name: &str, case_insensitive: bool) -> String {
    if case_insensitive {
        name.to_lowercase()
    } else {
        name.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn entry(parent: &str, name: &str, is_dir: bool) -> BatchRenameEntry {
        BatchRenameEntry {
            path: PathBuf::from(parent).join(name),
            // 2026-06-15 14:30:05 UTC
            modified: Some(UNIX_EPOCH + Duration::from_secs(1_781_533_805)),
            is_dir,
        }
    }

    fn siblings(parent: &str, names: &[&str]) -> SiblingNames {
        let mut siblings = SiblingNames::default();
        for name in names {
            siblings.add(Path::new(parent), OsStr::new(name));
        }
        siblings
    }

    #[test]
    fn template_tokens_expand_correctly() {
        let entries = vec![
            entry("/photos/trip", "img_a.jpg", false),
            entry("/photos/trip", "img_b.png", false),
        ];
        let sibs = siblings("/photos/trip", &["img_a.jpg", "img_b.png"]);
        let spec = BatchRenameSpec {
            template: "{parent}_{date}_{time}_{n:3}_{name}.{ext}".into(),
            counter_start: 10,
            counter_step: 5,
            ..Default::default()
        };
        let preview = preview_batch_rename_in_tz(&entries, &sibs, &spec, &TimeZone::UTC);
        assert!(preview.can_apply());
        assert_eq!(preview.changed_count(), 2);
        assert_eq!(preview.error_count(), 0);
        assert_eq!(
            preview.items[0].new_name,
            "trip_2026-06-15_14-30-05_010_img_a.jpg"
        );
        assert_eq!(
            preview.items[1].new_name,
            "trip_2026-06-15_14-30-05_015_img_b.png"
        );
    }

    #[test]
    fn default_padding_and_orig_token() {
        let entries = vec![entry("/dir", "a.txt", false), entry("/dir", "b.txt", false)];
        let sibs = siblings("/dir", &["a.txt", "b.txt"]);
        let spec = BatchRenameSpec {
            template: "{n}_{orig}".into(),
            counter_start: 1,
            counter_step: 1,
            counter_padding: 2,
            ..Default::default()
        };
        let preview = preview_batch_rename_in_tz(&entries, &sibs, &spec, &TimeZone::UTC);
        assert_eq!(preview.items[0].new_name, "01_a.txt");
        assert_eq!(preview.items[1].new_name, "02_b.txt");
    }

    #[test]
    fn find_and_replace_respects_case_and_extension_scope() {
        let entries = vec![
            entry("/dir", "Photo_OLD.old", false),
            entry("/dir", "dir.old", true),
        ];
        let sibs = siblings("/dir", &["Photo_OLD.old", "dir.old"]);

        // Stem only, case-insensitive
        let spec_stem = BatchRenameSpec {
            find: "old".into(),
            replace: "new".into(),
            case_sensitive: false,
            include_extension: false,
            ..Default::default()
        };
        let preview = preview_batch_rename_in_tz(&entries, &sibs, &spec_stem, &TimeZone::UTC);
        assert_eq!(preview.items[0].new_name, "Photo_new.old");
        // Directories don't have extensions, so full name is transformed.
        assert_eq!(preview.items[1].new_name, "dir.new");

        // Including extension, case-sensitive
        let spec_ext = BatchRenameSpec {
            find: "old".into(),
            replace: "new".into(),
            case_sensitive: true,
            include_extension: true,
            ..Default::default()
        };
        let preview2 = preview_batch_rename_in_tz(&entries, &sibs, &spec_ext, &TimeZone::UTC);
        assert_eq!(preview2.items[0].new_name, "Photo_OLD.new");
    }

    #[test]
    fn case_transforms_work_on_unicode_and_respect_extension() {
        let entries = vec![entry("/dir", "my_café-file.TXT", false)];
        let sibs = siblings("/dir", &["my_café-file.TXT"]);

        let mut spec = BatchRenameSpec {
            case_transform: CaseTransform::TitleCase,
            include_extension: false,
            ..Default::default()
        };
        let p = preview_batch_rename_in_tz(&entries, &sibs, &spec, &TimeZone::UTC);
        assert_eq!(p.items[0].new_name, "My_Café-File.TXT");

        spec.case_transform = CaseTransform::Lowercase;
        spec.include_extension = true;
        let p = preview_batch_rename_in_tz(&entries, &sibs, &spec, &TimeZone::UTC);
        assert_eq!(p.items[0].new_name, "my_café-file.txt");

        spec.case_transform = CaseTransform::Uppercase;
        let p = preview_batch_rename_in_tz(&entries, &sibs, &spec, &TimeZone::UTC);
        assert_eq!(p.items[0].new_name, "MY_CAFÉ-FILE.TXT");
    }

    #[test]
    fn detects_in_batch_and_on_disk_collisions_but_allows_swaps() {
        // In-batch collision: both map to same.txt
        let entries = vec![entry("/dir", "a.txt", false), entry("/dir", "b.txt", false)];
        let sibs = siblings("/dir", &["a.txt", "b.txt", "taken.txt"]);
        let spec_dup = BatchRenameSpec {
            template: "same.{ext}".into(),
            ..Default::default()
        };
        let p = preview_batch_rename_in_tz(&entries, &sibs, &spec_dup, &TimeZone::UTC);
        assert!(!p.can_apply());
        assert_eq!(p.error_count(), 2);
        assert_eq!(p.items[0].status, BatchRenameStatus::CollisionInBatch);
        assert_eq!(p.items[1].status, BatchRenameStatus::CollisionInBatch);

        // On-disk collision against unselected file `taken.txt`
        let spec_disk = BatchRenameSpec {
            find: "a".into(),
            replace: "taken".into(),
            ..Default::default()
        };
        let p = preview_batch_rename_in_tz(&entries, &sibs, &spec_disk, &TimeZone::UTC);
        assert!(!p.can_apply());
        assert_eq!(p.items[0].status, BatchRenameStatus::CollisionOnDisk);
        assert_eq!(p.items[1].status, BatchRenameStatus::Unchanged);

        // Chain: a.txt -> b.txt, b.txt -> c.txt (b.txt is moving away, so no disk collision)
        let chain_entries = vec![entry("/dir", "1.txt", false), entry("/dir", "2.txt", false)];
        let chain_sibs = siblings("/dir", &["1.txt", "2.txt"]);
        let spec_chain = BatchRenameSpec {
            template: "{n}.{ext}".into(),
            counter_start: 2,
            counter_step: 1,
            ..Default::default()
        };
        let p =
            preview_batch_rename_in_tz(&chain_entries, &chain_sibs, &spec_chain, &TimeZone::UTC);
        assert!(p.can_apply());
        assert_eq!(p.items[0].new_name, "2.txt");
        assert_eq!(p.items[0].status, BatchRenameStatus::Ready);
        assert_eq!(p.items[1].new_name, "3.txt");
        assert_eq!(p.items[1].status, BatchRenameStatus::Ready);
    }

    #[test]
    fn detects_invalid_names() {
        let entries = vec![entry("/dir", "a.txt", false)];
        let sibs = siblings("/dir", &["a.txt"]);
        let spec = BatchRenameSpec {
            template: "bad/name.txt".into(),
            ..Default::default()
        };
        let p = preview_batch_rename_in_tz(&entries, &sibs, &spec, &TimeZone::UTC);
        assert!(!p.can_apply());
        assert_eq!(
            p.items[0].status,
            BatchRenameStatus::InvalidName(NameError::InvalidChar('/'))
        );
    }

    #[test]
    fn an_empty_extension_leaves_no_dot() {
        let entries = vec![
            entry("/dir", "LICENSE", false),
            entry("/dir", "src.d", true),
        ];
        let spec = BatchRenameSpec {
            template: "{name}_{n}.{ext}".into(),
            ..Default::default()
        };
        let p =
            preview_batch_rename_in_tz(&entries, &SiblingNames::default(), &spec, &TimeZone::UTC);
        assert_eq!(p.items[0].new_name, "LICENSE_1");
        assert_eq!(p.items[1].new_name, "src.d_2");
    }

    #[test]
    fn an_entry_inside_a_selected_folder_is_an_error() {
        let entries = vec![
            entry("/dir", "sub", true),
            entry("/dir/sub", "a.txt", false),
        ];
        let spec = BatchRenameSpec {
            template: "x_{orig}".into(),
            ..Default::default()
        };
        let p =
            preview_batch_rename_in_tz(&entries, &SiblingNames::default(), &spec, &TimeZone::UTC);
        assert_eq!(p.items[0].status, BatchRenameStatus::Ready);
        assert_eq!(p.items[1].status, BatchRenameStatus::InsideRenamed);
        assert!(!p.can_apply());
    }

    #[test]
    fn names_are_read_from_disk_with_the_hidden_ones() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".hidden"), "").unwrap();
        fs::write(dir.path().join("a.txt"), "").unwrap();
        let siblings = SiblingNames::read([dir.path().to_path_buf(), dir.path().join("gone")]);
        let entries = vec![BatchRenameEntry {
            path: dir.path().join("a.txt"),
            modified: None,
            is_dir: false,
        }];
        let spec = BatchRenameSpec {
            template: ".hidden".into(),
            ..Default::default()
        };
        let p = preview_batch_rename(&entries, &siblings, &spec);
        assert_eq!(p.items[0].status, BatchRenameStatus::CollisionOnDisk);
    }
}
