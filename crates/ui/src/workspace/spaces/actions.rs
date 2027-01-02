//! Space lifecycle and editing actions: creation, activation, deletion, merging, and
//! the shared-set bookkeeping the sidebar follows.

use super::*;

impl Workspace {
    /// Mirror the window's path spaces into the open project's metadata.
    ///
    /// Terminal mode has no project, so its path spaces stay in the session.
    pub(in crate::workspace) fn persist_path_spaces(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.project.as_mut() else {
            return;
        };
        let saved: Vec<PathSpace> = self
            .spaces
            .set
            .read(cx)
            .iter()
            .filter(|entry| !entry.is_remote())
            .filter_map(|entry| match &entry.kind {
                SpaceKind::Path { name, root, .. } => Some(PathSpace {
                    name: name.clone(),
                    root: root.clone(),
                }),
                SpaceKind::Topical { .. } => None,
            })
            .collect();
        if let Err(problem) = project.set_path_spaces(saved) {
            tracing::error!(%problem, "project: could not save path spaces");
        }
    }

    /// Clear a space's command dot once the user can see the space's terminal again.
    pub(in crate::workspace) fn clear_space_status(
        &mut self,
        space: usize,
        cx: &mut Context<Self>,
    ) {
        let cleared = self.spaces.set.update(cx, |spaces, _| {
            spaces.get_mut(space).is_some_and(|entry| {
                entry.status_detail = None;
                entry.status.take().is_some()
            })
        });
        if cleared {
            self.attention.retain(|entry| entry.space != space);
            cx.notify();
        }
    }

    /// Clear the active tab's dot; the other tabs keep theirs until they are shown.
    pub(in crate::workspace) fn clear_active_tab_status(
        &mut self,
        space: usize,
        cx: &mut Context<Self>,
    ) {
        let active = self.active_tab_of(space, cx);
        let cleared = self.spaces.set.update(cx, |spaces, _| {
            let Some(entry) = spaces.get_mut(space) else {
                return false;
            };
            entry
                .tabs
                .get_mut(active)
                .is_some_and(|tab| tab.status.take().is_some())
        });
        if cleared {
            cx.notify();
        }
    }

    /// A path space with exactly one tab and one terminal is wherever that shell is: its
    /// root (where new tabs and splits start) and its sidebar name follow OSC 7. More tabs
    /// or panes have no single cwd, so the space stays put.
    pub(in crate::workspace) fn follow_terminal_cwd(
        &mut self,
        space: usize,
        terminal: &Entity<TerminalView>,
        cx: &mut Context<Self>,
    ) {
        if terminal.read(cx).is_remote() {
            let Some(cwd) = terminal.read(cx).remote_cwd() else {
                return;
            };
            let renamed = self.spaces.set.update(cx, |spaces, _| {
                // Another window may have closed the space.
                spaces
                    .get_mut(space)
                    .is_some_and(|entry| entry.set_remote_cwd(&cwd))
            });
            if renamed {
                if self.spaces.active == Some(space) {
                    self.sync_file_tree(cx);
                }
                cx.notify();
            }
            return;
        }
        // A local fallback pane in a remote space must not rename that space.
        if self
            .spaces
            .set
            .read(cx)
            .get(space)
            .is_some_and(SpaceEntry::is_remote)
        {
            return;
        }
        let entry = self.spaces.set.read(cx).get(space);
        let Some(entry) = entry else {
            return;
        };
        if entry.is_topical() || entry.tabs.len() != 1 {
            return;
        }
        let terminals = entry.tabs[0].terminals();
        if terminals.len() != 1 || terminals[0] != *terminal {
            return;
        }
        let Some(root) = terminal.read(cx).cwd().map(PathBuf::from) else {
            return;
        };
        if !root.is_dir() {
            return;
        }
        let name = path_space_name(&root);
        // The row is named after the directory and tinted by it: a path space that moves
        // with its shell follows both, so the mark names where the shell is now.
        let swatch = theme::swatch(&root.display().to_string());
        let changed = self.spaces.set.update(cx, |spaces, _| {
            // Another window may have closed the space.
            let Some(entry) = spaces.get_mut(space) else {
                return false;
            };
            let SpaceKind::Path {
                name: current,
                root: current_root,
                swatch: current_swatch,
            } = &mut entry.kind
            else {
                return false;
            };
            let moved = current_root.as_path() != root.as_path();
            if moved {
                *current_root = root;
                *current = name;
                *current_swatch = swatch;
                true
            } else {
                false
            }
        });
        if changed {
            self.persist_path_spaces(cx);
            cx.notify();
        }
    }

