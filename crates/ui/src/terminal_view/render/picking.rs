//! Mapping the window onto the grid: which cell a pointer is over, and which
//! columns a selection covers on a given screen row.

use gpui_kit::*;
use vt::Selection;

/// The cell under a window-space pointer position.
///
/// Mouse events arrive in window coordinates; the pane subtracts its own origin so a pane
/// anywhere on screen maps its cells the same way. `scroll` is how far the painted grid is
/// shifted up for sub-row smooth scrolling, so picking matches what the eye sees.
pub(in crate::terminal_view) fn cell_under(
    position: Point<Pixels>,
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    cols: u16,
    rows: u16,
    scroll: Pixels,
) -> (u16, u16) {
    let width = cell.width.max(px(1.0)).as_f32();
    let height = cell.height.max(px(1.0)).as_f32();
    let x = ((position.x - origin.x).as_f32() / width).floor().max(0.0) as u16;
    let y = ((position.y - origin.y + scroll).as_f32() / height)
        .floor()
        .max(0.0) as u16;
    (x.min(cols.saturating_sub(1)), y.min(rows.saturating_sub(1)))
}

/// The selected columns on `screen_row`, inclusive.
pub(in crate::terminal_view) fn selection_columns(
    selection: Selection,
    screen_row: u32,
) -> Option<(u16, u16)> {
    let (start, end) =
        if (selection.start.y, selection.start.x) <= (selection.end.y, selection.end.x) {
            (selection.start, selection.end)
        } else {
            (selection.end, selection.start)
        };
    if screen_row < start.y || screen_row > end.y {
        return None;
    }
    if selection.rectangular {
        let x0 = selection.start.x.min(selection.end.x);
        let x1 = selection.start.x.max(selection.end.x);
        return Some((x0, x1));
    }
    let x0 = if screen_row == start.y { start.x } else { 0 };
    let x1 = if screen_row == end.y { end.x } else { u16::MAX };
    Some((x0, x1))
}
