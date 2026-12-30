//! Workspace chrome: the tab strip, the expanded sidebar and its folded rail, and the
//! space rows and callback bundles those surfaces are built from. The window composes them
//! around the pane tree; each child module owns one surface.

use super::*;

mod actions;
mod panel;
mod rail;
mod rows;
mod strip;

/// The sidebar's space and chrome callbacks, built once per frame.
struct SidebarSpaceActions {
    on_select: sidebar::SpaceSelect,
    on_context: sidebar::SpaceContext,
    on_terminal_select: sidebar::SpaceSelect,
    on_terminal_context: sidebar::SpaceContext,
    on_move: sidebar::SpaceMove,
    on_hover: crate::drag::DragHoverAction,
    on_pane_drop: sidebar::PaneSpaceDrop,
    on_tab_drop: sidebar::TabSpaceDrop,
    on_pane_hover: sidebar::PaneSpaceHover,
    on_new_space: sidebar::NewSpaceAction,
    on_add_hover: sidebar::AddHover,
    on_add_menu_hover: sidebar::AddHover,
    on_add_menu: sidebar::WindowAction,
    on_project_menu: sidebar::PointAction,
    on_settings: sidebar::WindowAction,
}

/// The sidebar's remote, file-tree, and plugin callbacks.
struct SidebarExtraActions {
    on_remote_space_select: sidebar::RemoteSpaceSelect,
    on_remote_context: sidebar::SpaceContext,
    on_remotes_menu: sidebar::RemotesMenu,
    on_files_fold: sidebar::FileTreeFold,
    on_files_menu: sidebar::FileTreeMenu,
    on_file_menu: sidebar::FileTreeRowMenu,
    on_file_action: sidebar::FileTreeAction,
    on_file_drop: sidebar::FileTreeDrop,
    on_file_hover: sidebar::FileTreeHover,
    on_files_filter: sidebar::FileTreeFilterToggle,
    on_files_filter_close: sidebar::FileTreeFilterClose,
    on_plugin_command: sidebar::PluginCommand,
    on_plugin_pane_close: sidebar::SidebarPaneClose,
    on_plugin_pane_add: sidebar::SidebarPaneAdd,
}
