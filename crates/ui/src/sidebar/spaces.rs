//! The sidebar's space model and rows: the space kinds, row data, action callbacks, and
//! the expanded sidebar's space rows.

use super::*;

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Axis, Div, ElementId, IntoElement, MouseButton, Pixels, Point, SharedString,
    Stateful, Window, div, px,
};

use crate::drag::{DragGhost, DropSlot, PaneDrag, drop_line, track_drag_hover};
use crate::marks::MarkShape;
use crate::status::CommandStatus;
use crate::tab_strip::TabDrag;
use crate::theme::{self, color};

/// The mark drawn before a space's name: a circle for a path space, a squircle for a
/// note space, and a rounded pentagon for a remote connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpaceMark {
    Path,
    /// A path space that belongs to terminal mode while a project is open.
    PathDashed,
    Note,
    Remote,
}

/// Which space row the keyboard is focused on in the sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpaceFocus {
    Local(usize),
    Terminal(usize),
    Remote(usize),
}

/// One space in the list.
pub(crate) struct SpaceRow {
    pub index: usize,
    pub name: String,
    pub mark: SpaceMark,
    /// The unread outcome of the last command that finished unfocused.
    pub status: Option<CommandStatus>,
    /// The exit code and duration beside the dot.
    pub status_detail: Option<SharedString>,
    /// The stable per-space swatch color from `theme::swatch`.
    pub swatch: u32,
    /// The row's number among the spaces sharing its name, when more than one does.
    pub badge: Option<u32>,
    /// Whether any terminal in the space is in the shared-input selection.
    pub selected: bool,
}

/// What the sidebar's `+` creates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NewSpaceKind {
    Path,
    Note,
}

pub(crate) type NewSpaceAction = Rc<dyn Fn(NewSpaceKind, &mut Window, &mut App)>;

/// Activate a space row or rail icon; the boolean is whether Shift was held.
pub(crate) type SpaceSelect = Rc<dyn Fn(usize, bool, &mut Window, &mut App)>;

pub(crate) type SpaceMove = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;
/// A pane was dropped on the space row at `index`, local or remote.
pub(crate) type PaneSpaceDrop = Rc<dyn Fn(&PaneDrag, usize, &mut Window, &mut App)>;
/// A tab was dropped on the space row at `index`, local or remote.
pub(crate) type TabSpaceDrop = Rc<dyn Fn(&TabDrag, usize, &mut Window, &mut App)>;
/// A pane or tab drag moved onto (`Some`) or off (`None`) a space row.
pub(crate) type PaneSpaceHover = Rc<dyn Fn(Option<usize>, &mut Window, &mut App)>;
/// A right-click on a space row, with the window position to place the menu at.
pub(crate) type SpaceContext = Rc<dyn Fn(usize, Point<Pixels>, &mut Window, &mut App)>;

/// A filled mark for a space kind: circle, squircle, or rounded pentagon.
pub(super) fn space_mark(mark: SpaceMark, tint: u32, size: f32) -> AnyElement {
    let shape = match mark {
        SpaceMark::Path => MarkShape::Circle,
        SpaceMark::PathDashed => MarkShape::DashedCircle,
        SpaceMark::Note => MarkShape::Square,
        SpaceMark::Remote => MarkShape::Pentagon,
    };
    crate::marks::row_mark(shape, tint, size)
}

