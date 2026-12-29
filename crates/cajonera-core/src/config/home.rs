//! The home page (`[home]` in `config.toml`): what a new tab opens, the order of the
//! page's blocks, the hidden ones and the items the user pinned to it.
//!
//! Pins are separate from [`super::Favorites`]: they take files as well as folders and
//! only show on the page. Nothing here touches the disk, so a pin on a disconnected
//! drive costs nothing to keep, compare or move.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::favorites::normalize_absolute;
use super::schema::{HomeBlock, NewTab};
use crate::nav::Location;
use crate::tags::same_recent_path;

/// One pinned file or folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub path: PathBuf,
    /// Known when it was pinned, so the page can draw it without reading the disk.
    #[serde(default)]
    pub folder: bool,
}

/// `[home]`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeConfig {
    /// What a new tab opens.
    pub new_tab: NewTab,
    /// The folder a new tab opens when `new_tab` is `folder`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_tab_folder: Option<PathBuf>,
    /// Every block, in the order shown.
    pub blocks: Vec<HomeBlock>,
    /// The blocks the user hid.
    pub hidden: Vec<HomeBlock>,
    /// Pinned items, in the order the user gave them.
    pub pins: Vec<Pin>,
}

impl Default for HomeConfig {
    fn default() -> Self {
        Self {
            new_tab: NewTab::default(),
            new_tab_folder: None,
            blocks: HomeBlock::ALL.to_vec(),
            hidden: Vec::new(),
            pins: Vec::new(),
        }
    }
}

impl HomeConfig {
    /// Where a new tab starts, given the location of the active pane.
    pub fn new_tab_location(&self, current: Option<&Location>) -> Location {
        match self.new_tab {
            NewTab::Home => Location::Home,
            NewTab::Current => current.cloned().unwrap_or(Location::Home),
            NewTab::Folder => self
                .new_tab_folder
                .clone()
                .map_or(Location::Home, Location::Folder),
        }
    }

    /// Drops repeated blocks and appends the ones a file from another version lacks.
    pub fn complete_blocks(&mut self) {
        let mut blocks = Vec::with_capacity(HomeBlock::ALL.len());
        for block in self.blocks.iter().chain(HomeBlock::ALL) {
            if !blocks.contains(block) {
                blocks.push(*block);
            }
        }
        self.blocks = blocks;
    }

    pub fn is_hidden(&self, block: HomeBlock) -> bool {
        self.hidden.contains(&block)
    }

    pub fn set_hidden(&mut self, block: HomeBlock, hidden: bool) {
        self.hidden.retain(|other| *other != block);
        if hidden {
            self.hidden.push(block);
        }
    }

    /// Moves `block` one place up or down among the blocks that are not hidden. Returns
    /// whether it moved.
    pub fn move_block(&mut self, block: HomeBlock, down: bool) -> bool {
        let Some(from) = self.blocks.iter().position(|other| *other == block) else {
            return false;
        };
        let shown = |index: &usize| !self.hidden.contains(&self.blocks[*index]);
        let to = if down {
            (from + 1..self.blocks.len()).find(shown)
        } else {
            (0..from).rev().find(shown)
        };
        let Some(to) = to else {
            return false;
        };
        let block = self.blocks.remove(from);
        self.blocks.insert(to, block);
        true
    }

    pub fn is_pinned(&self, path: &Path) -> bool {
        self.pins
            .iter()
            .any(|pin| same_recent_path(&pin.path, path))
    }

    /// Pins `path` at `index`, or last. Relative paths, paths TOML cannot hold and
    /// items already pinned are ignored. Returns whether the list changed.
    pub fn pin(&mut self, path: &Path, folder: bool, index: Option<usize>) -> bool {
        let Some(path) = normalize_absolute(path).filter(|path| path.to_str().is_some()) else {
            return false;
        };
        if self.is_pinned(&path) {
            return false;
        }
        let index = index.unwrap_or(usize::MAX).min(self.pins.len());
        self.pins.insert(index, Pin { path, folder });
        true
    }

    pub fn unpin(&mut self, path: &Path) -> bool {
        let before = self.pins.len();
        self.pins.retain(|pin| !same_recent_path(&pin.path, path));
        self.pins.len() != before
    }

