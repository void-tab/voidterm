//! Selecting tabs and panes to share one keyboard.
//!
//! A normal click on a tab, space, or pane clears the shared selection and focuses it.
//! Holding Shift:
//! - on a tab selects every tab between the anchor tab and the clicked tab; every
//!   terminal pane in those tabs joins the shared selection;
//! - on a space selects every space between the anchor space and the clicked space;
//!   every terminal pane in those spaces joins the shared selection;
//! - on a pane header selects every pane between the anchor pane and the clicked pane in
//!   that tab's split order; when the current selection already spans more than one tab,
//!   the clicked pane is toggled in or out instead.
//!
//! The selection itself lives in `BroadcastHandle`; two or more selected panes share
//! typed input.

use super::space_set::TerminalSpaces;
use super::*;

/// Where the last normal selection or range started.
#[derive(Clone, PartialEq)]
pub(super) enum SelectionAnchor {
    /// A tab in the active space; a tab range is anchored here.
    Tab { space: usize, tab: usize },
    /// A space in the window's space set; a space range is anchored here.
    Space(usize),
    /// A terminal-mode path space; a range among those rows is anchored here.
    TerminalSpace(usize),
    /// A terminal pane; a pane range is anchored here.
    Pane(Entity<TerminalView>),
}

impl Workspace {
    /// Clear every selected pane and forget the range anchor.
    pub(super) fn clear_shared_selection(&mut self, cx: &mut Context<Self>) {
        let had_selection = self.broadcast.len() > 0
            || self.selection_anchor.is_some()
            || !self.tabs.selected.is_empty();
        self.broadcast.clear();
        self.selection_anchor = None;
        self.tabs.selected.clear();
        if had_selection {
            cx.notify();
        }
    }

    /// The selected tabs in the active space, in strip order.
    pub(super) fn selected_tabs(&self, cx: &App) -> Vec<usize> {
        let Some(space) = self.spaces.active else {
            return Vec::new();
        };
        let count = self.tabs_in(space, cx);
        let mut tabs: Vec<usize> = self
            .tabs
            .selected
            .iter()
            .copied()
            .filter(|index| *index < count)
            .collect();
        tabs.sort_unstable();
        tabs
    }

    /// Remember `space`'s tab as the start of a tab range.
    pub(super) fn remember_tab_anchor(&mut self, space: usize, tab: usize) {
        self.selection_anchor = Some(SelectionAnchor::Tab { space, tab });
    }

    /// A normal click on a space row clears shared input, anchors a space range there, and
    /// shows the space.
    pub(super) fn select_space(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.spaces.borrowed.is_some() {
            self.restore_project_view(cx);
        }
        if index >= self.spaces.set.read(cx).len() {
            return;
        }
        self.broadcast.clear();
        self.tabs.selected.clear();
        self.selection_anchor = Some(SelectionAnchor::Space(index));
        self.activate(index, window, cx);
    }

    /// Shift-clicking a space selects every space between the anchor space and the clicked
    /// space, shares their terminal panes' input, and shows the clicked space.
    pub(super) fn shift_space_click(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.spaces.borrowed.is_some() {
            self.restore_project_view(cx);
        }
        let count = self.spaces.set.read(cx).len();
        if index >= count {
            return;
        }
        let active = self
            .spaces
            .active
            .filter(|space| *space < count)
            .unwrap_or(index);
        let anchor = match &self.selection_anchor {
            Some(SelectionAnchor::Space(space)) if *space < count => *space,
            Some(SelectionAnchor::Tab { space, .. }) if *space < count => *space,
            Some(SelectionAnchor::Pane(terminal)) => self
                .tab_of_terminal(terminal, cx)
                .map(|(space, _)| space)
                .filter(|space| *space < count)
                .unwrap_or(active),
            _ => active,
        };
        // Keep the original anchor across repeated Shift-clicks; a first Shift-click
        // anchors at the space that was active before it.
        match &self.selection_anchor {
            Some(SelectionAnchor::Space(space)) if *space < count => {}
            _ => self.selection_anchor = Some(SelectionAnchor::Space(anchor)),
        }
        let (low, high) = (anchor.min(index), anchor.max(index));
        let panes: Vec<Entity<TerminalView>> = {
            let spaces = self.spaces.set.read(cx);
            spaces
                .iter()
                .enumerate()
                .filter(|(space, _)| *space >= low && *space <= high)
                .flat_map(|(_, entry)| entry.tabs.iter())
                .flat_map(Tab::terminals)
                .collect()
        };
        self.broadcast.replace(panes);
        self.tabs.selected.clear();
        self.activate(index, window, cx);
        cx.notify();
    }

    /// A normal click on a terminal-mode path space row clears shared input, anchors a
    /// range among those rows, and shows the space.
    pub(super) fn select_terminal_space(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(spaces) = TerminalSpaces::peek(cx) else {
            return;
        };
        if index >= spaces.read(cx).len() {
            return;
        }
        self.broadcast.clear();
        self.tabs.selected.clear();
        self.selection_anchor = Some(SelectionAnchor::TerminalSpace(index));
        self.view_terminal_space(index, window, cx);
    }

