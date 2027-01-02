//! Faceted filters over cached listing entries and recursive search hits.

use super::{FileKind, FilesPane, kind::classify_entry};
use cajonera_core::tags::TagLibrary;
use cajonera_core::{EntryKind, FileEntry};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub enum Attribute {
    Hidden,
    ReadOnly,
    Symlink,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum DateFilter {
    Today,
    Yesterday,
    Last7Days,
    Last30Days,
    ThisYear,
    Custom { from: Option<i64>, to: Option<i64> }, // inclusive Unix seconds
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SizeFilter {
    Empty,
    Small,
    Medium,
    Large,
    Huge,                                          // boundaries 1 MiB, 100 MiB, 1 GiB
    Custom { min: Option<u64>, max: Option<u64> }, // inclusive bytes
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilterSpec {
    pub kinds: BTreeSet<FileKind>,
    pub folders: bool,
    pub executables: bool,
    pub extensions: BTreeSet<String>, // lowercase, no leading dot
    pub attributes: BTreeSet<Attribute>,
    pub date: Option<DateFilter>,
    pub size: Option<SizeFilter>,
    /// Color tag ids.
    pub tags: BTreeSet<String>,
    /// The assignments of `tags`, copied by [`Self::resolve_tags`].
    #[serde(skip)]
    tagged: TagLibrary,
    /// Extensions of the only files a window that chooses one shows; folders and links stay.
    /// The user did not choose it, so clearing the filters keeps it.
    #[serde(skip)]
    pub offered: Option<&'static [&'static str]>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FilterAction {
    ToggleKind(FileKind),
    ToggleFolders,
    ToggleExecutables,
    ToggleExtension(String),
    ToggleAttribute(Attribute),
    ToggleTag(String),
    SetDate(Option<DateFilter>),
    SetSize(Option<SizeFilter>),
    Clear,
    Replace(FilterSpec),
}

fn extension(entry: &FileEntry) -> Option<String> {
    if entry.kind.is_dir() {
        return None;
    }
    let ext = Path::new(entry.name()).extension()?.to_str()?;
    (!ext.is_empty()).then(|| ext.to_lowercase())
}

/// Whether `path` has one of `extensions`, given in lowercase.
pub fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            extensions
                .iter()
                .any(|known| ext.eq_ignore_ascii_case(known))
        })
}

fn toggle<T: Ord>(set: &mut BTreeSet<T>, item: T) {
    if !set.remove(&item) {
        set.insert(item);
    }
}

impl FilterSpec {
    pub fn is_empty(&self) -> bool {
        self.active_count() == 0 && self.offered.is_none()
    }

    /// Forget what the user chose.
    pub(super) fn clear(&mut self) {
        *self = Self {
            offered: self.offered,
            ..Self::default()
        };
    }

    pub(super) fn depends_on_metadata(&self) -> bool {
        !self.kinds.is_empty()
            || self.executables
            || self.size.is_some()
            || self.date.is_some()
            || self.attributes.contains(&Attribute::ReadOnly)
    }

    pub fn active_count(&self) -> usize {
        self.kinds.len()
            + usize::from(self.folders)
            + usize::from(self.executables)
            + self.extensions.len()
            + self.attributes.len()
            + usize::from(self.date.is_some())
            + usize::from(self.size.is_some())
            + self.tags.len()
    }

    /// Copy what `library` says about the chosen tags and forget the deleted ones.
    /// Returns whether the matches may have changed.
    fn resolve_tags(&mut self, library: &TagLibrary) -> bool {
        let chosen = self.tags.len();
        self.tags.retain(|id| library.tag(id).is_some());
        let tagged = library.assigned_to(&self.tags);
        let changed = self.tags.len() != chosen || self.tagged != tagged;
        self.tagged = tagged;
        changed
    }

    pub fn apply(&mut self, action: FilterAction) {
        match action {
            FilterAction::ToggleKind(kind) => toggle(&mut self.kinds, kind),
            FilterAction::ToggleExecutables => self.executables = !self.executables,
            FilterAction::ToggleFolders => self.folders = !self.folders,
            FilterAction::ToggleExtension(ext) => {
                let ext = ext.trim_start_matches('.').to_lowercase();
                if !ext.is_empty() {
                    toggle(&mut self.extensions, ext);
                }
            }
            FilterAction::ToggleAttribute(attr) => toggle(&mut self.attributes, attr),
            FilterAction::ToggleTag(id) => toggle(&mut self.tags, id),
            FilterAction::SetDate(date) => self.date = date,
            FilterAction::SetSize(size) => self.size = size,
            FilterAction::Clear => self.clear(),
            FilterAction::Replace(spec) => {
                *self = Self {
                    offered: self.offered,
                    ..spec
                };
            }
        }
    }

