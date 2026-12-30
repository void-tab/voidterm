//! The paint pass over the prepared frame: decoration quads, the caret and the
//! composition underline, then the window-level mouse handlers.

use gpui::{
    AnyElement, App, Bounds, DispatchPhase, ElementInputHandler, Entity, FocusHandle, Hsla,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Window, fill, point,
    px, size,
};

use super::root::{EditorRoot, Prepaint};
use crate::{
    frame::FrameLayout,
    id::BlockId,
    state::BlockEditorState,
    style::BlockEditorStyle,
    support::{secondary_modifier, snap_caret_to_device_pixels},
    table::TableLine,
};

/// Pointer reach around a table where its corner handle shows.
const TABLE_HOVER_REACH: f32 = 28.;

pub(super) fn paint(
    root: &mut EditorRoot,
    bounds: Bounds<Pixels>,
    child: &mut AnyElement,
    prepaint: &mut Prepaint,
    window: &mut Window,
    cx: &mut App,
) {
    let state = root.state.read(cx);
    let focus = state.focus_handle.clone();
    let collapsed = state.selection_ranges().is_empty();
    let marked = state.marked_range();
    let caret = state.model.caret();
    let show_caret = state.show_caret(window, cx) && collapsed && state.fence_edit().is_none();
    let frame = state.frame.clone();
    let menu_line = state.table_menu.as_ref().map(|m| (m.table, m.line));
    let mouse = window.mouse_position();
    let grips = state.table_grips_at(mouse);
    let table_handles = table_handles(state, mouse);
    let selected_area = selected_area(state);

    window.handle_input(
        &focus,
        ElementInputHandler::new(bounds, root.state.clone()),
        cx,
    );
    child.paint(window, cx);

    {
        let frame = frame.borrow();
        let style = &root.style;
        paint_handles(
            root,
            window,
            cx,
            &frame,
            HandleInputs {
                mouse,
                table_handles,
                grips,
                menu_line,
            },
        );
        paint_backgrounds(window, selected_area, style);
        paint_drop_indicator(root, window, cx, style);
        paint_caret(window, &frame, style, marked, caret, show_caret);
    }

    install_mouse_handlers(root, prepaint, window, focus);
}

/// Whole-table corner handles to show: the hovered table's, and any
/// node-selected table's. `true` when the pointer is on the handle.
fn table_handles(state: &BlockEditorState, mouse: Point<Pixels>) -> Vec<(Bounds<Pixels>, bool)> {
    let on = state.table_handle_at(mouse);
    let selected: Vec<BlockId> = state
        .model
        .selected_blocks()
        .map(|(parent, range)| {
            state
                .model
                .doc
                .children(parent)
                .get(range)
                .unwrap_or_default()
                .to_vec()
        })
        .unwrap_or_default();
    let frame = state.frame.borrow();
    state
        .table_handles()
        .into_iter()
        .filter(|(table, handle)| {
            selected.contains(table)
                || on == Some(*table)
                || frame.grids.iter().any(|g| {
                    g.table == *table
                        && g.bounds
                            .union(handle)
                            .dilate(px(TABLE_HOVER_REACH))
                            .contains(&mouse)
                })
        })
        .map(|(table, handle)| (handle, on == Some(table) || selected.contains(&table)))
        .collect()
}

/// Node selection (a table, code block, …): the blocks' laid-out area.
/// A code block is selected as source lines; an outline and fill would
/// wrap it in a box again, so it is left out.
fn selected_area(state: &BlockEditorState) -> Option<Bounds<Pixels>> {
    state.model.selected_blocks().and_then(|(parent, range)| {
        let doc = &state.model.doc;
        let ids = doc.children(parent).get(range)?.to_vec();
        if ids.len() == 1
            && matches!(
                doc.kind(ids[0]),
                Some(crate::kind::BlockKindData::CodeBlock { .. })
            )
        {
            return None;
        }
        let frame = state.frame.borrow();
        frame
            .leaves
            .iter()
            .filter(|leaf| {
                let path = doc.path(leaf.info.block);
                ids.iter()
                    .any(|id| *id == leaf.info.block || path.contains(id))
            })
            .map(|leaf| leaf.bounds())
            .reduce(|a, b| a.union(&b))
    })
}

