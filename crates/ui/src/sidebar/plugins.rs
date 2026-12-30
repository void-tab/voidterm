//! The sidebar's plugin sections, panes, and item rows, plus the plugin section and pane
//! types the workspace supplies.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{Icon, IconName};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ElementId, Entity, IntoElement, SharedString, Window, div, px};

use plugin::PluginId;
use plugin::contribution::{CommandId, SidebarItem, SidebarSection};

use crate::theme::{self, color};

use super::menus::group_header;

/// Invoke a plugin command from a sidebar row or action.
pub(crate) type PluginCommand = Rc<dyn Fn(PluginId, CommandId, &mut Window, &mut App)>;

/// One plugin-contributed sidebar section and its items.
pub(crate) struct PluginSection {
    pub plugin: PluginId,
    pub section: SidebarSection,
    pub items: Vec<(PluginId, SidebarItem)>,
}

/// One plugin pane the sidebar draws, below the plugin sections.
pub(crate) struct SidebarPane {
    pub plugin: PluginId,
    pub pane: String,
    pub title: String,
    /// The command the `+` next to the title runs, when the pane type declares one.
    pub add: Option<CommandId>,
    pub view: Entity<crate::plugin_view::PluginView>,
}

/// Close a plugin pane the sidebar draws.
pub(crate) type SidebarPaneClose = Rc<dyn Fn(PluginId, String, &mut Window, &mut App)>;

/// Run the command behind a plugin pane's `+`.
pub(crate) type SidebarPaneAdd = Rc<dyn Fn(PluginId, CommandId, &mut Window, &mut App)>;

/// One plugin-contributed section: the core group header style and its items.
pub(super) fn plugin_group(
    section: PluginSection,
    on_plugin_command: PluginCommand,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let PluginSection {
        plugin,
        section,
        items,
    } = section;
    let mut rows = Vec::with_capacity(items.len());
    for (_, item) in items {
        rows.push(plugin_item_row(
            plugin.clone(),
            item,
            on_plugin_command.clone(),
            window,
            cx,
        ));
    }
    div()
        .flex()
        .flex_col()
        .pb_2()
        .child(group_header().child(section.title))
        .children(rows)
        .into_any_element()
}

/// One plugin pane the sidebar draws: a titled group header with an optional `+` and a
/// close button, and the plugin's own view under it.
pub(super) fn plugin_pane_group(
    pane: SidebarPane,
    on_close: SidebarPaneClose,
    on_add: SidebarPaneAdd,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let SidebarPane {
        plugin,
        pane: id,
        title,
        view,
        add,
    } = pane;
    let close_id = SharedString::from(format!("plugin-pane-close-{plugin}.{id}"));
    let group_id = SharedString::from(format!("plugin-pane-{id}"));
    let close_plugin = plugin.clone();
    let close_pane = id.clone();
    let close = on_close.clone();

    // The `+` runs a plugin command, the way the sidebar's `Spaces +` opens the space
    // menu: the host draws the button, the plugin answers.
    let add_button = add.map(|command| {
        let add_id = SharedString::from(format!("plugin-pane-add-{plugin}.{id}"));
        let add_plugin = plugin.clone();
        let add_command = command.clone();
        let on_add = on_add.clone();
        let element_id = ElementId::from(add_id);
        let (hover, on_hover) = crate::primitives::hover_progress(&element_id, window, cx);
        div()
            .id(element_id)
            .w(px(18.0))
            .h(px(18.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(3.0))
            .cursor_pointer()
            .test_support()
            .bg(color(theme::surface_hover()).opacity(hover))
            .on_hover(on_hover)
            .child(
                Icon::new(IconName::Plus)
                    .size(px(12.0))
                    .text_color(color(theme::dim())),
            )
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                on_add(add_plugin.clone(), add_command.clone(), window, cx);
            })
    });

    div()
        .id(group_id)
        .flex()
        .flex_col()
        .pb_2()
        .test_support()
        .child(
            group_header().child(SharedString::from(title)).child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .children(add_button)
                    .child({
                        let element_id = ElementId::from(close_id);
                        let (hover, on_hover) =
                            crate::primitives::hover_progress(&element_id, window, cx);
                        div()
                            .id(element_id)
                            .w(px(18.0))
                            .h(px(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.0))
                            .cursor_pointer()
                            .test_support()
                            .bg(color(theme::surface_hover()).opacity(hover))
                            .on_hover(on_hover)
                            .child(
                                Icon::new(IconName::Close)
                                    .size(px(11.0))
                                    .text_color(color(theme::dim())),
                            )
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                close(close_plugin.clone(), close_pane.clone(), window, cx);
                            })
                    }),
            ),
        )
        .child(view)
        .into_any_element()
}

/// One plugin item: title, optional subtitle and badge, status dot, and its action buttons.
fn plugin_item_row(
    plugin: PluginId,
    item: SidebarItem,
    on_plugin_command: PluginCommand,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = SharedString::from(format!("plugin-item-{}.{}", plugin, item.id));
    let element_id = ElementId::from(id.clone());
    let (hover, on_hover) = crate::primitives::hover_progress(&element_id, window, cx);
    let label = SharedString::from(item.title.clone());
    let subtitle = item.subtitle.clone().map(SharedString::from);
    let badge = item.badge.clone().map(SharedString::from);
    let status = item.status.map(theme::tone);
    let command = item.command.clone();
    let row_plugin = plugin.clone();
    let row_callback = on_plugin_command.clone();
    let mut row = div()
        .id(element_id)
        .min_h(px(28.0))
        .mx(px(4.0))
        .px(px(10.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .text_size(px(theme::UI_SIZE))
        .text_color(color(theme::text()))
        .cursor_pointer()
        .bg(color(theme::surface()).opacity(hover))
        .on_hover(on_hover)
        .on_click(move |_, window, cx| {
            if let Some(command) = &command {
                row_callback(row_plugin.clone(), command.clone(), window, cx);
            }
        })
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().min_w_0().text_ellipsis().child(label))
                .when_some(subtitle, |this, subtitle| {
                    this.child(
                        div()
                            .text_size(px(theme::SMALL_SIZE))
                            .text_color(color(theme::dim()))
                            .text_ellipsis()
                            .child(subtitle),
                    )
                }),
        );
    if let Some(tint) = status {
        row = row.child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(color(tint)),
        );
    }
    if let Some(badge) = badge {
        row = row.child(
            div()
                .px(px(4.0))
                .rounded(px(3.0))
                .text_size(px(theme::SMALL_SIZE))
                .text_color(color(theme::dim()))
                .bg(color(theme::surface_hover()))
                .child(badge),
        );
    }
    for action in item.actions {
        let action_id = SharedString::from(format!(
            "plugin-action-{}.{}.{}",
            plugin, item.id, action.id
        ));
        let action_label = SharedString::from(action.label);
        let command = action.command;
        let action_plugin = plugin.clone();
        let on_plugin_command = on_plugin_command.clone();
        let element_id = ElementId::from(action_id);
        let (hover, on_hover) = crate::primitives::hover_progress(&element_id, window, cx);
        row = row.child(
            div()
                .id(element_id)
                .px(px(5.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .text_size(px(theme::SMALL_SIZE))
                .text_color(color(theme::muted()))
                .cursor_pointer()
                .bg(color(theme::surface_hover()).opacity(hover))
                .on_hover(on_hover)
                .child(action_label)
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_plugin_command(action_plugin.clone(), command.clone(), window, cx);
                }),
        );
    }
    row.into_any_element()
}