    /// The directory terminals in the space at `index` start in: the path space's root, or the
    /// project root for a note space.
    pub(in crate::workspace) fn space_root(&self, index: usize, cx: &App) -> PathBuf {
        self.spaces
            .set
            .read(cx)
            .get(index)
            .map(|entry| entry.root().to_path_buf())
            .unwrap_or_else(|| self.work_dir.clone())
    }

    pub(in crate::workspace) fn activate(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.spaces.set.read(cx).len() {
            return;
        }
        // An inline rename belongs to the space it started on.
        let renaming = self.tabs.renaming.take();
        self.tabs.renaming = renaming.filter(|rename| rename.space == index);
        // A tab range belongs to the strip it was selected in.
        self.tabs.selected.clear();
        self.spaces.set.update(cx, |spaces, _| {
            if let Some(entry) = spaces.get_mut(index) {
                entry.status = None;
                entry.status_detail = None;
            }
        });
        self.attention.retain(|entry| entry.space != index);
        // The space being left keeps the pane that held its keyboard.
        self.remember_focused_pane(window, cx);
        self.spaces.active = Some(index);
        if let Some((id, name)) = self
            .spaces
            .set
            .read(cx)
            .get(index)
            .map(|entry| (entry.id, entry.name().to_owned()))
        {
            self.publish(auto::Event::SpaceActivated {
                space: format!("space-{id}"),
                name,
            });
        }
        self.overlays.add_hovered = false;
        self.overlays.add_menu_hovered = false;
        // The tree follows the space that is focused: its directory is where the files are.
        self.sync_file_tree(cx);
        // A space with no tab gets a terminal in its root. The terminal is made outside the
        // update: it is born in a window.
        let empty = self
            .spaces
            .set
            .read(cx)
            .get(index)
            .is_some_and(|entry| entry.tabs.is_empty());
        if empty && let Some(terminal) = self.new_terminal_for_space(index, window, cx) {
            let added = self.spaces.set.update(cx, |spaces, _| {
                // Another window may have closed the space.
                let Some(entry) = spaces.get_mut(index) else {
                    return false;
                };
                entry.tabs.push(Tab::terminal(terminal));
                true
            });
            if added {
                self.set_active_tab(index, 0);
            }
        }
        self.ensure_document_tab(index, cx);
        // The space's active tab gives the keyboard back where it was.
        self.focus_active_tab(window, cx);
        // A file that changed on disk is picked up when its tab is shown.
        self.sync_code_files(window, cx);
        self.clear_active_tab_status(index, cx);
        if self
            .spaces
            .set
            .read(cx)
            .get(index)
            .is_some_and(SpaceEntry::is_remote)
        {
            self.sync_file_tree(cx);
        }
        self.overlays.menu = None;
        cx.notify();
    }

    /// Rename a space's permanent inline title, which rewrites its H1 and file name.
    pub(in crate::workspace) fn rename_space(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.spaces.set.read(cx).get(index) else {
            return;
        };
        if !entry.is_topical() {
            if !entry.is_local_path() {
                return;
            }
            let id = entry.id;
            let name = entry.name().to_owned();
            self.open_path_rename_prompt(PathRenameTarget::Space(id), name, window, cx);
            return;
        }
        self.activate(index, window, cx);
        self.open_document(window, cx);
        if let Some(title) = self
            .document(index, cx)
            .map(|document| document.title.clone())
        {
            title.update(cx, |title, cx| {
                title.focus(window, cx);
                title.select_all(window, cx);
            });
        }
        self.overlays.menu = None;
        cx.notify();
    }

