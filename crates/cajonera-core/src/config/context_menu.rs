//! Pinned context-menu entries (`[context-menu]` in `config.toml`).
//!
//! `pinned` keeps the stable ids of the file menu's entries in the user's order. The
//! menu shows the ones that apply to what was clicked, so an id it does not know (from
//! another version, or a tag that no longer exists) is kept here and simply not shown.

use serde::{Deserialize, Serialize};

/// `[context-menu]`
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextMenu {
    /// Entry ids, first one on top.
    pub pinned: Vec<String>,
}

impl ContextMenu {
    /// Build from raw ids, dropping blanks and repeated ones.
    pub fn from_ids(ids: impl IntoIterator<Item = String>) -> Self {
        let mut menu = Self::default();
        for id in ids {
            let id = id.trim();
            if !id.is_empty() && !menu.is_pinned(id) {
                menu.pinned.push(id.to_owned());
            }
        }
        menu
    }

    /// Whether `id` is pinned.
    pub fn is_pinned(&self, id: &str) -> bool {
        self.pinned.iter().any(|pinned| pinned == id)
    }

    /// Pin `id` after the others, or unpin it; returns whether it is pinned now.
    pub fn toggle(&mut self, id: &str) -> bool {
        if self.is_pinned(id) {
            self.pinned.retain(|pinned| pinned != id);
            return false;
        }
        if id.trim().is_empty() {
            return false;
        }
        self.pinned.push(id.to_owned());
        true
    }

    /// Move `id` one place up or down among `visible`, the pinned ids on screen in
    /// order. Ids that are not on screen keep their place. Returns whether it moved.
    pub fn move_among(&mut self, id: &str, down: bool, visible: &[&str]) -> bool {
        let Some(at) = visible.iter().position(|shown| *shown == id) else {
            return false;
        };
        let neighbour = if down {
            at.checked_add(1)
        } else {
            at.checked_sub(1)
        };
        let Some(neighbour) = neighbour.and_then(|index| visible.get(index)) else {
            return false;
        };
        let place = |menu: &Self, id: &str| menu.pinned.iter().position(|pinned| pinned == id);
        let (Some(from), Some(to)) = (place(self, id), place(self, neighbour)) else {
            return false;
        };
        let moved = self.pinned.remove(from);
        self.pinned.insert(to, moved);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(ids: &[&str]) -> ContextMenu {
        ContextMenu::from_ids(ids.iter().map(|id| (*id).to_owned()))
    }

    #[test]
    fn blanks_and_repeats_are_dropped_and_order_is_kept() {
        assert_eq!(
            menu(&["rename", " ", "copy", "rename", " trash "]).pinned,
            ["rename", "copy", "trash"]
        );
    }

    #[test]
    fn toggling_appends_and_removes() {
        let mut menu = menu(&["copy"]);
        assert!(menu.toggle("rename"));
        assert_eq!(menu.pinned, ["copy", "rename"]);
        assert!(!menu.toggle("copy"));
        assert_eq!(menu.pinned, ["rename"]);
        assert!(!menu.toggle(" "));
        assert_eq!(menu.pinned, ["rename"]);
    }

    #[test]
    fn moving_skips_the_entries_that_are_not_on_screen() {
        let mut menu = menu(&["copy", "gone", "rename", "trash"]);
        let visible = ["copy", "rename", "trash"];
        assert!(menu.move_among("copy", true, &visible));
        assert_eq!(menu.pinned, ["gone", "rename", "copy", "trash"]);
        let visible = ["rename", "copy", "trash"];
        assert!(!menu.move_among("rename", false, &visible), "already first");
        assert!(!menu.move_among("trash", true, &visible), "already last");
        assert!(menu.move_among("trash", false, &visible));
        assert_eq!(menu.pinned, ["gone", "rename", "trash", "copy"]);
        assert!(!menu.move_among("gone", true, &visible), "not on screen");
    }
}