    /// Alternatives within a group, intersection across groups. No filesystem access.
    pub fn matches(&self, entry: &FileEntry) -> bool {
        if let Some(offered) = self.offered
            && !matches!(entry.kind, EntryKind::Dir | EntryKind::Symlink)
            && !has_extension(Path::new(&entry.name()), offered)
        {
            return false;
        }
        if self.folders || self.executables || !self.kinds.is_empty() {
            let included = if entry.kind.is_dir() {
                self.folders
            } else {
                let executable = extension(entry).is_some_and(|ext| {
                    matches!(
                        ext.as_str(),
                        "exe" | "com" | "msi" | "appimage" | "run" | "bin"
                    )
                }) || entry.mime.as_ref().is_some_and(|m| {
                    matches!(
                        m.mime.as_str(),
                        "application/x-executable"
                            | "application/x-pie-executable"
                            | "application/x-msdownload"
                            | "application/vnd.microsoft.portable-executable"
                    )
                });
                if executable {
                    self.executables
                } else {
                    self.kinds.contains(&classify_entry(entry))
                }
            };
            if !included {
                return false;
            }
        }
        if !self.extensions.is_empty()
            && !extension(entry).is_some_and(|ext| self.extensions.contains(&ext))
        {
            return false;
        }
        if !self.attributes.is_empty()
            && !self.attributes.iter().any(|a| match a {
                Attribute::Hidden => entry.hidden,
                Attribute::ReadOnly => entry.readonly,
                Attribute::Symlink => entry.kind == EntryKind::Symlink,
            })
        {
            return false;
        }
        if !self.tags.is_empty() && !self.tagged.is_tagged(&entry.path()) {
            return false;
        }
        if let Some(size) = self.size
            && !entry.size.is_some_and(|bytes| size.matches(bytes))
        {
            return false;
        }
        if let Some(date) = self.date {
            let Some(time) = entry
                .modified
                .and_then(|t| jiff::Timestamp::try_from(t).ok())
            else {
                return false;
            };
            return date.matches(time);
        }
        true
    }
}

impl SizeFilter {
    fn matches(self, bytes: u64) -> bool {
        const MIB: u64 = 1 << 20;
        match self {
            Self::Empty => bytes == 0,
            Self::Small => (1..MIB).contains(&bytes),
            Self::Medium => (MIB..100 * MIB).contains(&bytes),
            Self::Large => (100 * MIB..1024 * MIB).contains(&bytes),
            Self::Huge => bytes >= 1024 * MIB,
            Self::Custom { min, max } => {
                min.is_none_or(|n| bytes >= n) && max.is_none_or(|n| bytes <= n)
            }
        }
    }
}

impl DateFilter {
    fn matches(self, time: jiff::Timestamp) -> bool {
        if let Self::Custom { from, to } = self {
            return from.is_none_or(|n| time.as_second() >= n)
                && to.is_none_or(|n| time.as_second() <= n);
        }
        let now = jiff::ZonedDateTime::now();
        let date = time.to_zoned_datetime(now.time_zone().clone()).date();
        self.matches_calendar(date, now.date())
    }

    fn matches_calendar(self, date: jiff::civil::Date, today: jiff::civil::Date) -> bool {
        let days = date.duration_until(today).as_hours() / 24;
        match self {
            Self::Today => days == 0,
            Self::Yesterday => days == 1,
            Self::Last7Days => (0..7).contains(&days),
            Self::Last30Days => (0..30).contains(&days),
            Self::ThisYear => date.year() == today.year(),
            Self::Custom { .. } => unreachable!(),
        }
    }
}

impl FilesPane {
    pub fn filters(&self) -> &FilterSpec {
        &self.filters
    }

