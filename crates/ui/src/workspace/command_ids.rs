//! The IDs the core commands are known by.
//!
//! Every command the workspace runs is named by a stable ID: the menus, the palette
//! and the keymap table all speak it. The ID lives here, once, so a command's
//! spelling is written in one place instead of at every mention of it.
//!
//! A constant's name is its ID in capitals: `core.pane.split-right` is
//! `PANE_SPLIT_RIGHT`. The group stays in the name because two groups hold
//! commands that sound alike and are not the same command: `PANE_SPLIT_RIGHT`
//! splits the focused pane of the active tab, while `TAB_SPLIT_RIGHT` activates
//! the tab the caller names and splits it. Each says which it is.

/// The IDs of the commands the core registers.
pub mod core {
    /// Find in the focused pane: an editor's text, or the terminal's scrollback.
    pub const PANE_FIND: &str = "core.pane.find";
    /// Find and replace in the focused editor.
    pub const PANE_REPLACE: &str = "core.pane.replace";
    /// Copy the terminal's selection.
    pub const PANE_COPY: &str = "core.pane.copy";
    /// Paste the clipboard into the terminal.
    pub const PANE_PASTE: &str = "core.pane.paste";
    /// Select the terminal's whole text.
    pub const PANE_SELECT_ALL: &str = "core.pane.select-all";
    /// Insert the terminal's selection into the note.
    pub const PANE_INSERT_SELECTION: &str = "core.pane.insert-selection";
    /// Insert the terminal's last finished command and its output into the note.
    pub const PANE_INSERT_LAST_COMMAND: &str = "core.pane.insert-last-command";
    /// Copy the terminal's last finished command line.
    pub const PANE_COPY_LAST_COMMAND: &str = "core.pane.copy-last-command";
    /// Run the terminal's last finished command line again.
    pub const PANE_RERUN_LAST_COMMAND: &str = "core.pane.rerun-last-command";
    /// Split the focused pane to the right.
    pub const PANE_SPLIT_RIGHT: &str = "core.pane.split-right";
    /// Split the focused pane downwards.
    pub const PANE_SPLIT_DOWN: &str = "core.pane.split-down";
    /// Open a new tab in the active space.
    pub const PANE_NEW_TAB: &str = "core.pane.new-tab";
    /// Open a quickshell in the active space's pane.
    pub const PANE_NEW_QUICKSHELL: &str = "core.pane.new-quickshell";
    /// Close the active tab of the active space.
    ///
    /// The tab goes, not the pane: closing the focused pane is `PANE_CLOSE_PANE`,
    /// and closing a tab the caller names is `TAB_CLOSE_AT`.
    pub const PANE_CLOSE: &str = "core.pane.close";
    /// Close the focused pane, leaving the rest of its tab.
    pub const PANE_CLOSE_PANE: &str = "core.pane.close-pane";

    /// Rename the tab the caller names.
    pub const TAB_RENAME: &str = "core.tab.rename";
    /// Show or hide the space's document.
    pub const TAB_TOGGLE_DOCUMENT: &str = "core.tab.toggle-document";
    /// Toggle desktop notifications for commands that finish in the tab the caller names.
    pub const TAB_NOTIFY: &str = "core.tab.notify";
    /// Open a file in a code tab.
    pub const TAB_OPEN_FILE: &str = "core.tab.open-file";
    /// Edit the document's Markdown source.
    pub const TAB_MARKDOWN_RAW: &str = "core.tab.markdown-raw";
    /// Activate the tab after the active one.
    pub const TAB_NEXT: &str = "core.tab.next";
    /// Activate the tab before the active one.
    pub const TAB_PREVIOUS: &str = "core.tab.previous";
    /// Activate the tab the caller names and split its focused pane to the right.
    ///
    /// The tab is activated first, so this is not the focused pane's own split:
    /// that one is `PANE_SPLIT_RIGHT`.
    pub const TAB_SPLIT_RIGHT: &str = "core.tab.split-right";
    /// Activate the tab the caller names and split its focused pane downwards.
    ///
    /// The tab is activated first, so this is not the focused pane's own split:
    /// that one is `PANE_SPLIT_DOWN`.
    pub const TAB_SPLIT_DOWN: &str = "core.tab.split-down";
    /// Reopen the most recently closed tab.
    pub const TAB_REOPEN: &str = "core.tab.reopen";
    /// Close the tab the caller names.
    ///
    /// With no tab to name, the active one goes: that is the same tab
    /// `PANE_CLOSE` closes, which is where the window's own chord runs.
    pub const TAB_CLOSE_AT: &str = "core.tab.close-at";
    /// Close every tab except the one the caller names.
    pub const TAB_CLOSE_OTHERS: &str = "core.tab.close-others";
    /// Close every tab after the one the caller names.
    pub const TAB_CLOSE_RIGHT: &str = "core.tab.close-right";
    /// Delete the subnote the caller's note tab shows.
    pub const TAB_DELETE_SUBNOTE: &str = "core.tab.delete-subnote";

