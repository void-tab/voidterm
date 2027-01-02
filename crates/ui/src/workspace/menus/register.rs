//! Core command registration: the dispatcher and the quickshell, terminal, tab, project,
//! and tab-menu commands.

use super::super::command_ids;
use super::super::*;
use super::invoke::project_paths;
use super::{core_category, core_id};

impl Workspace {
    pub(super) fn register_core_command(
        &mut self,
        id: &'static str,
        title: &'static str,
        icon: IconName,
        handler: impl Fn(
            &mut Workspace,
            crate::commands::CommandInvocation,
            &mut Window,
            &mut Context<Workspace>,
        ) + 'static,
    ) {
        let _ = Rc::make_mut(&mut self.core_commands).register(crate::commands::Command {
            id: core_id(id),
            title: title.into(),
            category: Some(core_category(id).into()),
            icon: Some(icon),
            default_keys: Vec::new(),
            handler: Rc::new(handler),
        });
    }

    /// Register the commands the workspace's context menus run.
    pub(in crate::workspace) fn register_core_commands(&mut self) {
        self.register_quickshell_commands();
        self.register_terminal_commands();
        self.register_tab_commands();
        self.register_project_commands();
        self.register_tab_menu_commands();
        self.register_space_commands();
        self.register_app_commands();
    }

    /// Register the quickshell commands.
    fn register_quickshell_commands(&mut self) {
        self.register_core_command(
            command_ids::core::PANE_NEW_QUICKSHELL,
            "New quickshell",
            IconName::Terminal,
            |workspace: &mut Workspace, _invocation, _window, cx| {
                let Some(space) = workspace.spaces.active else {
                    return;
                };
                workspace.open_quickshell(space, cx);
            },
        );
        self.register_core_command(
            command_ids::core::NOTE_NEW_QUICKSHELL,
            "New quickshell",
            IconName::Terminal,
            |workspace: &mut Workspace, _invocation, _window, cx| {
                workspace.new_quickshell(cx);
            },
        );
        self.register_core_command(
            command_ids::core::QUICKSHELL_OPEN_IN_TAB,
            "Open quickshell in tab",
            IconName::ExternalLink,
            |workspace: &mut Workspace, _invocation, _window, cx| {
                let Some((space, target, block)) = workspace.quickshell_target(cx) else {
                    return;
                };
                workspace.open_quickshell_in_tab(space, target, block, cx);
            },
        );
    }

    /// Register the terminal commands.
    fn register_terminal_commands(&mut self) {
        self.register_terminal_clipboard_commands();
        self.register_terminal_search_zoom_commands();
    }