    /// Show only the files with one of `extensions`, besides folders and links.
    pub fn offer_only(&mut self, extensions: Option<&'static [&'static str]>) {
        self.filters.offered = extensions;
    }

    pub fn change_filter(&mut self, action: FilterAction, library: &TagLibrary) {
        self.filters.apply(action);
        self.filters.resolve_tags(library);
        self.files.grid.reset_folds();
        self.files.visible_dirty = true;
        self.refilter();
    }

    /// Follow a change in the tags or their assignments. Returns whether the pane is
    /// filtered by one that changed.
    pub fn tags_changed(&mut self, library: &TagLibrary) -> bool {
        let changed = !self.filters.tags.is_empty() && self.filters.resolve_tags(library);
        if changed {
            self.files.visible_dirty = true;
            self.refilter();
        }
        changed
    }

    pub fn unfiltered_count(&self) -> usize {
        self.listing.len()
    }

    pub fn extension_counts(&self) -> Vec<(String, usize)> {
        let mut counts = HashMap::new();
        for ext in self.listing.iter().filter_map(extension) {
            *counts.entry(ext).or_default() += 1usize;
        }
        let mut counts: Vec<(String, usize)> = counts.into_iter().collect();
        counts.sort_unstable_by(|(a, n), (b, m)| m.cmp(n).then_with(|| a.cmp(b)));
        counts
    }
}

#[cfg(test)]
mod tests {
    use super::FilterAction::*;
    use super::*;
    use crate::theme::Appearance;
    use cajonera_core::MetaState;

    fn row(id: u32, name: &str) -> FileEntry {
        let (parent, name) = FileEntry::split_path(Path::new(name));
        FileEntry {
            id,
            parent,
            name,
            kind: EntryKind::File,
            hidden: false,
            readonly: false,
            size: None,
            modified: None,
            mime: None,
            icon: Default::default(),
            meta: MetaState::Pending,
            extra: None,
        }
    }

    #[test]
    fn presets_use_local_calendar_days_and_nonoverlapping_sizes() {
        use jiff::civil::date;
        let today = date(2026, 1, 2);
        assert!(DateFilter::Today.matches_calendar(today, today));
        assert!(DateFilter::Yesterday.matches_calendar(date(2026, 1, 1), today));
        assert!(DateFilter::Last7Days.matches_calendar(date(2025, 12, 27), today));
        assert!(!DateFilter::Last7Days.matches_calendar(date(2025, 12, 26), today));
        assert!(!DateFilter::Last30Days.matches_calendar(date(2026, 1, 3), today));
        assert!(!DateFilter::ThisYear.matches_calendar(date(2025, 12, 31), today));
        let presets = [
            SizeFilter::Empty,
            SizeFilter::Small,
            SizeFilter::Medium,
            SizeFilter::Large,
            SizeFilter::Huge,
        ];
        for (index, bytes) in [0, 1, 1 << 20, 100 << 20, 1 << 30].into_iter().enumerate() {
            assert!(presets[index].matches(bytes));
            assert_eq!(presets.iter().filter(|p| p.matches(bytes)).count(), 1);
        }
    }

    #[test]
    fn groups_intersect_and_counts_include_excluded_rows() {
        let mut pane = FilesPane::new(Appearance::Dark);
        let mut rows = vec![
            row(0, "one.JPG"),
            row(1, "two.jpg"),
            row(2, "three.png"),
            row(3, "four.pdf"),
            row(4, "dir.jpg"),
        ];
        rows[0].hidden = true;
        rows[1].readonly = true;
        rows[2].kind = EntryKind::Symlink;
        rows[4].kind = EntryKind::Dir;
        pane.set_entries(rows);
        for action in [
            ToggleKind(FileKind::Images),
            ToggleKind(FileKind::Documents),
            ToggleExtension(".JPG".into()),
            ToggleExtension("png".into()),
            ToggleAttribute(Attribute::ReadOnly),
            ToggleAttribute(Attribute::Symlink),
        ] {
            pane.change_filter(action, &TagLibrary::default());
        }
        assert_eq!(pane.entries().len(), 2);
        assert_eq!(pane.unfiltered_count(), 5);
        assert_eq!(
            pane.extension_counts(),
            [("jpg".into(), 2), ("pdf".into(), 1), ("png".into(), 1)]
        );
        let saved: FilterSpec =
            serde_json::from_str(&serde_json::to_string(pane.filters()).unwrap()).unwrap();
        pane.set_filter("two");
        assert_eq!(pane.entries().len(), 1);
        pane.set_filter("t");
        assert_eq!(pane.entries().len(), 2);
        pane.set_filter("");
        pane.change_filter(Clear, &TagLibrary::default());
        assert_eq!(pane.entries().len(), 5);
        pane.change_filter(Replace(saved), &TagLibrary::default());
        pane.append_entries(vec![row(5, "extra.jpg")]);
        assert_eq!(pane.entries().len(), 2);
        assert_eq!(pane.unfiltered_count(), 6);
    }

