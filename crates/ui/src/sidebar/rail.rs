//! The folded sidebar rail: its vertical strip of space marks, add buttons, separator,
//! and terminal-mode rows.

use super::*;

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{Icon, IconName};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ElementId, IntoElement, MouseButton, Pixels, Point, Window, div, px,
};

use crate::theme::{self, color};

use super::chrome::{rail_header, rail_settings_button};
use super::spaces::{space_mark, with_space_drops};

pub(crate) fn rail(
    props: RailProps,
    actions: RailActions,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let RailProps {
        title,
        title_mark,
        rows,
        terminal_rows,
        remote_rows,
        active,
        active_terminal,
        focus,
        pane_target,
        show_logo,
        left_inset,
    } = props;
    let local_actions = SpaceActions::from_rail(&actions, false);
    let remote_actions = SpaceActions::from_rail(&actions, true);
    let terminal_actions = RowActions::from_rail_terminal(&actions);

    let mut items = Vec::with_capacity(rows.len() + 1);
    for row in rows {
        let focused = focus == Some(SpaceFocus::Local(row.index));
        items.push(rail_row(
            "rail-space",
            row,
            RowState {
                focused,
                active,
                pane_target,
            },
            local_actions.clone(),
            window,
            cx,
        ));
    }
    for row in terminal_rows {
        let focused = focus == Some(SpaceFocus::Terminal(row.index));
        items.push(rail_terminal_row(
            row,
            focused,
            active_terminal,
            terminal_actions.on_select.clone(),
            terminal_actions.on_context.clone(),
            window,
            cx,
        ));
    }
    // The `+` closes the local list: it makes the next local space.
    items.push(rail_add_space_button(
        actions.on_new_space.clone(),
        window,
        cx,
    ));
    // The separator divides the local spaces from the remote ones.
    items.push(rail_separator());
    let mut remote_items = Vec::with_capacity(remote_rows.len());
    for row in remote_rows {
        let focused = focus == Some(SpaceFocus::Remote(row.index));
        remote_items.push(rail_row(
            "rail-remote-space",
            row,
            RowState {
                focused,
                active,
                pane_target,
            },
            remote_actions.clone(),
            window,
            cx,
        ));
    }
    items.extend(remote_items);
    // The `+` under the remote list opens the host dropdown, which connects a new host.
    items.push(rail_add_remote_button(
        actions.on_remotes_menu.clone(),
        window,
        cx,
    ));
    div()
        .w(px(theme::SIDEBAR_RAIL_WIDTH + left_inset))
        .h_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .child(rail_header(
            title,
            title_mark,
            show_logo,
            left_inset,
            actions.on_project_menu.clone(),
            window,
            cx,
        ))
        .child(
            div()
                .id("rail-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .pl(px(left_inset))
                .pt_2()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .children(items),
        )
        .child(div().pl(px(left_inset)).child(rail_settings_button(
            actions.on_settings.clone(),
            window,
            cx,
        )))
        .into_any_element()
}

/// One space in the folded strip: the same mark and active fill as its expanded row, with the
/// name dropped. The button is 28 px, leaving 8 px of chrome on each side of the 44 px strip.
fn rail_row(
    kind: &'static str,
    row: SpaceRow,
    state: RowState,
    actions: SpaceActions,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let RowState {
        focused,
        active,
        pane_target,
    } = state;
    let SpaceActions {
        on_select,
        on_context,
        on_pane_drop,
        on_tab_drop,
        on_pane_hover,
    } = actions;
    let SpaceRow {
        index,
        mark,
        status,
        swatch,
        selected: row_selected,
        ..
    } = row;
    let id = ElementId::from((kind, index));
    let selected = crate::primitives::prop_progress(
        &id,
        "selected",
        active == Some(index) || row_selected,
        window,
        cx,
    );
    let focus_t = crate::primitives::prop_progress(&id, "focused", focused, window, cx);
    let (hover, on_hover) = crate::primitives::hover_progress(&id, window, cx);
    let targeted = pane_target == Some(index);
    let item = div()
        .id(id)
        .relative()
        .size(px(theme::ROW_HEIGHT))
        .mx(px(8.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(color(theme::accent()).opacity(focus_t))
        .flex()
        .items_center()
        .justify_center()
        .bg(color(theme::surface()).opacity(selected.max(hover).max(focus_t)))
        .when(targeted, |this| {
            this.bg(color(theme::accent()).opacity(0.18))
        })
        .cursor_pointer()
        .on_hover(on_hover)
        .child(space_mark(
            mark,
            if row_selected {
                theme::accent()
            } else {
                swatch
            },
            14.0,
        ))
        .when_some(status, |this, status| {
            this.child(
                div()
                    .absolute()
                    .top(px(2.0))
                    .right(px(2.0))
                    .size(px(6.0))
                    .rounded_full()
                    .bg(color(status.tint())),
            )
        })
        .on_click(move |event, window, cx| on_select(index, event.modifiers().shift, window, cx))
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            on_context(index, event.position, window, cx);
        })
        .test_support();
    with_space_drops(
        item,
        index,
        targeted,
        on_pane_drop,
        on_tab_drop,
        on_pane_hover,
    )
    .into_any_element()
}

/// The line between the local spaces and the remote ones in the folded strip. It spans the
/// same width as the space buttons, so it reads as a divider between the two groups.
fn rail_separator() -> AnyElement {
    div()
        .id("rail-separator")
        .mx(px(8.0))
        .h(px(1.0))
        .flex_shrink_0()
        .bg(color(theme::border()))
        .test_support()
        .into_any_element()
}

/// The `+` at the end of the local spaces: it makes the next local space, a path space, the
/// same one the expanded sidebar's `+` makes on a click.
fn rail_add_space_button(
    on_new_space: NewSpaceAction,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let make_space = on_new_space.clone();
    rail_add_button(
        "rail-add-space",
        Rc::new(
            move |_position: Point<Pixels>, window: &mut Window, cx: &mut App| {
                make_space(NewSpaceKind::Path, window, cx);
            },
        ),
        window,
        cx,
    )
}

/// The `+` under the remote spaces: it opens the host dropdown, whose hosts each become a
/// remote space.
fn rail_add_remote_button(on_open: RemotesMenu, window: &mut Window, cx: &mut App) -> AnyElement {
    rail_add_button(
        "rail-add-remote-space",
        Rc::new(
            move |position: Point<Pixels>, window: &mut Window, cx: &mut App| {
                // The dropdown opens beside the strip, not on top of it.
                on_open(
                    gpui_kit::point(position.x + px(theme::SIDEBAR_RAIL_WIDTH), position.y),
                    window,
                    cx,
                );
            },
        ),
        window,
        cx,
    )
}

/// The shell of the folded strip's `+`: the same 28 px slot as a space icon, so the list keeps
/// its rhythm, with the expanded sidebar's `+` tint.
fn rail_add_button(
    kind: &'static str,
    on_click: PointAction,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = ElementId::from(kind);
    let (hover, on_hover) = crate::primitives::hover_progress(&id, window, cx);
    div()
        .id(id)
        .relative()
        .size(px(theme::ROW_HEIGHT))
        .mx(px(8.0))
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(color(theme::surface_hover()).opacity(hover))
        .on_hover(on_hover)
        .child(
            Icon::new(IconName::Plus)
                .size(px(14.0))
                .text_color(color(theme::muted())),
        )
        .on_click(move |event, window, cx| on_click(event.position(), window, cx))
        .test_support()
        .into_any_element()
}

/// One terminal-mode path space in the folded strip.
fn rail_terminal_row(
    row: SpaceRow,
    focused: bool,
    active_terminal: Option<usize>,
    on_select: SpaceSelect,
    on_context: SpaceContext,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let index = row.index;
    let mark = row.mark;
    let swatch = row.swatch;
    let row_selected = row.selected;
    let id = ElementId::from(("rail-terminal-space", index));
    let selected = crate::primitives::prop_progress(
        &id,
        "selected",
        active_terminal == Some(index) || row_selected,
        window,
        cx,
    );
    let focus_t = crate::primitives::prop_progress(&id, "focused", focused, window, cx);
    let (hover, on_hover) = crate::primitives::hover_progress(&id, window, cx);
    div()
        .id(id)
        .relative()
        .size(px(theme::ROW_HEIGHT))
        .mx(px(8.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(color(theme::accent()).opacity(focus_t))
        .flex()
        .items_center()
        .justify_center()
        .bg(color(theme::surface()).opacity(selected.max(hover).max(focus_t)))
        .cursor_pointer()
        .on_hover(on_hover)
        .child(space_mark(
            mark,
            if row_selected {
                theme::accent()
            } else {
                swatch
            },
            14.0,
        ))
        .on_click(move |event, window, cx| on_select(index, event.modifiers().shift, window, cx))
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            on_context(index, event.position, window, cx);
        })
        .test_support()
        .into_any_element()
}
