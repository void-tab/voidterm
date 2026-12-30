//! Shared section chrome and the sidebar's add controls: group headers, the `+` buttons,
//! and the space-kind menu.

use super::*;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{Icon, IconName};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Div, ElementId, FontWeight, IntoElement, MouseButton, SharedString, Stateful,
    Window, div, px,
};

use crate::theme::{self, color};

use super::spaces::space_mark;

/// The shared shell of a section header: label row and an optional action.
pub(super) fn group_header() -> Div {
    div()
        .relative()
        .h(px(28.0))
        .px_3()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .text_size(px(theme::UI_SIZE))
        .text_color(color(theme::muted()))
        .font_weight(FontWeight::MEDIUM)
}

/// A section: a header with its label and an optional action, and the rows under it.
pub(super) fn group(
    label: &'static str,
    action: Option<AnyElement>,
    rows: Vec<AnyElement>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .pb_2()
        .child(
            group_header().child(label).child(
                div()
                    .relative()
                    .h_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .children(action),
            ),
        )
        .children(rows)
        .into_any_element()
}

/// The `+` a section header carries: the same 18 px button in every group, so the
/// sidebar's headers keep one rhythm. The caller gives it its action.
fn add_button(id: SharedString, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let element_id = ElementId::from(id.clone());
    let (hover, on_hover) = crate::primitives::hover_progress(&element_id, window, cx);
    div()
        .id(element_id)
        .size(px(18.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .bg(color(theme::surface_hover()).opacity(hover))
        .on_hover(on_hover)
        .child(
            Icon::new(IconName::Plus)
                .size(px(14.0))
                .text_color(color(theme::muted())),
        )
}

/// The `+` of a header that opens something over the window: the button sits in the
/// header's corner, and the click carries the position to open it at.
pub(super) fn add_overlay_button(
    id: &'static str,
    button_id: &'static str,
    on_open: PointAction,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    div()
        .id(id)
        .absolute()
        .top(px(5.0))
        .right(px(0.0))
        .flex()
        .flex_col()
        .items_end()
        .child(
            add_button(SharedString::from(button_id), window, cx)
                .on_click(move |event, window, cx| on_open(event.position(), window, cx))
                .test_support(),
        )
        .into_any_element()
}

/// The hovered `+` menu: path spaces and note spaces. Only project mode shows it.
fn add_space_menu(
    on_new_space: NewSpaceAction,
    on_hover: AddHover,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let mut menu = div()
        .id("add-space-menu")
        .mt(px(4.0))
        .w(px(154.0))
        .p(px(4.0))
        .rounded(px(theme::RADIUS))
        .bg(color(theme::surface()))
        .border_1()
        .border_color(color(theme::border()))
        .shadow_md()
        // The menu floats over the sidebar rows. While it is open they must not light up as
        // if the pointer were still on them, so the panel takes the mouse from them.
        .occlude()
        .on_hover(move |hovered, window, cx| on_hover(*hovered, window, cx))
        .flex()
        .flex_col()
        .gap(px(1.0));
    menu = menu.child(space_kind_row(
        "Path space",
        SpaceMark::Path,
        NewSpaceKind::Path,
        on_new_space.clone(),
        window,
        cx,
    ));
    menu = menu.child(space_kind_row(
        "Note space",
        SpaceMark::Note,
        NewSpaceKind::Note,
        on_new_space,
        window,
        cx,
    ));
    crate::primitives::enter_rise("add-space-menu-enter", menu, 4.0).into_any_element()
}

fn space_kind_row(
    label: &'static str,
    mark: SpaceMark,
    kind: NewSpaceKind,
    on_new_space: NewSpaceAction,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = ElementId::from(SharedString::from(format!("add-space-{label}")));
    let (hover, on_hover) = crate::primitives::hover_progress(&id, window, cx);
    div()
        .id(id)
        .h(px(28.0))
        .px_2()
        .rounded(px(4.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .cursor_pointer()
        .bg(color(theme::surface_hover()).opacity(hover))
        .on_hover(on_hover)
        .child(space_mark(mark, theme::muted(), 12.0))
        .child(
            div()
                .text_size(px(theme::UI_SIZE))
                .text_color(color(theme::text()))
                .child(label),
        )
        .on_click(move |_, window, cx| on_new_space(kind, window, cx))
        .into_any_element()
}

/// The expanded sidebar's `+` button and its hover/right-click kind menu.
pub(super) fn sidebar_add_button(
    actions: &SidebarActions,
    can_note: bool,
    add_menu_open: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let path_space = actions.on_new_space.clone();
    let menu_space = actions.on_new_space.clone();
    let add_hover = actions.on_add_hover.clone();
    let add_menu_hover = actions.on_add_menu_hover.clone();
    let add_menu = actions.on_add_menu.clone();
    // Terminal mode has no note spaces, so the `+` is a plain path-space button: no
    // kind menu on hover or right click.
    let mut add = div()
        .id("add-space")
        .absolute()
        .top(px(5.0))
        .right(px(0.0))
        .flex()
        .flex_col()
        .items_end()
        .when(can_note, |this| {
            this.on_hover(move |hovered, window, cx| add_hover(*hovered, window, cx))
        })
        .child(
            add_button(SharedString::from("add-space-button"), window, cx)
                .on_click(move |_, window, cx| {
                    path_space(NewSpaceKind::Path, window, cx);
                })
                .when(can_note, |this| {
                    this.on_mouse_down(MouseButton::Right, move |_, window, cx| {
                        cx.stop_propagation();
                        add_menu(window, cx);
                    })
                })
                .test_support(),
        );
    if can_note && add_menu_open {
        add = add.child(gpui_kit::deferred(add_space_menu(
            menu_space,
            add_menu_hover,
            window,
            cx,
        )));
    }
    add.into_any_element()
}