    /// Shift-clicking a terminal-mode path space selects the range of those spaces, shares
    /// their terminal panes' input, and shows the clicked space.
    pub(super) fn shift_terminal_space_click(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(spaces) = TerminalSpaces::peek(cx) else {
            return;
        };
        let count = spaces.read(cx).len();
        if index >= count {
            return;
        }
        let borrowed = self.spaces.borrowed.is_some();
        let active = self
            .borrowed_terminal_index(cx)
            .filter(|space| *space < count)
            .unwrap_or(index);
        let anchor = match &self.selection_anchor {
            Some(SelectionAnchor::TerminalSpace(space)) if *space < count => *space,
            Some(SelectionAnchor::Tab { space, .. }) if borrowed && *space < count => *space,
            Some(SelectionAnchor::Pane(terminal)) if borrowed => self
                .tab_of_terminal(terminal, cx)
                .map(|(space, _)| space)
                .filter(|space| *space < count)
                .unwrap_or(active),
            _ => active,
        };
        match &self.selection_anchor {
            Some(SelectionAnchor::TerminalSpace(space)) if *space < count => {}
            _ => self.selection_anchor = Some(SelectionAnchor::TerminalSpace(anchor)),
        }
        let (low, high) = (anchor.min(index), anchor.max(index));
        let panes: Vec<Entity<TerminalView>> = {
            let spaces = spaces.read(cx);
            spaces
                .iter()
                .enumerate()
                .filter(|(space, _)| *space >= low && *space <= high)
                .flat_map(|(_, entry)| entry.tabs.iter())
                .flat_map(Tab::terminals)
                .collect()
        };
        self.broadcast.replace(panes);
        self.tabs.selected.clear();
        self.view_terminal_space(index, window, cx);
        cx.notify();
    }

    /// Shift-clicking a tab selects a range of tabs and activates the clicked tab.
    ///
    /// The range is selected as tabs, whatever each tab holds, so non-terminal tabs can
    /// be closed together; the terminal panes in the range also share typed input.
    pub(super) fn shift_tab_click(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let count = self.tabs_in(space, cx);
        if index >= count {
            return;
        }
        let active_tab = self.active_tab_of(space, cx);
        let anchor_tab = match &self.selection_anchor {
            Some(SelectionAnchor::Tab {
                space: anchor_space,
                tab,
            }) if *anchor_space == space && *tab < count => *tab,
            Some(SelectionAnchor::Pane(terminal)) => self
                .tab_of_terminal(terminal, cx)
                .filter(|(anchor_space, _)| *anchor_space == space)
                .map(|(_, tab)| tab)
                .unwrap_or(active_tab),
            _ => active_tab,
        };
        // Keep the original anchor across repeated Shift-clicks; a first Shift-click
        // anchors at the tab that was active before it.
        match &self.selection_anchor {
            Some(SelectionAnchor::Tab {
                space: anchor_space,
                tab,
            }) if *anchor_space == space && *tab < count => {}
            _ => self.remember_tab_anchor(space, anchor_tab),
        }
        let (low, high) = (anchor_tab.min(index), anchor_tab.max(index));
        self.tabs.selected = (low..=high).collect();
        let panes: Vec<Entity<TerminalView>> = {
            let spaces = self.spaces.set.read(cx);
            let Some(entry) = spaces.get(space) else {
                return;
            };
            entry
                .tabs
                .iter()
                .enumerate()
                .filter(|(tab_index, _)| *tab_index >= low && *tab_index <= high)
                .flat_map(|(_, tab)| tab.terminals())
                .collect()
        };
        self.broadcast.replace(panes);
        self.activate_tab(index, window, cx);
        cx.notify();
    }

    /// Shift-clicking a terminal pane header selects a range of panes in its tab.
    pub(super) fn shift_pane_click(
        &mut self,
        terminal: &Entity<TerminalView>,
        tab: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let panes: Vec<Entity<TerminalView>> = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.tabs.get(tab))
            .map(Tab::terminals)
            .unwrap_or_default();
        if !panes.contains(terminal) {
            return;
        }
        // A range that already spans more than one tab is easier to adjust by toggling a
        // pane than by replacing the whole range.
        let selected_tabs: Vec<usize> = self
            .broadcast
            .targets(None)
            .into_iter()
            .filter_map(|member| self.tab_of_terminal(&member, cx).map(|(_, tab)| tab))
            .collect();
        let multi_tab = selected_tabs
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            > 1;
        if multi_tab {
            self.broadcast.toggle(terminal.clone());
            self.selection_anchor = Some(SelectionAnchor::Pane(terminal.clone()));
            cx.notify();
            return;
        }

        let anchor = match &self.selection_anchor {
            Some(SelectionAnchor::Pane(anchor)) if panes.contains(anchor) => anchor.clone(),
            _ => self
                .focused_terminal(window, cx)
                .filter(|focused| panes.contains(focused))
                .unwrap_or_else(|| terminal.clone()),
        };
        let anchor_index = panes.iter().position(|pane| pane == &anchor).unwrap_or(0);
        let clicked_index = panes
            .iter()
            .position(|pane| pane == terminal)
            .unwrap_or(anchor_index);
        let (low, high) = (
            anchor_index.min(clicked_index),
            anchor_index.max(clicked_index),
        );
        self.selection_anchor = Some(SelectionAnchor::Pane(anchor));
        self.broadcast.replace(panes[low..=high].iter().cloned());
        cx.notify();
    }

    /// A plain click on a pane header clears shared input and focuses a terminal pane.
    pub(super) fn normal_pane_click(
        &mut self,
        terminal: Option<Entity<TerminalView>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.broadcast.clear();
        self.tabs.selected.clear();
        self.selection_anchor = terminal
            .as_ref()
            .map(|terminal| SelectionAnchor::Pane(terminal.clone()));
        if let Some(terminal) = terminal {
            terminal.read(cx).focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }
}
