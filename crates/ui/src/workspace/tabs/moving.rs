//! Moving tabs and panes: reordering tabs and spaces, dragging a tab to another space,
//! and moving a pane to another space.

use super::*;

impl Workspace {
    /// A tab was dropped on another one: `from` lands on the side of `to` where the line was
    /// painted, and the same tab stays active.
    pub(in crate::workspace) fn move_tab(
        &mut self,
        from: usize,
        to: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = window;
        let after = match self.tabs.drop_mark {
            Some(DropMark::Tab(slot)) if slot.index == to => slot.after,
            _ => from < to,
        };
        self.tabs.drop_mark = None;
        let Some(space) = self.spaces.active else {
            cx.notify();
            return;
        };
        let count = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .map_or(0, |entry| entry.tabs.len());
        if from >= count || to >= count {
            cx.notify();
            return;
        }
        self.clear_shared_selection(cx);
        let boundary = to + usize::from(after);
        let insert = if boundary > from {
            boundary - 1
        } else {
            boundary
        };
        if insert == from {
            cx.notify();
            return;
        }
        self.spaces.set.update(cx, |spaces, _| {
            let Some(entry) = spaces.get_mut(space) else {
                return;
            };
            let tab = entry.tabs.remove(from);
            entry.tabs.insert(insert, tab);
        });
        self.set_active_tab(
            space,
            active_after_move(self.active_tab_of(space, cx), from, insert),
        );
        cx.notify();
    }

    /// A space was dropped on another row: `from` lands on the side of `to` where the line was
    /// painted. The active space and an in-place rename follow their row.
    pub(in crate::workspace) fn move_space(
        &mut self,
        from: usize,
        to: usize,
        cx: &mut Context<Self>,
    ) {
        let after = match self.tabs.drop_mark {
            Some(DropMark::Space(slot)) if slot.index == to => slot.after,
            _ => from < to,
        };
        self.tabs.drop_mark = None;
        let count = self.spaces.set.read(cx).len();
        if from >= count || to >= count {
            cx.notify();
            return;
        }
        let boundary = to + usize::from(after);
        let insert = if boundary > from {
            boundary - 1
        } else {
            boundary
        };
        if insert == from {
            cx.notify();
            return;
        }
        self.spaces.set.update(cx, |spaces, _| {
            let entry = spaces.remove(from);
            spaces.insert(insert, entry);
        });
        // The rows move with the space and tab each window shows; the remap matches them
        // by identity, so the selection does not stay on the row that took the vacated
        // index.
        self.shared_spaces_changed(cx);
        cx.notify();
    }

    /// The pointer is over a tab (`Tab`) or a space row (`Space`): paint the line at its slot.
    pub(in crate::workspace) fn tab_drag_hover(
        &mut self,
        hover: DragHover,
        cx: &mut Context<Self>,
    ) {
        let next = match hover {
            DragHover::Over(slot) => Some(DropMark::Tab(slot)),
            DragHover::Away { index } => match self.tabs.drop_mark {
                Some(DropMark::Tab(slot)) if slot.index == index => None,
                mark => mark,
            },
        };
        self.set_drop_mark(next, cx);
    }

    pub(in crate::workspace) fn space_drag_hover(
        &mut self,
        hover: DragHover,
        cx: &mut Context<Self>,
    ) {
        let next = match hover {
            DragHover::Over(slot) => Some(DropMark::Space(slot)),
            DragHover::Away { index } => match self.tabs.drop_mark {
                Some(DropMark::Space(slot)) if slot.index == index => None,
                mark => mark,
            },
        };
        self.set_drop_mark(next, cx);
    }

    fn set_drop_mark(&mut self, mark: Option<DropMark>, cx: &mut Context<Self>) {
        if self.tabs.drop_mark != mark {
            self.tabs.drop_mark = mark;
            cx.notify();
        }
    }

