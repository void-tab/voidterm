//! Opening, revealing, and closing the switcher, and where its keyboard focus starts.

use super::super::*;
use super::SwitcherTarget;

impl Workspace {
    /// Show or hide the workspace switcher panel.
    pub(in crate::workspace) fn toggle_switcher(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.switcher.visible {
            self.close_switcher(window, cx);
        } else {
            self.reveal_switcher(window, cx);
        }
    }

    /// Reveal the workspace switcher and give it the keyboard.
    pub(in crate::workspace) fn reveal_switcher(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs.sidebar_focus = None;
        self.tabs.focus = false;
        self.switcher.visible = true;
        self.clear_switcher_selection();
        self.refresh_switcher_projects();
        self.switcher.cursor = Some(self.switcher_default_target());
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Close the workspace switcher and return the keyboard to the active tab.
    pub(in crate::workspace) fn close_switcher(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_visible = self.switcher.visible;
        self.switcher.visible = false;
        self.switcher.cursor = None;
        self.clear_switcher_selection();
        // A project's context menu belongs to the panel: closing the panel drops it.
        self.overlays.menu = None;
        if was_visible {
            self.focus_active_tab(window, cx);
            cx.notify();
        }
    }

    /// Right from the switcher: close it and give the keyboard back to the focused space
    /// row, so one more Right returns to the terminal.
    pub(in crate::workspace) fn leave_switcher_to_spaces(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.switcher.visible {
            return;
        }
        self.switcher.visible = false;
        self.switcher.cursor = None;
        self.clear_switcher_selection();
        self.overlays.menu = None;
        self.tabs.focus = false;
        if let Some(target) = self.sidebar_default_focus(cx) {
            self.tabs.sidebar_focus = Some(target);
            self.focus.focus(window, cx);
        } else {
            self.focus_active_tab(window, cx);
        }
        cx.notify();
    }

    /// Drop the project multi-selection and its range anchor.
    pub(in crate::workspace) fn clear_switcher_selection(&mut self) {
        self.switcher.selected.clear();
        self.switcher.selection_anchor = None;
    }

    /// The row keyboard focus starts on when the switcher is revealed.
    pub(in crate::workspace) fn switcher_default_target(&self) -> SwitcherTarget {
        if let Some(project) = &self.project {
            SwitcherTarget::Project(project.root.clone())
        } else {
            SwitcherTarget::Terminal
        }
    }
}