    /// Open a space's Markdown document.
    pub(in crate::workspace) fn open_notes(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .spaces
            .set
            .read(cx)
            .get(index)
            .is_some_and(SpaceEntry::is_topical)
        {
            return;
        }
        self.activate(index, window, cx);
        self.open_document(window, cx);
        self.overlays.menu = None;
        cx.notify();
    }

    pub(in crate::workspace) fn delete_space(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.confirm_delete = None;
        let Some(entry) = self.spaces.set.read(cx).get(index) else {
            cx.notify();
            return;
        };
        if entry.is_remote() {
            // A remote space owns no local file: deleting it closes its sessions and
            // releases the host connection when nothing else on that host remains.
            self.disconnect_remote(index, cx);
            if let Some(active) = self.spaces.active {
                self.activate(active, window, cx);
            }
            cx.notify();
            return;
        }
        // A note space takes its Markdown to `.voidterm/trash`; a path space has no file, so
        // closing it ends its terminals and forgets its saved root.
        let topical = entry.topical().map(|space| {
            let folder = space.path.parent().map(|parent| parent.join(&space.slug));
            (space.slug.clone(), space.path.clone(), folder)
        });
        if let Some((slug, path, folder)) = topical {
            let Some(project) = self.project.as_mut() else {
                cx.notify();
                return;
            };
            if let Err(problem) = project.delete_space(&slug) {
                tracing::error!(%problem, "project: could not delete a space");
                self.overlays.error = Some(SharedString::from(problem.to_string()));
                cx.notify();
                return;
            }
            self.remote_note_deleted(&path, folder.as_deref(), cx);
        }
        self.remove_space_at(index, cx);
        if let Some(active) = self.spaces.active {
            self.activate(active, window, cx);
        }
        cx.notify();
    }

    /// Remove the row at `index`. The space and tab this window shows follow their rows;
    /// callers read anything they need from the row first.
    pub(in crate::workspace) fn remove_space_at(&mut self, index: usize, cx: &mut Context<Self>) {
        self.spaces.set.update(cx, |spaces, _| {
            spaces.remove(index);
        });
        // The rows that shared a name lose their number with the row that made them
        // share it: the remaining path space goes back to the bare directory name.
        self.spaces.set.update(cx, |spaces, _| {
            normalize_path_space_names(spaces.as_mut_slice())
        });
        // The remaining row's metadata must not keep a suffix either: a
        // project opened from disk draws the bare name from the stored root,
        // but the window's next save should not write an old suffix back.
        self.persist_path_spaces(cx);
        self.shared_spaces_changed(cx);
    }

