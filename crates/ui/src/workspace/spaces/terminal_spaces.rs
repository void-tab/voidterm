//! Terminal-mode path spaces: watching the app's set, borrowing a row into a project
//! window, and the view, rename, close, and import actions on those rows.

use super::*;

use super::super::menus::core_id;
use super::super::space_set::TerminalSpaces;

impl Workspace {
    /// Watch the app's terminal-mode spaces while a project window shows the path spaces
    /// that live there. The subscription is made once per terminal set.
    pub(in crate::workspace) fn watch_terminal_spaces(&mut self, cx: &mut Context<Self>) {
        if self.project.is_none() {
            self.spaces.terminal = None;
            return;
        }
        let Some(spaces) = TerminalSpaces::peek(cx) else {
            self.spaces.terminal = None;
            return;
        };
        if self
            .spaces
            .terminal
            .as_ref()
            .is_some_and(|(current, _)| *current == spaces)
        {
            return;
        }
        let subscription = cx.observe(&spaces, |workspace, _, cx| {
            workspace.terminal_spaces_notify(cx);
        });
        self.spaces.terminal = Some((spaces, subscription));
    }

    /// The project's spaces, even while this window borrows a terminal-mode space.
    pub(in crate::workspace) fn project_spaces(&self) -> &Entity<SpaceSet> {
        self.spaces
            .borrowed
            .as_ref()
            .map(|borrowed| &borrowed.project_spaces)
            .unwrap_or(&self.spaces.set)
    }

    /// The terminal-mode path-space row currently borrowed by this window, if any.
    pub(in crate::workspace) fn borrowed_terminal_index(&self, cx: &App) -> Option<usize> {
        let borrowed = self.spaces.borrowed.as_ref()?;
        let spaces = TerminalSpaces::peek(cx)?;
        let spaces = spaces.read(cx);
        spaces.iter().position(|entry| entry.id == borrowed.id)
    }

    /// The terminal-mode spaces changed: keep the borrowed row on the same space, or return
    /// to the project if the borrowed space was moved or closed.
    fn terminal_spaces_notify(&mut self, cx: &mut Context<Self>) {
        if self.spaces.borrowed.is_some() {
            match self.borrowed_terminal_index(cx) {
                Some(index) => {
                    if self.spaces.active != Some(index) {
                        self.spaces.active = Some(index);
                        self.spaces.active_tabs.clear();
                        self.tabs.selected.clear();
                        self.tabs.revealed = None;
                        self.tabs.reveal = None;
                    }
                }
                None => {
                    self.restore_project_view(cx);
                    return;
                }
            }
        }
        cx.notify();
    }

    /// Return from a borrowed terminal-mode space to the project's own spaces.
    pub(in crate::workspace) fn restore_project_view(&mut self, cx: &mut Context<Self>) {
        let Some(borrowed) = self.spaces.borrowed.take() else {
            return;
        };
        self.tabs.renaming = None;
        self.tabs.split_bounds.clear();
        self.tabs.dragging = None;
        self.tabs.drop_mark = None;
        self.tabs.pane_space_target = None;
        self.tabs.selected.clear();
        self.spaces.set = borrowed.project_spaces;
        self.spaces.active = borrowed.project_active;
        self.spaces.active_tabs = borrowed.project_active_tabs;
        self.tabs.revealed = borrowed.project_revealed_tab;
        self.tabs.reveal = borrowed.project_tab_reveal;
        self.shared_spaces_changed(cx);
        self.sync_file_tree(cx);
        self.session_mark_dirty(cx);
        cx.notify();
    }

    /// Select a project space, leaving any borrowed terminal-mode view first.
    pub(in crate::workspace) fn activate_project_space(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.spaces.borrowed.is_some() {
            self.restore_project_view(cx);
        }
        self.activate(index, window, cx);
    }

    /// Show a terminal-mode path space inside the open project, or switch to terminal mode
    /// and activate it when no project is open.
    pub(in crate::workspace) fn view_terminal_space(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project.is_some() {
            self.view_terminal_space_in_project(index, window, cx);
            return;
        }
        let Some(terminal) = TerminalSpaces::peek(cx) else {
            return;
        };
        let Some((root, local_path)) = terminal
            .read(cx)
            .get(index)
            .map(|entry| (entry.root().to_path_buf(), entry.is_local_path()))
        else {
            return;
        };
        if !local_path {
            return;
        }
        self.work_dir = root.clone();
        self.project = None;
        self.ensure_disk_watch(&root);
        self.snippets = None;
        let spaces = TerminalSpaces::get(cx);
        self.adopt_spaces(spaces, window, cx);
        self.dismiss_overlays();
        self.overlays.error = None;
        let fallback = self.ensure_path_space(&root, cx);
        let chosen = if index < self.spaces.set.read(cx).len() {
            index
        } else {
            fallback
        };
        self.spaces.terminal = None;
        self.activate(chosen, window, cx);
        self.sync_file_tree(cx);
        cx.notify();
    }