    #[test]
    fn tags_combine_with_other_groups_and_follow_the_library() {
        let mut library = TagLibrary::with_defaults();
        library.set_tag(Path::new("a.jpg"), "red", true);
        library.set_tag(Path::new("b.txt"), "blue", true);
        library.set_tag(Path::new("c.jpg"), "green", true);
        let mut pane = FilesPane::new(Appearance::Dark);
        pane.set_entries(vec![
            row(0, "a.jpg"),
            row(1, "b.txt"),
            row(2, "c.jpg"),
            row(3, "d.jpg"),
        ]);
        let names = |pane: &FilesPane| -> Vec<String> {
            pane.entries()
                .iter()
                .map(|e| e.name().to_string_lossy().into_owned())
                .collect()
        };
        pane.change_filter(ToggleTag("red".into()), &library);
        assert_eq!(names(&pane), ["a.jpg"]);
        pane.change_filter(ToggleTag("blue".into()), &library);
        assert_eq!(names(&pane), ["a.jpg", "b.txt"], "any of the chosen tags");
        pane.change_filter(ToggleExtension("jpg".into()), &library);
        assert_eq!(names(&pane), ["a.jpg"], "and every other group");

        assert!(!pane.tags_changed(&library), "nothing changed");
        library.set_tag(Path::new("c.jpg"), "amber", true);
        library.set_tag(Path::new("d.jpg"), "red", true);
        assert!(pane.tags_changed(&library));
        assert_eq!(names(&pane), ["a.jpg", "d.jpg"]);
        pane.append_entries(vec![row(4, "e.jpg")]);
        assert_eq!(names(&pane), ["a.jpg", "d.jpg"]);

        let saved = serde_json::to_string(pane.filters()).unwrap();
        assert!(
            !saved.contains("a.jpg"),
            "a preset stores no paths: {saved}"
        );
        pane.change_filter(Clear, &library);
        assert_eq!(pane.entries().len(), 5);
        library.remove_tag("blue");
        pane.change_filter(Replace(serde_json::from_str(&saved).unwrap()), &library);
        assert_eq!(names(&pane), ["a.jpg", "d.jpg"]);
        assert_eq!(pane.filters().active_count(), 2, "the deleted tag is gone");
        library.remove_tag("red");
        assert!(pane.tags_changed(&library));
        assert_eq!(names(&pane).len(), 4, "only the extension is left");
    }

    #[test]
    fn filters_saved_before_tags_existed_still_load() {
        let spec: FilterSpec = serde_json::from_str(r#"{"extensions":["pdf"]}"#).unwrap();
        assert_eq!(spec.active_count(), 1);
        assert!(spec.tags.is_empty());
    }

    #[test]
    fn inclusive_ranges_reconsider_streaming_metadata() {
        let mut pane = FilesPane::new(Appearance::Dark);
        for action in [
            SetDate(Some(DateFilter::Custom {
                from: Some(12),
                to: Some(12),
            })),
            SetSize(Some(SizeFilter::Custom {
                min: Some(17),
                max: Some(17),
            })),
            ToggleAttribute(Attribute::ReadOnly),
        ] {
            pane.change_filter(action, &TagLibrary::default());
        }
        pane.append_entries(vec![row(0, "notes.txt")]);
        assert!(pane.entries().is_empty());
        pane.update_metadata(vec![cajonera_core::MetaUpdate {
            id: 0,
            readonly: true,
            size: Some(17),
            modified: Some(std::time::UNIX_EPOCH + std::time::Duration::from_millis(12999)),
            mime: None,
            icon: None,
            meta: MetaState::Ready,
            extra: None,
        }]);
        assert_eq!(pane.entries().len(), 1);
        pane.change_filter(SetSize(Some(SizeFilter::Empty)), &TagLibrary::default());
        assert!(pane.entries().is_empty());
        pane.change_filter(SetSize(Some(SizeFilter::Small)), &TagLibrary::default());
        assert_eq!(pane.entries().len(), 1);
    }
}
