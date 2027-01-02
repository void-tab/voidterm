//! Core command registration for spaces, files, and the app.

use super::super::command_ids;
use super::super::tree::TreePromptKind;
use super::super::*;
use super::invoke::tree_path;

impl Workspace {
    /// Register the space commands.
    pub(super) fn register_space_commands(&mut self) {
        self.register_core_command(
            command_ids::core::SPACE_NEW_PATH,
            "New path space",
            IconName::SquareTerminal,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.new_space(sidebar::NewSpaceKind::Path, window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_NEW_NOTE,
            "New note space",
            IconName::FilePlus,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.new_space(sidebar::NewSpaceKind::Note, window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_TOGGLE_FILES,
            "Toggle files",
            IconName::Folder,
            |workspace: &mut Workspace, _invocation, _window, cx| {
                workspace.toggle_file_tree(cx);
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_TOGGLE_HIDDEN_FILES,
            "Include hidden files",
            IconName::Eye,
            |workspace: &mut Workspace, _invocation, _window, cx| {
                workspace.toggle_show_hidden(cx);
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_TOGGLE_IGNORED_FILES,
            "Include ignored files",
            IconName::Eye,
            |workspace: &mut Workspace, _invocation, _window, cx| {
                workspace.toggle_show_ignored(cx);
            },
        );
        self.register_core_command(
            command_ids::core::FILES_FOCUS,
            "Focus file tree",
            IconName::Folder,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.focus_file_tree(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::FILES_FILTER,
            "Filter files",
            IconName::Search,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.toggle_tree_filter(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::FILES_COLLAPSE_ALL,
            "Collapse all folders",
            IconName::Folder,
            |workspace: &mut Workspace, _invocation, _window, cx| {
                workspace.collapse_tree_all(cx);
            },
        );
        self.register_core_command(
            command_ids::core::FILES_DUPLICATE,
            "Duplicate",
            IconName::Copy,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(path) = tree_path(&invocation) {
                    workspace.duplicate_tree_paths(&path, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_COPY_RELATIVE_PATH,
            "Copy relative path",
            IconName::Link,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(path) = tree_path(&invocation) {
                    workspace.copy_relative_tree_paths(&path, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_OPEN_TERMINAL,
            "Open terminal here",
            IconName::SquareTerminal,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(path) = tree_path(&invocation) {
                    let dir = if path.is_dir() {
                        path
                    } else {
                        path.parent().map(Path::to_path_buf).unwrap_or_default()
                    };
                    workspace.open_terminal_here(&dir, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_REVEAL,
            "Reveal in file manager",
            IconName::Folder,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(path) = tree_path(&invocation) {
                    workspace.reveal_tree_paths(&path, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_SEARCH,
            "Search in files",
            IconName::Search,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.open_search_prompt(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::FILES_REVEAL_TERMINAL,
            "Reveal terminal directory",
            IconName::SquareTerminal,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.reveal_terminal_directory(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::FILES_REMOTE_NEW_FILE,
            "New file",
            IconName::FilePlus,
            |workspace: &mut Workspace, invocation, window, cx| {
                let host = invocation
                    .args
                    .get("host")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let dir = invocation
                    .args
                    .get("dir")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if !host.is_empty() {
                    workspace.open_tree_prompt(
                        TreePromptKind::RemoteNewFile { host, dir },
                        window,
                        cx,
                    );
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_REMOTE_NEW_FOLDER,
            "New folder",
            IconName::FolderPlus,
            |workspace: &mut Workspace, invocation, window, cx| {
                let host = invocation
                    .args
                    .get("host")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let dir = invocation
                    .args
                    .get("dir")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if !host.is_empty() {
                    workspace.open_tree_prompt(
                        TreePromptKind::RemoteNewFolder { host, dir },
                        window,
                        cx,
                    );
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_REMOTE_RENAME,
            "Rename file",
            IconName::Pencil,
            |workspace: &mut Workspace, invocation, window, cx| {
                let host = invocation
                    .args
                    .get("host")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let path = invocation
                    .args
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if !host.is_empty() && !path.is_empty() {
                    workspace.open_tree_prompt(
                        TreePromptKind::RemoteRename { host, path },
                        window,
                        cx,
                    );
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_REMOTE_OPEN_FOLDER,
            "Open remote folder",
            IconName::Folder,
            |workspace: &mut Workspace, invocation, window, cx| {
                let host = invocation
                    .args
                    .get("host")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let path = invocation
                    .args
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if host.is_empty() || path.is_empty() {
                    return;
                }
                let remote_id = workspace
                    .remotes
                    .iter()
                    .find(|remote| remote.alias() == host)
                    .map(|remote| remote.id.clone())
                    .unwrap_or_else(|| crate::ssh::RemoteId::ssh_config(&host));
                workspace.open_remote_project(&remote_id, &path, window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::FILES_REMOTE_COPY_PATH,
            "Copy path",
            IconName::Link,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(path) = invocation
                    .args
                    .get("path")
                    .and_then(serde_json::Value::as_str)
                {
                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(path.to_owned()));
                    let _ = workspace;
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_NEW_FILE,
            "New file",
            IconName::FilePlus,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(dir) = tree_path(&invocation) {
                    workspace.new_untitled_code_tab(Some(dir), window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_NEW_FOLDER,
            "New folder",
            IconName::FolderPlus,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(dir) = tree_path(&invocation) {
                    workspace.open_tree_prompt(TreePromptKind::NewFolder { dir }, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_RENAME,
            "Rename file",
            IconName::Pencil,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(path) = tree_path(&invocation) {
                    workspace.open_tree_prompt(TreePromptKind::Rename { path }, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_DELETE,
            "Delete file",
            IconName::Trash,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(path) = tree_path(&invocation) {
                    workspace.overlays.confirm_tree_delete =
                        Some(workspace.tree_command_paths(&path));
                    cx.notify();
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_CUT,
            "Cut file",
            IconName::Scissors,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(path) = tree_path(&invocation) {
                    let paths = workspace.tree_command_paths(&path);
                    workspace.set_tree_clipboard_command(paths, true, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_COPY,
            "Copy file",
            IconName::Copy,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(path) = tree_path(&invocation) {
                    let paths = workspace.tree_command_paths(&path);
                    workspace.set_tree_clipboard_command(paths, false, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::FILES_PASTE,
            "Paste file",
            IconName::ClipboardPaste,
            |workspace: &mut Workspace, invocation, _window, cx| {
                let host = invocation
                    .args
                    .get("host")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned);
                let dir = invocation
                    .args
                    .get("dir")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned);
                let path = tree_path(&invocation);
                workspace.paste_tree_target(host, dir, path, cx);
            },
        );
        self.register_core_command(
            command_ids::core::FILES_COPY_PATH,
            "Copy file path",
            IconName::Link,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(path) = tree_path(&invocation) {
                    workspace.copy_tree_path(&path, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_RENAME,
            "Rename space",
            IconName::Pencil,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = workspace.menu_space_index(&invocation) {
                    workspace.rename_space(index, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_NOTES,
            "Notes",
            IconName::NotebookPen,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = workspace.menu_space_index(&invocation) {
                    workspace.open_notes(index, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_OPEN_SUBNOTE,
            "Open subnote",
            IconName::NotebookText,
            |workspace: &mut Workspace, invocation, window, cx| {
                let Some(index) = workspace.menu_space_index(&invocation) else {
                    return;
                };
                let Some(slug) = invocation
                    .args
                    .get("slug")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
                else {
                    return;
                };
                workspace.open_subnote(index, &slug, window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_DELETE,
            "Delete space",
            IconName::Trash,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(index) = workspace.menu_space_index(&invocation) {
                    workspace.overlays.confirm_delete = Some(index);
                    cx.notify();
                }
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_ADD_DOCUMENT,
            "Add document",
            IconName::FilePlus,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = workspace.menu_space_index(&invocation) {
                    workspace.add_document(index, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_MERGE,
            "Merge space",
            IconName::GitMerge,
            |workspace: &mut Workspace, invocation, window, cx| {
                let (Some(source), Some(target)) = (
                    Self::menu_arg(&invocation, "source"),
                    Self::menu_arg(&invocation, "target"),
                ) else {
                    return;
                };
                workspace.merge_space(source, target, window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_TERMINAL_VIEW,
            "View in terminal mode",
            IconName::SquareTerminal,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = Self::menu_arg(&invocation, "index") {
                    workspace.view_terminal_space(index, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_TERMINAL_RENAME,
            "Rename terminal-mode space",
            IconName::Pencil,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = Self::menu_arg(&invocation, "index") {
                    workspace.rename_terminal_space(index, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_TERMINAL_CLOSE,
            "Close terminal-mode space",
            IconName::Trash,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(index) = Self::menu_arg(&invocation, "index") {
                    workspace.close_terminal_space(index, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_TERMINAL_IMPORT,
            "Move into project",
            IconName::FolderInput,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = Self::menu_arg(&invocation, "index") {
                    workspace.import_terminal_space(index, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::SPACE_DISCONNECT_REMOTE,
            "Disconnect",
            IconName::Unplug,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(index) = workspace.menu_space_index(&invocation) {
                    workspace.disconnect_remote(index, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::TAB_TOGGLE_DOCUMENT,
            "Show or hide document",
            IconName::NotebookPen,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.toggle_document(window, cx);
            },
        );
    }

    /// Register the app commands.
    pub(super) fn register_app_commands(&mut self) {
        // The palette is the window's one searchable surface, so every surface the
        // chrome opens from a button is also a command here: settings (on any page)
        // and the window's own chrome.
        self.register_core_command(
            command_ids::core::REMOTE_OPEN_FOLDER,
            "Open remote folder",
            IconName::Folder,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.open_remote_folder_picker(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::APP_SETTINGS,
            "Open settings",
            IconName::Settings,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.open_settings(window, cx);
            },
        );
        for (id, title, section) in [
            (
                command_ids::core::APP_SETTINGS_LOOK,
                "Settings: Look",
                SettingsSection::Look,
            ),
            (
                command_ids::core::APP_SETTINGS_PROJECTS,
                "Settings: Projects",
                SettingsSection::Projects,
            ),
            (
                command_ids::core::APP_SETTINGS_REMOTES,
                "Settings: Remotes",
                SettingsSection::Remotes,
            ),
            (
                command_ids::core::APP_SETTINGS_PLUGINS,
                "Settings: Plugins",
                SettingsSection::Plugins,
            ),
            (
                command_ids::core::APP_SETTINGS_ABOUT,
                "Settings: About",
                SettingsSection::About,
            ),
        ] {
            self.register_core_command(
                id,
                title,
                section.icon(),
                move |workspace: &mut Workspace, _invocation, window, cx| {
                    workspace.open_settings_at(section, window, cx);
                },
            );
        }
        self.register_core_command(
            command_ids::core::APP_TOGGLE_SIDEBAR,
            "Toggle sidebar",
            IconName::PanelLeft,
            |workspace: &mut Workspace, _invocation, _window, cx| {
                workspace.sidebar_visible = !workspace.sidebar_visible;
                cx.notify();
            },
        );
        self.register_core_command(
            command_ids::core::APP_TOGGLE_SWITCHER,
            "Toggle workspace switcher",
            IconName::PanelLeft,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.toggle_switcher(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::APP_QUIT,
            "Quit",
            IconName::LogOut,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.request_quit(window, cx);
            },
        );
    }
}