    /// A tab was dropped on a space row: move it into that space.
    pub(in crate::workspace) fn move_tab_to_space(
        &mut self,
        drag: &TabDrag,
        target: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs.pane_space_target = None;
        self.tabs.drop_mark = None;
        self.tabs.pane_drop = None;
        let Some(dragging) = self.tabs.dragging.take() else {
            cx.notify();
            return;
        };
        let Some(source) = self.spaces.active else {
            cx.notify();
            return;
        };
        if dragging.space != source || dragging.tab != drag.index {
            cx.notify();
            return;
        }
        self.move_tab_between_spaces(source, drag.index, target, window, cx);
    }

    /// Move a tab from one space to another. The source space stays usable: a path space
    /// refills an emptied strip with a fresh shell, and a remote space whose last remote
    /// session left does not close a connection that moved with the tab.
    fn move_tab_between_spaces(
        &mut self,
        source: usize,
        tab_index: usize,
        target: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let len = self.spaces.set.read(cx).len();
        if source == target || source >= len || target >= len {
            cx.notify();
            return false;
        }
        let Some((movable, moved_panes, moved_remote, source_remote)) =
            self.spaces.set.read(cx).get(source).map(|entry| {
                let tab = entry.tabs.get(tab_index);
                let moved_panes = tab.map(Tab::panes).unwrap_or_default();
                let moved_remote = tab.is_some_and(|tab| {
                    tab.terminals()
                        .iter()
                        .any(|terminal| terminal.read(cx).is_remote())
                });
                (
                    tab.is_some_and(|tab| !tab.contains_document()),
                    moved_panes,
                    moved_remote,
                    entry.is_remote(),
                )
            })
        else {
            cx.notify();
            return false;
        };
        if !movable || moved_panes.is_empty() {
            cx.notify();
            return false;
        }
        self.clear_shared_selection(cx);
        // The tab the pane came from keeps the pane that held its keyboard.
        self.remember_focused_pane(window, cx);
        let active = self.active_tab_of(source, cx);
        let moved = self.spaces.set.update(cx, |spaces, _| {
            let tab = {
                let entry = spaces.get_mut(source)?;
                if tab_index >= entry.tabs.len() {
                    return None;
                }
                entry.tabs.remove(tab_index)
            };
            let target_entry = spaces.get_mut(target)?;
            target_entry.tabs.push(tab);
            Some(())
        });
        if moved.is_none() {
            cx.notify();
            return false;
        }
        self.retarget_quickshells(&moved_panes, target);
        let remaining = self.tabs_in(source, cx);
        self.set_active_tab(
            source,
            match active {
                active if tab_index < active => active - 1,
                active if tab_index == active => active.min(remaining.saturating_sub(1)),
                active => active,
            },
        );
        let source_path_empty = self.spaces.set.read(cx).get(source).is_some_and(|entry| {
            !entry.is_remote() && !entry.is_topical() && entry.tabs.is_empty()
        });
        if source_path_empty {
            if let Some(terminal) = self.new_terminal_for_space(source, window, cx) {
                self.spaces.set.update(cx, |spaces, _| {
                    if let Some(entry) = spaces.get_mut(source)
                        && entry.tabs.is_empty()
                    {
                        entry.tabs.push(Tab::terminal(terminal));
                    }
                });
                self.set_active_tab(source, 0);
            }
        } else {
            let (source_empty, has_remote) = self
                .spaces
                .set
                .read(cx)
                .get(source)
                .map(|entry| {
                    (
                        entry.tabs.is_empty(),
                        entry
                            .tabs
                            .iter()
                            .flat_map(Tab::terminals)
                            .any(|terminal| terminal.read(cx).is_remote()),
                    )
                })
                .unwrap_or((false, false));
            if source_remote && source_empty && !has_remote {
                if moved_remote {
                    // The moved tab still holds the SSH session; keep the connection and
                    // only drop the now-empty remote space row.
                    self.remove_space_at(source, cx);
                    self.dismiss_overlays();
                } else {
                    self.disconnect_remote(source, cx);
                }
            }
        }
        self.focus_active_tab(window, cx);
        self.overlays.menu = None;
        cx.notify();
        true
    }

