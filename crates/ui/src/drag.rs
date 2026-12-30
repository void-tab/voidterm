//! Shared drag pieces: the pill that follows the pointer, the hover event a row reports while
//! a drag is over it, and the insertion line painted at the drop position.

use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, Axis, Pixels, Point, SharedString, Window, div, px};

use crate::theme::{self, color};

/// The pill that follows the pointer while a row is being dragged.
pub(crate) struct DragGhost {
    pub title: SharedString,
    /// Where the pointer sat inside the dragged row when the drag began. GPUI paints the
    /// ghost at `pointer - cursor_offset`; the pill shifts back by the same offset, so its
    /// top-left sits at the pointer instead of moving with the grab point.
    pub cursor_offset: Point<Pixels>,
}

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let offset = self.cursor_offset;
        div().child(
            div()
                .relative()
                .left(offset.x)
                .top(offset.y)
                .max_w(px(200.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(color(theme::border()))
                .bg(color(theme::surface()))
                .text_size(px(13.0))
                .text_color(color(theme::text()))
                .text_ellipsis()
                .child(self.title.clone()),
        )
    }
}

/// The entries a file tree row carries while it is dragged to another directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TreeDrag {
    pub paths: Vec<std::path::PathBuf>,
}

/// The payload a pane carries while it is dragged out of a split.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PaneDrag {
    /// The space the pane came from, by its process-wide id.
    pub space_id: u64,
    /// The tab the pane came from.
    pub tab: usize,
    /// Child indices from the tab's split root down to the leaf.
    pub path: Vec<usize>,
}

/// A boundary between rows: before row `index`, or after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DropSlot {
    pub index: usize,
    pub after: bool,
}

/// What a row tells the workspace while a drag moves over it.
pub(crate) enum DragHover {
    Over(DropSlot),
    /// The pointer left the row that currently paints the line.
    Away {
        index: usize,
    },
}

pub(crate) type DragHoverAction = Rc<dyn Fn(DragHover, &mut Window, &mut App)>;

/// Make `div` report the side of itself the pointer is on while a `T` is dragged. `axis` is the
/// list's direction, so tabs split left/right and sidebar rows split top/bottom. Only the row
/// that paints the line reports `Away`, so listener order between rows does not matter.
pub(crate) fn track_drag_hover<T: 'static, E: InteractiveElement>(
    div: E,
    index: usize,
    axis: Axis,
    marked: bool,
    on_hover: DragHoverAction,
) -> E {
    div.on_drag_move::<T>(move |event, window, cx| {
        if event.bounds.contains(&event.event.position) {
            let (origin, extent, position) = match axis {
                Axis::Horizontal => (
                    event.bounds.origin.x,
                    event.bounds.size.width,
                    event.event.position.x,
                ),
                Axis::Vertical => (
                    event.bounds.origin.y,
                    event.bounds.size.height,
                    event.event.position.y,
                ),
            };
            on_hover(
                DragHover::Over(DropSlot {
                    index,
                    after: position - origin > extent / 2.0,
                }),
                window,
                cx,
            );
        } else if marked {
            on_hover(DragHover::Away { index }, window, cx);
        }
    })
}

/// The insertion line: 2 px of ACCENT at the slot between two rows. Horizontal lists get a
/// vertical line at the left or right edge; vertical lists get a horizontal line at the top or
/// bottom edge.
pub(crate) fn drop_line(after: bool, axis: Axis) -> AnyElement {
    div()
        .absolute()
        .rounded_full()
        .bg(color(theme::accent()))
        .when(axis == Axis::Horizontal, |this| {
            this.top(px(0.0))
                .bottom(px(0.0))
                .w(px(2.0))
                .when(after, |this| this.right(px(0.0)))
                .when(!after, |this| this.left(px(0.0)))
        })
        .when(axis == Axis::Vertical, |this| {
            this.left(px(6.0))
                .right(px(6.0))
                .h(px(2.0))
                .when(after, |this| this.bottom(px(0.0)))
                .when(!after, |this| this.top(px(0.0)))
        })
        .into_any_element()
}
