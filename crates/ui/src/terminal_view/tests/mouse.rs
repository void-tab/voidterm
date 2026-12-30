//! Pointer-to-cell mapping and drag selection.

use super::helpers::*;
use super::*;
use gpui_kit::test::TestWindowExt as _;

#[test]
fn a_pointer_maps_to_its_cell_through_the_pane_origin() {
    let origin = point(px(232.0), px(300.0));
    let cell = size(px(8.0), px(16.0));

    // A few pixels into the pane is cell (0, 0), not column 29 as window coordinates
    // would give.
    let inside = point(px(232.0 + 4.0), px(300.0 + 6.0));
    assert_eq!(cell_under(inside, origin, cell, 120, 40, px(0.0)), (0, 0));

    let eleven = point(px(232.0 + 90.0), px(300.0 + 6.0));
    assert_eq!(cell_under(eleven, origin, cell, 120, 40, px(0.0)), (11, 0));

    // Past the edges clamps onto the grid instead of overflowing.
    let far = point(px(232.0 + 10_000.0), px(300.0 + 10_000.0));
    assert_eq!(cell_under(far, origin, cell, 120, 40, px(0.0)), (119, 39));

    // Left of the pane clamps to column zero too.
    let left = point(px(0.0), px(300.0 + 6.0));
    assert_eq!(cell_under(left, origin, cell, 120, 40, px(0.0)), (0, 0));

    // A row partially scrolled off the top belongs to the next cell down when the grid
    // is shifted up: the pixel at the pane's top edge shows row 1, not row 0.
    let shifted = point(px(232.0 + 4.0), px(300.0 + 2.0));
    assert_eq!(cell_under(shifted, origin, cell, 120, 40, px(14.0)), (0, 1));
}

#[test]
fn a_click_selects_nothing_and_dragging_does() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the selection check");
        return;
    }

    let mut cx = crate::test_support::headless_context();
    let slot = Rc::new(std::cell::RefCell::new(None));
    let handle = cx
        .open_window(size(px(400.0), px(200.0)), {
            let slot = slot.clone();
            move |window, cx| {
                let view = cx.new(|cx| super::TerminalView::new_in("/bin/sh", None, window, cx));
                *slot.borrow_mut() = Some(view.clone());
                view
            }
        })
        .expect("window")
        .into();
    let view: Entity<super::TerminalView> = slot.borrow().clone().expect("view");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");

    let (origin, cell) = view.read_with(&cx, |view, _| (view.canvas.origin, view.surface.cell));
    let at =
        |column: f32, row: f32| point(origin.x + cell.width * column, origin.y + cell.height * row);
    let press = |position| {
        PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        })
    };
    let release = |position| {
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        })
    };
    let moved = |position| {
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        })
    };

    // Pressing and releasing without moving leaves nothing selected.
    dispatch(&mut cx, handle, press(at(2.0, 0.0)));
    dispatch(&mut cx, handle, release(at(2.0, 0.0)));
    assert!(
        view.read_with(&cx, |view, _| view.surface.selection)
            .is_none(),
        "a plain click selected text"
    );

    // Moving the pointer while the button is down selects; releasing keeps it.
    dispatch(&mut cx, handle, press(at(2.0, 0.0)));
    dispatch(&mut cx, handle, moved(at(6.0, 0.0)));
    assert!(
        view.read_with(&cx, |view, _| view.surface.selection)
            .is_some(),
        "dragging selected nothing"
    );
    dispatch(&mut cx, handle, release(at(6.0, 0.0)));
    assert!(
        view.read_with(&cx, |view, _| view.surface.selection)
            .is_some(),
        "releasing the button cleared the selection"
    );

    // A release the pane never saw leaves the drag ended: the next move without the
    // button held must freeze the selection instead of extending it.
    dispatch(&mut cx, handle, press(at(2.0, 0.0)));
    dispatch(&mut cx, handle, moved(at(6.0, 0.0)));
    let frozen = view
        .read_with(&cx, |view, _| view.surface.selection)
        .expect("selection");
    dispatch(
        &mut cx,
        handle,
        PlatformInput::MouseMove(MouseMoveEvent {
            position: at(12.0, 0.0),
            pressed_button: None,
            modifiers: Modifiers::default(),
        }),
    );
    assert!(
        view.read_with(&cx, |view, _| view.surface.drag).is_none(),
        "a move after a missed release left the drag live"
    );
    assert_eq!(
        view.read_with(&cx, |view, _| view.surface.selection),
        Some(frozen),
        "a move after a missed release kept extending the selection"
    );

    // Releasing outside the pane ends the drag immediately, even without a later move.
    dispatch(&mut cx, handle, press(at(2.0, 0.0)));
    dispatch(&mut cx, handle, moved(at(6.0, 0.0)));
    dispatch(&mut cx, handle, release(point(px(4000.0), px(4000.0))));
    assert!(
        view.read_with(&cx, |view, _| view.surface.drag).is_none(),
        "releasing outside the pane left the drag live"
    );
    assert!(
        view.read_with(&cx, |view, _| view.surface.selection)
            .is_some(),
        "releasing outside the pane cleared the selection"
    );

    // A later click clears the selection again.
    dispatch(&mut cx, handle, press(at(3.0, 0.0)));
    dispatch(&mut cx, handle, release(at(3.0, 0.0)));
    assert!(
        view.read_with(&cx, |view, _| view.surface.selection)
            .is_none(),
        "a plain click kept the old selection"
    );

    // Shift+Left starts a keyboard selection from the cursor.
    let keystroke = Keystroke::parse("shift-left").expect("keystroke");
    cx.update_window(handle, |_, window, cx| {
        window.dispatch_keystroke(keystroke, cx);
    })
    .expect("key");
    assert!(
        view.read_with(&cx, |view, _| view.surface.selection)
            .is_some(),
        "Shift+Left did not start a selection"
    );
}

