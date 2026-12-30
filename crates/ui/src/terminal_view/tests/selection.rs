//! The painted selection and the clipboard copy/paste paths.

use super::helpers::*;
use super::*;
use gpui_kit::test::TestWindowExt as _;

#[test]
fn a_live_selection_paints_without_a_frame_rebuild() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the selection paint check");
        return;
    }

    let frame = Rc::new(terminal_frame(40, 6));
    // Select blank cells after "voidterm ready" so the tint lands on the background.
    let selection = Selection::new(
        SelectionPoint::new(18, 0, Space::Screen),
        SelectionPoint::new(25, 0, Space::Screen),
    );
    let mut cx = crate::test_support::headless_context();
    let handle = cx
        .open_window(size(px(320.0), px(114.0)), {
            let frame = frame.clone();
            move |_, cx| {
                cx.new(|_| FrameView {
                    frame,
                    images: Rc::new(Vec::new()),
                    selection: Some(selection),
                    hover: None,
                })
            }
        })
        .expect("window")
        .into();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");

    let image = cx.capture_screenshot(handle).expect("capture");
    let scale = image.dimensions().0 as f32 / 320.0;
    let pixel = image
        .get_pixel((24.5 * 8.0 * scale) as u32, (9.0 * scale) as u32)
        .0;
    let plain = background();
    assert!(
        pixel[0] as i32 - plain.r as i32 > 8
            && pixel[1] as i32 - plain.g as i32 > 8
            && pixel[2] as i32 - plain.b as i32 > 8,
        "the selection tint did not paint: {pixel:?}"
    );
}

#[test]
fn a_rectangular_selection_keeps_the_same_columns_on_every_row() {
    let selection = Selection {
        start: SelectionPoint::new(2, 1, Space::Screen),
        end: SelectionPoint::new(6, 3, Space::Screen),
        rectangular: true,
    };
    use crate::terminal_view::render::selection_columns;
    assert_eq!(selection_columns(selection, 0), None);
    assert_eq!(selection_columns(selection, 1), Some((2, 6)));
    assert_eq!(selection_columns(selection, 2), Some((2, 6)));
    assert_eq!(selection_columns(selection, 3), Some((2, 6)));
    assert_eq!(selection_columns(selection, 4), None);

    let reading_order = Selection::new(
        SelectionPoint::new(2, 1, Space::Screen),
        SelectionPoint::new(6, 3, Space::Screen),
    );
    assert_eq!(selection_columns(reading_order, 2), Some((0, u16::MAX)));
}

#[test]
fn ctrl_c_copies_the_selection_and_ctrl_shift_c_still_copies() {
    let (mut cx, handle, terminal) = crate::test_support::terminal_pane_window("/bin/sh");

    // Split the word in the command so only the output has it.
    terminal.update(&mut cx, |view, _| {
        view.session
            .write_raw(b"printf 'SMART%s\\n' -COPY\r")
            .expect("the shell");
    });
    wait_for_screen(&mut cx, handle, &terminal, "SMART-COPY");

    terminal.update(&mut cx, |view, cx| view.select_all(cx));
    cx.update(|cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("before".to_owned()));
    });
    press_terminal_key(&mut cx, handle, &terminal, "ctrl-c");
    let copied = cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("the clipboard");
    assert!(copied.contains("SMART-COPY"), "Ctrl+C copied {copied:?}");

    // Ctrl+Shift+C still copies the selection as it did before.
    terminal.update(&mut cx, |view, cx| {
        view.surface.selection = None;
        view.select_all(cx);
    });
    cx.update(|cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("stale".to_owned()));
    });
    press_terminal_key(&mut cx, handle, &terminal, "ctrl-shift-c");
    let copied = cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("the clipboard");
    assert!(
        !copied.contains("stale"),
        "Ctrl+Shift+C left the old clipboard: {copied:?}"
    );
}

#[test]
fn ctrl_c_without_a_selection_interrupts_the_program_while_ctrl_shift_c_does_not() {
    let (mut cx, handle, terminal) = crate::test_support::terminal_pane_window("/bin/cat");
    pump(&mut cx, handle, 10);
    cx.update(|cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string("keep".to_owned()));
    });

    // The legacy copy chord consumes the key even with nothing selected: cat lives.
    press_terminal_key(&mut cx, handle, &terminal, "ctrl-shift-c");
    pump(&mut cx, handle, 10);
    assert!(
        !terminal.read_with(&cx, |view, _| view.session.closed()),
        "Ctrl+Shift+C reached the program"
    );
    let clipboard = cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("the clipboard");
    assert_eq!(clipboard, "keep");

    // Without a selection, Ctrl+C is the program's interrupt: cat exits.
    press_terminal_key(&mut cx, handle, &terminal, "ctrl-c");
    let mut closed = false;
    for _ in 0..400 {
        pump(&mut cx, handle, 1);
        closed = terminal.read_with(&cx, |view, _| view.session.closed());
        if closed {
            break;
        }
    }
    assert!(closed, "Ctrl+C was not sent to the program");
    let clipboard = cx
        .update(|cx| cx.read_from_clipboard().and_then(|item| item.text()))
        .expect("the clipboard");
    assert_eq!(clipboard, "keep", "Ctrl+C copied without a selection");
}

#[test]
fn ctrl_v_and_ctrl_shift_v_paste_the_clipboard() {
    let (mut cx, handle, terminal) = crate::test_support::terminal_pane_window("/bin/sh");

    cx.update(|cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
            "printf 'PASTE%s\\n' -CTRLV".to_owned(),
        ));
    });
    press_terminal_key(&mut cx, handle, &terminal, "ctrl-v");
    press_terminal_key(&mut cx, handle, &terminal, "enter");
    wait_for_screen(&mut cx, handle, &terminal, "PASTE-CTRLV");

    cx.update(|cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
            "printf 'PASTE%s\\n' -SHIFTV".to_owned(),
        ));
    });
    press_terminal_key(&mut cx, handle, &terminal, "ctrl-shift-v");
    press_terminal_key(&mut cx, handle, &terminal, "enter");
    wait_for_screen(&mut cx, handle, &terminal, "PASTE-SHIFTV");
}

#[test]
fn a_clipboard_image_pastes_as_a_temporary_file_path() {
    let mut cx = crate::test_support::headless_context();
    cx.update(|cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_image(
            &gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, b"png bytes".to_vec()),
        ));
        let contents = super::input::clipboard_contents(cx);
        assert_eq!(contents.len(), 1, "expected one clipboard representation");
        assert_eq!(contents[0].mime, b"image/png");
        assert_eq!(contents[0].data, b"png bytes");
        let pasted = super::input::clipboard_paste_text(cx).expect("a pasted path");
        assert!(pasted.ends_with(".png"), "{pasted:?}");
        assert_eq!(
            std::fs::read(&pasted).expect("the pasted image"),
            b"png bytes"
        );
        std::fs::remove_file(&pasted).expect("remove the pasted image");
    });
}

#[test]
fn dropped_paths_are_shell_escaped_with_a_trailing_space() {
    use crate::terminal_view::input::escaped_path_list;
    let paths = [
        std::path::PathBuf::from("/tmp/plain.txt"),
        std::path::PathBuf::from("/tmp/two words/here.txt"),
    ];
    assert_eq!(
        escaped_path_list(&paths),
        "/tmp/plain.txt '/tmp/two words/here.txt' "
    );
    assert_eq!(escaped_path_list(&[]), "");
}
