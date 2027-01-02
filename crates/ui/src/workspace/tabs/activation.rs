//! Tab activation, selection, strip focus, and pane keyboard focus.

use super::*;

impl Workspace {
    pub(in crate::workspace) fn active_tab<'a>(&self, cx: &'a App) -> Option<&'a Tab> {
        let entry = self.active_space_entry(cx)?;
        let active = self.active_tab_of(self.spaces.active?, cx);
        entry.tabs.get(active)
    }

    /// Activate the tab at `index` in the active space. The tab being left keeps the pane
    /// that held its keyboard; the tab being shown gives the keyboard back where it was.
    ///
    /// A normal tab click clears any shared-input selection and anchors a tab range here.
    pub(in crate::workspace) fn select_tab(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let count = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .map_or(0, |entry| entry.tabs.len());
        if index >= count {
            return;
        }
        self.broadcast.clear();
        self.tabs.selected.clear();
        self.remember_tab_anchor(space, index);
        self.activate_tab(index, window, cx);
    }

    /// Activate a tab without touching the shared-input selection.
    pub(in crate::workspace) fn activate_tab(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let count = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .map_or(0, |entry| entry.tabs.len());
        if index >= count {
            return;
        }
        self.remember_focused_pane(window, cx);
        self.set_active_tab(space, index);
        self.focus_active_tab(window, cx);
        // The tree marks the file the active tab shows: switching between file tabs
        // moves the tree's selection with them.
        self.select_active_file_in_tree(cx);
        // A file that changed on disk is picked up when its tab is shown.
        self.sync_code_files(window, cx);
        cx.notify();
    }

    /// Give the tab strip the keyboard, focusing the active tab.
    pub(in crate::workspace) fn focus_tab_strip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.focus {
            return;
        }
        let Some(space) = self.spaces.active else {
            return;
        };
        let count = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .map_or(0, |entry| entry.tabs.len());
        if count == 0 {
            return;
        }
        self.tabs.sidebar_focus = None;
        self.content.tree.focused = false;
        if self.switcher.visible {
            self.switcher.visible = false;
            self.switcher.cursor = None;
        }
        self.tabs.focus = true;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Cycle the active tab from the focused tab strip, keeping the strip's keyboard.
    pub(in crate::workspace) fn cycle_tab_focus(
        &mut self,
        step: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.tabs.focus {
            return;
        }
        let Some(space) = self.spaces.active else {
            return;
        };
        let count = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .map_or(0, |entry| entry.tabs.len());
        if count == 0 {
            self.focus_content_from_tabs(window, cx);
            return;
        }
        self.cycle_tab(step, window, cx);
        self.tabs.focus = true;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Down/Enter/Escape from the focused tab strip: focus the tab's page.
    pub(in crate::workspace) fn focus_content_from_tabs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if std::mem::take(&mut self.tabs.focus) {
            self.focus_active_tab(window, cx);
            cx.notify();
        }
    }

    /// Activate the tab `step` places from the active one, wrapping around.
    pub(in crate::workspace) fn cycle_tab(
        &mut self,
        step: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let count = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .map_or(0, |entry| entry.tabs.len());
        if count == 0 {
            return;
        }
        let active = self.active_tab_of(space, cx) as isize;
        let next = (active + step).rem_euclid(count as isize) as usize;
        self.select_tab(next, window, cx);
    }

    /// Bring the active tab into view in the strip.
    ///
    /// The strip scrolls, so a tab that is off the viewport is a tab the user
    /// cannot find. The tab is kept a fillet's width inside the viewport: the
    /// active tab's flare reaches past the tab it belongs to, and the
    /// viewport's edge would cut it.
    ///
    /// The strip's bounds are the last frame's, so a reveal that moves the
    /// strip waits for the next frame and settles there.
    pub(in crate::workspace) fn reveal_active_tab(&mut self) {
        let Some((space, tab)) = self.tabs.reveal else {
            return;
        };
        if self.spaces.active != Some(space) {
            self.tabs.reveal = None;
            return;
        }
        let scroll = &self.tabs.scroll;
        // The strip has not been laid out yet, or the tab is not in it.
        let Some(bounds) = scroll.bounds_for_item(tab) else {
            return;
        };
        let viewport = scroll.bounds();
        let offset = scroll.offset();
        let margin = px(theme::TAB_FILLET);
        let target = if bounds.left() + offset.x < viewport.left() + margin {
            viewport.left() + margin - bounds.left()
        } else if bounds.right() + offset.x > viewport.right() - margin {
            viewport.right() - margin - bounds.right()
        } else {
            offset.x
        };
        if target != offset.x {
            scroll.set_offset(point(target, offset.y));
            return;
        }
        self.tabs.reveal = None;
    }

    /// The pane with keyboard focus: a terminal, or the document in a split.
    pub(in crate::workspace) fn focused_pane(&self, window: &Window, cx: &App) -> Option<Pane> {
        let space = self.spaces.active?;
        let entry = self.active_space_entry(cx)?;
        let tab = entry.tabs.get(self.active_tab_of(space, cx))?;
        tab.panes()
            .into_iter()
            .find(|pane| self.pane_is_focused(pane, space, window, cx))
    }

    /// Whether the pane holds the keyboard.
    fn pane_is_focused(&self, pane: &Pane, space: usize, window: &Window, cx: &App) -> bool {
        match pane {
            Pane::Terminal(terminal) => terminal.read(cx).is_focused(window),
            Pane::Quickshell(shell) => shell.read(cx).is_focused(window),
            Pane::Document => self.document(space, cx).is_some_and(|document| {
                document.state.read(cx).focus_handle(cx).is_focused(window)
            }),
            Pane::Code(view) => view.read(cx).focus_handle(cx).is_focused(window),
            Pane::Markdown(view) => view.read(cx).focus_handle(cx).is_focused(window),
            Pane::Media(view) => view.read(cx).focus_handle(cx).is_focused(window),
            Pane::Plugin { plugin, pane, .. } => self
                .content
                .plugin_views
                .get(&format!("{plugin}.{pane}"))
                .is_some_and(|view| view.read(cx).focus_handle(cx).is_focused(window)),
        }
    }

    /// The pane with keyboard focus anywhere in the active space, and the tab that holds
    /// it. The keyboard can sit in a tab that is no longer the active one.
    fn focused_pane_in_space(&self, window: &Window, cx: &App) -> Option<(usize, Pane)> {
        let space = self.spaces.active?;
        let entry = self.active_space_entry(cx)?;
        entry.tabs.iter().enumerate().find_map(|(index, tab)| {
            tab.panes()
                .into_iter()
                .find(|pane| self.pane_is_focused(pane, space, window, cx))
                .map(|pane| (index, pane))
        })
    }

    /// Remember the pane that holds the keyboard, in the tab that owns it, so that tab
    /// gives the keyboard back where it was when it is shown again.
    pub(in crate::workspace) fn remember_focused_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let Some((tab, pane)) = self.focused_pane_in_space(window, cx) else {
            return;
        };
        self.spaces.set.update(cx, |spaces, _| {
            let Some(entry) = spaces.get_mut(space) else {
                return;
            };
            if let Some(slot) = entry.tabs.get_mut(tab) {
                slot.focused = Some(pane);
            }
        });
    }

    /// Give keyboard focus to a pane, or to the tab's first terminal when `pane` is `None`.
    pub(in crate::workspace) fn focus_pane(
        &self,
        pane: Option<&Pane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let Some(entry) = self.active_space_entry(cx) else {
            return;
        };
        let active = self.active_tab_of(space, cx);
        match pane {
            Some(Pane::Terminal(terminal)) => {
                terminal.read(cx).focus_handle(cx).focus(window, cx);
            }
            Some(Pane::Quickshell(shell)) => {
                shell.read(cx).focus_handle(cx).focus(window, cx);
            }
            Some(Pane::Document) => {
                if let Some(document) = self.document(space, cx) {
                    document.state.read(cx).focus_handle(cx).focus(window, cx);
                }
            }
            Some(Pane::Code(view)) => {
                view.read(cx).focus_handle(cx).focus(window, cx);
            }
            Some(Pane::Markdown(view)) => {
                view.read(cx).focus_handle(cx).focus(window, cx);
            }
            Some(Pane::Media(view)) => {
                view.read(cx).focus_handle(cx).focus(window, cx);
            }
            Some(Pane::Plugin { plugin, pane, .. }) => {
                if let Some(view) = self.content.plugin_views.get(&format!("{plugin}.{pane}")) {
                    view.read(cx).focus_handle(cx).focus(window, cx);
                }
            }
            None => {
                if let Some(terminal) = entry.active_terminal(active) {
                    terminal.read(cx).focus_handle(cx).focus(window, cx);
                }
            }
        }
    }

    /// Focus the pane in `direction` from the focused one.
    pub(in crate::workspace) fn focus_pane_in(
        &mut self,
        direction: PaneDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs.sidebar_focus = None;
        self.tabs.focus = false;
        let Some(space) = self.spaces.active else {
            return;
        };
        let index = self.active_tab_of(space, cx);
        let Some(tab) = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.tabs.get(index))
        else {
            return;
        };
        let Some(focused) = self
            .focused_pane(window, cx)
            .or_else(|| tab.root.first_pane())
        else {
            return;
        };
        let Some(path) = tab.root.path_of(&focused) else {
            return;
        };
        let Some(target) = tab.root.neighbour(&path, direction) else {
            return;
        };
        let Some(pane) = tab.root.pane_at(&target) else {
            return;
        };
        self.focus_pane(Some(&pane), window, cx);
    }

    /// Give keyboard focus back to whatever the active tab shows: the pane that held it
    /// when the tab was left, if it is still there, else the tab's first pane.
    pub(in crate::workspace) fn focus_active_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs.sidebar_focus = None;
        self.tabs.focus = false;
        let Some(space) = self.spaces.active else {
            return;
        };
        let active = self.active_tab_of(space, cx);
        let Some(pane) = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.tabs.get(active))
            .and_then(|tab| tab.restore_pane())
        else {
            return;
        };
        // The note's editor is built on demand: a tab that shows the note needs the
        // editor before it can take the keyboard.
        let needs_editor = matches!(pane, Pane::Document) && self.document(space, cx).is_none();
        if needs_editor {
            self.ensure_document(space, window, cx);
        }
        self.focus_pane(Some(&pane), window, cx);
    }
}
