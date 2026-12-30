//! Tests for the quickshell's pane layout and history scrolling.

use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

// No gpui glob here: it would shadow Rust's `#[test]` with GPUI's test macro.
use gpui_kit::prelude::*;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Entity, point, px, size};

use super::{MIN_ROWS, Quickshell};

#[test]
fn write_input_reduces_a_multi_line_seed_to_one_printable_line() {
    let mut cx = crate::test_support::headless_context();
    let slot = Rc::new(std::cell::RefCell::new(None));
    let _handle = cx
        .open_window(size(px(420.0), px(WINDOW)), {
            let slot = slot.clone();
            move |_, cx| {
                let view = cx.new(|cx| Quickshell::new_in("/bin/sh", Path::new("/tmp"), cx));
                *slot.borrow_mut() = Some(view.clone());
                view
            }
        })
        .expect("window");
    let view: Entity<Quickshell> = slot.borrow().clone().expect("view");
    cx.run_until_parked();

    view.update(&mut cx, |view, _| {
        view.write_input("touch /tmp/vt-qs-pwned\necho done\r\x15\t");
    });
    let pending = view.read_with(&cx, |view, _| view.pending.clone());
    assert_eq!(pending, "touch /tmp/vt-qs-pwned echo done   ");
    assert!(
        !pending.chars().any(char::is_control),
        "a control character survived into the shell's input: {pending:?}"
    );
}

/// The height of the test window, and the padding the pane's grid keeps.
const WINDOW: f32 = 220.0;
const PADDING: f32 = 16.0;

/// A quickshell in a tab is a shell in a pane: the grid takes the whole pane,
/// and the wheel moves through the history behind it.
#[test]
fn a_quickshell_in_a_tab_fills_the_pane_and_scrolls_its_history() {
    let mut cx = crate::test_support::headless_context();
    let slot = Rc::new(std::cell::RefCell::new(None));
    let handle = cx
        .open_window(size(px(420.0), px(WINDOW)), {
            let slot = slot.clone();
            move |_, cx| {
                let view = cx.new(|cx| Quickshell::new_in("/bin/sh", Path::new("/tmp"), cx));
                *slot.borrow_mut() = Some(view.clone());
                view
            }
        })
        .expect("window")
        .into();
    let view: Entity<Quickshell> = slot.borrow().clone().expect("view");
    cx.run_until_parked();

    // The shell moves into a tab: it fills the pane from now on.
    view.update(&mut cx, |view, cx| view.set_in_tab(true, cx));
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");

    let (rows, cell) = cx.update_entity(&view, |view, _| (view.size().rows, view.surface.cell));
    let pane_rows = ((WINDOW - PADDING) / cell.height.as_f32()).floor() as u16;
    assert!(
        rows > MIN_ROWS && rows <= pane_rows + 1,
        "the shell did not fill the pane: {rows} rows, the pane holds {pane_rows}"
    );

    // The shell runs a command that prints more than the pane is tall, so
    // there is a history to scroll through.
    view.update(&mut cx, |view, _| view.write_input("seq 1 60"));
    view.update(&mut cx, |view, cx| view.run_line(cx));
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(10));
        view.update(&mut cx, |view, cx| view.pump(cx));
        let bar = view.read_with(&cx, |view, _| {
            view.session.terminal().scrollbar().expect("bar")
        });
        if bar.total > bar.len + 10 {
            break;
        }
    }
    let bar = view.read_with(&cx, |view, _| {
        view.session.terminal().scrollbar().expect("bar")
    });
    assert!(
        bar.total > bar.len,
        "the shell has no history to scroll: {bar:?}"
    );
    let bottom = bar.total - bar.len;

    // The wheel moves the viewport back through the history.
    let wheel = gpui_kit::ScrollEvent {
        position: point(px(200.0), px(100.0)),
        delta: gpui_kit::ScrollDelta::Lines(point(0.0, 1.0)),
        ..Default::default()
    };
    view.update(&mut cx, |view, cx| view.on_scroll(&wheel, cx));
    let mut scrolled = false;
    for _ in 0..100 {
        std::thread::sleep(Duration::from_millis(10));
        view.update(&mut cx, |view, cx| view.pump(cx));
        let bar = view.read_with(&cx, |view, _| {
            view.session.terminal().scrollbar().expect("bar")
        });
        if bar.offset < bottom {
            scrolled = true;
            break;
        }
    }
    assert!(scrolled, "the wheel did not scroll the shell's history");

    // The shell keeps the place the user scrolled to: the next command's
    // output does not yank the view back to the bottom.
    view.update(&mut cx, |view, _| view.write_input("seq 61 80"));
    view.update(&mut cx, |view, cx| view.run_line(cx));
    for _ in 0..60 {
        std::thread::sleep(Duration::from_millis(10));
        view.update(&mut cx, |view, cx| view.pump(cx));
    }
    let bar = view.read_with(&cx, |view, _| {
        view.session.terminal().scrollbar().expect("bar")
    });
    assert!(
        bar.offset < bar.total - bar.len,
        "the output yanked the view back to the bottom: {bar:?}"
    );
}
