//! Shared input for selected terminal panes.
//!
//! Selecting more than one pane or tab puts their terminal panes in this set: while two
//! or more live member panes are selected, keys typed in any member pane are written to
//! every other member as well. Selecting a single pane arms nothing until another pane
//! joins. A normal click on a tab or pane clears the selection.

use std::{cell::RefCell, rc::Rc};

use gpui_kit::{Entity, WeakEntity};

use crate::terminal_view::TerminalView;

/// The selection shared by the workspace and its terminals.
#[derive(Clone, Default)]
pub struct BroadcastHandle {
    state: Rc<RefCell<BroadcastState>>,
}

#[derive(Default)]
struct BroadcastState {
    /// The selected panes, weak so a closed tab does not keep a terminal alive.
    panes: Vec<WeakEntity<TerminalView>>,
}

impl BroadcastHandle {
    /// A new, empty selection.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether input is shared: two or more selected panes are live.
    pub fn is_sharing(&self) -> bool {
        self.len() >= 2
    }

    /// Whether `terminal` is selected.
    pub fn contains(&self, terminal: &Entity<TerminalView>) -> bool {
        self.state
            .borrow()
            .panes
            .iter()
            .filter_map(WeakEntity::upgrade)
            .any(|member| member == *terminal)
    }

    /// Replace the selected panes with `panes`, in order and without duplicates.
    pub fn replace(&self, panes: impl IntoIterator<Item = Entity<TerminalView>>) {
        let mut members: Vec<WeakEntity<TerminalView>> = Vec::new();
        for pane in panes {
            if members
                .iter()
                .filter_map(WeakEntity::upgrade)
                .any(|member| member == pane)
            {
                continue;
            }
            members.push(pane.downgrade());
        }
        self.state.borrow_mut().panes = members;
    }

    /// Add or remove `terminal`; returns whether it is now selected.
    pub fn toggle(&self, terminal: Entity<TerminalView>) -> bool {
        if self.contains(&terminal) {
            self.remove(&terminal);
            false
        } else {
            let mut state = self.state.borrow_mut();
            state.panes.retain(|weak| weak.upgrade().is_some());
            state.panes.push(terminal.downgrade());
            true
        }
    }

    /// Remove `terminal` from the selection.
    pub fn remove(&self, terminal: &Entity<TerminalView>) {
        let mut state = self.state.borrow_mut();
        state
            .panes
            .retain(|weak| weak.upgrade().is_some_and(|member| member != *terminal));
    }

    /// Clear the selection.
    pub fn clear(&self) {
        self.state.borrow_mut().panes.clear();
    }

    /// How many live selected panes there are.
    pub fn len(&self) -> usize {
        self.state
            .borrow()
            .panes
            .iter()
            .filter_map(WeakEntity::upgrade)
            .count()
    }

    /// The live selected panes other than `source`.
    pub fn targets(&self, source: Option<&Entity<TerminalView>>) -> Vec<Entity<TerminalView>> {
        self.state
            .borrow()
            .panes
            .iter()
            .filter_map(WeakEntity::upgrade)
            .filter(|member| source.is_none_or(|source| member != source))
            .collect()
    }
}
