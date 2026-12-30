//! Sidebar header and keyboard focus over the space rows.

use super::*;

impl Workspace {
    /// The sidebar header's title. Project mode names the project; terminal mode has no
    /// project to name, so the header carries the product's name instead.
    pub(in crate::workspace) fn header_title(&self, _cx: &App) -> String {
        match &self.project {
            Some(project) => project.name.clone(),
            None => "voidterm".to_owned(),
        }
    }

    /// The project-space row that should read as active in the sidebar.
    pub(in crate::workspace) fn sidebar_active(&self) -> Option<usize> {
        if self.spaces.borrowed.is_some() {
            None
        } else {
            self.spaces.active
        }
    }

    /// The sidebar's selectable space rows, top to bottom.
    pub(in crate::workspace) fn sidebar_space_targets(
        &self,
        cx: &App,
    ) -> Vec<crate::sidebar::SpaceFocus> {
        use crate::sidebar::SpaceFocus;
        let mut targets: Vec<SpaceFocus> = self
            .space_rows(cx)
            .into_iter()
            .map(|row| SpaceFocus::Local(row.index))
            .collect();
        targets.extend(
            self.terminal_space_rows(cx)
                .into_iter()
                .map(|row| SpaceFocus::Terminal(row.index)),
        );
        targets.extend(
            self.remote_space_rows(cx)
                .into_iter()
                .map(|row| SpaceFocus::Remote(row.index)),
        );
        targets
    }

    /// The row keyboard focus starts on when it returns to the sidebar: the active space
    /// row, else the first row.
    pub(in crate::workspace) fn sidebar_default_focus(
        &self,
        cx: &App,
    ) -> Option<crate::sidebar::SpaceFocus> {
        use crate::sidebar::SpaceFocus;
        let targets = self.sidebar_space_targets(cx);
        if let Some(index) = self.borrowed_terminal_index(cx) {
            let target = SpaceFocus::Terminal(index);
            if targets.contains(&target) {
                return Some(target);
            }
        }
        let active = self.sidebar_active().map(|index| {
            let remote = self
                .project_spaces()
                .read(cx)
                .get(index)
                .is_some_and(SpaceEntry::is_remote);
            if remote {
                SpaceFocus::Remote(index)
            } else {
                SpaceFocus::Local(index)
            }
        });
        active
            .filter(|target| targets.contains(target))
            .or_else(|| targets.into_iter().next())
    }

    /// Move the sidebar's keyboard focus through the space rows and show the row it lands
    /// on. Navigation wraps at the ends.
    pub(in crate::workspace) fn move_sidebar_focus(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::sidebar::SpaceFocus;
        let targets = self.sidebar_space_targets(cx);
        if targets.is_empty() {
            self.focus_content_from_sidebar(window, cx);
            return;
        }
        let active = self.sidebar_active().map(|index| {
            let remote = self
                .project_spaces()
                .read(cx)
                .get(index)
                .is_some_and(SpaceEntry::is_remote);
            if remote {
                SpaceFocus::Remote(index)
            } else {
                SpaceFocus::Local(index)
            }
        });
        let current = self
            .tabs
            .sidebar_focus
            .as_ref()
            .and_then(|focus| targets.iter().position(|target| target == focus));
        let next = match (current, delta.signum()) {
            (Some(index), sign) => {
                (index as isize + sign + targets.len() as isize) % targets.len() as isize
            }
            (None, sign) if sign > 0 => active
                .and_then(|focus| targets.iter().position(|target| target == &focus))
                .unwrap_or(0) as isize,
            (None, _) => targets.len() as isize - 1,
        };
        let target = targets[next as usize];
        self.content.tree.focused = false;
        self.tabs.sidebar_focus = Some(target);
        match target {
            SpaceFocus::Local(index) | SpaceFocus::Remote(index) => {
                self.activate_project_space(index, window, cx);
            }
            SpaceFocus::Terminal(index) => self.view_terminal_space(index, window, cx),
        }
        // Activation gives the terminal the keyboard; bring it back to the focused row.
        self.tabs.sidebar_focus = Some(target);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Left from a focused space row: open the workspace switcher.
    pub(in crate::workspace) fn open_switcher_from_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.sidebar_focus.take().is_some() {
            self.reveal_switcher(window, cx);
        }
    }

    /// Right/Enter/Escape from a focused space row: give the keyboard back to the terminal.
    pub(in crate::workspace) fn focus_content_from_sidebar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.sidebar_focus.take().is_some() {
            self.focus_active_tab(window, cx);
            cx.notify();
        }
    }
}
