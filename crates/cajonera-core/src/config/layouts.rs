//! Named multi-pane layouts persisted in `config.toml` (`[[layouts]]`).
//!
//! Each saved layout captures the split tree, split ratios and location (a folder or
//! the home page) of every leaf pane, without directory contents or navigation history.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::{PaneNode, SplitAxis};
use crate::nav::Location;
use crate::session::{MAX_PANES_PER_TAB, clamp_ratio};

/// Maximum nesting depth accepted when loading a hand-edited saved layout.
const MAX_LAYOUT_DEPTH: usize = 16;

/// One named layout entry in `[[layouts]]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedLayout {
    pub name: String,
    pub root: SavedLayoutNode,
}

impl SavedLayout {
    /// Captures a live pane tree under `name`. Returns `None` if `name` is blank
    /// or the tree exceeds [`MAX_PANES_PER_TAB`].
    pub fn from_pane_node(name: impl Into<String>, node: &PaneNode) -> Option<Self> {
        let name = name.into().trim().to_owned();
        if name.is_empty() {
            return None;
        }
        let root = SavedLayoutNode::from_pane_node(node).sanitized()?;
        Some(Self { name, root })
    }
}

/// Serializable split tree node for a saved layout.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SavedLayoutNode {
    /// A pane on a folder.
    Leaf { path: PathBuf },
    /// A pane on the home page.
    Home,
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: Box<SavedLayoutNode>,
        second: Box<SavedLayoutNode>,
    },
}

impl PartialEq for SavedLayoutNode {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Leaf { path: a }, Self::Leaf { path: b }) => a == b,
            (Self::Home, Self::Home) => true,
            (
                Self::Split {
                    axis: a_axis,
                    ratio: a_ratio,
                    first: a_first,
                    second: a_second,
                },
                Self::Split {
                    axis: b_axis,
                    ratio: b_ratio,
                    first: b_first,
                    second: b_second,
                },
            ) => {
                a_axis == b_axis
                    && clamp_ratio(*a_ratio).to_bits() == clamp_ratio(*b_ratio).to_bits()
                    && a_first == b_first
                    && a_second == b_second
            }
            _ => false,
        }
    }
}

impl Eq for SavedLayoutNode {}

impl SavedLayoutNode {
    /// Converts a live [`PaneNode`] tree into a [`SavedLayoutNode`] tree.
    pub fn from_pane_node(node: &PaneNode) -> Self {
        match node {
            PaneNode::Leaf(group) => match group.active_pane().map(|pane| &pane.nav.current) {
                Some(Location::Folder(path)) => Self::Leaf { path: path.clone() },
                // Saved layouts never restore an unlocked Secret Folder:
                // they reopen the locked vault folder.
                Some(Location::Secret { root, .. }) => Self::Leaf { path: root.clone() },
                Some(Location::Archive { archive, .. }) => archive
                    .parent()
                    .map(|p| Self::Leaf {
                        path: p.to_path_buf(),
                    })
                    .unwrap_or(Self::Home),
                Some(Location::Home) | None => Self::Home,
            },
            PaneNode::Split {
                axis,
                ratio,
                first,
                second,
            } => Self::Split {
                axis: *axis,
                ratio: clamp_ratio(*ratio),
                first: Box::new(Self::from_pane_node(first)),
                second: Box::new(Self::from_pane_node(second)),
            },
        }
    }

    /// Number of leaf panes in this layout tree.
    pub fn pane_count(&self) -> usize {
        match self {
            Self::Leaf { .. } | Self::Home => 1,
            Self::Split { first, second, .. } => first.pane_count() + second.pane_count(),
        }
    }

    /// Validates depth and pane count and clamps every split ratio.
    /// Returns `None` if the tree is too deep or exceeds [`MAX_PANES_PER_TAB`].
    pub fn sanitized(&self) -> Option<Self> {
        let mut count = 0usize;
        let node = self.sanitize_inner(0, &mut count)?;
        (1..=MAX_PANES_PER_TAB).contains(&count).then_some(node)
    }

    fn sanitize_inner(&self, depth: usize, count: &mut usize) -> Option<Self> {
        if depth > MAX_LAYOUT_DEPTH {
            return None;
        }
        match self {
            Self::Leaf { .. } | Self::Home => {
                *count += 1;
                (*count <= MAX_PANES_PER_TAB).then(|| self.clone())
            }
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let first = first.sanitize_inner(depth + 1, count)?;
                let second = second.sanitize_inner(depth + 1, count)?;
                Some(Self::Split {
                    axis: *axis,
                    ratio: clamp_ratio(*ratio),
                    first: Box::new(first),
                    second: Box::new(second),
                })
            }
        }
    }
}
