//! The scrollback indicator and wheel/drag scrolling.

use super::helpers::*;
use super::*;
use gpui_kit::test::TestWindowExt as _;

#[test]
fn the_scrollbar_thumb_tracks_the_scrollback() {
    let track = px(240.0);

    // At the live bottom there is nothing to show.
    assert_eq!(scrollbar_thumb(0, 500, 50, track), None);
    // A viewport that covers the whole history has no scrollback to indicate.
    assert_eq!(scrollbar_thumb(10, 40, 40, track), None);

    // Halfway up a 500-row history with a 50-row viewport: the thumb is a tenth of
    // the track and sits halfway through its travel.
    let thumb = 240.0 * 50.0 / 500.0;
    let (top, height) = scrollbar_thumb(225, 500, 50, track).expect("mid-scroll thumb");
    assert!((height.as_f32() - thumb).abs() < 0.01, "{height:?}");
    assert!(
        (top.as_f32() - (240.0 - thumb) / 2.0).abs() < 0.01,
        "{top:?}"
    );
    assert!(top >= px(0.0));
    assert!(top + height <= track);

    // A longer history leaves the viewport a smaller share, so the thumb shrinks.
    let (_, deep) = scrollbar_thumb(100, 400, 50, track).expect("deep thumb");
    let (_, shallow) = scrollbar_thumb(100, 200, 50, track).expect("shallow thumb");
    assert!(deep < shallow, "{deep:?} is not shorter than {shallow:?}");

    // At the oldest row the thumb rests at the top of the track.
    let (top, _) = scrollbar_thumb(u32::MAX, 500, 50, track).expect("top thumb");
    assert_eq!(top, px(0.0));
}

