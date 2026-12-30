//! Workspace actions and their payloads, re-exported from the render module.

use super::*;

gpui_kit::actions!(
    workspace,
    [
        NewTab,
        NewQuickshell,
        CloseTab,
        ReopenTab,
        ToggleDocument,
        OpenFile,
        FocusFileTree,
        SearchWorkspace,
        SplitRight,
        SplitDown,
        ClosePane,
        RenameTab,
        RenameSpace,
        NextTab,
        PreviousTab,
        ToggleSidebar,
        InsertSelection,
        FindInNote,
        ReplaceInNote,
        OpenProject,
        OpenPalette,
        OhmanReference,
        OpenOhman,
        NextAttention,
        Quit,
        FocusTabStrip,
        ToggleFrameTimes
    ]
);

/// Activate the tab at an index.
#[derive(Clone, Debug, PartialEq, Eq, gpui_kit::Action)]
#[action(namespace = workspace, no_json)]
pub struct SelectTab {
    /// The tab's index in the space.
    pub index: usize,
}

/// Focus the pane in a direction.
#[derive(Clone, Debug, PartialEq, Eq, gpui_kit::Action)]
#[action(namespace = workspace, no_json)]
pub struct FocusPane {
    /// The direction the focus moves.
    pub direction: PaneDirection,
}

/// Run a plugin command bound to one of its declared default keys.
#[derive(Clone, Debug, PartialEq, Eq, gpui_kit::Action)]
#[action(namespace = workspace, no_json)]
pub struct RunPluginCommand {
    pub plugin: String,
    pub command: String,
}