    /// Register the terminal clipboard and command-block commands.
    fn register_terminal_clipboard_commands(&mut self) {
        self.register_core_command(
            command_ids::core::PANE_INSERT_SELECTION,
            "Insert selection into note",
            IconName::ClipboardPaste,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let terminal = workspace
                    .overlays
                    .menu_terminal
                    .clone()
                    .or_else(|| workspace.focused_terminal(window, cx));
                if let Some(terminal) = terminal
                    && let Some(snippet) = terminal.read(cx).selection_snippet()
                {
                    workspace.insert_terminal_snippet(snippet, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::PANE_INSERT_LAST_COMMAND,
            "Insert last command into note",
            IconName::ClipboardPaste,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let terminal = workspace
                    .overlays
                    .menu_terminal
                    .clone()
                    .or_else(|| workspace.focused_terminal(window, cx));
                let Some(block) =
                    terminal.and_then(|terminal| terminal.read(cx).last_command_block().cloned())
                else {
                    return;
                };
                workspace.insert_command_block(block, window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::PANE_COPY_LAST_COMMAND,
            "Copy last command",
            IconName::Copy,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let terminal = workspace
                    .overlays
                    .menu_terminal
                    .clone()
                    .or_else(|| workspace.focused_terminal(window, cx));
                let Some(command) = terminal
                    .and_then(|terminal| terminal.read(cx).last_command_block().cloned())
                    .map(|block| block.command)
                else {
                    return;
                };
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(command));
            },
        );
        self.register_core_command(
            command_ids::core::PANE_RERUN_LAST_COMMAND,
            "Re-run last command",
            IconName::RefreshCw,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let terminal = workspace
                    .overlays
                    .menu_terminal
                    .clone()
                    .or_else(|| workspace.focused_terminal(window, cx));
                if let Some(terminal) = terminal {
                    terminal.update(cx, |terminal, cx| terminal.rerun_last_command(cx));
                }
            },
        );
        self.register_core_command(
            command_ids::core::PANE_COPY,
            "Copy",
            IconName::Copy,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let terminal = workspace
                    .overlays
                    .menu_terminal
                    .clone()
                    .or_else(|| workspace.focused_terminal(window, cx));
                if let Some(terminal) = terminal {
                    terminal.update(cx, |terminal, cx| terminal.copy_selection(cx));
                }
            },
        );
        self.register_core_command(
            command_ids::core::PANE_PASTE,
            "Paste",
            IconName::ClipboardPaste,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let terminal = workspace
                    .overlays
                    .menu_terminal
                    .clone()
                    .or_else(|| workspace.focused_terminal(window, cx));
                if let Some(terminal) = terminal {
                    terminal.update(cx, |terminal, cx| terminal.paste(window, cx));
                }
            },
        );
        self.register_core_command(
            command_ids::core::PANE_SELECT_ALL,
            "Select all",
            IconName::TextCursorInput,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let terminal = workspace
                    .overlays
                    .menu_terminal
                    .clone()
                    .or_else(|| workspace.focused_terminal(window, cx));
                if let Some(terminal) = terminal {
                    terminal.update(cx, |terminal, cx| terminal.select_all(cx));
                }
            },
        );
    }

    /// Register the terminal search, manual, and zoom commands.
    fn register_terminal_search_zoom_commands(&mut self) {
        self.register_core_command(
            command_ids::core::TERMINAL_SEARCH,
            "Search scrollback",
            IconName::Search,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let terminal = workspace
                    .overlays
                    .menu_terminal
                    .clone()
                    .or_else(|| workspace.focused_terminal(window, cx));
                if let Some(terminal) = terminal {
                    // The command toggles: a second press closes the bar it opened.
                    if terminal.read(cx).is_searching() {
                        terminal.update(cx, |terminal, cx| terminal.close_search(window, cx));
                    } else {
                        terminal.update(cx, |terminal, cx| terminal.open_search(window, cx));
                    }
                }
            },
        );
        self.register_core_command(
            command_ids::core::PANE_FIND,
            "Find in focused pane",
            IconName::Search,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.find_in_focused_pane(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::PANE_REPLACE,
            "Find and replace",
            IconName::Replace,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.replace_in_focused_pane(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::TERMINAL_ZOOM_IN,
            "Zoom in",
            IconName::ZoomIn,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let terminal = workspace
                    .overlays
                    .menu_terminal
                    .clone()
                    .or_else(|| workspace.focused_terminal(window, cx));
                if let Some(terminal) = terminal {
                    terminal.update(cx, |terminal, cx| terminal.zoom(1.0, cx));
                }
            },
        );
        self.register_core_command(
            command_ids::core::TERMINAL_ZOOM_OUT,
            "Zoom out",
            IconName::ZoomOut,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let terminal = workspace
                    .overlays
                    .menu_terminal
                    .clone()
                    .or_else(|| workspace.focused_terminal(window, cx));
                if let Some(terminal) = terminal {
                    terminal.update(cx, |terminal, cx| terminal.zoom(-1.0, cx));
                }
            },
        );
        self.register_core_command(
            command_ids::core::TERMINAL_ZOOM_RESET,
            "Reset zoom",
            IconName::Maximize,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let terminal = workspace
                    .overlays
                    .menu_terminal
                    .clone()
                    .or_else(|| workspace.focused_terminal(window, cx));
                if let Some(terminal) = terminal {
                    terminal.update(cx, |terminal, cx| terminal.reset_zoom(cx));
                }
            },
        );
    }

    /// Register the tab commands.
    fn register_tab_commands(&mut self) {
        self.register_core_command(
            command_ids::core::TAB_REOPEN,
            "Reopen closed tab",
            IconName::RotateCcw,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.reopen_closed_tab(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::TAB_OPEN_FILE,
            "Open file…",
            IconName::FileCode,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.open_file_prompt(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::PANE_SPLIT_RIGHT,
            "Split right",
            IconName::Columns2,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.split(Axis::Horizontal, window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::PANE_SPLIT_DOWN,
            "Split down",
            IconName::Rows2,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.split(Axis::Vertical, window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::PANE_NEW_TAB,
            "New tab",
            IconName::Plus,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.new_tab(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::PANE_CLOSE,
            "Close tab",
            IconName::X,
            |workspace: &mut Workspace, _invocation, window, cx| {
                if let Some(space) = workspace.spaces.active {
                    let index = workspace.active_tab_of(space, cx);
                    workspace.close_tab(index, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::PANE_CLOSE_PANE,
            "Close pane",
            IconName::X,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.close_pane(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::TAB_NEXT,
            "Next tab",
            IconName::ChevronRight,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.cycle_tab(1, window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::TAB_PREVIOUS,
            "Previous tab",
            IconName::ChevronLeft,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.cycle_tab(-1, window, cx);
            },
        );
    }

    /// Register the project commands.
    fn register_project_commands(&mut self) {
        self.register_core_command(
            command_ids::core::PROJECT_OPEN_PICKER,
            "Open project…",
            IconName::FolderOpen,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.toggle_switcher(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::PROJECT_NEW,
            "New project…",
            IconName::FolderPlus,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.open_new_project_dialog(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::PROJECT_TERMINAL_HERE,
            "Terminal mode here",
            IconName::SquareTerminal,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let root = workspace.work_dir.clone();
                workspace.open_terminal_mode(&root, window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::PROJECT_PROJECT_HERE,
            "New project from this folder",
            IconName::FolderPlus,
            |workspace: &mut Workspace, _invocation, window, cx| {
                // The project is the folder the user works in; its data goes to the
                // projects folder, and the folder itself keeps no marker.
                let root = workspace.terminal_folder(cx);
                let data_dir = workspace.settings.claim_project_data_dir(&root);
                match init_project(&data_dir) {
                    Ok(()) => workspace.open_project(&root, window, cx),
                    Err(error) => {
                        workspace.overlays.error = Some(SharedString::from(format!(
                            "Could not make {} a project: {error}",
                            root.display()
                        )));
                        cx.notify();
                    }
                }
            },
        );
        self.register_core_command(
            command_ids::core::PROJECT_ENTER,
            "Enter project",
            IconName::LogIn,
            |workspace: &mut Workspace, _invocation, window, cx| {
                let root = workspace.terminal_folder(cx);
                workspace.open_project(&root, window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::APP_NEXT_ATTENTION,
            "Next finished or failed command",
            IconName::Bell,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.next_attention(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::PROJECT_SAVE_LAYOUT,
            "Save current as layout",
            IconName::Save,
            |workspace: &mut Workspace, _invocation, window, cx| {
                workspace.open_save_layout_prompt(window, cx);
            },
        );
        self.register_core_command(
            command_ids::core::PROJECT_ARCHIVE,
            "Archive project",
            IconName::Archive,
            |workspace: &mut Workspace, invocation, _window, cx| {
                let paths = project_paths(&invocation);
                if !paths.is_empty() {
                    workspace.archive_projects(&paths, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::PROJECT_UNARCHIVE,
            "Unarchive project",
            IconName::ArchiveRestore,
            |workspace: &mut Workspace, invocation, _window, cx| {
                let paths = project_paths(&invocation);
                if !paths.is_empty() {
                    workspace.unarchive_projects(&paths, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::PROJECT_DELETE,
            "Delete project",
            IconName::Trash,
            |workspace: &mut Workspace, invocation, _window, cx| {
                let paths = project_paths(&invocation);
                if !paths.is_empty() {
                    // Keep the switcher open behind the confirmation: cancelling or
                    // deleting leaves the project list where the user left it.
                    workspace.overlays.confirm_project_delete = Some(paths);
                    cx.notify();
                }
            },
        );
    }

    /// Register the tab menu commands.
    fn register_tab_menu_commands(&mut self) {
        self.register_core_command(
            command_ids::core::TAB_NOTIFY,
            "Notify on command finish",
            IconName::Bell,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(index) = workspace.menu_tab_index(&invocation, cx) {
                    workspace.toggle_tab_notify(index, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::TAB_CLOSE_AT,
            "Close tab",
            IconName::X,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = workspace.menu_tab_index(&invocation, cx) {
                    workspace.close_tab(index, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::TAB_CLOSE_OTHERS,
            "Close other tabs",
            IconName::X,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = workspace.menu_tab_index(&invocation, cx) {
                    workspace.close_other_tabs(index, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::TAB_CLOSE_RIGHT,
            "Close tabs to the right",
            IconName::X,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = workspace.menu_tab_index(&invocation, cx) {
                    workspace.close_tabs_to_right(index, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::TAB_RENAME,
            "Rename tab",
            IconName::Pencil,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = workspace.menu_tab_index(&invocation, cx) {
                    workspace.begin_rename(index, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::TAB_MARKDOWN_RAW,
            "Edit Markdown source",
            IconName::FileCode,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = workspace.menu_tab_index(&invocation, cx) {
                    workspace.toggle_markdown_raw(index, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::TAB_SPLIT_RIGHT,
            "Split right",
            IconName::Columns2,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = workspace.menu_tab_index(&invocation, cx) {
                    workspace.split_tab(index, Axis::Horizontal, window, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::TAB_DELETE_SUBNOTE,
            "Delete subnote",
            IconName::Trash,
            |workspace: &mut Workspace, invocation, _window, cx| {
                if let Some(index) = workspace.menu_tab_index(&invocation, cx) {
                    workspace.request_delete_subnote_at_tab(index, cx);
                }
            },
        );
        self.register_core_command(
            command_ids::core::TAB_SPLIT_DOWN,
            "Split down",
            IconName::Rows2,
            |workspace: &mut Workspace, invocation, window, cx| {
                if let Some(index) = workspace.menu_tab_index(&invocation, cx) {
                    workspace.split_tab(index, Axis::Vertical, window, cx);
                }
            },
        );
    }
}