/// Everything the handle pass needs from the pointer and the table seam.
struct HandleInputs {
    mouse: Point<Pixels>,
    table_handles: Vec<(Bounds<Pixels>, bool)>,
    grips: Vec<(BlockId, TableLine, Bounds<Pixels>)>,
    menu_line: Option<(BlockId, TableLine)>,
}

/// Block handle, selected image, table corner handles and table grips.
fn paint_handles(
    root: &EditorRoot,
    window: &mut Window,
    cx: &App,
    frame: &FrameLayout,
    handles: HandleInputs,
) {
    let HandleInputs {
        mouse,
        table_handles,
        grips,
        menu_line,
    } = handles;
    let state = root.state.read(cx);
    let style = &root.style;
    // Block handle: a grip in the left edge of the hovered table or code
    // block; clicking the edge node-selects it (`block_handle_at`).
    // Tables use the corner handle below instead.
    let hovered = frame
        .leaves
        .iter()
        .filter(|l| state_plain(&root.state, l.info.block, cx))
        .map(|l| l.bounds())
        .find(|b| {
            mouse.y >= b.top()
                && mouse.y < b.bottom()
                && mouse.x >= b.left() - px(24.)
                && mouse.x < b.right()
        });
    if let Some(b) = hovered {
        let grip = Bounds::new(
            point(b.left() - px(14.), b.top() + px(2.)),
            size(px(4.), px(16.).min(b.size.height)),
        );
        window.paint_quad(fill(grip, style.caret().opacity(0.35)).corner_radii(px(2.)));
    }
    // A selected image: outline its box and show the resize grip. The
    // grip is painted at the bottom-right corner, pointing away from
    // the fixed top-left of the resize.
    if let Some((_, _, image, handle)) = state.selected_image_handle() {
        window.paint_quad(gpui::quad(
            image.dilate(px(2.)),
            px(3.),
            Hsla::transparent_black(),
            px(1.5),
            style.caret().opacity(0.8),
            gpui::BorderStyle::Solid,
        ));
        window.paint_quad(
            fill(handle, style.caret().opacity(0.9))
                .corner_radii(px(2.))
                .border_widths(px(1.))
                .border_color(style.selection()),
        );
    }
    // Whole-table handle: a small rounded square with a 2x2 grid glyph
    // at the frame's outer top-left corner, distinct from the thin
    // row / column grips.
    for (handle, active) in table_handles {
        let alpha = if active { 0.9 } else { 0.45 };
        window.paint_quad(gpui::quad(
            handle,
            px(3.),
            style.selection().opacity(if active { 0.45 } else { 0.0 }),
            px(1.),
            style.caret().opacity(alpha),
            gpui::BorderStyle::Solid,
        ));
        let dot = px(2.);
        let c = handle.center();
        for (dx, dy) in [(-2.5, -2.5), (0.5, -2.5), (-2.5, 0.5), (0.5, 0.5)] {
            window.paint_quad(fill(
                Bounds::new(point(c.x + px(dx), c.y + px(dy)), size(dot, dot)),
                style.caret().opacity(alpha),
            ));
        }
    }
    // The column boundary under the pointer: a hint that it can be dragged.
    if let Some(edge) = state.table_resize_edge_at(mouse) {
        window.paint_quad(fill(
            Bounds::new(
                point(edge.edge - px(1.), edge.top),
                size(px(2.), edge.bottom - edge.top),
            ),
            style.caret().opacity(0.7),
        ));
    }
    // Table grips (D20): only for the hovered column / row, or the
    // line whose menu is open.
    for (table, line, grip) in grips {
        let open = menu_line == Some((table, line));
        let alpha = if open { 0.8 } else { 0.35 };
        window.paint_quad(fill(grip, style.caret().opacity(alpha)).corner_radii(px(2.)));
    }
}

