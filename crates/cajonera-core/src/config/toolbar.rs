//! User-defined command bar layout (`[toolbar]` in `config.toml`).
//!
//! The file stores an ordered list of action ids plus the ids that show their name.
//! The core does not know which actions exist: an id it cannot name may come from a
//! newer version or from a typo, so it is kept and the application skips it.
//! Both keys are absent while they match the defaults, which keeps the file of anyone
//! who never customized the bar unchanged and lets later defaults reach them.

use serde::{Deserialize, Serialize};

/// Entry of [`ToolbarConfig::items`] that draws a divider. The only id that may repeat.
pub const TOOLBAR_SEPARATOR: &str = "separator";

/// The bar of a user who never customized it.
pub const DEFAULT_ITEMS: &[&str] = &[
    "command_bar.new",
    TOOLBAR_SEPARATOR,
    "ops.cut",
    "ops.copy",
    "ops.paste",
    "ops.rename",
    "ops.share",
    "ops.trash",
    TOOLBAR_SEPARATOR,
    "command_bar.sort",
    "command_bar.filter",
];

/// Actions that show their name by default.
pub const DEFAULT_LABELS: &[&str] = &["command_bar.new", "command_bar.sort", "command_bar.filter"];

/// `[toolbar]`
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolbarConfig {
    /// Action ids and separators in display order; `None` for [`DEFAULT_ITEMS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    items: Option<Vec<String>>,
    /// Ids that show their name next to the icon; `None` for [`DEFAULT_LABELS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    labels: Option<Vec<String>>,
}

impl ToolbarConfig {
    /// Build from raw lists, trimming ids and dropping blank and repeated ones.
    pub fn new(items: Option<Vec<String>>, labels: Option<Vec<String>>) -> Self {
        let mut config = Self::default();
        if let Some(items) = items {
            config.set_items(items);
        }
        if let Some(labels) = labels {
            config.set_labels(labels);
        }
        config
    }

    /// The ids to show, in order, separators and unknown ids included.
    pub fn items(&self) -> Vec<&str> {
        match &self.items {
            Some(items) => items.iter().map(String::as_str).collect(),
            None => DEFAULT_ITEMS.to_vec(),
        }
    }

    /// Whether the bar holds the action `id`.
    pub fn contains(&self, id: &str) -> bool {
        self.items().contains(&id)
    }

    /// Whether the action `id` shows its name. Kept after removing the action, so adding
    /// it back restores the choice.
    pub fn shows_label(&self, id: &str) -> bool {
        match &self.labels {
            Some(labels) => labels.iter().any(|label| label == id),
            None => DEFAULT_LABELS.contains(&id),
        }
    }

    /// Whether nothing differs from the defaults.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Replace the whole order; returns whether it changed.
    pub fn set_items(&mut self, items: Vec<String>) -> bool {
        let items = unique(items, true);
        let next = (items != DEFAULT_ITEMS).then_some(items);
        let changed = self.items != next;
        self.items = next;
        changed
    }

    /// Insert `id` at `index` (the end when `None`). An action already in the bar stays
    /// where it is.
    pub fn insert(&mut self, id: &str, index: Option<usize>) -> bool {
        let mut items = self.owned_items();
        let index = index.unwrap_or(items.len()).min(items.len());
        items.insert(index, id.to_owned());
        if id != TOOLBAR_SEPARATOR && self.contains(id) {
            return false;
        }
        self.set_items(items)
    }

    /// Remove the entry at `index`.
    pub fn remove_at(&mut self, index: usize) -> bool {
        let mut items = self.owned_items();
        if index >= items.len() {
            return false;
        }
        items.remove(index);
        self.set_items(items)
    }

    /// Remove the action `id`.
    pub fn remove(&mut self, id: &str) -> bool {
        match self.items().iter().position(|item| *item == id) {
            Some(index) => self.remove_at(index),
            None => false,
        }
    }

    /// Move the entry at `from` so that it ends up at `to`.
    pub fn move_item(&mut self, from: usize, to: usize) -> bool {
        let mut items = self.owned_items();
        if from >= items.len() || to >= items.len() || from == to {
            return false;
        }
        let item = items.remove(from);
        items.insert(to, item);
        self.set_items(items)
    }