    /// The shared set changed: another window added, removed or moved a space, or changed
    /// the tabs in one.
    ///
    /// The space and tab this window shows follow their spaces by identity, so a window
    /// that adds or removes a row does not move what another window is looking at. A
    /// selection whose space is gone falls back to the nearest row.
    pub(in crate::workspace) fn shared_spaces_changed(&mut self, cx: &mut Context<Self>) {
        // While a terminal-mode space is borrowed the window's `spaces` points at the
        // app's set; the project set's own changes are reconciled when the view returns.
        if self.spaces.borrowed.is_some() {
            return;
        }
        let current: Vec<SpaceId> = self.spaces.set.read(cx).iter().map(SpaceId::of).collect();
        if current != self.spaces.ids {
            let map = space_index_map(&self.spaces.ids, &current);
            // A space past the snapshot is one this window made since: it stays where it is.
            self.spaces.active = match self.spaces.active {
                Some(index) => match map.get(index) {
                    Some(Some(index)) => Some(*index),
                    Some(None) if current.is_empty() => None,
                    Some(None) => Some(index.min(current.len() - 1)),
                    None => Some(index),
                },
                None => None,
            };
            self.spaces.active_tabs = std::mem::take(&mut self.spaces.active_tabs)
                .into_iter()
                .filter_map(|(space, tab)| match map.get(space) {
                    Some(Some(space)) => Some((*space, tab)),
                    Some(None) => None,
                    None => Some((space, tab)),
                })
                .collect();
            // An editor is keyed by the space it belongs to: a moved or renamed space keeps
            // it, and one whose space is gone loses it.
            let live: Vec<u64> = self
                .spaces
                .set
                .read(cx)
                .iter()
                .map(|entry| entry.id)
                .collect();
            self.documents.editors.retain(|id, _| live.contains(id));
            self.tabs.renaming = self.tabs.renaming.take().and_then(|mut rename| {
                rename.space = match map.get(rename.space) {
                    Some(Some(space)) => *space,
                    Some(None) => return None,
                    None => rename.space,
                };
                Some(rename)
            });
            // Bounds and drag marks were measured against the list that no longer exists.
            self.tabs.split_bounds.clear();
            self.tabs.drop_mark = None;
            self.tabs.pane_space_target = None;
            self.tabs.dragging = None;
            self.tabs.revealed = None;
            self.tabs.reveal = None;
            self.spaces.ids = current;
        }
        self.clamp_selections(cx);
    }

    /// Watch a shared set for changes the other windows make.
    pub(in crate::workspace) fn watch_spaces(&mut self, cx: &mut Context<Self>) {
        self.spaces.change = Some(cx.observe(&self.spaces.set, |workspace, _, cx| {
            workspace.shared_spaces_changed(cx);
            cx.notify();
        }));
    }

    /// Show a shared set: it belongs to a project or, in terminal mode, to the app.
    ///
    /// The window's own selection starts over: its spaces are the new set's. Its note
    /// editors stay: a space keeps its process-wide id, so returning to a live project
    /// reuses the editor it left instead of reading and parsing the note again.
    pub(in crate::workspace) fn adopt_spaces(
        &mut self,
        spaces: Entity<SpaceSet>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.spaces.borrowed = None;
        self.spaces.set = spaces;
        self.watch_spaces(cx);
        self.wire_space_terminals(window, cx);
        self.spaces.active = None;
        self.spaces.active_tabs.clear();
        // A live project's quickshells keep their shells across a switch; the shell the
        // note is showing takes the keyboard again, as it did when the project reopened.
        self.spaces.set.update(cx, |spaces, _| {
            for live in spaces
                .iter_mut()
                .flat_map(|entry| entry.quickshells.live_mut())
            {
                live.wants_focus = true;
            }
        });
        self.tabs.renaming = None;
        self.tabs.split_bounds.clear();
        self.tabs.dragging = None;
        self.tabs.drop_mark = None;
        self.tabs.pane_space_target = None;
        self.tabs.selected.clear();
        self.spaces.ids = self.spaces.set.read(cx).iter().map(SpaceId::of).collect();
    }

    /// Keep the space, tab and editor selections inside the shared set: a tab another
    /// window closed takes with it the selection of a tab that is no longer there.
    fn clamp_selections(&mut self, cx: &App) {
        let counts: Vec<usize> = self
            .spaces
            .set
            .read(cx)
            .iter()
            .map(|entry| entry.tabs.len())
            .collect();
        if let Some(active) = self.spaces.active
            && active >= counts.len()
        {
            self.spaces.active = (!counts.is_empty()).then(|| active.min(counts.len() - 1));
        }
        self.spaces
            .active_tabs
            .retain(|space, tab| match counts.get(*space) {
                Some(count) if *count > 0 => {
                    *tab = (*tab).min(count - 1);
                    true
                }
                _ => false,
            });
        if let Some(count) = self.spaces.active.and_then(|space| counts.get(space)) {
            self.tabs.selected.retain(|index| *index < *count);
        }
    }

