//! Tab creation and closing: opening terminals and documents, new tabs, and closing
//! panes and tabs.

use super::*;

/// How long the pointer rests on `+` before the type picker reveals.
const NEW_TAB_DWELL: Duration = Duration::from_millis(800);

/// Whether closing `pane` would discard unsaved edits.
fn pane_needs_close_prompt(pane: &Pane, cx: &App) -> (bool, bool) {
    let dirty = pane_needs_discard(pane, cx);
    let running = matches!(pane, Pane::Terminal(view) if view.read(cx).has_running_job());
    (dirty, running)
}

pub(in crate::workspace) fn pane_needs_discard(pane: &Pane, cx: &App) -> bool {
    match pane {
        Pane::Code(view) => view.read(cx).needs_discard_confirm(),
        Pane::Markdown(view) => {
            let view = view.read(cx);
            view.has_conflict() && view.is_dirty()
        }
        Pane::Media(view) => view.read(cx).is_dirty(),
        _ => false,
    }
}

impl Workspace {
    /// Append a terminal tab to `space`, choosing remote or local from its kind.
    pub(in crate::workspace) fn add_tab_for_space(
        &mut self,
        space: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_shared_selection(cx);
        // The tab the new one opens beside keeps the pane that held its keyboard.
        if self.spaces.active == Some(space) {
            self.remember_focused_pane(window, cx);
        }
        let Some(terminal) = self.new_terminal_for_space(space, window, cx) else {
            return;
        };
        let added = self.spaces.set.update(cx, |spaces, _| {
            // Another window may have closed the space.
            let entry = spaces.get_mut(space)?;
            entry.tabs.push(Tab::terminal(terminal));
            Some(entry.tabs.len() - 1)
        });
        let Some(added) = added else {
            return;
        };
        self.set_active_tab(space, added);
        self.overlays.menu = None;
        cx.notify();
    }

    /// The tabs the space holds.
    pub(in crate::workspace) fn tabs_in(&self, space: usize, cx: &App) -> usize {
        self.spaces
            .set
            .read(cx)
            .get(space)
            .map(|entry| entry.tabs.len())
            .unwrap_or(0)
    }

    /// The space and tab whose panes hold `terminal`, if it still has a tab.
    pub(in crate::workspace) fn tab_of_terminal(
        &self,
        terminal: &Entity<TerminalView>,
        cx: &App,
    ) -> Option<(usize, usize)> {
        self.spaces
            .set
            .read(cx)
            .iter()
            .enumerate()
            .find_map(|(space, entry)| {
                entry
                    .tabs
                    .iter()
                    .position(|tab| tab.terminals().contains(terminal))
                    .map(|tab| (space, tab))
            })
    }

    /// A note space always has its document tab, inserted first. The editor itself is built
    /// only when the tab is shown, so switching spaces stays cheap.
    pub(in crate::workspace) fn ensure_document_tab(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let topical = self
            .spaces
            .set
            .read(cx)
            .get(index)
            .is_some_and(SpaceEntry::is_topical);
        if !topical {
            return;
        }
        let added = self.spaces.set.update(cx, |spaces, _| {
            let Some(entry) = spaces.get_mut(index) else {
                return false;
            };
            if entry.tabs.iter().any(Tab::contains_document) {
                return false;
            }
            entry.tabs.insert(0, Tab::document());
            true
        });
        if added {
            // The note's tab takes the place the tabs shift to.
            let tab = self.active_tab_of(index, cx) + 1;
            self.set_active_tab(index, tab.min(self.tabs_in(index, cx).saturating_sub(1)));
        }
    }

