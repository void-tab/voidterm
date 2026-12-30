//! The expanded sidebar: its frame, scrollable groups, and assembly of the space,
//! remote, file-tree, and plugin sections.

use super::*;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, IntoElement, Window, div, px};

use crate::theme;

use super::chrome::{header, settings_footer};
use super::files::files_group;
use super::menus::{group, sidebar_add_button};
use super::plugins::{plugin_group, plugin_pane_group};
use super::remotes::{remote_group, remote_space_row};
use super::spaces::{space_row, terminal_space_row};

pub(crate) fn sidebar(
    props: SidebarProps,
    actions: SidebarActions,
    marker: Option<DropSlot>,
    pane_target: Option<usize>,
    show_logo: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let SidebarProps {
        title,
        title_mark,
        header_path,
        rows,
        terminal_rows,
        active,
        active_terminal,
        focus,
        left_inset,
        remote_spaces,
        add_menu_open,
        can_note,
        files,
        plugin_sections,
        plugin_panes,
        scroll,
    } = props;
    let groups = sidebar_groups(
        SidebarGroupInputs {
            rows,
            terminal_rows,
            remote_spaces,
            focus,
            active,
            active_terminal,
            marker,
            pane_target,
            files,
            plugin_sections,
            plugin_panes,
        },
        &actions,
        window,
        cx,
    );
    let add = sidebar_add_button(&actions, can_note, add_menu_open, window, cx);
    div()
        .w(px(theme::SIDEBAR_WIDTH + left_inset))
        .h_full()
        .flex()
        .flex_col()
        .child(header(
            HeaderProps {
                title,
                title_mark,
                header_path,
                on_project_menu: actions.on_project_menu.clone(),
                show_logo,
                left_inset,
            },
            window,
            cx,
        ))
        .child(
            div()
                .id("sidebar-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&scroll)
                .pl(px(left_inset))
                .pt_1()
                .child(group("Spaces", Some(add), groups.rows))
                .child(remote_group(
                    actions.on_remotes_menu.clone(),
                    groups.remote_rows,
                    window,
                    cx,
                ))
                .child(groups.files)
                .children(groups.plugin_groups)
                .children(groups.plugin_panes),
        )
        .child(settings_footer(
            actions.on_settings.clone(),
            left_inset,
            window,
            cx,
        ))
        .into_any_element()
}

/// Build the sidebar's space, remote, file-tree, and plugin sections.
fn sidebar_groups(
    inputs: SidebarGroupInputs,
    actions: &SidebarActions,
    window: &mut Window,
    cx: &mut App,
) -> SidebarGroups {
    let SidebarGroupInputs {
        rows,
        terminal_rows,
        remote_spaces,
        focus,
        active,
        active_terminal,
        marker,
        pane_target,
        files: files_props,
        plugin_sections,
        plugin_panes,
    } = inputs;
    let local_actions = LocalSpaceActions {
        select: SpaceActions::from_sidebar(actions, false),
        on_move: actions.on_move.clone(),
        on_hover: actions.on_hover.clone(),
    };
    let remote_actions = SpaceActions::from_sidebar(actions, true);
    let terminal_actions = RowActions::from_terminal(actions);

    let local_rows: Vec<AnyElement> = rows
        .into_iter()
        .map(|row| {
            let focused = focus == Some(SpaceFocus::Local(row.index));
            space_row(
                row,
                RowState {
                    focused,
                    active,
                    pane_target,
                },
                marker,
                local_actions.clone(),
                window,
                cx,
            )
        })
        .collect();
    let terminal_rows: Vec<AnyElement> = terminal_rows
        .into_iter()
        .map(|row| {
            let focused = focus == Some(SpaceFocus::Terminal(row.index));
            terminal_space_row(
                row,
                RowState {
                    focused,
                    active: active_terminal,
                    pane_target: None,
                },
                terminal_actions.clone(),
                window,
                cx,
            )
        })
        .collect();
    let remote_rows: Vec<AnyElement> = remote_spaces
        .into_iter()
        .map(|row| {
            let focused = focus == Some(SpaceFocus::Remote(row.index));
            remote_space_row(
                row,
                RowState {
                    focused,
                    active,
                    pane_target,
                },
                remote_actions.clone(),
                window,
                cx,
            )
        })
        .collect();
    let plugin_groups: Vec<AnyElement> = plugin_sections
        .into_iter()
        .filter(|section| !section.items.is_empty())
        .map(|section| plugin_group(section, actions.on_plugin_command.clone(), window, cx))
        .collect();
    let plugin_panes: Vec<AnyElement> = plugin_panes
        .into_iter()
        .map(|pane| {
            plugin_pane_group(
                pane,
                actions.on_plugin_pane_close.clone(),
                actions.on_plugin_pane_add.clone(),
                window,
                cx,
            )
        })
        .collect();
    let files = files_group(
        files_props,
        actions.on_files_fold.clone(),
        actions.on_files_menu.clone(),
        actions.on_file_menu.clone(),
        actions.on_file_action.clone(),
        actions.on_file_drop.clone(),
        actions.on_file_hover.clone(),
        actions.on_files_filter.clone(),
        actions.on_files_filter_close.clone(),
        window,
        cx,
    );
    SidebarGroups {
        rows: local_rows.into_iter().chain(terminal_rows).collect(),
        remote_rows,
        files,
        plugin_groups,
        plugin_panes,
    }
}