/// One wheel notch eases to its target instead of jumping; an exact device moves
/// between rows; both paint the row below the viewport so the shift leaves no band.
#[test]
fn scrolling_glides_and_paints_between_rows() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the scroll check");
        return;
    }

    let mut cx = crate::test_support::headless_context();
    let slot = Rc::new(std::cell::RefCell::new(None));
    let handle = cx
        .open_window(size(px(420.0), px(220.0)), {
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

    // Ask the shell for history, then pump the PTY until it arrives.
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
    let bar = cx.update_entity(&view, |view, cx| {
        view.refresh(cx);
        view.session.terminal().scrollbar().expect("bar")
    });
    let max = bar.total - bar.len;
    assert!(max >= 10, "not enough history: {bar:?}");
    assert_eq!(
        bar.offset, max,
        "the viewport should start at the live bottom"
    );
    let cell = view.read_with(&cx, |view, _| view.surface.cell);

    // A wheel notch asks for three rows; the painted position stays put until the
    // animation steps, so the motion eases instead of jumping.
    let wheel = gpui_kit::ScrollEvent {
        position: point(px(200.0), px(100.0)),
        delta: gpui_kit::ScrollDelta::Lines(point(0.0, 1.0)),
        ..Default::default()
    };
    cx.update_entity(&view, |view, cx| view.on_scroll(&wheel, cx));
    let (position, target) = cx.update_entity(&view, |view, _| {
        (view.surface.scroll.position, view.surface.scroll.target)
    });
    assert_eq!(position, max as f32, "the wheel jumped instead of easing");
    assert_eq!(target, max as f32 - 3.0);

    // Drive the ease the way the tick loop does.
    for _ in 0..200 {
        let moved = cx.update_entity(&view, |view, cx| {
            view.surface.scroll.at =
                std::time::Instant::now() - std::time::Duration::from_millis(40);
            let moved = view.surface.scroll.animate();
            if moved {
                view.refresh(cx);
            }
            moved
        });
        if !moved {
            break;
        }
    }
    let (bar, scroll, rows) = cx.update_entity(&view, |view, _| {
        (
            view.session.terminal().scrollbar().expect("bar"),
            view.surface.frame.scroll,
            view.surface
                .frame
                .rows
                .iter()
                .map(|row| row.y)
                .collect::<Vec<_>>(),
        )
    });
    assert_eq!(bar.offset, max - 3, "the eased viewport did not land");
    assert_eq!(scroll, px(0.0));
    assert!(
        rows.contains(&(bar.len as i32)),
        "the row below the viewport is not painted: {rows:?}"
    );

    // Half a row from a precise device: the viewport steps back one row and the grid
    // shifts the remaining half, so the motion tracks the finger.
    let precise = gpui_kit::ScrollEvent {
        position: point(px(200.0), px(100.0)),
        delta: gpui_kit::ScrollDelta::Pixels(point(px(0.0), cell.height * 0.5)),
        ..Default::default()
    };
    cx.update_entity(&view, |view, cx| view.on_scroll(&precise, cx));
    let (bar, scroll, position, target) = cx.update_entity(&view, |view, _| {
        (
            view.session.terminal().scrollbar().expect("bar"),
            view.surface.frame.scroll,
            view.surface.scroll.position,
            view.surface.scroll.target,
        )
    });
    assert_eq!(position, target, "a precise scroll should not ease");
    assert!(position > (max - 4) as f32 && position < (max - 3) as f32);
    assert_eq!(bar.offset, max - 4);
    let expected = cell.height * 0.5;
    assert!(
        (scroll.as_f32() - expected.as_f32()).abs() < 0.01,
        "painted shift {scroll:?} is not half a row ({expected:?})"
    );
    assert!(scroll < cell.height);
}

/// The scrollback indicator sits against the card's edge, and its thumb can be dragged:
/// the history follows the pointer.
#[test]
fn the_scrollbar_thumb_can_be_dragged() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the scrollbar check");
        return;
    }

    let mut cx = crate::test_support::headless_context();
    let slot = Rc::new(std::cell::RefCell::new(None));
    let handle = cx
        .open_window(size(px(420.0), px(220.0)), {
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

    // An exact wheel moves the viewport without easing, so the indicator is there at once.
    let cell = view.read_with(&cx, |view, _| view.surface.cell);
    let wheel = gpui_kit::ScrollEvent {
        position: point(px(200.0), px(100.0)),
        delta: gpui_kit::ScrollDelta::Pixels(point(px(0.0), cell.height * 20.0)),
        ..Default::default()
    };
    cx.update_entity(&view, |view, cx| view.on_scroll(&wheel, cx));

    let (canvas, right, thumb) = view.read_with(&cx, |view, _| {
        (view.canvas, view.pane_right(), view.scrollbar_thumb())
    });
    let (top, height) = thumb.expect("the indicator shows while the viewport is back");
    // The indicator lives in the card's padding, against its right edge.
    let grid_right = canvas.origin.x + canvas.size.width;
    let strip_left = right - px(super::paint::SCROLLBAR_INSET + super::paint::SCROLLBAR_WIDTH);
    assert!(
        strip_left >= grid_right,
        "the indicator is inside the grid: {strip_left:?} < {grid_right:?}"
    );
    assert!(
        right - px(super::paint::SCROLLBAR_INSET) <= grid_right + px(super::PANE_PADDING),
        "the indicator left the card: {right:?}"
    );

    let strip_x = strip_left + px(super::paint::SCROLLBAR_WIDTH / 2.0);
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

    // Take hold of the thumb and drag it to the top of the track: the history follows.
    let grip = point(strip_x, canvas.origin.y + top + height * 0.5);
    dispatch(&mut cx, handle, press(grip));
    dispatch(&mut cx, handle, moved(point(strip_x, canvas.origin.y)));
    let bar = cx.update_entity(&view, |view, _| {
        view.session.terminal().scrollbar().expect("bar")
    });
    assert_eq!(bar.offset, 0, "the drag did not reach the oldest row");

    // Keep the frame for a human to look at; it is our window, not the screen.
    if let Ok(dir) = std::env::var("UI_FRAME_DIR") {
        let image = cx.capture_screenshot(handle).expect("capture");
        image
            .save(format!("{dir}/terminal-scrollbar.png"))
            .expect("save the frame");
    }

    // The release ends the drag: the history stays where the pointer left it.
    dispatch(&mut cx, handle, release(point(strip_x, canvas.origin.y)));
    dispatch(
        &mut cx,
        handle,
        moved(point(strip_x, canvas.origin.y + px(100.0))),
    );
    let bar = cx.update_entity(&view, |view, _| {
        view.session.terminal().scrollbar().expect("bar")
    });
    assert_eq!(bar.offset, 0, "the drag kept going after the release");
}

#[test]
fn keyboard_selection_scrolls_offscreen_end_into_view() {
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
        .open_window(size(px(420.0), px(220.0)), {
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

    cx.update_entity(&view, |view, _| {
        view.session
            .paste("for i in $(seq 1 80); do echo line$i; done\n")
            .expect("paste");
    });
    let mut waited = 0;
    loop {
        let (total, len) = cx.update_entity(&view, |view, _| {
            let _ = view.session.pump();
            let bar = view.session.terminal().scrollbar().expect("bar");
            (bar.total, bar.len)
        });
        if total >= len + 20 || waited >= 300 {
            break;
        }
        waited += 1;
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let before = cx.update_entity(&view, |view, cx| {
        view.refresh(cx);
        view.session.terminal().scrollbar().expect("bar")
    });
    let max = before.total - before.len;
    assert_eq!(
        before.offset, max,
        "the viewport should start at the bottom"
    );

    let steps = before.len as usize + 6;
    cx.update_entity(&view, |view, cx| {
        for _ in 0..steps {
            view.select_by_keyboard(vt::SelectionAdjust::Up, cx);
        }
    });
    let (bar, end_row, offset) = cx.update_entity(&view, |view, cx| {
        view.refresh(cx);
        let terminal = view.session.terminal();
        let selection = view.surface.selection.expect("a selection");
        let end = terminal
            .point_in(selection.end, vt::Space::Screen)
            .expect("screen point");
        (
            terminal.scrollbar().expect("bar"),
            u64::from(end.y),
            view.surface.scroll.position,
        )
    });
    assert!(
        bar.offset < max,
        "the viewport did not follow the keyboard selection: {} == {}",
        bar.offset,
        max
    );
    assert!(
        end_row >= bar.offset && end_row < bar.offset + bar.len,
        "selection end {end_row} is outside the viewport {}..+{}",
        bar.offset,
        bar.len
    );
    assert!(
        (offset - bar.offset as f32).abs() < 1.0,
        "the painted scroll position did not adopt the jump"
    );
}
