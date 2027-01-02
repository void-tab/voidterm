//! What the tree does: the props the sidebar draws, selection and keyboard navigation,
//! showing and hiding it, opening a row, file operations, and deleting entries.

use super::helpers::{
    copy_tree_path, move_tree_path, tree_drop_destination, unique_copy_destination,
};
use super::*;

impl Workspace {
    /// The file tree's rows, as the sidebar draws them.
    pub(in crate::workspace) fn file_tree_props(&self, cx: &App) -> sidebar::FileTreeProps {
        if let Some(host) = self.active_remote_host(cx) {
            let tree = self
                .content
                .remote
                .tree
                .as_ref()
                .filter(|tree| tree.host == host);
            let cut: HashSet<PathBuf> = self
                .content
                .remote
                .clipboard
                .as_ref()
                .filter(|clipboard| clipboard.cut && clipboard.host == host)
                .map(|clipboard| {
                    clipboard
                        .entries
                        .iter()
                        .filter_map(|entry| self.remote_mirror_path(&clipboard.host, &entry.path))
                        .collect()
                })
                .unwrap_or_default();
            let rows = tree.map_or_else(|| Rc::new(Vec::new()), |tree| tree.drawn.clone());
            let tree_root = tree.map_or("~", |tree| tree.root.as_str());
            let loading = tree.is_none_or(|tree| !tree.loaded);
            return sidebar::FileTreeProps {
                root: format!("{host}: {tree_root}"),
                root_path: PathBuf::new(),
                rows,
                collapsed: self.content.tree.collapsed,
                active: self.open_code_file_path(cx),
                cut: Rc::new(cut),
                selected: Rc::new(tree.map(|tree| tree.selected.clone()).unwrap_or_default()),
                cursor: tree.and_then(|tree| tree.cursor.clone()),
                focused: false,
                show_ignored: false,
                loading,
                filter: String::new(),
                filter_input: None,
                drop_target: self.content.tree.drop_target.clone(),
                reveal: None,
                scroll: self.content.tree_scroll.clone(),
            };
        }
        let root = self.content.tree.root.clone();
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| display_path(&root));
        let cut = self
            .content
            .tree_clipboard
            .as_ref()
            .filter(|clipboard| clipboard.cut)
            .map(|clipboard| clipboard.paths.iter().cloned().collect())
            .unwrap_or_default();
        sidebar::FileTreeProps {
            root: name,
            root_path: root,
            rows: self.content.tree.drawn.clone(),
            collapsed: self.content.tree.collapsed,
            active: self.open_code_file_path(cx),
            cut: Rc::new(cut),
            selected: Rc::new(self.content.tree.selected.clone()),
            cursor: self.content.tree.cursor.clone(),
            focused: self.content.tree.focused,
            show_ignored: self.content.tree.show_ignored,
            loading: false,
            filter: self.content.tree.filter.clone(),
            filter_input: self.content.tree_filter.clone(),
            drop_target: self.content.tree.drop_target.clone(),
            reveal: self.content.tree.reveal.clone(),
            scroll: self.content.tree_scroll.clone(),
        }
    }

    /// Select the file the active tab shows in the file tree, when its row is shown.
    pub(in crate::workspace) fn select_active_file_in_tree(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.open_code_file_path(cx) else {
            return;
        };
        if self.file_tree_is_remote(cx) {
            let Some(tree) = self.content.remote.tree.as_mut() else {
                return;
            };
            if !tree.drawn.iter().any(|row| row.path == path) {
                return;
            }
            if tree.selected.len() == 1 && tree.selected.contains(&path) {
                return;
            }
            tree.selected.clear();
            tree.selected.insert(path.clone());
            tree.cursor = Some(path.clone());
            tree.anchor = Some(path);
            cx.notify();
            return;
        }
        if !self.content.tree.rows.iter().any(|row| row.path == path) {
            return;
        }
        if self.content.tree.selected.len() == 1 && self.content.tree.selected.contains(&path) {
            return;
        }
        self.content.tree.select_only(&path);
        cx.notify();
    }

    /// The file open in the active tab, when it is a file the editor holds.
    fn open_code_file_path(&self, cx: &App) -> Option<PathBuf> {
        let entry = self.active_space_entry(cx)?;
        let tab = entry
            .tabs
            .get(self.active_tab_of(self.spaces.active?, cx))?;
        tab.panes().into_iter().find_map(|pane| match pane {
            Pane::Code(view) => view.read(cx).path.clone(),
            Pane::Markdown(view) => Some(view.read(cx).path.clone()),
            Pane::Media(view) => Some(view.read(cx).path.clone()),
            _ => None,
        })
    }

    /// Remember the tree's open directories for this project.
    pub(in crate::workspace) fn persist_tree_expanded(&mut self) {
        let roots = self.content.tree.expanded_roots();
        if let Some(project) = self.project.as_mut()
            && let Err(problem) = project.set_files_expanded_roots(roots)
        {
            tracing::error!(%problem, "project: could not save the file tree's open directories");
        }
    }

    /// Show or hide the tree's hidden files, and remember it for this project.
    pub(in crate::workspace) fn toggle_show_hidden(&mut self, cx: &mut Context<Self>) {
        self.content.tree.show_hidden = !self.content.tree.show_hidden;
        if let Some(project) = self.project.as_mut()
            && let Err(problem) = project.set_files_show_hidden(self.content.tree.show_hidden)
        {
            tracing::error!(%problem, "project: could not save the file tree's hidden-file setting");
        }
        // The tree is read again: what was hidden shows now, and vice versa.
        self.watch_disk(cx);
        cx.notify();
    }

    /// Show or hide files git ignores, and remember it for this project.
    pub(in crate::workspace) fn toggle_show_ignored(&mut self, cx: &mut Context<Self>) {
        self.content.tree.show_ignored = !self.content.tree.show_ignored;
        if let Some(project) = self.project.as_mut()
            && let Err(problem) = project.set_files_show_ignored(self.content.tree.show_ignored)
        {
            tracing::error!(%problem, "project: could not save the file tree's ignored-file setting");
        }
        self.watch_disk(cx);
        cx.notify();
    }

    /// Fold or unfold the tree's section, and remember it for this project.
    pub(in crate::workspace) fn toggle_file_tree(&mut self, cx: &mut Context<Self>) {
        self.content.tree.collapsed = !self.content.tree.collapsed;
        if self.content.tree.collapsed {
            self.content.tree.focused = false;
        }
        if let Some(project) = self.project.as_mut()
            && let Err(problem) = project.set_files_collapsed(self.content.tree.collapsed)
        {
            tracing::error!(%problem, "project: could not save the file tree's state");
        }
        // An open tree shows what is on disk: the watcher reads it again.
        if !self.content.tree.collapsed {
            self.watch_disk(cx);
        }
        cx.notify();
    }

    /// Open the tree's filter bar.
    pub(in crate::workspace) fn open_tree_filter(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_tree_is_remote(cx) {
            return;
        }
        if let Some(input) = self.content.tree_filter.clone() {
            input.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        if self.content.tree.collapsed {
            self.toggle_file_tree(cx);
        }
        let input = cx
            .new(|cx| InputState::new(window, cx).placeholder(SharedString::from("Filter files")));
        let events = cx.subscribe_in(
            &input,
            window,
            |workspace, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let value = workspace
                        .content
                        .tree_filter
                        .as_ref()
                        .map(|input| input.read(cx).value().to_string())
                        .unwrap_or_default();
                    workspace.set_tree_filter(value, cx);
                }
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.content.tree_filter = Some(input);
        self.content.tree_filter_events = Some(events);
        self.content.tree.focused = false;
        self.tabs.sidebar_focus = None;
        self.tabs.focus = false;
        cx.notify();
    }

    /// Apply a filter query to the tree and read it again.
    pub(in crate::workspace) fn set_tree_filter(&mut self, value: String, cx: &mut Context<Self>) {
        if self.content.tree.filter == value {
            return;
        }
        self.content.tree.filter = value;
        self.watch_disk(cx);
        cx.notify();
    }

    /// Close the tree's filter bar and clear its text.
    pub(in crate::workspace) fn close_tree_filter(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had_filter = !self.content.tree.filter.is_empty();
        self.content.tree_filter = None;
        self.content.tree_filter_events = None;
        self.content.tree.filter.clear();
        if had_filter {
            self.watch_disk(cx);
        }
        self.content.tree.focused = true;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Open or close the tree's filter bar.
    pub(in crate::workspace) fn toggle_tree_filter(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.content.tree_filter.is_some() {
            self.close_tree_filter(window, cx);
        } else {
            self.open_tree_filter(window, cx);
        }
    }

    /// Give the tree the keyboard.
    pub(in crate::workspace) fn focus_file_tree(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_visible = true;
        if self.content.tree.collapsed {
            self.toggle_file_tree(cx);
        }
        self.tabs.focus = false;
        self.tabs.sidebar_focus = None;
        self.content.tree.focused = true;
        self.focus.focus(window, cx);
        if self.content.tree.cursor.is_none() {
            if let Some(active) = self.open_code_file_path(cx)
                && self.content.tree.rows.iter().any(|row| row.path == active)
            {
                self.content.tree.select_only(&active);
            } else if let Some(first) = self.content.tree.rows.first() {
                let path = first.path.clone();
                self.content.tree.select_only(&path);
            }
        }
        cx.notify();
    }

    /// Give the keyboard back to the active tab.
    pub(in crate::workspace) fn unfocus_file_tree(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if std::mem::take(&mut self.content.tree.focused) {
            self.focus_active_tab(window, cx);
            cx.notify();
        }
    }

    /// A click in the tree: select the row, extend the selection, or open it.
    pub(in crate::workspace) fn tree_row_clicked(
        &mut self,
        path: &Path,
        shift: bool,
        toggle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_tree_is_remote(cx) {
            self.remote_row_clicked(path, shift, toggle, window, cx);
            return;
        }
        self.content.tree.focused = true;
        self.tabs.sidebar_focus = None;
        self.tabs.focus = false;
        self.focus.focus(window, cx);
        if shift {
            self.content.tree.select_range(path);
            cx.notify();
            return;
        }
        if toggle {
            self.content.tree.toggle_selected(path);
            cx.notify();
            return;
        }
        self.content.tree.select_only(path);
        let is_dir = path.is_dir()
            || self
                .content
                .remote
                .files
                .get(path)
                .is_some_and(|remote| remote.is_dir);
        self.open_tree_row(path, window, cx);
        if !is_dir {
            self.content.tree.focused = false;
        }
    }

    /// Select a remote row, extend the selection, or open it.
    fn remote_row_clicked(
        &mut self,
        path: &Path,
        shift: bool,
        toggle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if !self.content.remote.files.contains_key(&path) {
            self.open_tree_row(&path, window, cx);
            return;
        }
        if shift {
            let rows: Vec<PathBuf> = self
                .content
                .remote
                .tree
                .as_ref()
                .map(|tree| tree.drawn.iter().map(|row| row.path.clone()).collect())
                .unwrap_or_default();
            let anchor = self
                .content
                .remote
                .tree
                .as_ref()
                .and_then(|tree| tree.anchor.clone())
                .unwrap_or_else(|| path.clone());
            let selected: HashSet<PathBuf> = match (
                rows.iter().position(|row| row == &anchor),
                rows.iter().position(|row| row == &path),
            ) {
                (Some(from), Some(to)) => {
                    let (start, end) = if from <= to { (from, to) } else { (to, from) };
                    rows[start..=end].iter().cloned().collect()
                }
                _ => HashSet::from([path.clone()]),
            };
            if let Some(tree) = self.content.remote.tree.as_mut() {
                tree.selected = selected;
                tree.cursor = Some(path);
            }
            cx.notify();
            return;
        }
        if toggle {
            if let Some(tree) = self.content.remote.tree.as_mut() {
                if !tree.selected.remove(&path) {
                    tree.selected.insert(path.clone());
                }
                tree.cursor = Some(path.clone());
                tree.anchor = Some(path);
            }
            cx.notify();
            return;
        }
        if let Some(tree) = self.content.remote.tree.as_mut() {
            tree.selected.clear();
            tree.selected.insert(path.clone());
            tree.cursor = Some(path.clone());
            tree.anchor = Some(path.clone());
        }
        self.open_tree_row(&path, window, cx);
    }

    /// A click in the tree: a directory opens or closes, a file opens in a code tab.
    pub(in crate::workspace) fn open_tree_row(
        &mut self,
        path: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(entry) = self.content.remote.files.get(path).cloned() {
            if entry.is_dir {
                let (host, root) = if let Some(tree) = self.content.remote.tree.as_mut() {
                    if !tree.expanded.remove(&entry.path) {
                        tree.expanded.insert(entry.path.clone());
                    }
                    (tree.host.clone(), tree.source_root.clone())
                } else {
                    return;
                };
                self.refresh_remote_tree(&host, &root, cx);
                cx.notify();
            } else {
                self.open_remote_file(&entry.host, &entry.path, None, None, window, cx);
            }
            return;
        }
        if path.is_dir() {
            self.content.tree.toggle(path);
            // The watcher reads the tree again: the directory the user opened shows
            // what is inside it.
            self.persist_tree_expanded();
            self.watch_disk(cx);
            cx.notify();
            return;
        }
        // A file that cannot be opened says so in the window's message.
        self.reveal_in_tree(path, cx);
        self.open_code_file(path.to_path_buf(), window, cx);
    }

    /// Open the tree on the directory holding `path`, when it is under the tree.
    pub(in crate::workspace) fn reveal_in_tree(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.file_tree_is_remote(cx) || self.content.tree.collapsed {
            return;
        }
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if self.content.tree.root.as_os_str().is_empty()
            || !path.starts_with(&self.content.tree.root)
        {
            return;
        }
        if self.content.tree.reveal_path(&path) {
            self.persist_tree_expanded();
            self.watch_disk(cx);
            cx.notify();
        }
    }

    /// Enter, Space, or a double click on the cursor row.
    pub(in crate::workspace) fn tree_activate_cursor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.content.tree.cursor.clone() else {
            return;
        };
        self.content.tree.select_only(&path);
        let is_dir = self
            .content
            .tree
            .rows
            .iter()
            .find(|row| row.path == path)
            .is_some_and(|row| row.is_dir);
        self.open_tree_row(&path, window, cx);
        if !is_dir {
            self.content.tree.focused = false;
            cx.notify();
        }
    }

    /// Handle a key press while the tree holds the keyboard. Returns whether the key was
    /// consumed.
    pub(in crate::workspace) fn tree_handle_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.content.tree.focused {
            return false;
        }
        let key = event.keystroke.key.to_ascii_lowercase();
        let modifiers = &event.keystroke.modifiers;
        if modifiers.control || modifiers.platform {
            if modifiers.alt || modifiers.shift {
                return false;
            }
            match key.as_str() {
                "a" => {
                    self.content.tree.select_all();
                    cx.notify();
                    return true;
                }
                "c" => {
                    let paths = self.content.tree.selected_paths();
                    self.set_tree_clipboard_paths(paths, false, cx);
                    return true;
                }
                "x" => {
                    let paths = self.content.tree.selected_paths();
                    self.set_tree_clipboard_paths(paths, true, cx);
                    return true;
                }
                "v" => {
                    let dir = self.tree_cursor_target_dir();
                    self.paste_tree_clipboard(&dir, cx);
                    return true;
                }
                _ => return false,
            }
        }
        if modifiers.alt {
            return false;
        }
        let extend = modifiers.shift;
        match key.as_str() {
            "down" => {
                self.content.tree.move_cursor(1, extend);
                cx.notify();
                true
            }
            "up" => {
                self.content.tree.move_cursor(-1, extend);
                cx.notify();
                true
            }
            "home" => {
                self.content.tree.move_cursor_edge(false, extend);
                cx.notify();
                true
            }
            "end" => {
                self.content.tree.move_cursor_edge(true, extend);
                cx.notify();
                true
            }
            "right" => {
                if let Some(row) = self.content.tree.cursor_row() {
                    let path = row.path.clone();
                    let is_dir = row.is_dir;
                    let expanded = row.expanded;
                    if is_dir && !expanded {
                        self.content.tree.toggle(&path);
                        self.persist_tree_expanded();
                        self.watch_disk(cx);
                    } else if is_dir && expanded {
                        // Move into the first visible child, when the rows already hold it.
                        if let Some(child) = self.content.tree.rows.iter().find(|row| {
                            row.depth == row_depth(&self.content.tree, &path) + 1
                                && row.path.starts_with(&path)
                        }) {
                            let child = child.path.clone();
                            self.content.tree.select_only(&child);
                        }
                    }
                }
                cx.notify();
                true
            }
            "left" => {
                let row = self
                    .content
                    .tree
                    .cursor_row()
                    .map(|row| (row.path.clone(), row.is_dir, row.expanded));
                match row {
                    Some((path, true, true)) => {
                        self.content.tree.toggle(&path);
                        self.persist_tree_expanded();
                        self.watch_disk(cx);
                    }
                    _ => {
                        self.content.tree.select_parent();
                    }
                }
                cx.notify();
                true
            }
            "enter" => {
                self.tree_activate_cursor(window, cx);
                true
            }
            "space" => {
                let path = self
                    .content
                    .tree
                    .cursor_row()
                    .and_then(|row| (row.is_dir).then(|| row.path.clone()));
                if let Some(path) = path {
                    self.content.tree.toggle(&path);
                    self.persist_tree_expanded();
                    self.watch_disk(cx);
                    cx.notify();
                }
                true
            }
            "f2" => {
                if let Some(path) = self.content.tree.cursor_row().map(|row| row.path.clone()) {
                    self.open_tree_prompt(TreePromptKind::Rename { path }, window, cx);
                }
                true
            }
            "delete" => {
                let paths = self.content.tree.selected_paths();
                if !paths.is_empty() {
                    self.overlays.confirm_tree_delete = Some(paths);
                    cx.notify();
                }
                true
            }
            "escape" => {
                self.unfocus_file_tree(window, cx);
                true
            }
            "/" => {
                self.open_tree_filter(window, cx);
                true
            }
            _ => {
                if !modifiers.control
                    && !modifiers.alt
                    && let Some(ch) = event.keystroke.key.chars().next()
                    && ch.is_alphanumeric()
                    && self.tree_typeahead(ch, extend)
                {
                    cx.notify();
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Jump to the next row whose name starts with `ch`.
    fn tree_typeahead(&mut self, ch: char, extend: bool) -> bool {
        if self.content.tree.rows.is_empty() {
            return false;
        }
        let start = self
            .content
            .tree
            .cursor
            .as_ref()
            .and_then(|cursor| self.content.tree.row_index(cursor))
            .map(|index| index + 1)
            .unwrap_or(0);
        let lower = ch.to_lowercase().to_string();
        let count = self.content.tree.rows.len();
        let found = (0..count).find_map(|offset| {
            let index = (start + offset) % count;
            let row = &self.content.tree.rows[index];
            row.name
                .to_lowercase()
                .starts_with(&lower)
                .then(|| row.path.clone())
        });
        let Some(path) = found else {
            return false;
        };
        if extend {
            self.content.tree.select_range(&path);
        } else {
            self.content.tree.select_only(&path);
        }
        self.content.tree.reveal = Some(path);
        true
    }

    /// The directory a paste or new entry in the tree should target: the cursor directory,
    /// the cursor file's parent, or the root.
    pub(in crate::workspace) fn tree_cursor_target_dir(&self) -> PathBuf {
        if let Some(row) = self.content.tree.cursor_row() {
            if row.is_dir {
                return row.path.clone();
            }
            if let Some(parent) = row.path.parent() {
                return parent.to_path_buf();
            }
        }
        self.content.tree.root.clone()
    }

    /// Put paths on the local or remote tree clipboard, depending on where they live.
    pub(in crate::workspace) fn set_tree_clipboard_command(
        &mut self,
        paths: Vec<PathBuf>,
        cut: bool,
        cx: &mut Context<Self>,
    ) {
        if paths.first().is_some_and(|path| self.path_is_remote(path)) {
            self.set_remote_tree_clipboard(paths, cut, cx);
        } else {
            self.set_tree_clipboard_paths(paths, cut, cx);
        }
    }

    /// Paste the clipboard into the row or directory the menu command named.
    pub(in crate::workspace) fn paste_tree_target(
        &mut self,
        host: Option<String>,
        dir: Option<String>,
        path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if let (Some(host), Some(dir)) = (host, dir) {
            self.paste_remote_tree_clipboard(&host, &dir, cx);
            return;
        }
        let Some(path) = path else {
            return;
        };
        if let Some(remote) = self.content.remote.files.get(&path).cloned() {
            let dir = if remote.is_dir {
                remote.path
            } else {
                super::super::remote::remote_parent_path(&remote.path)
            };
            self.paste_remote_tree_clipboard(&remote.host, &dir, cx);
        } else {
            self.paste_tree_clipboard(&path, cx);
        }
    }

    /// Put entries on the tree clipboard.
    pub(in crate::workspace) fn set_tree_clipboard_paths(
        &mut self,
        paths: Vec<PathBuf>,
        cut: bool,
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<PathBuf> = paths
            .into_iter()
            .filter(|path| fs::symlink_metadata(path).is_ok())
            .collect();
        if paths.is_empty() {
            return;
        }
        self.content.tree_clipboard = Some(TreeClipboard { paths, cut });
        self.overlays.error = None;
        cx.notify();
    }

    /// Copy entries' full paths to the system clipboard, one per line.
    pub(in crate::workspace) fn copy_tree_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        let paths = self.tree_command_paths(path);
        self.copy_paths_to_clipboard(&paths, false, cx);
    }

    /// Copy entries' paths relative to the tree root to the system clipboard.
    pub(in crate::workspace) fn copy_relative_tree_paths(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        let paths = self.tree_command_paths(path);
        self.copy_paths_to_clipboard(&paths, true, cx);
    }

    /// Put paths on the system clipboard, either absolute or relative to the tree root.
    pub(in crate::workspace) fn copy_paths_to_clipboard(
        &mut self,
        paths: &[PathBuf],
        relative: bool,
        cx: &mut Context<Self>,
    ) {
        let root = self.content.tree.root.clone();
        let text = paths
            .iter()
            .map(|path| {
                if relative {
                    path.strip_prefix(&root)
                        .unwrap_or(path)
                        .to_string_lossy()
                        .into_owned()
                } else {
                    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
                    absolute.to_string_lossy().into_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
    }

    /// The paths a row command acts on: the selection when the clicked path is part of it,
    /// otherwise the one path.
    pub(in crate::workspace) fn tree_command_paths(&self, path: &Path) -> Vec<PathBuf> {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if self.content.remote.files.contains_key(&path) {
            let selected: Vec<PathBuf> = self
                .content
                .remote
                .tree
                .as_ref()
                .filter(|tree| tree.selected.contains(&path))
                .map(|tree| tree.selected.iter().cloned().collect())
                .unwrap_or_default();
            if !selected.is_empty() {
                return selected;
            }
            return vec![path];
        }
        if self.content.tree.selected.contains(&path) {
            let selected = self.content.tree.selected_paths();
            if !selected.is_empty() {
                return selected;
            }
        }
        vec![path]
    }

    /// Paste the tree clipboard into `dir`, copying or moving each entry.
    ///
    /// The recursive disk work runs on the background executor so pasting a large
    /// folder does not freeze the window; the tree and open editors update when it lands.
    pub(in crate::workspace) fn paste_tree_clipboard(
        &mut self,
        dir: &Path,
        cx: &mut Context<Self>,
    ) {
        let Some(clipboard) = self.content.tree_clipboard.clone() else {
            return;
        };
        let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
        if !dir.is_dir() {
            return;
        }
        let cut = clipboard.cut;
        let paths = clipboard.paths.clone();
        let work_dir = dir.clone();
        cx.spawn(async move |workspace, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { paste_paths(&work_dir, &paths, cut) })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    for (source, destination) in &outcome.moved {
                        workspace.retarget_open_paths(source, destination, cx);
                        workspace.content.tree.rename_prefix(source, destination);
                    }
                    if cut && outcome.moved_all {
                        workspace.content.tree_clipboard = None;
                    }
                    if let Some(error) = outcome.error {
                        workspace.overlays.error = Some(SharedString::from(error));
                    } else if !outcome.created.is_empty() {
                        workspace.overlays.error = None;
                    }
                    if !outcome.created.is_empty() {
                        workspace.content.tree.expand(&dir);
                        workspace.content.tree.selected = outcome.created.iter().cloned().collect();
                        workspace.content.tree.cursor = outcome.created.last().cloned();
                        workspace.content.tree.reveal = outcome.created.last().cloned();
                        workspace.content.tree.anchor = workspace.content.tree.cursor.clone();
                    }
                    workspace.persist_tree_expanded();
                    workspace.watch_disk(cx);
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    /// Move or copy dragged tree entries onto a directory or file row.
    pub(in crate::workspace) fn drop_tree_paths(
        &mut self,
        target: &Path,
        paths: &[PathBuf],
        copy: bool,
        cx: &mut Context<Self>,
    ) {
        self.content.tree.drop_target = None;
        if self.file_tree_is_remote(cx)
            || self.path_is_remote(target)
            || paths.iter().any(|path| self.path_is_remote(path))
        {
            self.drop_remote_tree_paths(target, paths, copy, cx);
            return;
        }
        let Some(dir) = tree_drop_destination(target) else {
            return;
        };
        let dir = std::path::absolute(&dir).unwrap_or(dir);
        let work_paths = paths.to_vec();
        let work_dir = dir.clone();
        cx.spawn(async move |workspace, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { drop_paths(&work_dir, &work_paths, copy) })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    for (source, destination) in &outcome.moved {
                        workspace.retarget_open_paths(source, destination, cx);
                        workspace.content.tree.rename_prefix(source, destination);
                    }
                    if let Some(error) = outcome.error {
                        workspace.overlays.error = Some(SharedString::from(error));
                    }
                    if !outcome.created.is_empty() {
                        workspace.content.tree.expand(&dir);
                        workspace.content.tree.selected = outcome.created.iter().cloned().collect();
                        workspace.content.tree.cursor = outcome.created.last().cloned();
                        workspace.content.tree.reveal = outcome.created.last().cloned();
                        workspace.content.tree.anchor = workspace.content.tree.cursor.clone();
                    }
                    workspace.persist_tree_expanded();
                    workspace.watch_disk(cx);
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    /// Highlight the directory a dragged tree entry is over.
    pub(in crate::workspace) fn tree_drop_hover(
        &mut self,
        target: Option<&Path>,
        cx: &mut Context<Self>,
    ) {
        let target = target.and_then(|path| {
            if self.file_tree_is_remote(cx) {
                if path.as_os_str().is_empty() {
                    return None;
                }
                let remote = self.content.remote.files.get(path)?;
                if remote.is_dir {
                    Some(path.to_path_buf())
                } else {
                    let parent = crate::workspace::remote::remote_parent_path(&remote.path);
                    self.remote_mirror_path(&remote.host, &parent)
                }
            } else {
                tree_drop_destination(path)
            }
        });
        if self.content.tree.drop_target == target {
            return;
        }
        self.content.tree.drop_target = target;
        cx.notify();
    }

    /// Update every open editor or viewer whose file moved from `from` to `to`.
    pub(in crate::workspace) fn retarget_open_paths(
        &mut self,
        from: &Path,
        to: &Path,
        cx: &mut Context<Self>,
    ) {
        let panes: Vec<(usize, Pane)> = self
            .spaces
            .set
            .read(cx)
            .iter()
            .enumerate()
            .flat_map(|(space, entry)| {
                entry
                    .tabs
                    .iter()
                    .flat_map(|tab| tab.panes())
                    .map(move |pane| (space, pane))
            })
            .collect();
        for (space, pane) in panes {
            match pane {
                Pane::Code(view) => {
                    let Some(path) = view.read(cx).path.clone() else {
                        continue;
                    };
                    if let Some(next) = rebase_path(&path, from, to) {
                        view.update(cx, |view, cx| view.relocate(next, cx));
                    }
                }
                Pane::Markdown(view) => {
                    let path = view.read(cx).path.clone();
                    if let Some(next) = rebase_path(&path, from, to) {
                        view.update(cx, |view, cx| view.relocate(next.clone(), cx));
                        // The file's quickshells follow it to its new path.
                        self.spaces.set.update(cx, |spaces, _| {
                            if let Some(entry) = spaces.get_mut(space)
                                && let Some(shells) = entry.quickshells.files.remove(&path)
                            {
                                entry.quickshells.files.insert(next, shells);
                            }
                        });
                    }
                }
                Pane::Media(view) => {
                    let path = view.read(cx).path.clone();
                    if let Some(next) = rebase_path(&path, from, to) {
                        view.update(cx, |view, cx| view.relocate(next, cx));
                    }
                }
                _ => {}
            }
        }
        // A quickshell tab that came from a renamed file settles into the new path.
        for tab in &mut self.documents.quickshell_tabs {
            if let quickshell::QuickshellTarget::File(path) = &mut tab.target
                && let Some(next) = rebase_path(path, from, to)
            {
                *path = next;
            }
        }
    }

    /// Show the active terminal's working directory in the file tree, opening a path
    /// space for it when it lies outside the tree's current root.
    pub(in crate::workspace) fn reveal_terminal_directory(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_tree_is_remote(cx) {
            return;
        }
        let cwd = self.active_space_entry(cx).and_then(|entry| {
            entry
                .tabs
                .iter()
                .flat_map(Tab::terminals)
                .find_map(|terminal| terminal.read(cx).cwd())
        });
        let Some(cwd) = cwd.map(PathBuf::from) else {
            return;
        };
        if !cwd.is_dir() {
            return;
        }
        let cwd = std::path::absolute(&cwd).unwrap_or(cwd);
        self.sidebar_visible = true;
        if cwd.starts_with(&self.content.tree.root)
            && !self.content.tree.root.as_os_str().is_empty()
        {
            if self.content.tree.collapsed {
                self.toggle_file_tree(cx);
            }
            self.reveal_in_tree(&cwd, cx);
            return;
        }
        let index = self.ensure_path_space(&cwd, cx);
        self.persist_path_spaces(cx);
        self.activate(index, window, cx);
        if self.content.tree.collapsed {
            self.toggle_file_tree(cx);
        }
        self.sync_file_tree(cx);
        cx.notify();
    }

    /// Tell open editors and viewers that their file was deleted.
    fn note_deleted_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let panes: Vec<Pane> = self
            .spaces
            .set
            .read(cx)
            .iter()
            .flat_map(|entry| entry.tabs.iter())
            .flat_map(|tab| tab.panes())
            .collect();
        for pane in panes {
            match pane {
                Pane::Code(view) => {
                    let Some(path) = view.read(cx).path.clone() else {
                        continue;
                    };
                    if paths.iter().any(|deleted| path.starts_with(deleted)) {
                        view.update(cx, |view, cx| view.note_deleted(cx));
                    }
                }
                Pane::Markdown(view) => {
                    let path = view.read(cx).path.clone();
                    if paths.iter().any(|deleted| path.starts_with(deleted)) {
                        view.update(cx, |view, cx| view.cancel_pending_on_delete(cx));
                    }
                }
                Pane::Media(view) => {
                    let path = view.read(cx).path.clone();
                    if paths.iter().any(|deleted| path.starts_with(deleted)) {
                        view.update(cx, |view, cx| view.note_deleted(cx));
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether the file tree shows a remote host's directory.
    pub(in crate::workspace) fn file_tree_is_remote(&self, cx: &App) -> bool {
        self.content.remote.tree.as_ref().is_some_and(|tree| {
            self.active_remote_host(cx)
                .is_some_and(|host| host == tree.host)
        })
    }

    /// Delete the entries the tree asked to confirm, and read the tree again.
    pub(in crate::workspace) fn confirm_tree_deletion(&mut self, cx: &mut Context<Self>) {
        let Some(paths) = self.overlays.confirm_tree_delete.take() else {
            return;
        };
        let mut jobs = Vec::with_capacity(paths.len());
        for path in paths {
            if let Some(remote) = self.content.remote.files.get(&path).cloned() {
                let rpc = self
                    .remote_agent_for(&remote.host, cx)
                    .map(|agent| agent.rpc());
                jobs.push(DeleteJob::Remote {
                    path,
                    host: remote.host,
                    remote_path: remote.path,
                    rpc,
                });
                continue;
            }
            jobs.push(DeleteJob::Local(path));
        }
        cx.spawn(async move |workspace, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { delete_paths(jobs) })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    for path in &outcome.local_deleted {
                        workspace.content.tree.forget(path);
                    }
                    if let Some(error) = outcome.error {
                        workspace.overlays.error = Some(SharedString::from(error));
                    }
                    if !outcome.deleted.is_empty() {
                        for path in &outcome.deleted {
                            workspace.file_service.forget_prefix(path);
                        }
                        workspace.note_deleted_paths(&outcome.deleted, cx);
                        workspace.content.tree.clear_selection();
                    }
                    workspace.persist_tree_expanded();
                    if outcome.remote_changed {
                        workspace.refresh_active_remote_tree(cx);
                    }
                    workspace.watch_disk(cx);
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    /// The delete confirmation for the tree's selected entries.
    pub(in crate::workspace) fn tree_delete_overlay(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let paths = self.overlays.confirm_tree_delete.clone()?;
        let (title, body) = if paths.len() == 1 {
            let path = &paths[0];
            let name = file_name(path);
            let is_dir = fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
                || self
                    .content
                    .remote
                    .files
                    .get(path)
                    .is_some_and(|remote| remote.is_dir);
            let body = if is_dir {
                "The folder and everything in it is deleted from disk. This cannot be undone."
            } else {
                "The file is deleted from disk. This cannot be undone."
            };
            (format!("Delete \u{201c}{name}\u{201d}?"), body)
        } else {
            (
                format!("Delete {} items?", paths.len()),
                "The selected files and folders are deleted from disk. This cannot be undone.",
            )
        };
        let cancel: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.overlays.confirm_tree_delete = None;
                    cx.notify();
                });
            })
        };
        let cancel_button = cancel.clone();
        let backdrop = cancel;
        let confirm: WindowCallback = {
            let workspace = cx.entity();
            Rc::new(move |_, cx| {
                workspace.update(cx, |workspace, cx| {
                    workspace.confirm_tree_deletion(cx);
                });
            })
        };
        let text = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child(body);
        Some(modal(Modal {
            icon: IconName::Trash,
            width: 400.0,
            title: title.into(),
            meta: None,
            content: vec![text.into_any_element()],
            actions: vec![
                primitives::tool_button("tree-delete-cancel")
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel_button(window, cx))
                    .into_any_element(),
                primitives::tool_button("tree-delete-confirm")
                    .danger()
                    .label("Delete")
                    .on_click(move |_event, window, cx| confirm(window, cx))
                    .into_any_element(),
            ],
            backdrop,
            keys: None,
        }))
    }

    /// Open a new local terminal tab rooted at `dir` in the active space.
    pub(in crate::workspace) fn open_terminal_here(
        &mut self,
        dir: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(space) = self.spaces.active else {
            return;
        };
        if !dir.is_dir() {
            return;
        }
        let terminal = self.new_terminal_with_env(dir, &[], window, cx);
        let added = self.spaces.set.update(cx, |spaces, _| {
            let entry = spaces.get_mut(space)?;
            entry.tabs.push(Tab::terminal(terminal));
            Some(entry.tabs.len() - 1)
        });
        if let Some(added) = added {
            self.set_active_tab(space, added);
            self.focus_active_tab(window, cx);
            cx.notify();
        }
    }

    /// Collapse every open directory in the tree.
    pub(in crate::workspace) fn collapse_tree_all(&mut self, cx: &mut Context<Self>) {
        self.content.tree.collapse_all();
        self.persist_tree_expanded();
        self.watch_disk(cx);
        cx.notify();
    }

    /// Duplicate the selected tree entries beside themselves.
    pub(in crate::workspace) fn duplicate_tree_paths(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        let paths = self.tree_command_paths(path);
        cx.spawn(async move |workspace, cx| {
            let (created, error) = cx
                .background_executor()
                .spawn(async move {
                    let mut created = Vec::new();
                    let mut error: Option<String> = None;
                    for source in paths {
                        let Ok(metadata) = fs::symlink_metadata(&source) else {
                            continue;
                        };
                        let Some(parent) = source.parent() else {
                            continue;
                        };
                        let is_dir = metadata.is_dir();
                        let destination = unique_copy_destination(parent, &source, is_dir);
                        match copy_tree_path(&source, &destination) {
                            Ok(()) => created.push(destination),
                            Err(problem) => {
                                error = Some(format!(
                                    "Could not duplicate {}: {problem}",
                                    file_name(&source)
                                ));
                            }
                        }
                    }
                    (created, error)
                })
                .await;
            workspace
                .update(cx, |workspace, cx| {
                    if let Some(error) = error {
                        workspace.overlays.error = Some(SharedString::from(error));
                    }
                    if !created.is_empty() {
                        workspace.content.tree.selected = created.iter().cloned().collect();
                        workspace.content.tree.cursor = created.last().cloned();
                        workspace.content.tree.anchor = workspace.content.tree.cursor.clone();
                        workspace.content.tree.reveal = created.last().cloned();
                    }
                    workspace.watch_disk(cx);
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    /// Open the system file manager at the entry's directory.
    pub(in crate::workspace) fn reveal_tree_paths(&mut self, path: &Path, cx: &mut Context<Self>) {
        let target = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.content.tree.root.clone())
        };
        match std::process::Command::new("xdg-open").arg(&target).spawn() {
            Ok(mut child) => {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(error) => {
                self.overlays.error = Some(SharedString::from(format!(
                    "Could not open a file manager: {error}"
                )));
                cx.notify();
            }
        }
    }
}

/// The result of a background paste or drop run.
struct TransferOutcome {
    created: Vec<PathBuf>,
    moved: Vec<(PathBuf, PathBuf)>,
    moved_all: bool,
    error: Option<String>,
}

/// Copy or cut every clipboard entry into `dir` on the background executor.
fn paste_paths(dir: &Path, paths: &[PathBuf], cut: bool) -> TransferOutcome {
    let mut moved_all = true;
    let mut created = Vec::new();
    let mut moved = Vec::new();
    let mut error: Option<String> = None;
    for source in paths {
        let source = std::path::absolute(source).unwrap_or_else(|_| source.clone());
        let Ok(metadata) = fs::symlink_metadata(&source) else {
            error = Some(format!("{} is no longer on disk", file_name(&source)));
            if cut {
                moved_all = false;
            }
            continue;
        };
        let is_dir = metadata.is_dir();
        if is_dir && (dir == source || dir.starts_with(&source)) {
            error = Some(format!("Cannot paste {} inside itself", file_name(&source)));
            if cut {
                moved_all = false;
            }
            continue;
        }
        let Some(name) = source.file_name().map(PathBuf::from) else {
            continue;
        };
        let destination = if cut {
            let destination = dir.join(&name);
            if destination == source {
                continue;
            }
            if fs::symlink_metadata(&destination).is_ok() {
                error = Some(format!(
                    "A file or folder named \u{201c}{}\u{201d} already exists",
                    name.to_string_lossy()
                ));
                moved_all = false;
                continue;
            }
            destination
        } else {
            unique_copy_destination(dir, &source, is_dir)
        };
        let result = if cut {
            move_tree_path(&source, &destination)
        } else {
            copy_tree_path(&source, &destination)
        };
        match result {
            Ok(()) => {
                if cut {
                    moved.push((source, destination.clone()));
                }
                created.push(destination);
            }
            Err(problem) => {
                error = Some(format!("Could not paste {}: {problem}", file_name(&source)));
                moved_all = false;
            }
        }
    }
    TransferOutcome {
        created,
        moved,
        moved_all,
        error,
    }
}

/// Move or copy dragged entries into `dir` on the background executor.
fn drop_paths(dir: &Path, paths: &[PathBuf], copy: bool) -> TransferOutcome {
    let mut created = Vec::new();
    let mut moved = Vec::new();
    let mut error: Option<String> = None;
    for source in paths {
        let source = std::path::absolute(source).unwrap_or_else(|_| source.clone());
        let Ok(metadata) = fs::symlink_metadata(&source) else {
            continue;
        };
        if source == dir {
            continue;
        }
        let is_dir = metadata.is_dir();
        if is_dir && dir.starts_with(&source) {
            error = Some(format!("Cannot move {} inside itself", file_name(&source)));
            continue;
        }
        let destination = if copy {
            unique_copy_destination(dir, &source, is_dir)
        } else {
            let Some(name) = source.file_name().map(PathBuf::from) else {
                continue;
            };
            let destination = dir.join(name);
            if destination == source {
                continue;
            }
            if fs::symlink_metadata(&destination).is_ok() {
                error = Some(format!(
                    "A file or folder named \u{201c}{}\u{201d} already exists",
                    destination
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ));
                continue;
            }
            destination
        };
        let result = if copy {
            copy_tree_path(&source, &destination)
        } else {
            move_tree_path(&source, &destination)
        };
        match result {
            Ok(()) => {
                if !copy {
                    moved.push((source, destination.clone()));
                }
                created.push(destination);
            }
            Err(problem) => {
                error = Some(format!("Could not move {}: {problem}", file_name(&source)));
            }
        }
    }
    TransferOutcome {
        created,
        moved,
        moved_all: false,
        error,
    }
}

/// One entry to delete on the background executor.
enum DeleteJob {
    Local(PathBuf),
    Remote {
        path: PathBuf,
        host: String,
        remote_path: String,
        rpc: Option<::remote::AgentRpc>,
    },
}

/// What a background delete run removed and failed on.
struct DeleteOutcome {
    deleted: Vec<PathBuf>,
    local_deleted: Vec<PathBuf>,
    remote_changed: bool,
    error: Option<String>,
}

/// Delete local entries recursively and ask remote agents to remove theirs.
fn delete_paths(jobs: Vec<DeleteJob>) -> DeleteOutcome {
    let mut deleted = Vec::new();
    let mut local_deleted = Vec::new();
    let mut remote_changed = false;
    let mut error = None;
    for job in jobs {
        match job {
            DeleteJob::Remote {
                path,
                host,
                remote_path,
                rpc,
            } => {
                let result = rpc
                    .ok_or_else(|| format!("{host} is not connected"))
                    .and_then(|rpc| rpc.remove(&remote_path));
                match result {
                    Ok(()) => {
                        deleted.push(path);
                        remote_changed = true;
                    }
                    Err(problem) => {
                        error = Some(format!("Could not delete {}: {problem}", file_name(&path)));
                    }
                }
            }
            DeleteJob::Local(path) => {
                let is_dir = fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir());
                let result = if is_dir {
                    fs::remove_dir_all(&path)
                } else {
                    fs::remove_file(&path)
                };
                match result {
                    Ok(()) => {
                        local_deleted.push(path.clone());
                        deleted.push(path);
                    }
                    Err(problem) => {
                        tracing::error!(
                            %problem,
                            path = %path.display(),
                            "workspace: could not delete a file tree entry"
                        );
                        error = Some(format!("Could not delete {}: {problem}", file_name(&path)));
                    }
                }
            }
        }
    }
    DeleteOutcome {
        deleted,
        local_deleted,
        remote_changed,
        error,
    }
}

/// The depth of a row path, for moving right into a first child.
fn row_depth(tree: &FileTree, path: &Path) -> usize {
    tree.rows
        .iter()
        .find(|row| row.path == path)
        .map(|row| row.depth)
        .unwrap_or(0)
}

/// Map `path` from under `from` to under `to`.
fn rebase_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    if rest.as_os_str().is_empty() {
        Some(to.to_path_buf())
    } else {
        Some(to.join(rest))
    }
}