    /// The space the window is showing.
    ///
    /// The reference lives as long as the borrow of the app, so a caller can read what it
    /// needs and then act on the window.
    pub(in crate::workspace) fn active_space_entry<'a>(
        &self,
        cx: &'a App,
    ) -> Option<&'a SpaceEntry> {
        let index = self.spaces.active?;
        self.spaces.set.read(cx).get(index)
    }

    /// The space at `index`, when it is there.
    pub(in crate::workspace) fn space<'a>(
        &self,
        index: usize,
        cx: &'a App,
    ) -> Option<&'a SpaceEntry> {
        self.spaces.set.read(cx).get(index)
    }

    pub(in crate::workspace) fn create_space(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let created = match self.project.as_mut() {
            Some(project) => project.create_space("New space"),
            None => return,
        };
        match created {
            Ok(space) => {
                let root = self
                    .project
                    .as_ref()
                    .map(|project| project.root.clone())
                    .unwrap_or_else(|| self.work_dir.clone());
                let path = space.path.clone();
                let index = self.spaces.set.update(cx, |spaces, _| {
                    spaces.push(SpaceEntry::note(space, root));
                    spaces.len() - 1
                });
                self.remote_note_created(&path, cx);
                self.activate(index, window, cx);
                // The new space's Markdown is the point of creating it: open it.
                self.open_document(window, cx);
            }
            Err(problem) => {
                tracing::error!(%problem, "project: could not create a space");
                self.overlays.error = Some(SharedString::from(problem.to_string()));
                cx.notify();
            }
        }
    }

    /// The sidebar's `+`: its left click creates a path space, and its menu picks either kind.
    pub(in crate::workspace) fn new_space(
        &mut self,
        kind: NewSpaceKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.add_hovered = false;
        self.overlays.add_menu_hovered = false;
        match kind {
            NewSpaceKind::Path => self.create_path_space(window, cx),
            NewSpaceKind::Note => self.create_space(window, cx),
        }
    }

    /// Add a Markdown document to a path space in place: the space keeps its root and terminal
    /// tabs and becomes a note space. Project mode only; terminal mode has no project to hold
    /// the file.
    pub(in crate::workspace) fn add_document(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = self.spaces.set.read(cx).get(index) else {
            return;
        };
        if entry.is_topical() {
            return;
        }
        let name = entry.name().to_owned();
        let Some(project) = self.project.as_mut() else {
            return;
        };
        match project.create_space(&name) {
            Ok(space) => {
                let note_path = space.path.clone();
                let noted = self.spaces.set.update(cx, |spaces, _| {
                    // Another window may have closed the space.
                    let Some(entry) = spaces.get_mut(index) else {
                        return false;
                    };
                    entry.set_note(space);
                    true
                });
                if !noted {
                    return;
                }
                self.remote_note_created(&note_path, cx);
                self.persist_path_spaces(cx);
                self.activate(index, window, cx);
                self.open_document(window, cx);
            }
            Err(problem) => {
                tracing::error!(%problem, "project: could not add a document to a path space");
                self.overlays.error = Some(SharedString::from(problem.to_string()));
                cx.notify();
            }
        }
    }

    /// The space for `root`, made when the app holds none for it yet.
    ///
    /// A path the app already has a space for is that space: a launch finds the space it
    /// names rather than making a second one for the same directory.
    pub(in crate::workspace) fn ensure_path_space(
        &mut self,
        root: &Path,
        cx: &mut Context<Self>,
    ) -> usize {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let existing = self
            .spaces
            .set
            .read(cx)
            .position(|entry| match &entry.kind {
                SpaceKind::Path {
                    root: space_root, ..
                } => !entry.is_remote() && same_path(space_root, &root),
                SpaceKind::Topical { .. } => false,
            });
        if let Some(index) = existing {
            return index;
        }
        let name = path_space_name(&root);
        self.spaces.set.update(cx, |spaces, _| {
            spaces.push(SpaceEntry::path(root, name));
            spaces.len() - 1
        })
    }

    /// A terminal-only space rooted at the focused shell's directory (or the active space's).
    pub(in crate::workspace) fn create_path_space(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.path_space_root(window, cx);
        let name = path_space_name(&root);
        let index = self.spaces.set.update(cx, |spaces, _| {
            spaces.push(SpaceEntry::path(root, name));
            spaces.len() - 1
        });
        self.persist_path_spaces(cx);
        self.activate(index, window, cx);
    }

    /// Where a new path space is rooted: the focused shell's live directory when it is a real
    /// directory, otherwise the active space's root.
    fn path_space_root(&self, window: &Window, cx: &App) -> PathBuf {
        if let Some(terminal) = self.focused_terminal(window, cx)
            && let Some(cwd) = terminal.read(cx).cwd()
        {
            let path = PathBuf::from(cwd);
            if path.is_dir() {
                return path;
            }
        }
        self.spaces
            .active
            .map(|index| self.space_root(index, cx))
            .unwrap_or_else(|| self.work_dir.clone())
    }

    /// Merge the local path space at `source` into the space at `target`.
    ///
    /// A path space can merge into another path space (most usefully one rooted at the same
    /// directory) or into a note space: the target keeps its identity and folder and gains
    /// the source's tabs. A note space is never merged into another note space; only a path
    /// space is a merge source, so the note's document stays with its own note.
    pub(in crate::workspace) fn merge_space(
        &mut self,
        source: usize,
        target: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if source == target {
            return;
        }
        let len = self.spaces.set.read(cx).len();
        if source >= len || target >= len {
            return;
        }
        let (source_note, target_note, source_remote, target_remote) = {
            let spaces = self.spaces.set.read(cx);
            let Some(source_entry) = spaces.get(source) else {
                return;
            };
            let Some(target_entry) = spaces.get(target) else {
                return;
            };
            (
                source_entry.is_topical(),
                target_entry.is_topical(),
                source_entry.is_remote(),
                target_entry.is_remote(),
            )
        };
        // A note space cannot merge into another note space, and a remote space is a
        // runtime session rather than a local workspace.
        if (source_note && target_note) || source_note || source_remote || target_remote {
            return;
        }
        let active_before = self.spaces.active;
        let target_after = self.spaces.set.update(cx, |spaces, _| {
            let mut entry = spaces.remove(source);
            let target_after = if source < target { target - 1 } else { target };
            if let Some(target_entry) = spaces.get_mut(target_after) {
                target_entry.tabs.append(&mut entry.tabs);
            }
            target_after
        });
        self.spaces.set.update(cx, |spaces, _| {
            normalize_path_space_names(spaces.as_mut_slice())
        });
        self.persist_path_spaces(cx);
        self.shared_spaces_changed(cx);
        if active_before == Some(source) || active_before == Some(target) {
            self.activate(target_after, window, cx);
        } else {
            cx.notify();
        }
    }
}

/// Where each old space sits in the new list, matched by identity in order so duplicated
/// path spaces map to themselves.
///
/// A note renamed in place changes its id but not its row: an unmatched space takes the
/// unmatched row at its own index when it is the same kind of space, so renaming a note
/// does not drop what the window shows for it.
fn space_index_map(old: &[SpaceId], new: &[SpaceId]) -> Vec<Option<usize>> {
    let mut used = vec![false; new.len()];
    let mut map = Vec::with_capacity(old.len());
    for id in old {
        let at = new
            .iter()
            .enumerate()
            .position(|(index, candidate)| !used[index] && candidate == id);
        if let Some(index) = at {
            used[index] = true;
        }
        map.push(at);
    }
    for (index, id) in old.iter().enumerate() {
        if map[index].is_some() {
            continue;
        }
        if index < new.len() && !used[index] && id.same_kind(&new[index]) {
            used[index] = true;
            map[index] = Some(index);
        }
    }
    map
}