    /// Rename the space the caller names.
    pub const SPACE_RENAME: &str = "core.space.rename";
    /// Open the space's notes.
    pub const SPACE_NOTES: &str = "core.space.notes";
    /// Open one subnote owned by the space the caller names.
    pub const SPACE_OPEN_SUBNOTE: &str = "core.space.open-subnote";
    /// Delete the space the caller names.
    pub const SPACE_DELETE: &str = "core.space.delete";
    /// Add a document to the space the caller names.
    pub const SPACE_ADD_DOCUMENT: &str = "core.space.add-document";
    /// Merge the source path space into the target space.
    pub const SPACE_MERGE: &str = "core.space.merge";
    /// View a terminal-mode path space in terminal mode.
    pub const SPACE_TERMINAL_VIEW: &str = "core.space.view-in-terminal";
    /// Rename a terminal-mode path space.
    pub const SPACE_TERMINAL_RENAME: &str = "core.space.rename-in-terminal";
    /// Close a terminal-mode path space.
    pub const SPACE_TERMINAL_CLOSE: &str = "core.space.close-in-terminal";
    /// Move a terminal-mode path space into the open project.
    pub const SPACE_TERMINAL_IMPORT: &str = "core.space.move-into-project";
    /// Create a new path space at the focused shell's directory.
    pub const SPACE_NEW_PATH: &str = "core.space.new-path";
    /// Create a new note space in the project.
    pub const SPACE_NEW_NOTE: &str = "core.space.new-note";
    /// Show or hide the file tree in the sidebar.
    pub const SPACE_TOGGLE_FILES: &str = "core.space.toggle-files";
    /// Show or hide the file tree's hidden files.
    pub const SPACE_TOGGLE_HIDDEN_FILES: &str = "core.space.toggle-hidden-files";
    /// Show or hide files git ignores in the file tree.
    pub const SPACE_TOGGLE_IGNORED_FILES: &str = "core.space.toggle-ignored-files";
    /// Focus the file tree for keyboard navigation.
    pub const FILES_FOCUS: &str = "core.files.focus";
    /// Open or close the file tree's filter.
    pub const FILES_FILTER: &str = "core.files.filter";
    /// Collapse every open directory in the file tree.
    pub const FILES_COLLAPSE_ALL: &str = "core.files.collapse-all";
    /// Duplicate the tree entries the caller names.
    pub const FILES_DUPLICATE: &str = "core.files.duplicate";
    /// Copy the selected entries' paths relative to the tree root.
    pub const FILES_COPY_RELATIVE_PATH: &str = "core.files.copy-relative-path";
    /// Open a terminal in the tree directory the caller names.
    pub const FILES_OPEN_TERMINAL: &str = "core.files.open-terminal";
    /// Open the system file manager at a tree entry.
    pub const FILES_REVEAL: &str = "core.files.reveal";
    /// Create a file on a remote host.
    pub const FILES_REMOTE_NEW_FILE: &str = "core.files.remote-new-file";
    /// Create a folder on a remote host.
    pub const FILES_REMOTE_NEW_FOLDER: &str = "core.files.remote-new-folder";
    /// Rename an entry on a remote host.
    pub const FILES_REMOTE_RENAME: &str = "core.files.remote-rename";
    /// Copy a remote path to the system clipboard.
    pub const FILES_REMOTE_COPY_PATH: &str = "core.files.remote-copy-path";
    /// Open a remote directory as the window's remote project.
    pub const FILES_REMOTE_OPEN_FOLDER: &str = "core.files.remote-open-folder";
    /// Search the text of every file in the workspace.
    pub const FILES_SEARCH: &str = "core.files.search";
    /// Reveal the active terminal's working directory in the file tree.
    pub const FILES_REVEAL_TERMINAL: &str = "core.files.reveal-terminal";
    /// Create a file in the tree directory the caller names.
    pub const FILES_NEW_FILE: &str = "core.files.new-file";
    /// Create a folder in the tree directory the caller names.
    pub const FILES_NEW_FOLDER: &str = "core.files.new-folder";
    /// Rename the tree entry the caller names.
    pub const FILES_RENAME: &str = "core.files.rename";
    /// Delete the tree entry the caller names.
    pub const FILES_DELETE: &str = "core.files.delete";
    /// Cut the tree entry the caller names to the tree clipboard.
    pub const FILES_CUT: &str = "core.files.cut";
    /// Copy the tree entry the caller names to the tree clipboard.
    pub const FILES_COPY: &str = "core.files.copy";
    /// Paste the tree clipboard into the directory the caller names.
    pub const FILES_PASTE: &str = "core.files.paste";
    /// Copy the full path of the tree entry the caller names to the system clipboard.
    pub const FILES_COPY_PATH: &str = "core.files.copy-path";
    /// Disconnect the remote space the caller names.
    pub const SPACE_DISCONNECT_REMOTE: &str = "core.space.disconnect-remote";
    /// Open a remote folder in the connected remote window.
    pub const REMOTE_OPEN_FOLDER: &str = "core.remote.open-folder";