/// Node-selection area: an outline and fill around the selected blocks.
fn paint_backgrounds(
    window: &mut Window,
    selected_area: Option<Bounds<Pixels>>,
    style: &BlockEditorStyle,
) {
    if let Some(area) = selected_area {
        let area = area.dilate(px(4.));
        window.paint_quad(gpui::quad(
            area,
            px(4.),
            style.selection().opacity(0.35),
            px(2.),
            style.caret(),
            gpui::BorderStyle::Solid,
        ));
    }
}

/// D22: where a dragged block would drop.
fn paint_drop_indicator(
    root: &EditorRoot,
    window: &mut Window,
    cx: &App,
    style: &BlockEditorStyle,
) {
    if let Some(line) = root.state.read(cx).drop_indicator() {
        window.paint_quad(fill(line, style.caret()).corner_radii(px(1.)));
    }
}

/// The composition underline and the caret.
fn paint_caret(
    window: &mut Window,
    frame: &FrameLayout,
    style: &BlockEditorStyle,
    marked: Option<(BlockId, std::ops::Range<usize>)>,
    caret: Option<crate::position::BlockPosition>,
    show_caret: bool,
) {
    if let Some((block, range)) = marked
        && let Some(leaf) = frame.leaf(block)
    {
        let a = leaf.caret_point(range.start);
        let b = leaf.caret_point(range.end);
        let thickness = style.caret_width();
        let underline = Bounds::new(
            point(a.x, a.y + leaf.line_height() - thickness),
            size((b.x - a.x).max(thickness), thickness),
        );
        window.paint_quad(fill(underline, style.composition_underline()));
    }
    if show_caret
        && let Some(pos) = caret
        && let Some(b) = frame.caret_bounds(pos, style.caret_width())
    {
        // Whole device pixels, like the input caret: a 1px line at a
        // fractional x would blur over two pixels.
        let b = snap_caret_to_device_pixels(b, window.scale_factor());
        window.paint_quad(fill(b, style.caret()));
    }
}

