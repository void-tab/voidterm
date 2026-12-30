//! Keyboard focus: whether the pane's focus handle holds the keyboard, and whether the
//! window that holds it is the one the user is looking at.

use super::super::*;

impl TerminalView {
    /// Whether this pane has keyboard focus.
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// Whether the pane holds the keyboard in a window the user is looking at.
    pub(in crate::terminal_view) fn focused_in_an_active_window(&self) -> bool {
        self.focused
            .iter()
            .any(|(id, focused)| *focused && self.window_active.get(id).copied().unwrap_or(false))
    }
}