/// The shell every space-like row shares: size, selection fill, mark, name, and status dot.
/// Returns the row and its insertion marker, if this row is the drop target.
pub(super) fn space_row_shell(
    kind: &'static str,
    row: SpaceRow,
    state: RowState,
    marker: Option<DropSlot>,
    actions: RowActions,
    window: &mut Window,
    cx: &mut App,
) -> (Stateful<Div>, Option<DropSlot>) {
    let RowState {
        focused,
        active,
        pane_target,
    } = state;
    let RowActions {
        on_select,
        on_context,
    } = actions;
    let SpaceRow {
        index,
        name,
        mark,
        status,
        status_detail,
        swatch,
        badge,
        selected: row_selected,
    } = row;
    let pane_target = pane_target == Some(index);
    let id = ElementId::from((kind, index));
    let selected_t = crate::primitives::prop_progress(
        &id,
        "selected",
        active == Some(index) || row_selected,
        window,
        cx,
    );
    let focus_t = crate::primitives::prop_progress(&id, "focused", focused, window, cx);
    let (hover_t, on_hover) = crate::primitives::hover_progress(&id, window, cx);
    let ink = crate::primitives::mix(
        color(theme::muted()),
        color(theme::text()),
        selected_t.max(focus_t),
    );
    let marked = marker.filter(|slot| slot.index == index);
    let item = div()
        .id(id)
        .relative()
        .h(px(theme::ROW_HEIGHT))
        .mx(px(4.0))
        .px(px(14.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(color(theme::accent()).opacity(focus_t))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .bg(color(theme::surface()).opacity(selected_t.max(hover_t).max(focus_t)))
        .when(pane_target, |this| {
            this.bg(color(theme::accent()).opacity(0.18))
        })
        .text_size(px(13.5))
        .text_color(ink)
        .cursor_pointer()
        .on_hover(on_hover)
        .on_click(move |event, window, cx| on_select(index, event.modifiers().shift, window, cx))
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            on_context(index, event.position, window, cx);
        })
        .child(space_mark(
            mark,
            if row_selected {
                theme::accent()
            } else {
                swatch
            },
            12.0,
        ))
        .child(div().flex_1().min_w_0().text_ellipsis().child(name))
        .when_some(status_detail, |this, detail| {
            this.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(10.0))
                    .text_color(color(theme::dim()))
                    .child(detail),
            )
        })
        .when_some(badge, |this, badge| {
            this.child(
                div()
                    .flex_shrink_0()
                    .h(px(16.0))
                    .min_w(px(16.0))
                    .px(px(4.0))
                    .rounded(px(4.0))
                    .bg(color(theme::surface_hover()))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.5))
                    .text_color(color(theme::dim()))
                    .child(badge.to_string()),
            )
        })
        .child(
            div()
                .w(px(6.0))
                .h(px(6.0))
                .flex_shrink_0()
                .rounded_full()
                .when_some(status, |this, status| this.bg(color(status.tint()))),
        );
    (item, marked)
}

/// A terminal-mode path space in the open project's directory: selectable and
/// right-clickable like a project row, but it has no drag or pane-drop targets in this
/// set because its tabs live in the app's terminal-mode spaces.
pub(super) fn terminal_space_row(
    row: SpaceRow,
    state: RowState,
    actions: RowActions,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let (item, _) = space_row_shell("terminal-space", row, state, None, actions, window, cx);
    item.test_support().into_any_element()
}

pub(super) fn space_row(
    row: SpaceRow,
    state: RowState,
    marker: Option<DropSlot>,
    actions: LocalSpaceActions,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let LocalSpaceActions {
        select,
        on_move,
        on_hover,
    } = actions;
    let index = row.index;
    let drag_name = row.name.clone();
    let targeted = state.pane_target == Some(index);
    let (mut item, marked) = space_row_shell("space", row, state, marker, select.row(), window, cx);
    item = item
        .on_drop::<SpaceDrag>(move |drag, window, cx| {
            on_move(drag.index, index, window, cx);
        })
        .on_drag(SpaceDrag { index }, move |_, offset, _, cx| {
            cx.new(|_| DragGhost {
                title: drag_name.clone().into(),
                cursor_offset: offset,
            })
        });
    item =
        track_drag_hover::<SpaceDrag, _>(item, index, Axis::Vertical, marked.is_some(), on_hover);
    item = with_space_drops(
        item,
        index,
        targeted,
        select.on_pane_drop,
        select.on_tab_drop,
        select.on_pane_hover,
    );
    if let Some(slot) = marked {
        item = item.child(drop_line(slot.after, Axis::Vertical));
    }
    item.test_support().into_any_element()
}

/// Make a space row accept dragged panes and tabs and report when the pointer is on it.
pub(super) fn with_space_drops<E: InteractiveElement>(
    item: E,
    index: usize,
    targeted: bool,
    on_pane_drop: PaneSpaceDrop,
    on_tab_drop: TabSpaceDrop,
    on_hover: PaneSpaceHover,
) -> E {
    let pane_hover = on_hover.clone();
    let tab_hover = on_hover;
    item.on_drop::<PaneDrag>(move |drag, window, cx| {
        on_pane_drop(drag, index, window, cx);
    })
    .on_drop::<TabDrag>(move |drag, window, cx| {
        on_tab_drop(drag, index, window, cx);
    })
    .on_drag_move::<PaneDrag>(move |event, window, cx| {
        if event.bounds.contains(&event.event.position) {
            pane_hover(Some(index), window, cx);
        } else if targeted {
            pane_hover(None, window, cx);
        }
    })
    .on_drag_move::<TabDrag>(move |event, window, cx| {
        if event.bounds.contains(&event.event.position) {
            tab_hover(Some(index), window, cx);
        } else if targeted {
            tab_hover(None, window, cx);
        }
    })
}