/// Mouse: handlers update the entity at event time, never in paint.
fn install_mouse_handlers(
    root: &EditorRoot,
    prepaint: &Prepaint,
    window: &mut Window,
    focus: FocusHandle,
) {
    let hitbox = prepaint.hitbox.clone();
    // Dismiss the right-click menu on a press outside it; registered
    // before the right-click opener so a new menu opens after the old
    // one closes.
    let entity = root.state.clone();
    let menu_hitbox = prepaint.hitbox.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble {
            return;
        }
        let dismiss = match event.button {
            MouseButton::Left => true,
            // Right clicks inside the editor are the opener's business.
            MouseButton::Right => !menu_hitbox.is_hovered(window),
            _ => false,
        };
        if !dismiss || !entity.read(cx).context_menu_open() {
            return;
        }
        entity.update(cx, |state, cx| {
            if !state.context_menu_contains(event.position) {
                state.close_context_menu(cx);
            }
        });
    });
    // Right-click opens the context menu at the pointer. The menu moves
    // the caret to the press unless it lands inside the selection.
    let entity = root.state.clone();
    let menu_hitbox = prepaint.hitbox.clone();
    let menu_focus = focus.clone();
    let quickshell_live = root.quickshell_live.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble
            || event.button != MouseButton::Right
            || !menu_hitbox.is_hovered(window)
        {
            return;
        }
        // A quickshell in the note is the host's: the host's menu opens over
        // it, not the note's.
        if let Some(live) = &quickshell_live
            && let Some(block) = entity.read(cx).frame.borrow().block_at(event.position)
            && live(block)
        {
            return;
        }
        window.focus(&menu_focus, cx);
        entity.update(cx, |state, cx| {
            state.open_context_menu(event.position, cx);
            cx.stop_propagation();
        });
    });
    let entity = root.state.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
            return;
        }
        // Resize grips straddle the editor's edge: the image handle sits
        // centered on the image's bottom-right corner, half outside the
        // content. Accept a press on one even when the root hitbox stops a
        // pixel short of it.
        let hovered = hitbox.is_hovered(window);
        let on_resize_grip = !hovered
            && entity.read_with(cx, |state, _| {
                state.image_handle_at(event.position)
                    || state.table_resize_edge_at(event.position).is_some()
            });
        if !hovered && !on_resize_grip {
            return;
        }
        // A column boundary starts a width drag; the press never moves the
        // caret, starts a selection, or opens the column menu.
        if !event.modifiers.shift
            && entity.update(cx, |state, cx| state.begin_table_resize(event.position, cx))
        {
            let focus = entity.read(cx).focus_handle.clone();
            window.focus(&focus, cx);
            cx.stop_propagation();
            return;
        }
        // The selected image's corner grip starts a resize drag; the
        // press never moves the caret or a block.
        if !event.modifiers.shift
            && entity.update(cx, |state, cx| state.begin_image_resize(event.position, cx))
        {
            let focus = entity.read(cx).focus_handle.clone();
            window.focus(&focus, cx);
            cx.stop_propagation();
            return;
        }
        // A table grip selects its row / column and opens the menu;
        // any other click closes an open menu.
        if !event.modifiers.shift
            && entity.update(cx, |state, cx| {
                let hit = state.click_table_grip(event.position, cx);
                if !hit {
                    state.close_table_menu(cx);
                }
                hit
            })
        {
            let focus = entity.read(cx).focus_handle.clone();
            window.focus(&focus, cx);
            cx.stop_propagation();
            return;
        }
        // A task checkbox toggles without moving the caret or starting
        // a drag; nothing else handles this mouse-down.
        if !event.modifiers.shift
            && entity.update(cx, |state, cx| state.click_checkbox(event.position, cx))
        {
            cx.stop_propagation();
            return;
        }
        entity.update(cx, |state, cx| {
            let focus = state.focus_handle.clone();
            window.focus(&focus, cx);
            if secondary_modifier().is_subset_of(&event.modifiers)
                && state.follow_link_at(event.position, cx)
            {
                return;
            }
            // A wiki link is followed by the host, which owns the notes: a
            // plain click names the target and selects the link as one unit.
            if !event.modifiers.shift && state.click_wiki_link(event.position, cx) {
                cx.stop_propagation();
                return;
            }
            // Shift+click on a revealed fence selects the whole code
            // block source (fences included); a plain click edits it.
            if event.modifiers.shift && state.select_fence_block(event.position, cx) {
                cx.stop_propagation();
                return;
            }
            if !event.modifiers.shift && state.click_fence(event.position, cx) {
                cx.stop_propagation();
                return;
            }
            state.dragging = true;
            if !event.modifiers.shift {
                state.arm_block_drag(event.position);
            }
            state.mouse_at(event.position, event.modifiers.shift, cx);
            if !event.modifiers.shift && event.click_count >= 2 {
                state.select_unit(event.click_count >= 3, cx);
            }
        });
    });
    let entity = root.state.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase != DispatchPhase::Bubble {
            return;
        }
        if event.pressed_button.is_none() {
            entity.update(cx, |state, cx| {
                // A release outside the editor never reaches the mouse-up
                // handler: a move with no button ends the drag.
                state.finish_image_resize(cx);
                state.finish_table_resize(cx);
                state.hover_at(
                    event.position,
                    secondary_modifier().is_subset_of(&event.modifiers),
                    cx,
                )
            });
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        entity.update(cx, |state, cx| {
            if state.table_resize_to(event.position, cx) {
                return;
            }
            if state.image_resize_to(event.position, cx) {
                return;
            }
            if state.drag_fence_selection(event.position, cx) {
                return;
            }
            if state.block_drag_to(event.position, cx) {
                return;
            }
            if state.dragging {
                state.mouse_at(event.position, true, cx);
            }
        });
    });
    let entity = root.state.clone();
    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Bubble {
            entity.update(cx, |state, cx| {
                state.dragging = false;
                state.fence_drag = None;
                state.finish_image_resize(cx);
                state.finish_table_resize(cx);
                state.finish_block_drag(cx);
            });
        }
    });
}

fn state_plain(state: &Entity<BlockEditorState>, block: BlockId, cx: &App) -> bool {
    state.read(cx).model.doc.plain(block).is_some()
}
