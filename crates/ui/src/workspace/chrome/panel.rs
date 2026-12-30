//! The expanded sidebar: title, space rows, files, plugin sections and panes, composed
//! into one panel whose callbacks forward into the workspace.

use super::super::*;

impl Workspace {
    pub(in crate::workspace) fn sidebar(
        &mut self,
        show_logo: bool,
        left_inset: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = self.header_title(cx);
        let header_path = (self.switcher.visible && left_inset > 0.0)
            .then(|| display_path(&self.terminal_folder(cx)));
        self.watch_terminal_spaces(cx);
        let rows = self.space_rows(cx);
        let terminal_rows = self.terminal_space_rows(cx);
        let active_terminal = self.borrowed_terminal_index(cx);
        let remote_spaces = self.remote_space_rows(cx);
        let plugin_sections: Vec<sidebar::PluginSection> = self
            .plugins
            .state
            .sections()
            .into_iter()
            .map(|(plugin, section)| sidebar::PluginSection {
                plugin,
                items: self.plugins.state.items_for(&section.id),
                section,
            })
            .collect();
        // The panes a plugin hosts in the sidebar, with the view each one draws.
        let sidebar_panes: Vec<(PluginId, String, String, String)> = self
            .plugins
            .state
            .sidebar_panes()
            .into_iter()
            .map(|(plugin, pane)| {
                (
                    plugin,
                    pane.id.clone(),
                    pane.title.clone(),
                    pane.pane_type.clone(),
                )
            })
            .collect();
        let plugin_panes: Vec<sidebar::SidebarPane> = sidebar_panes
            .into_iter()
            .filter_map(|(plugin, pane, title, pane_type)| {
                let view = self.plugin_view(&plugin, &pane)?;
                let add = self.plugins.state.pane_add_command(&plugin, &pane_type);
                Some(sidebar::SidebarPane {
                    plugin,
                    pane,
                    title,
                    add,
                    view,
                })
            })
            .collect();
        let props = SidebarProps {
            title,
            title_mark: None,
            header_path,
            rows,
            terminal_rows,
            active: self.sidebar_active(),
            active_terminal,
            focus: self.tabs.sidebar_focus,
            left_inset,
            remote_spaces,
            add_menu_open: self.add_menu_open(),
            can_note: self.project.is_some(),
            files: self.file_tree_props(cx),
            plugin_sections,
            plugin_panes,
            scroll: self.content.tree_scroll.clone(),
        };

        let space_actions = self.sidebar_space_actions(cx);
        let extra_actions = self.sidebar_extra_actions(cx);
        let marker = match self.tabs.drop_mark {
            Some(DropMark::Space(slot)) => Some(slot),
            _ => None,
        };
        // Keep the reveal request until the row it names is actually on screen:
        // the scan that expands its ancestors may land a frame later.
        let reveal_ready = self
            .content
            .tree
            .reveal
            .as_ref()
            .is_some_and(|reveal| self.content.tree.rows.iter().any(|row| &row.path == reveal));
        let element = sidebar::sidebar(
            props,
            sidebar::SidebarActions {
                on_select: space_actions.on_select,
                on_context: space_actions.on_context,
                on_terminal_select: space_actions.on_terminal_select,
                on_terminal_context: space_actions.on_terminal_context,
                on_move: space_actions.on_move,
                on_hover: space_actions.on_hover,
                on_pane_drop: space_actions.on_pane_drop,
                on_tab_drop: space_actions.on_tab_drop,
                on_pane_hover: space_actions.on_pane_hover,
                on_new_space: space_actions.on_new_space,
                on_add_hover: space_actions.on_add_hover,
                on_add_menu_hover: space_actions.on_add_menu_hover,
                on_add_menu: space_actions.on_add_menu,
                on_project_menu: space_actions.on_project_menu,
                on_settings: space_actions.on_settings,
                on_remote_space_select: extra_actions.on_remote_space_select,
                on_remote_context: extra_actions.on_remote_context,
                on_remotes_menu: extra_actions.on_remotes_menu,
                on_files_fold: extra_actions.on_files_fold,
                on_files_menu: extra_actions.on_files_menu,
                on_file_menu: extra_actions.on_file_menu,
                on_file_action: extra_actions.on_file_action,
                on_file_drop: extra_actions.on_file_drop,
                on_file_hover: extra_actions.on_file_hover,
                on_files_filter: extra_actions.on_files_filter,
                on_files_filter_close: extra_actions.on_files_filter_close,
                on_plugin_command: extra_actions.on_plugin_command,
                on_plugin_pane_close: extra_actions.on_plugin_pane_close,
                on_plugin_pane_add: extra_actions.on_plugin_pane_add,
            },
            marker,
            self.tabs.pane_space_target,
            show_logo,
            window,
            cx,
        );
        if reveal_ready {
            self.content.tree.reveal = None;
        }
        element
    }
}