    /// Moves a pin so that it ends up at `to`, counted without the pin itself.
    /// Returns whether the order changed.
    pub fn move_pin(&mut self, path: &Path, to: usize) -> bool {
        let Some(from) = self
            .pins
            .iter()
            .position(|pin| same_recent_path(&pin.path, path))
        else {
            return false;
        };
        let pin = self.pins.remove(from);
        let to = to.min(self.pins.len());
        self.pins.insert(to, pin);
        from != to
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ConfigFile;

    fn path(name: &str) -> PathBuf {
        std::env::temp_dir().join(name)
    }

    #[test]
    fn a_new_tab_opens_what_the_setting_says() {
        let here = Location::from(path("here"));
        let mut home = HomeConfig::default();
        assert_eq!(home.new_tab_location(Some(&here)), Location::Home);
        home.new_tab = NewTab::Current;
        assert_eq!(home.new_tab_location(Some(&here)), here);
        assert_eq!(home.new_tab_location(None), Location::Home);
        home.new_tab = NewTab::Folder;
        assert_eq!(
            home.new_tab_location(Some(&here)),
            Location::Home,
            "no folder chosen yet"
        );
        home.new_tab_folder = Some(path("work"));
        assert_eq!(home.new_tab_location(Some(&here)), path("work"));
    }

    #[test]
    fn blocks_move_past_the_hidden_ones() {
        let mut home = HomeConfig::default();
        assert_eq!(home.blocks[0], HomeBlock::Pinned);
        assert!(!home.move_block(HomeBlock::Pinned, false), "already first");
        home.set_hidden(HomeBlock::Favorites, true);
        home.set_hidden(HomeBlock::Favorites, true);
        assert_eq!(home.hidden, [HomeBlock::Favorites]);
        assert!(home.move_block(HomeBlock::Pinned, true));
        assert_eq!(
            home.blocks[..3],
            [HomeBlock::Favorites, HomeBlock::Continue, HomeBlock::Pinned]
        );
        home.set_hidden(HomeBlock::Favorites, false);
        assert!(!home.is_hidden(HomeBlock::Favorites));
    }

    #[test]
    fn pins_keep_the_order_of_the_user() {
        let mut home = HomeConfig::default();
        assert!(home.pin(&path("a"), true, None));
        assert!(home.pin(&path("b.txt"), false, None));
        assert!(home.pin(&path("c"), true, Some(0)));
        assert!(!home.pin(&path("a"), true, None), "already pinned");
        assert!(!home.pin(Path::new("relative"), true, None));
        let names = |home: &HomeConfig| {
            home.pins
                .iter()
                .map(|pin| pin.path.file_name().unwrap().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&home), ["c", "a", "b.txt"]);
        assert!(home.move_pin(&path("c"), 2));
        assert_eq!(names(&home), ["a", "b.txt", "c"]);
        assert!(!home.move_pin(&path("c"), 9), "already last");
        assert!(home.unpin(&path("b.txt")));
        assert!(!home.unpin(&path("b.txt")));
        assert_eq!(names(&home), ["a", "c"]);
    }

    #[test]
    fn the_section_survives_a_save_and_a_reload() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        let mut config = ConfigFile::load(&file);
        assert_eq!(config.config().home, HomeConfig::default());
        let home = &mut config.config_mut().home;
        home.new_tab = NewTab::Folder;
        home.new_tab_folder = Some(path("work"));
        home.set_hidden(HomeBlock::Tags, true);
        home.move_block(HomeBlock::Disks, false);
        home.pin(&path("a.txt"), false, None);
        home.pin(&path("a"), true, None);
        let expected = home.clone();
        config.save().unwrap();

        let mut reloaded = ConfigFile::load(&file);
        assert!(reloaded.issues().is_empty(), "{:?}", reloaded.issues());
        assert_eq!(reloaded.config().home, expected);

        reloaded.config_mut().home.new_tab_folder = None;
        reloaded.save().unwrap();
        assert_eq!(ConfigFile::load(&file).config().home.new_tab_folder, None);
    }

    #[test]
    fn a_broken_section_keeps_what_is_usable() {
        let pinned = path("kept");
        let source = format!(
            r#"[home]
new_tab = "elsewhere"
new_tab_folder = "relative"
blocks = ["disks", "disks", "weather", "pinned"]
hidden = ["tags", 3]
pins = [{{ path = {path}, folder = true }}, {{ path = {path} }}, "loose"]
"#,
            path = toml::Value::String(pinned.display().to_string())
        );
        let file = ConfigFile::from_source("config.toml", &source);
        let home = &file.config().home;
        assert_eq!(home.new_tab, NewTab::Home);
        assert_eq!(home.new_tab_folder, None);
        assert_eq!(home.blocks[..2], [HomeBlock::Disks, HomeBlock::Pinned]);
        assert_eq!(home.blocks.len(), HomeBlock::ALL.len());
        assert_eq!(home.hidden, [HomeBlock::Tags]);
        assert_eq!(
            home.pins,
            [Pin {
                path: pinned,
                folder: true
            }]
        );
        let keys: Vec<_> = file
            .issues()
            .iter()
            .filter_map(|issue| issue.key.as_deref())
            .collect();
        for key in [
            "home.new_tab",
            "home.new_tab_folder",
            "home.blocks",
            "home.hidden",
            "home.pins",
        ] {
            assert!(keys.contains(&key), "{key} is not reported in {keys:?}");
        }
    }
}
