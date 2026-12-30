//! Links: the Ctrl-hover underline and the path printed on screen.

use super::helpers::*;
use super::*;
use gpui_kit::test::TestWindowExt as _;

#[test]
fn a_held_ctrl_underlines_the_link_under_the_pointer() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the paint check");
        return;
    }

    let frame = Rc::new(frame_from(b"src/main.rs\r\n"));
    let underline = links::Span {
        screen_row: 0,
        start: 0,
        end: 11,
    };
    let mut cx = crate::test_support::headless_context();
    let slot = Rc::new(std::cell::RefCell::new(None));
    let handle = cx
        .open_window(size(px(320.0), px(114.0)), {
            let frame = frame.clone();
            let slot = slot.clone();
            move |_, cx| {
                let view = cx.new(|_| FrameView {
                    frame,
                    images: Rc::new(Vec::new()),
                    selection: None,
                    hover: Some(underline),
                });
                *slot.borrow_mut() = Some(view.clone());
                view
            }
        })
        .expect("window")
        .into();
    let view: Entity<FrameView> = slot.borrow().clone().expect("the frame view");
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");

    // The underline sits two pixels above the row's foot, across the whole path.
    let image = cx.capture_screenshot(handle).expect("capture");
    let scale = image.dimensions().0 as f32 / 320.0;
    let lit = (0..88)
        .filter(|x| {
            (17..19).any(|y| {
                let pixel = image
                    .get_pixel((*x as f32 * scale) as u32, (y as f32 * scale) as u32)
                    .0;
                pixel[0] > 120 && pixel[1] > 120
            })
        })
        .count();
    assert!(lit > 80, "the Ctrl hover painted no underline: {lit}/88");

    // Without the hover, the row's foot is the grid's background.
    cx.update_entity(&view, |view, cx| {
        view.hover = None;
        cx.notify();
    });
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");
    let image = cx.capture_screenshot(handle).expect("capture");
    let scale = image.dimensions().0 as f32 / 320.0;
    let lit = (0..88)
        .filter(|x| {
            (17..19).any(|y| {
                let pixel = image
                    .get_pixel((*x as f32 * scale) as u32, (y as f32 * scale) as u32)
                    .0;
                pixel[0] > 120 && pixel[1] > 120
            })
        })
        .count();
    assert_eq!(lit, 0, "the underline outlived the Ctrl");
}

#[test]
fn a_path_printed_on_screen_is_a_link_to_its_file() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let file = dir.path().join("main.rs");
    std::fs::write(&file, "fn main() {}\n").expect("the file");

    let (mut cx, handle, terminal) = crate::test_support::terminal_pane_window("/bin/sh");
    terminal.update(&mut cx, |view, _| {
        view.session
            .write_raw(format!("printf '%s\\r\\n' {}\r", file.display()).as_bytes())
            .expect("the shell");
    });
    pump(&mut cx, handle, 40);

    // The pane's painted rows say where the path landed.
    let printed = file.display().to_string();
    let found = terminal.read_with(&cx, |view, _| {
        view.surface.frame.rows.iter().find_map(|row| {
            let at = row.text.find(&printed)?;
            let screen_row = i64::from(view.surface.frame.first_screen_row) + i64::from(row.y);
            (screen_row >= 0).then(|| {
                let x = row.text[..at].chars().count() as u16;
                let cell = view.surface.cell;
                // The grid cell's centre, where the pointer would rest on it.
                let window_point = point(
                    view.canvas.origin.x + cell.width * (x as f32 + 0.5),
                    view.canvas.origin.y + cell.height * (row.y as f32 + 0.5)
                        - view.surface.frame.scroll,
                );
                (
                    SelectionPoint::new(x, screen_row as u32, Space::Screen),
                    window_point,
                )
            })
        })
    });
    let (point, window_point) = found.expect("the path's cell");

    let target = terminal
        .read_with(&cx, |view, _| view.path_target(point))
        .expect("a path");
    assert_eq!(target.path, file, "the link names another file");

    // A held Ctrl underlines the whole path, and releasing it takes the underline away.
    terminal.update(&mut cx, |view, cx| {
        view.pointer = Some(window_point);
        view.control = true;
        view.refresh_hover_link(cx);
    });
    let hover = terminal
        .read_with(&cx, |view, _| view.hover_link)
        .expect("the Ctrl hover underlines the path");
    assert_eq!(hover.screen_row, point.y);
    assert!(hover.start <= point.x && point.x < hover.end);
    assert_eq!(
        hover.end - hover.start,
        printed.chars().count() as u16,
        "the underline covers another run"
    );

    terminal.update(&mut cx, |view, cx| {
        view.on_modifiers_changed(&gpui_kit::ModifiersChangedEvent::default(), cx);
    });
    assert!(
        terminal.read_with(&cx, |view, _| view.hover_link).is_none(),
        "releasing Ctrl left the underline"
    );
}