    /// Show or hide the name of the action `id`.
    pub fn set_label(&mut self, id: &str, show: bool) -> bool {
        if self.shows_label(id) == show {
            return false;
        }
        let mut labels: Vec<String> = match &self.labels {
            Some(labels) => labels.clone(),
            None => DEFAULT_LABELS.iter().map(|id| (*id).to_owned()).collect(),
        };
        if show {
            labels.push(id.to_owned());
        } else {
            labels.retain(|label| label != id);
        }
        self.set_labels(labels);
        true
    }

    fn owned_items(&self) -> Vec<String> {
        self.items().into_iter().map(str::to_owned).collect()
    }

    fn set_labels(&mut self, labels: Vec<String>) {
        let labels = unique(labels, false);
        // The order of this list means nothing.
        let default = labels.len() == DEFAULT_LABELS.len()
            && labels
                .iter()
                .all(|id| DEFAULT_LABELS.contains(&id.as_str()));
        self.labels = (!default).then_some(labels);
    }
}

/// Trim ids and keep the first of each; only separators may repeat.
fn unique(ids: Vec<String>, separators: bool) -> Vec<String> {
    let mut kept: Vec<String> = Vec::with_capacity(ids.len());
    for id in ids {
        let id = id.trim();
        let repeats = separators && id == TOOLBAR_SEPARATOR;
        if !id.is_empty() && (repeats || !kept.iter().any(|item| item == id)) {
            kept.push(id.to_owned());
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(ids: &[&str]) -> ToolbarConfig {
        ToolbarConfig::new(Some(ids.iter().map(|id| (*id).to_owned()).collect()), None)
    }

    #[test]
    fn an_untouched_bar_stores_nothing() {
        let config = ToolbarConfig::default();
        assert_eq!(config.items(), DEFAULT_ITEMS);
        assert!(config.shows_label("command_bar.new"));
        assert!(!config.shows_label("ops.copy"));
        assert_eq!(toml::to_string(&config).unwrap(), "");
        assert!(items(DEFAULT_ITEMS).is_default());
    }

    #[test]
    fn edits_that_return_to_the_default_store_nothing() {
        let mut config = ToolbarConfig::default();
        assert!(config.insert("ops.copy_path", None));
        assert!(config.set_label("ops.copy_path", true));
        assert!(!config.is_default());
        assert!(config.set_label("ops.copy_path", false));
        assert!(config.remove("ops.copy_path"));
        assert!(config.is_default());
        assert!(config.set_label("command_bar.new", false));
        assert!(config.set_label("command_bar.new", true));
        assert!(config.is_default(), "label order does not matter");
    }

    #[test]
    fn repeated_and_blank_ids_are_dropped_and_unknown_ones_kept() {
        let config = items(&[
            " ops.copy ",
            "separator",
            "future.action",
            "ops.copy",
            "",
            "separator",
            "ops.cut",
        ]);
        assert_eq!(
            config.items(),
            [
                "ops.copy",
                "separator",
                "future.action",
                "separator",
                "ops.cut"
            ]
        );
    }

    #[test]
    fn insert_move_and_remove_keep_every_other_entry() {
        let mut config = items(&["a", "separator", "b"]);
        assert!(!config.insert("a", None), "an action appears once");
        assert!(config.insert("c", Some(1)));
        assert!(config.insert("separator", None));
        assert_eq!(config.items(), ["a", "c", "separator", "b", "separator"]);
        assert!(config.move_item(3, 0));
        assert_eq!(config.items(), ["b", "a", "c", "separator", "separator"]);
        assert!(!config.move_item(0, 9));
        assert!(!config.move_item(2, 2));
        assert!(config.remove_at(3));
        assert!(!config.remove_at(9));
        assert!(!config.remove("missing"));
        assert_eq!(config.items(), ["b", "a", "c", "separator"]);
    }

    #[test]
    fn an_emptied_bar_stays_empty() {
        let mut config = items(&["ops.copy"]);
        assert!(config.remove("ops.copy"));
        assert!(config.items().is_empty());
        assert_eq!(toml::to_string(&config).unwrap(), "items = []\n");
    }
}