#[test]
fn dragging_a_selection_past_the_edge_scrolls_the_scrollback() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the selection scroll check");
        return;
    }

    let mut cx = crate::test_support::headless_context();
    let slot = Rc::new(std::cell::RefCell::new(None));
    let handle = cx
        .open_window(size(px(400.0), px(200.0)), {
            let slot = slot.clone();
            move |window, cx| {
                let view = cx.new(|cx| super::TerminalView::new_in("/bin/sh", None, window, cx));
                *slot.borrow_mut() = Some(view.clone());
                view
            }
        })
        .expect("window")
        .into();
    let view: Entity<super::TerminalView> = slot.borrow().clone().expect("view");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");

    // The shell prints enough lines to leave a scrollback.
    cx.update_entity(&view, |view, _| {
        view.session
            .paste("for i in $(seq 1 60); do echo line$i; done\n")
            .expect("paste");
    });
    let mut waited = 0;
    loop {
        let (total, len) = cx.update_entity(&view, |view, _| {
            let _ = view.session.pump();
            let bar = view.session.terminal().scrollbar().expect("bar");
            (bar.total, bar.len)
        });
        if total >= len + 10 || waited >= 300 {
            break;
        }
        waited += 1;
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    cx.update_entity(&view, |view, cx| view.refresh(cx));
    let bar = view.read_with(&cx, |view, _| {
        view.session.terminal().scrollbar().expect("bar")
    });
    let max = bar.total - bar.len;
    assert!(max >= 10, "not enough history: {bar:?}");

    // Drag from the middle of the viewport up past its top edge: the viewport
    // scrolls back and the selection keeps extending into the revealed rows.
    let (origin, cell) = view.read_with(&cx, |view, _| (view.canvas.origin, view.surface.cell));
    let start = point(origin.x + cell.width * 2.0, origin.y + cell.height * 2.0);
    let edge = point(origin.x + cell.width * 2.0, origin.y);
    let press = PlatformInput::MouseDown(MouseDownEvent {
        button: MouseButton::Left,
        position: start,
        modifiers: Modifiers::default(),
        click_count: 1,
        first_mouse: false,
    });
    let moved = PlatformInput::MouseMove(MouseMoveEvent {
        position: edge,
        pressed_button: Some(MouseButton::Left),
        modifiers: Modifiers::default(),
    });
    dispatch(&mut cx, handle, press);
    dispatch(&mut cx, handle, moved);

    for _ in 0..80 {
        pump(&mut cx, handle, 1);
        let offset = view.read_with(&cx, |view, _| {
            view.session.terminal().scrollbar().expect("bar").offset
        });
        if offset < max {
            break;
        }
    }
    let (offset, selection) = view.read_with(&cx, |view, _| {
        (
            view.session.terminal().scrollbar().expect("bar").offset,
            view.surface.selection,
        )
    });
    assert!(
        offset < max,
        "dragging past the edge did not scroll: {offset} / {max}"
    );
    let selection = selection.expect("selection");
    assert!(
        selection.start.y > selection.end.y,
        "the selection did not extend back into the scrollback: {selection:?}"
    );
    assert!(
        u64::from(selection.end.y) < max,
        "the selection head stayed on the live rows: {selection:?}"
    );

    dispatch(
        &mut cx,
        handle,
        PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position: edge,
            modifiers: Modifiers::default(),
            click_count: 1,
        }),
    );
    assert!(
        view.read_with(&cx, |view, _| view.surface.drag).is_none(),
        "releasing left the drag live"
    );
}
