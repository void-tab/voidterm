//! Context menu construction for spaces, tabs, terminals, the file tree, and quickshells.

use super::super::spaces::same_path;
use super::super::*;
use super::entry::core_id;
use super::invoke::tree_arg;

impl Workspace {
    /// Right-click on a sidebar space: Rename, Notes, Delete.
    pub(in crate::workspace) fn open_space_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.spaces.borrowed.is_some() {
            self.restore_project_view(cx);
        }
        if index >= self.spaces.set.read(cx).len() {
            return;
        }
        self.dismiss_overlays();
        let mut items = if self
            .spaces
            .set
            .read(cx)
            .get(index)
            .is_some_and(SpaceEntry::is_topical)
        {
            let subnotes: Vec<(String, String)> = self
                .spaces
                .set
                .read(cx)
                .get(index)
                .map(|entry| {
                    entry
                        .subnotes
                        .iter()
                        .map(|note| (note.name.clone(), note.slug.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let mut items = vec![
                MenuEntry::new(
                    "Rename",
                    core_id(command_ids::core::SPACE_RENAME),
                    serde_json::json!({ "index": index }),
                    IconName::Pencil,
                ),
                MenuEntry::new(
                    "Notes",
                    core_id(command_ids::core::SPACE_NOTES),
                    serde_json::json!({ "index": index }),
                    IconName::NotebookPen,
                ),
            ];
            for (position, (name, slug)) in subnotes.iter().enumerate() {
                let mut entry = MenuEntry::new(
                    name.clone(),
                    core_id(command_ids::core::SPACE_OPEN_SUBNOTE),
                    serde_json::json!({ "index": index, "slug": slug }),
                    IconName::NotebookText,
                );
                entry.separator_before = position == 0;
                items.push(entry);
            }
            let mut delete = MenuEntry::new(
                "Delete",
                core_id(command_ids::core::SPACE_DELETE),
                serde_json::json!({ "index": index }),
                IconName::Trash,
            );
            delete.separator_before = !subnotes.is_empty();
            items.push(delete);
            items
        } else {
            let mut items = vec![
                MenuEntry::new(
                    "Rename",
                    core_id(command_ids::core::SPACE_RENAME),
                    serde_json::json!({ "index": index }),
                    IconName::Pencil,
                ),
                MenuEntry::new(
                    "New tab",
                    core_id(command_ids::core::PANE_NEW_TAB),
                    serde_json::Value::Null,
                    IconName::Plus,
                ),
            ];
            // A quickshell settles into a note, and a note is what "Add
            // document" makes: only a project holds either, so terminal mode
            // offers neither.
            if self.holds_notes() {
                items.push(MenuEntry::new(
                    "New quickshell",
                    core_id(command_ids::core::PANE_NEW_QUICKSHELL),
                    serde_json::Value::Null,
                    IconName::Terminal,
                ));
                items.push(MenuEntry::new(
                    "Add document",
                    core_id(command_ids::core::SPACE_ADD_DOCUMENT),
                    serde_json::json!({ "index": index }),
                    IconName::FilePlus,
                ));
            }
            // A path space is the only merge source: it can merge into another path
            // space (most usefully one on the same directory) or into a note space.
            // A note space is never offered as a merge source into another note.
            let source_root = self
                .spaces
                .set
                .read(cx)
                .get(index)
                .map(|entry| entry.root().to_path_buf());
            let candidates: Vec<(usize, String, bool)> = source_root
                .as_deref()
                .map(|source_root| {
                    let spaces = self.spaces.set.read(cx);
                    let mut names: HashMap<&str, usize> = HashMap::new();
                    for (candidate_index, candidate) in spaces.iter().enumerate() {
                        if candidate_index != index && !candidate.is_remote() {
                            *names.entry(candidate.name()).or_default() += 1;
                        }
                    }
                    let mut seen: HashMap<&str, usize> = HashMap::new();
                    spaces
                        .iter()
                        .enumerate()
                        .filter(|(candidate_index, candidate)| {
                            *candidate_index != index && !candidate.is_remote()
                        })
                        .map(|(candidate_index, candidate)| {
                            let same_root =
                                !candidate.is_topical() && same_path(candidate.root(), source_root);
                            let name = candidate.name();
                            let count = names.get(name).copied().unwrap_or(0);
                            let label = if count > 1 {
                                let number = seen.entry(name).or_default();
                                *number += 1;
                                if same_root {
                                    format!("Merge with {name} #{}", *number)
                                } else {
                                    format!("Merge into {name} #{}", *number)
                                }
                            } else if same_root {
                                format!("Merge with {name}")
                            } else {
                                format!("Merge into {name}")
                            };
                            (candidate_index, label, same_root)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let mut candidates = candidates;
            candidates.sort_by_key(|(_, _, same_root)| !*same_root);
            for (position, (target, label, _)) in candidates.into_iter().enumerate() {
                let mut entry = MenuEntry::new(
                    label,
                    core_id(command_ids::core::SPACE_MERGE),
                    serde_json::json!({ "source": index, "target": target }),
                    IconName::GitMerge,
                );
                entry.separator_before = position == 0;
                items.push(entry);
            }
            items.push(MenuEntry::new(
                "Close space",
                core_id(command_ids::core::SPACE_DELETE),
                serde_json::json!({ "index": index }),
                IconName::Trash,
            ));
            items
        };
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

    /// Right-click on a tab: rename it, split it, or close it. The note tab's Rename edits the
    /// space's permanent inline title, so the space is renamed from its tab.
    pub(in crate::workspace) fn open_tab_menu(
        &mut self,
        index: usize,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        if !self.tabs.selected.contains(&index) {
            self.clear_shared_selection(cx);
        }
        let selected_count = if self.tabs.selected.contains(&index) {
            self.selected_tabs(cx).len()
        } else {
            1
        };
        let Some(tab) = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .and_then(|entry| entry.tabs.get(index))
        else {
            return;
        };
        let tab_count = self
            .spaces
            .set
            .read(cx)
            .get(space)
            .map_or(0, |entry| entry.tabs.len());
        let (rename_command, rename_index) = if tab.is_document() {
            (core_id(command_ids::core::SPACE_RENAME), space)
        } else {
            (core_id(command_ids::core::TAB_RENAME), index)
        };
        let contains_document = tab.contains_document();
        let markdown_raw = tab.markdown_view().map(|view| view.read(cx).is_raw());
        let is_subnote = tab
            .markdown_view()
            .is_some_and(|view| view.read(cx).is_note());
        let has_terminal = !tab.terminals().is_empty();
        let notify_on_finish = tab.notify_on_finish;
        self.dismiss_overlays();
        let mut items = vec![
            MenuEntry::new(
                "Rename",
                rename_command,
                serde_json::json!({ "index": rename_index }),
                IconName::Pencil,
            ),
            MenuEntry::new(
                "Split right",
                core_id(command_ids::core::TAB_SPLIT_RIGHT),
                serde_json::json!({ "index": index }),
                IconName::Columns2,
            ),
            MenuEntry::new(
                "Split down",
                core_id(command_ids::core::TAB_SPLIT_DOWN),
                serde_json::json!({ "index": index }),
                IconName::Rows2,
            ),
            MenuEntry::new(
                "New tab",
                core_id(command_ids::core::PANE_NEW_TAB),
                serde_json::Value::Null,
                IconName::Plus,
            ),
            MenuEntry::new(
                "Open file…",
                core_id(command_ids::core::TAB_OPEN_FILE),
                serde_json::Value::Null,
                IconName::FileCode,
            ),
        ];
        if let Some(raw) = markdown_raw {
            items.push(MenuEntry::new(
                if raw { "Edit as Markdown" } else { "Edit raw" },
                core_id(command_ids::core::TAB_MARKDOWN_RAW),
                serde_json::json!({ "index": index }),
                IconName::FileCode,
            ));
        }
        if has_terminal {
            items.push(MenuEntry::new(
                if notify_on_finish {
                    "Disable command notifications"
                } else {
                    "Notify on command finish"
                },
                core_id(command_ids::core::TAB_NOTIFY),
                serde_json::json!({ "index": index }),
                if notify_on_finish {
                    IconName::BellOff
                } else {
                    IconName::Bell
                },
            ));
        }
        if !contains_document {
            items.push(MenuEntry::new(
                if selected_count > 1 {
                    "Close selected tabs"
                } else {
                    "Close tab"
                },
                core_id(command_ids::core::TAB_CLOSE_AT),
                serde_json::json!({ "index": index }),
                IconName::X,
            ));
        }
        if tab_count > 1 {
            items.push(MenuEntry::new(
                "Close other tabs",
                core_id(command_ids::core::TAB_CLOSE_OTHERS),
                serde_json::json!({ "index": index }),
                IconName::X,
            ));
            items.push(MenuEntry::new(
                "Close tabs to the right",
                core_id(command_ids::core::TAB_CLOSE_RIGHT),
                serde_json::json!({ "index": index }),
                IconName::X,
            ));
        }
        if is_subnote {
            let mut delete = MenuEntry::new(
                "Delete note",
                core_id(command_ids::core::TAB_DELETE_SUBNOTE),
                serde_json::json!({ "index": index }),
                IconName::Trash,
            );
            delete.separator_before = true;
            items.push(delete);
        }
        let context = self.plugin_menu_context(MenuTarget::Tab, position, cx);
        self.append_plugin_menu(MenuTarget::Tab, &mut items, &context);
        self.overlays.menu = Some(Menu {
            position,
            items,
            highlight: None,
            terminal: None,
        });
        cx.notify();
    }

    pub(in crate::workspace) fn open_menu(
        &mut self,
        position: Point<Pixels>,
        terminal: Entity<TerminalView>,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_overlays();
        let has_selection = terminal.read(cx).has_selection();
        let has_command = terminal
            .read(cx)
            .last_command_block()
            .is_some_and(|block| !block.command.trim().is_empty());
        let mut items = Vec::new();
        // The selection goes into a note, and only a project holds notes.
        if has_selection && self.holds_notes() {
            items.push(MenuEntry::new(
                "Insert selection into note",
                core_id(command_ids::core::PANE_INSERT_SELECTION),
                serde_json::Value::Null,
                IconName::ClipboardPaste,
            ));
        }
        if has_command && self.holds_notes() {
            items.push(MenuEntry::new(
                "Insert last command into note",
                core_id(command_ids::core::PANE_INSERT_LAST_COMMAND),
                serde_json::Value::Null,
                IconName::ClipboardPaste,
            ));
        }
        if has_selection {
            items.push(MenuEntry::new(
                "Copy",
                core_id(command_ids::core::PANE_COPY),
                serde_json::Value::Null,
                IconName::Copy,
            ));
        }
        items.extend([
            MenuEntry::new(
                "Paste",
                core_id(command_ids::core::PANE_PASTE),
                serde_json::Value::Null,
                IconName::ClipboardPaste,
            ),
            MenuEntry::new(
                "Split right",
                core_id(command_ids::core::PANE_SPLIT_RIGHT),
                serde_json::Value::Null,
                IconName::Columns2,
            ),
            MenuEntry::new(
                "Split down",
                core_id(command_ids::core::PANE_SPLIT_DOWN),
                serde_json::Value::Null,
                IconName::Rows2,
            ),
            MenuEntry::new(
                "Close pane",
                core_id(command_ids::core::PANE_CLOSE_PANE),
                serde_json::Value::Null,
                IconName::X,
            ),
        ]);
        let notify_on_finish = self.spaces.active.is_some_and(|space| {
            let tab = self.active_tab_of(space, cx);
            self.spaces
                .set
                .read(cx)
                .get(space)
                .and_then(|entry| entry.tabs.get(tab))
                .is_some_and(|tab| tab.notify_on_finish)
        });
        items.push(MenuEntry::new(
            if notify_on_finish {
                "Disable command notifications"
            } else {
                "Notify on command finish"
            },
            core_id(command_ids::core::TAB_NOTIFY),
            serde_json::Value::Null,
            if notify_on_finish {
                IconName::BellOff
            } else {
                IconName::Bell
            },
        ));
        let context =
            self.plugin_menu_context_for(MenuTarget::TerminalPane, position, Some(&terminal), cx);
        self.append_plugin_menu(MenuTarget::TerminalPane, &mut items, &context);
        self.overlays.menu = Some(Menu {
            position,
            items,
            highlight: None,
            terminal: Some(terminal),
        });
        cx.notify();
    }

    /// Right-click on the file tree's section header: create entries in the tree's root,
    /// or include or hide hidden files.
    pub(in crate::workspace) fn open_tree_menu(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_overlays();
        let show_hidden = self.content.tree.show_hidden;
        let show_ignored = self.content.tree.show_ignored;
        let filter_open = self.content.tree_filter.is_some();
        let mut items = Vec::new();
        let remote_tree = self
            .file_tree_is_remote(cx)
            .then(|| {
                self.content
                    .remote
                    .tree
                    .as_ref()
                    .map(|tree| (tree.host.clone(), tree.root.clone()))
            })
            .flatten();
        if !self.file_tree_is_remote(cx) {
            let root = if self.content.tree.root.as_os_str().is_empty() {
                self.files_root(cx)
            } else {
                self.content.tree.root.clone()
            };
            items.push(MenuEntry::new(
                "New file",
                core_id(command_ids::core::FILES_NEW_FILE),
                tree_arg(&root),
                IconName::FilePlus,
            ));
            items.push(MenuEntry::new(
                "New folder",
                core_id(command_ids::core::FILES_NEW_FOLDER),
                tree_arg(&root),
                IconName::FolderPlus,
            ));
            if self.content.tree_clipboard.is_some() {
                let mut paste = MenuEntry::new(
                    "Paste",
                    core_id(command_ids::core::FILES_PASTE),
                    tree_arg(&root),
                    IconName::ClipboardPaste,
                );
                paste.separator_before = true;
                items.push(paste);
            }
            let mut filter = MenuEntry::new(
                if filter_open {
                    "Close file filter"
                } else {
                    "Filter files"
                },
                core_id(command_ids::core::FILES_FILTER),
                serde_json::Value::Null,
                IconName::Search,
            );
            filter.separator_before = true;
            items.push(filter);
        } else if let Some((host, root)) = remote_tree {
            items.push(MenuEntry::new(
                "Open Folder",
                core_id(command_ids::core::FILES_REMOTE_OPEN_FOLDER),
                serde_json::json!({ "host": host, "path": root }),
                IconName::Folder,
            ));
            items.push(MenuEntry::new(
                "New file",
                core_id(command_ids::core::FILES_REMOTE_NEW_FILE),
                serde_json::json!({ "host": host, "dir": root }),
                IconName::FilePlus,
            ));
            items.push(MenuEntry::new(
                "New folder",
                core_id(command_ids::core::FILES_REMOTE_NEW_FOLDER),
                serde_json::json!({ "host": host, "dir": root }),
                IconName::FolderPlus,
            ));
            if self
                .content
                .remote
                .clipboard
                .as_ref()
                .is_some_and(|clipboard| clipboard.host == host)
            {
                let mut paste = MenuEntry::new(
                    "Paste",
                    core_id(command_ids::core::FILES_PASTE),
                    serde_json::json!({ "host": host, "dir": root }),
                    IconName::ClipboardPaste,
                );
                paste.separator_before = true;
                items.push(paste);
            }
        }
        items.push(MenuEntry::new(
            if show_ignored {
                "Hide ignored files"
            } else {
                "Include ignored files"
            },
            core_id(command_ids::core::SPACE_TOGGLE_IGNORED_FILES),
            serde_json::Value::Null,
            if show_ignored {
                IconName::EyeOff
            } else {
                IconName::Eye
            },
        ));
        items.push(MenuEntry::new(
            if show_hidden {
                "Hide hidden files"
            } else {
                "Include hidden files"
            },
            core_id(command_ids::core::SPACE_TOGGLE_HIDDEN_FILES),
            serde_json::Value::Null,
            if show_hidden {
                IconName::EyeOff
            } else {
                IconName::Eye
            },
        ));
        self.overlays.menu = Some(Menu {
            position,
            items,
            highlight: None,
            terminal: None,
        });
        cx.notify();
    }

    /// Right-click on a row in the file tree: new entries, cut, copy, paste, copy
    /// path, rename, delete.
    pub(in crate::workspace) fn open_tree_row_menu(
        &mut self,
        path: &Path,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.file_tree_is_remote(cx) {
            let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
            let Some(remote) = self.content.remote.files.get(&absolute).cloned() else {
                return;
            };
            self.dismiss_overlays();
            // Right-clicking an unselected row selects it; right-clicking inside a
            // multi-selection keeps the selection for batch actions.
            if let Some(tree) = self.content.remote.tree.as_mut() {
                if !tree.selected.contains(&absolute) {
                    tree.selected.clear();
                    tree.selected.insert(absolute.clone());
                    tree.anchor = Some(absolute.clone());
                }
                tree.cursor = Some(absolute.clone());
            }
            let dir = if remote.is_dir {
                remote.path.clone()
            } else {
                remote_parent_path(&remote.path)
            };
            let can_paste = remote.is_dir
                && self
                    .content
                    .remote
                    .clipboard
                    .as_ref()
                    .is_some_and(|clipboard| clipboard.host == remote.host);
            let mut items = Vec::new();
            if remote.is_dir {
                items.push(MenuEntry::new(
                    "Open Folder",
                    core_id(command_ids::core::FILES_REMOTE_OPEN_FOLDER),
                    serde_json::json!({ "host": remote.host, "path": remote.path }),
                    IconName::Folder,
                ));
            }
            items.push(MenuEntry::new(
                "New file",
                core_id(command_ids::core::FILES_REMOTE_NEW_FILE),
                serde_json::json!({ "host": remote.host, "dir": dir }),
                IconName::FilePlus,
            ));
            items.push(MenuEntry::new(
                "New folder",
                core_id(command_ids::core::FILES_REMOTE_NEW_FOLDER),
                serde_json::json!({ "host": remote.host, "dir": dir }),
                IconName::FolderPlus,
            ));
            let mut cut = MenuEntry::new(
                "Cut",
                core_id(command_ids::core::FILES_CUT),
                tree_arg(&absolute),
                IconName::Scissors,
            );
            cut.separator_before = true;
            items.push(cut);
            items.push(MenuEntry::new(
                "Copy",
                core_id(command_ids::core::FILES_COPY),
                tree_arg(&absolute),
                IconName::Copy,
            ));
            if can_paste {
                items.push(MenuEntry::new(
                    "Paste",
                    core_id(command_ids::core::FILES_PASTE),
                    serde_json::json!({ "host": remote.host, "dir": remote.path }),
                    IconName::ClipboardPaste,
                ));
            }
            items.push(MenuEntry::new(
                "Copy path",
                core_id(command_ids::core::FILES_REMOTE_COPY_PATH),
                tree_arg(&PathBuf::from(&remote.path)),
                IconName::Link,
            ));
            let mut rename = MenuEntry::new(
                "Rename",
                core_id(command_ids::core::FILES_REMOTE_RENAME),
                serde_json::json!({
                    "host": remote.host,
                    "path": remote.path,
                }),
                IconName::Pencil,
            );
            rename.separator_before = true;
            items.push(rename);
            items.push(MenuEntry::new(
                "Delete",
                core_id(command_ids::core::FILES_DELETE),
                tree_arg(&absolute),
                IconName::Trash,
            ));
            self.overlays.menu = Some(Menu {
                position,
                items,
                highlight: None,
                terminal: None,
            });
            cx.notify();
            return;
        }
        self.dismiss_overlays();
        // Right-clicking an unselected row selects it; right-clicking inside a
        // multi-selection keeps the selection for batch actions.
        let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if !self.content.tree.selected.contains(&absolute) {
            self.content.tree.select_only(&absolute);
        } else {
            self.content.tree.cursor = Some(absolute.clone());
        }
        let is_dir = absolute.is_dir();
        // A directory's new entries go inside it; a file's go beside it.
        let dir = if is_dir {
            path.to_path_buf()
        } else {
            path.parent().map(Path::to_path_buf).unwrap_or_default()
        };
        let mut items = vec![
            MenuEntry::new(
                "New file",
                core_id(command_ids::core::FILES_NEW_FILE),
                tree_arg(&dir),
                IconName::FilePlus,
            ),
            MenuEntry::new(
                "New folder",
                core_id(command_ids::core::FILES_NEW_FOLDER),
                tree_arg(&dir),
                IconName::FolderPlus,
            ),
        ];
        let mut cut = MenuEntry::new(
            "Cut",
            core_id(command_ids::core::FILES_CUT),
            tree_arg(path),
            IconName::Scissors,
        );
        cut.separator_before = true;
        items.push(cut);
        items.push(MenuEntry::new(
            "Copy",
            core_id(command_ids::core::FILES_COPY),
            tree_arg(path),
            IconName::Copy,
        ));
        if is_dir && self.content.tree_clipboard.is_some() {
            items.push(MenuEntry::new(
                "Paste",
                core_id(command_ids::core::FILES_PASTE),
                tree_arg(path),
                IconName::ClipboardPaste,
            ));
        }
        items.push(MenuEntry::new(
            "Copy path",
            core_id(command_ids::core::FILES_COPY_PATH),
            tree_arg(path),
            IconName::Link,
        ));
        items.push(MenuEntry::new(
            "Copy relative path",
            core_id(command_ids::core::FILES_COPY_RELATIVE_PATH),
            tree_arg(path),
            IconName::Link,
        ));
        items.push(MenuEntry::new(
            "Duplicate",
            core_id(command_ids::core::FILES_DUPLICATE),
            tree_arg(path),
            IconName::Copy,
        ));
        let mut terminal = MenuEntry::new(
            "Open terminal here",
            core_id(command_ids::core::FILES_OPEN_TERMINAL),
            tree_arg(path),
            IconName::SquareTerminal,
        );
        terminal.separator_before = true;
        items.push(terminal);
        items.push(MenuEntry::new(
            "Reveal in file manager",
            core_id(command_ids::core::FILES_REVEAL),
            tree_arg(path),
            IconName::Folder,
        ));
        let mut rename = MenuEntry::new(
            "Rename",
            core_id(command_ids::core::FILES_RENAME),
            tree_arg(path),
            IconName::Pencil,
        );
        rename.separator_before = true;
        items.push(rename);
        items.push(MenuEntry::new(
            "Delete",
            core_id(command_ids::core::FILES_DELETE),
            tree_arg(path),
            IconName::Trash,
        ));
        self.overlays.menu = Some(Menu {
            position,
            items,
            highlight: None,
            terminal: None,
        });
        cx.notify();
    }

    /// Right-click on a quickshell in the note: open it in a tab of its own.
    ///
    /// The quickshell in the note is the note's own business: its menu is
    /// the shell's, not the text's.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::workspace) fn open_quickshell_menu(
        &mut self,
        space: usize,
        block: BlockId,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.open_quickshell_menu_for(
            space,
            quickshell::QuickshellTarget::Master,
            block,
            position,
            cx,
        );
    }

    /// Right-click on a quickshell in any Markdown note or file: open it in a
    /// tab of its own.
    pub(in crate::workspace) fn open_quickshell_menu_for(
        &mut self,
        space: usize,
        target: quickshell::QuickshellTarget,
        block: BlockId,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_overlays();
        self.overlays.menu_quickshell = Some((space, target, block));
        self.overlays.menu = Some(Menu {
            position,
            items: vec![MenuEntry::new(
                "Open in tab",
                core_id(command_ids::core::QUICKSHELL_OPEN_IN_TAB),
                serde_json::Value::Null,
                IconName::ExternalLink,
            )],
            highlight: None,
            terminal: None,
        });
        cx.notify();
    }
}

/// The parent directory of a remote path string.
fn remote_parent_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some(("", _)) => "/".to_owned(),
        Some((parent, _)) if !parent.is_empty() => parent.to_owned(),
        _ => "~".to_owned(),
    }
}