    fn retarget_quickshells(&mut self, panes: &[Pane], target: usize) {
        for pane in panes {
            if let Pane::Quickshell(shell) = pane {
                for entry in &mut self.documents.quickshell_tabs {
                    if entry.shell == *shell {
                        entry.space = target;
                    }
                }
            }
        }
    }

    /// A pane was dropped on a space row: take it out of its source split and make it a tab
    /// of the target space. A document cannot leave its space, because each note space
    /// owns its own document.
    pub(in crate::workspace) fn move_pane_to_space(
        &mut self,
        drag: &PaneDrag,
        target: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs.pane_space_target = None;
        self.tabs.drop_mark = None;
        self.tabs.pane_drop = None;
        let Some(source) = self.spaces.active else {
            cx.notify();
            return;
        };
        let valid_source = self
            .spaces
            .set
            .read(cx)
            .get(source)
            .is_some_and(|entry| entry.id == drag.space_id);
        if !valid_source || target == source || target >= self.spaces.set.read(cx).len() {
            cx.notify();
            return;
        }
        // The pane was rendered in the active tab of the active space, so only that tab's
        // path names it.
        if drag.tab != self.active_tab_of(source, cx) {
            cx.notify();
            return;
        }
        // A header on a whole-tab pane (a file, plugin or quickshell tab) moves the tab.
        if drag.path.is_empty() {
            self.move_tab_between_spaces(source, drag.tab, target, window, cx);
            return;
        }
        let movable = self
            .spaces
            .set
            .read(cx)
            .get(source)
            .and_then(|entry| entry.tabs.get(drag.tab))
            .and_then(|tab| tab.root.pane_at(&drag.path))
            .is_some_and(|pane| !matches!(pane, Pane::Document));
        if !movable {
            cx.notify();
            return;
        }
        // The tab the pane left keeps the pane that held its keyboard.
        self.remember_focused_pane(window, cx);
        let moved = self.spaces.set.update(cx, |spaces, _| {
            let source_tab = spaces.get_mut(source)?.tabs.get_mut(drag.tab)?;
            let pane = source_tab.root.remove_at(&drag.path)?;
            let target_entry = spaces.get_mut(target)?;
            target_entry.tabs.push(Tab::pane(pane.clone()));
            Some(pane)
        });
        let Some(pane) = moved else {
            cx.notify();
            return;
        };
        self.retarget_quickshells(std::slice::from_ref(&pane), target);
        self.focus_active_tab(window, cx);
        // Removing the last remote pane ends the remote space, as closing it does. A remote
        // pane that moved somewhere else is still running, so its connection stays open.
        let (source_remote, source_has_remote, source_has_panes) = self
            .spaces
            .set
            .read(cx)
            .get(source)
            .map(|entry| {
                (
                    entry.is_remote(),
                    entry
                        .tabs
                        .iter()
                        .flat_map(Tab::terminals)
                        .any(|terminal| terminal.read(cx).is_remote()),
                    entry.tabs.iter().any(|tab| !tab.panes().is_empty()),
                )
            })
            .unwrap_or((false, false, false));
        if source_remote && !source_has_remote && !source_has_panes {
            let moved_remote = matches!(
                &pane,
                Pane::Terminal(terminal) if terminal.read(cx).is_remote()
            );
            if moved_remote {
                // Leave the SSH connection state alone: the moved shell still uses it.
                self.remove_space_at(source, cx);
                self.dismiss_overlays();
            } else {
                self.disconnect_remote(source, cx);
            }
        }
        self.overlays.menu = None;
        cx.notify();
    }

    /// The pointer is over the space row at `index` while a pane is dragged, or away from
    /// every row when `None`.
    pub(in crate::workspace) fn pane_space_drag_hover(
        &mut self,
        index: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let next = index.filter(|&index| index < self.spaces.set.read(cx).len());
        if self.tabs.pane_space_target != next {
            self.tabs.pane_space_target = next;
            cx.notify();
        }
    }
}
