//! The split tree inside a tab: its leaves are panes, and every split divides the space
//! between its two children.

use super::*;

/// One pane in a tab's split tree.
#[derive(Clone)]
pub(in crate::workspace) enum PaneNode {
    Leaf(Pane),
    Split {
        axis: Axis,
        /// Share of the first child, 0.0–1.0.
        ratio: f32,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

impl PaneNode {
    pub(in crate::workspace) fn is_split(&self) -> bool {
        matches!(self, Self::Split { .. })
    }

    pub(in crate::workspace) fn panes(&self, out: &mut Vec<Pane>) {
        match self {
            Self::Leaf(pane) => out.push(pane.clone()),
            Self::Split { first, second, .. } => {
                first.panes(out);
                second.panes(out);
            }
        }
    }

    pub(in crate::workspace) fn terminals(&self, out: &mut Vec<Entity<TerminalView>>) {
        match self {
            Self::Leaf(Pane::Terminal(terminal)) => out.push(terminal.clone()),
            Self::Leaf(
                Pane::Document
                | Pane::Code(_)
                | Pane::Markdown(_)
                | Pane::Media(_)
                | Pane::Plugin { .. }
                | Pane::Quickshell(_),
            ) => {}
            Self::Split { first, second, .. } => {
                first.terminals(out);
                second.terminals(out);
            }
        }
    }

    pub(in crate::workspace) fn first_pane(&self) -> Option<Pane> {
        match self {
            Self::Leaf(pane) => Some(pane.clone()),
            Self::Split { first, .. } => first.first_pane(),
        }
    }

    /// Child indices (0 = first, 1 = second) from this node down to `target`.
    pub(in crate::workspace) fn path_of(&self, target: &Pane) -> Option<Vec<usize>> {
        match self {
            Self::Leaf(pane) if pane == target => Some(Vec::new()),
            Self::Leaf(_) => None,
            Self::Split { first, second, .. } => first
                .path_of(target)
                .map(|mut path| {
                    path.insert(0, 0);
                    path
                })
                .or_else(|| {
                    second.path_of(target).map(|mut path| {
                        path.insert(0, 1);
                        path
                    })
                }),
        }
    }

    /// Replace the leaf at `path` with a split of `new` and that leaf. `before` puts the new
    /// subtree on the leading side (left or top).
    pub(in crate::workspace) fn split_at_node(
        &mut self,
        path: &[usize],
        new: PaneNode,
        axis: Axis,
        before: bool,
    ) -> bool {
        match path.split_first() {
            None => {
                let old = std::mem::replace(self, Self::Leaf(Pane::Document));
                let (first, second) = if before { (new, old) } else { (old, new) };
                *self = Self::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(first),
                    second: Box::new(second),
                };
                true
            }
            Some((index, rest)) => match self {
                Self::Split { first, second, .. } => match *index {
                    0 => first.split_at_node(rest, new, axis, before),
                    1 => second.split_at_node(rest, new, axis, before),
                    _ => false,
                },
                Self::Leaf(_) => false,
            },
        }
    }

    /// Replace the leaf at `path` with a split of `new` and that leaf.
    pub(in crate::workspace) fn split_at(
        &mut self,
        path: &[usize],
        new: Pane,
        axis: Axis,
        before: bool,
    ) -> bool {
        self.split_at_node(path, Self::Leaf(new), axis, before)
    }

    /// Remove the leaf at `path` and collapse its parent into the surviving sibling. `None`
    /// when the path is empty or does not name a leaf.
    pub(in crate::workspace) fn remove_at(&mut self, path: &[usize]) -> Option<Pane> {
        let (index, rest) = path.split_first()?;
        if rest.is_empty() {
            let (removed, sibling) = {
                let Self::Split { first, second, .. } = self else {
                    return None;
                };
                let is_leaf = match index {
                    0 => matches!(first.as_ref(), Self::Leaf(_)),
                    1 => matches!(second.as_ref(), Self::Leaf(_)),
                    _ => false,
                };
                if !is_leaf {
                    return None;
                }
                let (child, sibling) = if *index == 0 {
                    (first, second)
                } else {
                    (second, first)
                };
                (
                    std::mem::replace(child.as_mut(), Self::Leaf(Pane::Document)),
                    std::mem::replace(sibling.as_mut(), Self::Leaf(Pane::Document)),
                )
            };
            *self = sibling;
            match removed {
                Self::Leaf(pane) => Some(pane),
                Self::Split { .. } => None,
            }
        } else {
            match self {
                Self::Split { first, second, .. } => match *index {
                    0 => first.remove_at(rest),
                    1 => second.remove_at(rest),
                    _ => None,
                },
                Self::Leaf(_) => None,
            }
        }
    }

    /// The node at `path`: child indices (0 = first, 1 = second) from this node down.
    pub(in crate::workspace) fn node_at_mut(&mut self, path: &[usize]) -> Option<&mut PaneNode> {
        let Some((index, rest)) = path.split_first() else {
            return Some(self);
        };
        match self {
            Self::Leaf(_) => None,
            Self::Split { first, second, .. } => match *index {
                0 => first.node_at_mut(rest),
                1 => second.node_at_mut(rest),
                _ => None,
            },
        }
    }

    /// The pane at `path`, if the path names a leaf.
    pub(in crate::workspace) fn pane_at(&self, path: &[usize]) -> Option<Pane> {
        match path.split_first() {
            None => match self {
                Self::Leaf(pane) => Some(pane.clone()),
                Self::Split { .. } => None,
            },
            Some((index, rest)) => match self {
                Self::Split { first, second, .. } => match *index {
                    0 => first.pane_at(rest),
                    1 => second.pane_at(rest),
                    _ => None,
                },
                Self::Leaf(_) => None,
            },
        }
    }

    /// The path of the leaf in `direction` from the leaf at `path`.
    ///
    /// The neighbour is the pane the split tree puts beside it: the sibling of the
    /// nearest split along that axis, or a pane inside it. The leaf nearest the seam
    /// is the one that takes the focus.
    pub(in crate::workspace) fn neighbour(
        &self,
        path: &[usize],
        direction: PaneDirection,
    ) -> Option<Vec<usize>> {
        let (index, rest) = path.split_first()?;
        let Self::Split {
            axis,
            first,
            second,
            ..
        } = self
        else {
            return None;
        };
        // The pane's own split holds a neighbour closer than this one.
        let child = if *index == 0 { first } else { second };
        if let Some(mut found) = child.neighbour(rest, direction) {
            found.insert(0, *index);
            return Some(found);
        }
        let wanted = match direction {
            PaneDirection::Left | PaneDirection::Right => Axis::Horizontal,
            PaneDirection::Up | PaneDirection::Down => Axis::Vertical,
        };
        if *axis != wanted {
            return None;
        }
        let forward = matches!(direction, PaneDirection::Right | PaneDirection::Down);
        let sibling = match (forward, *index) {
            (true, 0) => second,
            (false, 1) => first,
            _ => return None,
        };
        let mut found = match direction {
            PaneDirection::Right | PaneDirection::Down => sibling.first_leaf(),
            PaneDirection::Left | PaneDirection::Up => sibling.last_leaf(),
        };
        // The path enters the sibling, not the pane the search started from.
        found.insert(0, if forward { 1 } else { 0 });
        Some(found)
    }

    /// The path of the first leaf in the tree, from this node.
    pub(in crate::workspace) fn first_leaf(&self) -> Vec<usize> {
        let mut path = Vec::new();
        let mut node = self;
        while let Self::Split { first, .. } = node {
            path.push(0);
            node = first;
        }
        path
    }

    /// The path of the last leaf in the tree, from this node.
    pub(in crate::workspace) fn last_leaf(&self) -> Vec<usize> {
        let mut path = Vec::new();
        let mut node = self;
        while let Self::Split { second, .. } = node {
            path.push(1);
            node = second;
        }
        path
    }

    /// Move the divider of the split at `path`; false when the path holds no split.
    pub(in crate::workspace) fn set_ratio(&mut self, path: &[usize], ratio: f32) -> bool {
        match self.node_at_mut(path) {
            Some(Self::Split { ratio: current, .. }) => {
                *current = ratio;
                true
            }
            _ => false,
        }
    }
}