    pub(in crate::workspace) fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.spaces.active else {
            return;
        };
        self.add_tab_for_space(index, window, cx);
    }

    /// Whether a modal or menu keeps the hover dwell from opening the picker.
    fn new_tab_picker_blocked(&self) -> bool {
        self.shortcuts_blocked()
            || self.overlays.menu.is_some()
            || self.overlays.remotes_menu.is_some()
    }

    /// Collapse the new-tab picker and cancel any pending dwell.
    pub(in crate::workspace) fn close_new_tab_menu(&mut self, cx: &mut Context<Self>) {
        self.tabs.new_tab_generation = self.tabs.new_tab_generation.wrapping_add(1);
        self.tabs.new_tab_dwell = None;
        if self.tabs.new_tab_open {
            self.tabs.new_tab_open = false;
            cx.notify();
        }
    }

    /// The pointer entered or left the `+` slot (the button, or the revealed picker).
    pub(in crate::workspace) fn new_tab_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if self.tabs.new_tab_hovered == hovered {
            return;
        }
        self.tabs.new_tab_hovered = hovered;
        if !hovered {
            self.close_new_tab_menu(cx);
            self.tabs.new_tab_armed = true;
            return;
        }
        if self.tabs.new_tab_open || !self.tabs.new_tab_armed || self.new_tab_picker_blocked() {
            return;
        }
        self.tabs.new_tab_generation = self.tabs.new_tab_generation.wrapping_add(1);
        let generation = self.tabs.new_tab_generation;
        self.tabs.new_tab_dwell = Some(cx.spawn(async move |workspace, cx| {
            cx.background_executor().timer(NEW_TAB_DWELL).await;
            workspace
                .update(cx, |workspace, cx| {
                    if workspace.tabs.new_tab_generation != generation
                        || !workspace.tabs.new_tab_hovered
                        || !workspace.tabs.new_tab_armed
                        || workspace.tabs.new_tab_open
                        || workspace.new_tab_picker_blocked()
                    {
                        return;
                    }
                    workspace.tabs.new_tab_dwell = None;
                    workspace.tabs.new_tab_open = true;
                    cx.notify();
                })
                .ok();
        }));
    }

    /// Shift+click or right-click on `+`: reveal the type picker now.
    pub(in crate::workspace) fn open_new_tab_menu(&mut self, cx: &mut Context<Self>) {
        self.tabs.new_tab_generation = self.tabs.new_tab_generation.wrapping_add(1);
        self.tabs.new_tab_dwell = None;
        self.overlays.menu = None;
        self.overlays.remotes_menu = None;
        if !self.tabs.new_tab_open {
            self.tabs.new_tab_open = true;
            cx.notify();
        }
    }

    /// A plain click on `+`: create a terminal tab and keep the picker closed
    /// while the pointer rests on the button.
    pub(in crate::workspace) fn new_tab_click(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_new_tab_menu(cx);
        self.tabs.new_tab_armed = false;
        self.new_tab(window, cx);
    }

    /// A picker choice: close the picker and create that tab type.
    pub(in crate::workspace) fn pick_new_tab(
        &mut self,
        kind: NewTabKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_new_tab_menu(cx);
        self.tabs.new_tab_armed = false;
        match kind {
            NewTabKind::Terminal => self.new_tab(window, cx),
            NewTabKind::Note => {
                if !self.holds_notes() {
                    return;
                }
                let Some(space) = self.spaces.active else {
                    return;
                };
                let topical = self
                    .spaces
                    .set
                    .read(cx)
                    .get(space)
                    .is_some_and(SpaceEntry::is_topical);
                if topical {
                    self.create_subnote_tab(space, window, cx);
                } else {
                    self.add_document(space, window, cx);
                }
            }
            NewTabKind::Code => self.new_untitled_code_tab(None, window, cx),
        }
    }

    /// Right-click → Delete note on a subnote tab: ask first.
    pub(in crate::workspace) fn request_delete_subnote_at_tab(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let Some(slug) = self.spaces.set.read(cx).get(space).and_then(|entry| {
            let tab = entry.tabs.get(index)?;
            let view = tab.markdown_view()?;
            let view = view.read(cx);
            if !view.is_note() {
                return None;
            }
            entry
                .subnotes
                .iter()
                .find(|note| note.path == view.path)
                .map(|note| note.slug.clone())
        }) else {
            return;
        };
        self.dismiss_overlays();
        self.overlays.confirm_subnote_delete = Some(PendingSubnoteDelete { space, slug });
        cx.notify();
    }

    /// Delete a confirmed subnote: move its file to the trash, close its tabs and
    /// quickshells, and drop it from the space's subnote list.
    pub(in crate::workspace) fn delete_subnote(
        &mut self,
        space: usize,
        slug: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.confirm_subnote_delete = None;
        self.tabs.selected.clear();
        let Some((master_slug, path)) = self.spaces.set.read(cx).get(space).and_then(|entry| {
            let master = entry.topical()?.slug.clone();
            let note = entry.subnote(slug)?;
            Some((master, note.path.clone()))
        }) else {
            cx.notify();
            return;
        };
        let Some(project) = self.project.as_mut() else {
            cx.notify();
            return;
        };
        if let Err(problem) = project.delete_subnote(&master_slug, slug) {
            tracing::error!(%problem, "project: could not delete a subnote");
            self.overlays.error = Some(SharedString::from(problem.to_string()));
            cx.notify();
            return;
        }
        self.remote_note_deleted(&path, None, cx);
        let shells: Vec<Entity<crate::terminal_view::quickshell::Quickshell>> = self
            .documents
            .quickshell_tabs
            .iter()
            .filter(|tab| {
                tab.space == space
                    && matches!(&tab.target, quickshell::QuickshellTarget::File(file) if *file == path)
            })
            .map(|tab| tab.shell.clone())
            .collect();
        self.documents.quickshell_tabs.retain(|tab| {
            !(tab.space == space
                && matches!(&tab.target, quickshell::QuickshellTarget::File(file) if *file == path))
        });
        let mut shown = self.active_tab_of(space, cx);
        shown = self.spaces.set.update(cx, |spaces, cx| {
            let Some(entry) = spaces.get_mut(space) else {
                return shown;
            };
            entry.subnotes.retain(|note| note.slug != slug);
            entry.quickshells.files.remove(&path);
            let mut index = 0;
            while index < entry.tabs.len() {
                let remove_tab = {
                    let tab = &mut entry.tabs[index];
                    loop {
                        let paths: Vec<Vec<usize>> = tab
                            .panes()
                            .into_iter()
                            .filter(|pane| match pane {
                                Pane::Markdown(view) => view.read(cx).path == path,
                                Pane::Quickshell(shell) => shells.contains(shell),
                                _ => false,
                            })
                            .filter_map(|pane| tab.root.path_of(&pane))
                            .collect();
                        let Some(target) = paths.into_iter().min_by_key(Vec::len) else {
                            break false;
                        };
                        if target.is_empty() {
                            break true;
                        }
                        tab.root.remove_at(&target);
                    }
                };
                if remove_tab {
                    entry.tabs.remove(index);
                    if index < shown {
                        shown -= 1;
                    } else if index == shown {
                        shown = shown.min(entry.tabs.len().saturating_sub(1));
                    }
                } else {
                    index += 1;
                }
            }
            shown
        });
        self.set_active_tab(space, shown);
        if self.spaces.active == Some(space) {
            self.focus_active_tab(window, cx);
        }
        cx.notify();
    }

    /// Close the focused pane, leaving the rest of its tab.
    pub(in crate::workspace) fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_pane_checked(false, window, cx);
    }

    fn close_pane_checked(&mut self, force: bool, window: &mut Window, cx: &mut Context<Self>) {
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
        let Some(focused) = self.focused_pane(window, cx) else {
            return;
        };
        let Some(path) = tab.root.path_of(&focused) else {
            return;
        };
        if !force {
            let (dirty, running_job) = pane_needs_close_prompt(&focused, cx);
            if dirty || running_job {
                self.overlays.confirm_discard = Some(PendingDiscard {
                    space,
                    tabs: vec![index],
                    pane: Some(path),
                    dirty,
                    running_job,
                });
                cx.notify();
                return;
            }
        }
        self.close_pane_at(space, index, path, window, cx);
    }

    /// Remove the pane at `path` from `space`'s tab `index`.
    fn close_pane_at(
        &mut self,
        space: usize,
        index: usize,
        path: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_shared_selection(cx);
        // A lone pane is a tab of its own, not a pane of a split: there is none to close.
        let Some(removed) = self.spaces.set.update(cx, |spaces, _| {
            // The tab was there a moment ago: a miss is a bug, not a race.
            let Some(entry) = spaces.get_mut(space) else {
                tracing::warn!("workspace: a pane was closed in a space that is gone");
                return None;
            };
            let Some(tab) = entry.tabs.get_mut(index) else {
                tracing::warn!("workspace: a pane was closed in a tab that is gone");
                return None;
            };
            tab.root.remove_at(&path)
        }) else {
            return;
        };
        let remote = match &removed {
            Pane::Terminal(terminal) => terminal.read(cx).is_remote(),
            _ => false,
        };
        let has_remote = self.spaces.set.read(cx).get(space).is_some_and(|entry| {
            entry
                .tabs
                .iter()
                .flat_map(Tab::terminals)
                .any(|terminal| terminal.read(cx).is_remote())
        });
        // A note space always has its document: closing the pane that holds it puts
        // the document back in a tab of its own.
        if matches!(removed, Pane::Document) {
            self.ensure_document_tab(space, cx);
        }
        self.focus_active_tab(window, cx);
        // Closing the last remote pane ends the connection, as closing its tab does.
        if remote && !has_remote {
            self.disconnect_remote(space, cx);
            return;
        }
        cx.notify();
    }

    /// Discard was confirmed: close the tab or pane that asked.
    pub(in crate::workspace) fn confirm_discard_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.overlays.confirm_discard.take() else {
            return;
        };
        match pending.pane {
            Some(path) => {
                let tab = pending.tabs.first().copied().unwrap_or(0);
                self.close_pane_at(pending.space, tab, path, window, cx);
            }
            None => self.close_tabs_impl(pending.space, pending.tabs, true, window, cx),
        }
    }

    /// Close `index`, or every selected tab when `index` belongs to a multi-tab selection.
    pub(in crate::workspace) fn close_tab(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let selected = self.selected_tabs(cx);
        let tabs = if selected.len() > 1 && selected.contains(&index) {
            selected
        } else {
            vec![index]
        };
        self.close_tab_list(space, tabs, window, cx);
    }

    /// Close every tab after `index` in the active space.
    pub(in crate::workspace) fn close_tabs_to_right(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let count = self.tabs_in(space, cx);
        let tabs: Vec<usize> = (index.saturating_add(1)..count).collect();
        self.close_tab_list(space, tabs, window, cx);
    }

    /// Close every tab in the active space except `index`.
    pub(in crate::workspace) fn close_other_tabs(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        let count = self.tabs_in(space, cx);
        let tabs: Vec<usize> = (0..count).filter(|tab| *tab != index).collect();
        self.close_tab_list(space, tabs, window, cx);
    }

    /// Close the closable tabs in `tabs`, asking once when any tab holds unsaved edits or a
    /// running job.
    fn close_tab_list(
        &mut self,
        space: usize,
        tabs: Vec<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.tabs_in(space, cx);
        let mut tabs: Vec<usize> = tabs.into_iter().filter(|index| *index < count).collect();
        tabs.sort_unstable();
        tabs.dedup();
        // A note space's document tab is permanent.
        tabs.retain(|index| {
            self.spaces
                .set
                .read(cx)
                .get(space)
                .and_then(|entry| entry.tabs.get(*index))
                .is_some_and(|tab| !tab.contains_document())
        });
        if tabs.is_empty() {
            return;
        }
        self.close_tabs_impl(space, tabs, false, window, cx);
    }

    fn close_tabs_impl(
        &mut self,
        space: usize,
        tabs: Vec<usize>,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tabs.is_empty() {
            return;
        }
        if !force {
            let (dirty, running_job) = {
                let spaces = self.spaces.set.read(cx);
                let Some(entry) = spaces.get(space) else {
                    return;
                };
                let mut dirty = false;
                let mut running_job = false;
                for index in &tabs {
                    let Some(tab) = entry.tabs.get(*index) else {
                        continue;
                    };
                    dirty |= tab.panes().iter().any(|pane| pane_needs_discard(pane, cx));
                    running_job |= tab.panes().iter().any(
                        |pane| matches!(pane, Pane::Terminal(view) if view.read(cx).has_running_job()),
                    );
                }
                (dirty, running_job)
            };
            if dirty || running_job {
                self.overlays.confirm_discard = Some(PendingDiscard {
                    space,
                    tabs,
                    pane: None,
                    dirty,
                    running_job,
                });
                cx.notify();
                return;
            }
        }
        // Close from the end: the indices before the one being removed do not shift.
        for index in tabs.into_iter().rev() {
            if index < self.tabs_in(space, cx) {
                self.close_tab_impl(space, index, true, window, cx);
            }
        }
    }

    fn close_tab_impl(
        &mut self,
        space: usize,
        index: usize,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.tabs.get(index))
        else {
            return;
        };
        // A note space's document tab is permanent.
        if tab.contains_document() {
            return;
        }
        let dirty = tab.panes().iter().any(|pane| pane_needs_discard(pane, cx));
        let running_job = tab
            .panes()
            .iter()
            .any(|pane| matches!(pane, Pane::Terminal(view) if view.read(cx).has_running_job()));
        if !force && (dirty || running_job) {
            self.overlays.confirm_discard = Some(PendingDiscard {
                space,
                tabs: vec![index],
                pane: None,
                dirty,
                running_job,
            });
            cx.notify();
            return;
        }
        self.clear_shared_selection(cx);
        self.tabs.selected.clear();
        // A rename that outlived its tab would write into whichever tab takes its place.
        let renaming = self
            .tabs
            .renaming
            .as_ref()
            .map(|rename| (rename.space, rename.tab));
        match renaming {
            Some((rename_space, rename_tab)) if rename_space == space && rename_tab == index => {
                self.tabs.renaming = None;
            }
            Some((rename_space, rename_tab)) if rename_space == space && rename_tab > index => {
                if let Some(rename) = self.tabs.renaming.as_mut() {
                    rename.tab = rename_tab - 1;
                }
            }
            _ => {}
        }
        // A quickshell that came from a block settles into that block when
        // its tab closes: the session is over, and the transcript is the
        // block's text.
        let closing: Vec<Entity<crate::terminal_view::quickshell::Quickshell>> = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.tabs.get(index))
            .map(|tab| {
                tab.panes()
                    .into_iter()
                    .filter_map(|pane| match pane {
                        Pane::Quickshell(shell) => Some(shell),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let shown = self.active_tab_of(space, cx);
        // A clean local tab is kept alive in the closed-tab history so it can reopen
        // with its shell, scrollback, and layout intact. Dirty buffers and running
        // foreground jobs were just discarded by the user's confirmation, so they are
        // not resurrected. Remote tabs and quickshell tabs are runtime state too.
        let reopenable = !dirty
            && !running_job
            && self.spaces.set.read(cx).get(space).is_some_and(|entry| {
                !entry.is_remote()
                    && entry.tabs.get(index).is_some_and(|tab| {
                        !tab.panes()
                            .iter()
                            .any(|pane| matches!(pane, Pane::Quickshell(_) | Pane::Document))
                    })
            });
        let closed_tab = if reopenable {
            let id = self.spaces.set.read(cx).get(space).map(|entry| entry.id);
            let tab = self
                .spaces
                .set
                .read(cx)
                .get(space)
                .and_then(|entry| entry.tabs.get(index))
                .cloned();
            id.zip(tab).map(|(space_id, tab)| ClosedTab {
                space_id,
                index,
                tab,
            })
        } else {
            None
        };
        let has_remote_terminal = self.spaces.set.update(cx, |spaces, cx| {
            // The tab was there a moment ago: a miss is a bug, not a race.
            let Some(entry) = spaces.get_mut(space) else {
                tracing::warn!("workspace: a tab was closed in a space that is gone");
                return false;
            };
            entry.tabs.remove(index);
            entry
                .tabs
                .iter()
                .flat_map(Tab::terminals)
                .any(|terminal| terminal.read(cx).is_remote())
        });
        if let Some(closed) = closed_tab {
            self.closed_tabs.push(closed);
            // Bound the history so closed shells do not accumulate forever.
            if self.closed_tabs.len() > 20 {
                self.closed_tabs.remove(0);
            }
        }
        // The tab the window showed follows the tabs that shift.
        self.set_active_tab(
            space,
            match shown {
                shown if index < shown => shown - 1,
                shown if index == shown => shown.min(self.tabs_in(space, cx).saturating_sub(1)),
                shown => shown,
            },
        );
        // A path space is a terminal workspace: closing its last tab leaves a fresh shell
        // in its root instead of an empty page. A remote space's last tab ends the
        // connection instead, below.
        let empty_path_space = self.spaces.set.read(cx).get(space).is_some_and(|entry| {
            !entry.is_remote() && !entry.is_topical() && entry.tabs.is_empty()
        });
        if empty_path_space && let Some(terminal) = self.new_terminal_for_space(space, window, cx) {
            self.spaces.set.update(cx, |spaces, _| {
                // Another window may have put a tab back meanwhile.
                if let Some(entry) = spaces.get_mut(space)
                    && entry.tabs.is_empty()
                {
                    entry.tabs.push(Tab::terminal(terminal));
                }
            });
            self.set_active_tab(space, 0);
        }
        for shell in closing {
            let from_a_block = self
                .documents
                .quickshell_tabs
                .iter()
                .any(|entry| entry.shell == shell && entry.block.is_some());
            if from_a_block {
                self.settle_quickshell(shell, cx);
            }
        }
        // The tab that takes the closed one's place gives the keyboard back where it was.
        self.focus_active_tab(window, cx);
        self.overlays.menu = None;
        // Closing the last remote pane ends the connection: the remote space disappears and
        // the host returns to the dropdown.
        if self
            .spaces
            .set
            .read(cx)
            .get(space)
            .is_some_and(SpaceEntry::is_remote)
            && !has_remote_terminal
        {
            self.disconnect_remote(space, cx);
            return;
        }
        cx.notify();
    }

    /// Bring the most recently closed tab back into its space, keeping its live panes.
    pub(in crate::workspace) fn reopen_closed_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        while let Some(closed) = self.closed_tabs.pop() {
            let Some(space) = self
                .spaces
                .set
                .read(cx)
                .iter()
                .position(|entry| entry.id == closed.space_id && !entry.is_remote())
            else {
                continue;
            };
            let inserted = self.spaces.set.update(cx, |spaces, _| {
                let entry = spaces.get_mut(space)?;
                let index = closed.index.min(entry.tabs.len());
                entry.tabs.insert(index, closed.tab);
                Some(index)
            });
            let Some(index) = inserted else {
                continue;
            };
            self.clear_shared_selection(cx);
            if self.spaces.active != Some(space) {
                self.activate(space, window, cx);
            }
            self.set_active_tab(space, index);
            self.focus_active_tab(window, cx);
            self.overlays.menu = None;
            cx.notify();
            return;
        }
    }
}