    /// Open the workspace switcher to choose a project.
    pub const PROJECT_OPEN_PICKER: &str = "core.project.open-picker";
    /// Create a new project and open it.
    pub const PROJECT_NEW: &str = "core.project.new";
    /// Open a terminal rooted in the folder the window is in.
    pub const PROJECT_TERMINAL_HERE: &str = "core.project.terminal-here";
    /// Make the folder the window is in a project of its own.
    pub const PROJECT_PROJECT_HERE: &str = "core.project.project-here";
    /// Open the folder the window is in as the project.
    pub const PROJECT_ENTER: &str = "core.project.enter";
    /// Save the current workspace as a named layout.
    pub const PROJECT_SAVE_LAYOUT: &str = "core.project.save-layout";
    /// Hide the project the caller names from the active Projects list.
    pub const PROJECT_ARCHIVE: &str = "core.project.archive";
    /// Put the archived project the caller names back in the active Projects list.
    pub const PROJECT_UNARCHIVE: &str = "core.project.unarchive";
    /// Delete the project the caller names.
    pub const PROJECT_DELETE: &str = "core.project.delete";

    /// Search the terminal's scrollback.
    pub const TERMINAL_SEARCH: &str = "core.terminal.search";
    /// Make the terminal's text larger.
    pub const TERMINAL_ZOOM_IN: &str = "core.terminal.zoom-in";
    /// Make the terminal's text smaller.
    pub const TERMINAL_ZOOM_OUT: &str = "core.terminal.zoom-out";
    /// Put the terminal's text back to the size it opened at.
    pub const TERMINAL_ZOOM_RESET: &str = "core.terminal.zoom-reset";

    /// Open a quickshell in the note.
    pub const NOTE_NEW_QUICKSHELL: &str = "core.note.new-quickshell";

    /// Move a quickshell in the note into a tab of its own.
    pub const QUICKSHELL_OPEN_IN_TAB: &str = "core.quickshell.open-in-tab";

    /// Open the settings.
    pub const APP_SETTINGS: &str = "core.app.settings";
    /// Open the settings' look page.
    pub const APP_SETTINGS_LOOK: &str = "core.app.settings-look";
    /// Open the settings' projects page.
    pub const APP_SETTINGS_PROJECTS: &str = "core.app.settings-projects";
    /// Open the settings' remotes page.
    pub const APP_SETTINGS_REMOTES: &str = "core.app.settings-remotes";
    /// Open the settings' plugins page.
    pub const APP_SETTINGS_PLUGINS: &str = "core.app.settings-plugins";
    /// Open the settings' about page.
    pub const APP_SETTINGS_ABOUT: &str = "core.app.settings-about";
    /// Jump to the next finished or failed command.
    pub const APP_NEXT_ATTENTION: &str = "core.app.next-attention";
    /// Fold the sidebar away, or bring it back.
    pub const APP_TOGGLE_SIDEBAR: &str = "core.app.toggle-sidebar";
    /// Show or hide the workspace switcher panel.
    pub const APP_TOGGLE_SWITCHER: &str = "core.app.toggle-switcher";
    /// Quit the window.
    pub const APP_QUIT: &str = "core.app.quit";
}