    /// Show a terminal-mode path space in this project window without changing modes: the
    /// sidebar keeps the project, while the content and tab strip show the borrowed space's
    /// tabs, and the dashed row is highlighted.
    fn view_terminal_space_in_project(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = TerminalSpaces::peek(cx) else {
            return;
        };
        let Some(id) = terminal
            .read(cx)
            .get(index)
            .filter(|entry| entry.is_local_path())
            .map(|entry| entry.id)
        else {
            return;
        };
        match self.spaces.borrowed.as_mut() {
            None => {
                let project_spaces = self.spaces.set.clone();
                let project_active = self.spaces.active;
                let project_active_tabs = self.spaces.active_tabs.clone();
                let project_revealed_tab = self.tabs.revealed;
                let project_tab_reveal = self.tabs.reveal;
                self.spaces.borrowed = Some(BorrowedSpace {
                    project_spaces,
                    project_active,
                    project_active_tabs,
                    project_revealed_tab,
                    project_tab_reveal,
                    id,
                });
            }
            Some(borrowed) => borrowed.id = id,
        }
        self.spaces.set = terminal;
        self.spaces.active = None;
        self.spaces.active_tabs.clear();
        self.tabs.revealed = None;
        self.tabs.reveal = None;
        self.tabs.renaming = None;
        self.dismiss_overlays();
        self.overlays.error = None;
        if index < self.spaces.set.read(cx).len() {
            self.activate(index, window, cx);
        } else {
            self.restore_project_view(cx);
        }
    }

    /// Right-click on a terminal-mode path space shown in a project: view, move it into
    /// the project, rename it, or close it.
    pub(in crate::workspace) fn open_terminal_space_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = TerminalSpaces::peek(cx) else {
            return;
        };
        let valid = terminal
            .read(cx)
            .get(index)
            .is_some_and(SpaceEntry::is_local_path);
        if !valid {
            return;
        }
        self.dismiss_overlays();
        let view_label = if self.project.is_some() {
            "View in project"
        } else {
            "View in terminal mode"
        };
        let mut items = vec![
            MenuEntry::new(
                view_label,
                core_id(command_ids::core::SPACE_TERMINAL_VIEW),
                serde_json::json!({ "index": index }),
                IconName::SquareTerminal,
            ),
            MenuEntry::new(
                "Rename",
                core_id(command_ids::core::SPACE_TERMINAL_RENAME),
                serde_json::json!({ "index": index }),
                IconName::Pencil,
            ),
        ];
        if self.project.is_some() {
            items.push(MenuEntry::new(
                "Move into project",
                core_id(command_ids::core::SPACE_TERMINAL_IMPORT),
                serde_json::json!({ "index": index }),
                IconName::FolderInput,
            ));
        }
        items.push(MenuEntry::new(
            "Close space",
            core_id(command_ids::core::SPACE_TERMINAL_CLOSE),
            serde_json::json!({ "index": index }),
            IconName::Trash,
        ));
        let context = self.plugin_menu_context(MenuTarget::SidebarSpace, position, cx);
        self.append_plugin_menu(MenuTarget::SidebarSpace, &mut items, &context);
        self.overlays.menu = Some(Menu {
            position,
            items,
            highlight: None,
            terminal: None,
        });
        cx.notify();
    }

    /// Rename a terminal-mode path space from a project window.
    pub(in crate::workspace) fn rename_terminal_space(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = TerminalSpaces::peek(cx) else {
            return;
        };
        let Some((id, name)) = terminal
            .read(cx)
            .get(index)
            .filter(|entry| entry.is_local_path())
            .map(|entry| (entry.id, entry.name().to_owned()))
        else {
            return;
        };
        self.open_path_rename_prompt(PathRenameTarget::Terminal(id), name, window, cx);
    }

    /// Close a terminal-mode path space from a project window.
    pub(in crate::workspace) fn close_terminal_space(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(terminal) = TerminalSpaces::peek(cx) else {
            return;
        };
        let valid = terminal
            .read(cx)
            .get(index)
            .is_some_and(SpaceEntry::is_local_path);
        if !valid {
            return;
        }
        terminal.update(cx, |spaces, _| {
            spaces.remove(index);
            normalize_path_space_names(spaces.as_mut_slice());
        });
        cx.notify();
    }

    /// Move a terminal-mode path space into the open project.
    pub(in crate::workspace) fn import_terminal_space(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.project.is_none() {
            return;
        }
        if self.spaces.borrowed.is_some() {
            self.restore_project_view(cx);
        }
        let Some(terminal) = TerminalSpaces::peek(cx) else {
            return;
        };
        let valid = terminal
            .read(cx)
            .get(index)
            .is_some_and(SpaceEntry::is_local_path);
        if !valid {
            return;
        }
        let entry = terminal.update(cx, |spaces, _| {
            let entry = spaces.remove(index);
            normalize_path_space_names(spaces.as_mut_slice());
            entry
        });
        let new_index = self.spaces.set.update(cx, |spaces, _| {
            spaces.push(entry);
            spaces.len() - 1
        });
        self.persist_path_spaces(cx);
        self.shared_spaces_changed(cx);
        if self.spaces.active.is_none() {
            self.activate(new_index, window, cx);
        } else {
            cx.notify();
        }
    }
}
