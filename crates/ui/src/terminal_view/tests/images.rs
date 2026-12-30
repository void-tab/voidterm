//! Kitty image placements and the pixels they paint.

use super::helpers::*;
use super::*;
use gpui_kit::test::TestWindowExt as _;

#[test]
fn a_kitty_image_paints_at_its_cells() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the image paint check");
        return;
    }

    let mut terminal = vt::Terminal::new(vt::TerminalOptions {
        size: TerminalSize::new(20, 4, 8, 19),
        ..vt::TerminalOptions::default()
    })
    .expect("terminal");
    terminal
        .set_default_colors(foreground(), background(), None)
        .expect("colors");
    terminal
        .set_default_cursor(vt::CursorStyle::Bar, false)
        .expect("cursor style");
    // One red RGBA pixel, drawn over four cells by two at the second cell of
    // the second row. z=0 puts it over the text, in the pane's blank area.
    terminal.write(b"\x1b[2;2H\x1b_Ga=T,f=32,s=1,v=1,c=4,r=2,i=1,z=0,q=2;/wAA/w==\x1b\\");

    let cell = Size {
        width: px(8.0),
        height: px(19.0),
    };
    let font = font("Noto Sans Mono");
    let mut render = RenderState::new().expect("render state");
    render.update(&terminal).expect("update");
    let frame = Rc::new(build_frame(
        &mut render,
        cell,
        px(14.0),
        &font,
        0,
        px(0.0),
        &mut super::RowCache::new(),
    ));
    let mut cache = ImageCache::default();
    let images = Rc::new(build_images(&mut render, &mut terminal, &mut cache, cell));
    assert_eq!(images.len(), 1, "the placement was not built");

    let mut cx = crate::test_support::headless_context();
    let handle = cx
        .open_window(size(px(320.0), px(114.0)), {
            let frame = frame.clone();
            let images = images.clone();
            move |_, cx| {
                cx.new(|_| FrameView {
                    frame,
                    images,
                    selection: None,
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
    // The placement starts at column 1, row 1: (8, 19) in pane pixels, and it
    // covers 4x2 cells (32x38 pixels). Sample its middle.
    let pixel = image
        .get_pixel((24.0 * scale) as u32, (38.0 * scale) as u32)
        .0;
    assert!(
        pixel[0] > 200 && pixel[1] < 40 && pixel[2] < 40,
        "the Kitty image did not paint red: {pixel:?}"
    );
}

#[test]
fn a_kitty_unicode_placeholder_paints_the_image_without_tofu() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the image paint check");
        return;
    }

    let mut terminal = vt::Terminal::new(vt::TerminalOptions {
        size: TerminalSize::new(20, 4, 8, 19),
        ..vt::TerminalOptions::default()
    })
    .expect("terminal");
    terminal
        .set_default_colors(foreground(), background(), None)
        .expect("colors");
    terminal
        .set_default_cursor(vt::CursorStyle::Bar, false)
        .expect("cursor style");
    // A red 1x1 RGBA image shown only through placeholder cells: a virtual
    // placement (U=1) covering four columns and two rows, followed by the
    // U+10EEEE placeholder graphemes that encode the image and its row and
    // column in the image. The foreground palette index is the image ID and
    // the underline palette index is the placement ID.
    let command = concat!(
        "\x1b_Ga=T,t=d,f=32,i=1,p=1,s=1,v=1,U=1,c=4,r=2,q=2;/wAA/w==\x1b\\",
        "\x1b[2;3H\x1b[38;5;1;58;5;1m",
        "\u{10EEEE}\u{0305}\u{0305}\u{10EEEE}\u{0305}\u{030D}",
        "\u{10EEEE}\u{0305}\u{030E}\u{10EEEE}\u{0305}\u{0310}",
        "\x1b[3;3H",
        "\u{10EEEE}\u{030D}\u{0305}\u{10EEEE}\u{030D}\u{030D}",
        "\u{10EEEE}\u{030D}\u{030E}\u{10EEEE}\u{030D}\u{0310}",
        "\x1b[0m",
    );
    terminal.write(command.as_bytes());

    let cell = Size {
        width: px(8.0),
        height: px(19.0),
    };
    let font = font("Noto Sans Mono");
    let mut render = RenderState::new().expect("render state");
    render.update(&terminal).expect("update");
    let frame = Rc::new(build_frame(
        &mut render,
        cell,
        px(14.0),
        &font,
        0,
        px(0.0),
        &mut super::RowCache::new(),
    ));
    for row in &frame.rows {
        assert!(
            !row.text.contains('\u{10EEEE}'),
            "the placeholder cell was shaped as text: {:?}",
            row.text
        );
    }

    let mut cache = ImageCache::default();
    let images = Rc::new(build_images(&mut render, &mut terminal, &mut cache, cell));
    assert_eq!(images.len(), 2, "the two placeholder rows did not place");

    let mut cx = crate::test_support::headless_context();
    let handle = cx
        .open_window(size(px(320.0), px(114.0)), {
            let frame = frame.clone();
            let images = images.clone();
            move |_, cx| {
                cx.new(|_| FrameView {
                    frame,
                    images,
                    selection: None,
                    hover: None,
                })
            }
        })
        .expect("window")
        .into();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");

    let rendered = cx.capture_screenshot(handle).expect("capture");
    let scale = rendered.dimensions().0 as f32 / 320.0;
    // The run starts at column 2, row 1 (16, 19) and covers 4x2 cells. The
    // square image fits the 32-pixel width and is centered vertically in the
    // top row, so its middle is at (32, 30).
    let pixel = rendered
        .get_pixel((32.0 * scale) as u32, (30.0 * scale) as u32)
        .0;
    assert!(
        pixel[0] > 200 && pixel[1] < 40 && pixel[2] < 40,
        "the virtual placement did not paint red: {pixel:?}"
    );
}

#[test]
fn a_kitty_placement_paints_only_its_source_rectangle() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the image paint check");
        return;
    }

    let mut terminal = vt::Terminal::new(vt::TerminalOptions {
        size: TerminalSize::new(20, 4, 8, 19),
        ..vt::TerminalOptions::default()
    })
    .expect("terminal");
    terminal
        .set_default_colors(foreground(), background(), None)
        .expect("colors");
    terminal
        .set_default_cursor(vt::CursorStyle::Bar, false)
        .expect("cursor style");
    // A 2x2 image: red on top, blue below. Only the top row is placed, as a
    // 4x1-cell placement — the clipped source-rectangle layout pi-tui/omp uses
    // for direct kitty image rows (a=t under an id, then a=p with x/y/w/h).
    let pixels = [
        255, 0, 0, 255, 255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 255, 255,
    ];
    terminal.write(
        format!(
            "\x1b_Ga=t,f=32,s=2,v=2,i=3,q=2;{}\x1b\\\
             \x1b[2;2H\x1b_Ga=p,q=2,C=1,i=3,p=1,x=0,y=0,w=2,h=1,c=4,r=1\x1b\\",
            encode_base64(&pixels)
        )
        .as_bytes(),
    );

    let cell = Size {
        width: px(8.0),
        height: px(19.0),
    };
    let font = font("Noto Sans Mono");
    let mut render = RenderState::new().expect("render state");
    render.update(&terminal).expect("update");
    let frame = Rc::new(build_frame(
        &mut render,
        cell,
        px(14.0),
        &font,
        0,
        px(0.0),
        &mut super::RowCache::new(),
    ));
    let mut cache = ImageCache::default();
    let images = Rc::new(build_images(&mut render, &mut terminal, &mut cache, cell));
    assert_eq!(images.len(), 1, "the placement was not built");

    let mut cx = crate::test_support::headless_context();
    let handle = cx
        .open_window(size(px(320.0), px(114.0)), {
            let frame = frame.clone();
            let images = images.clone();
            move |_, cx| {
                cx.new(|_| FrameView {
                    frame,
                    images,
                    selection: None,
                    hover: None,
                })
            }
        })
        .expect("window")
        .into();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .expect("render");

    let rendered = cx.capture_screenshot(handle).expect("capture");
    let scale = rendered.dimensions().0 as f32 / 320.0;
    let sample = |x: f32, y: f32| rendered.get_pixel((x * scale) as u32, (y * scale) as u32).0;
    let red = sample(24.0, 28.0);
    assert!(
        red[0] > 200 && red[1] < 40 && red[2] < 40,
        "the placed source row did not paint red: {red:?}"
    );
    // The blue half of the image is outside both the 4x1-cell destination and
    // the source rectangle; it must not paint below the placement.
    let below = sample(24.0, 48.0);
    let empty = sample(300.0, 100.0);
    assert_eq!(
        below, empty,
        "the image painted outside its placement rectangle: {below:?}"
    );
}

fn encode_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let first = chunk[0] as u32;
        let second = chunk.get(1).copied().unwrap_or(0) as u32;
        let third = chunk.get(2).copied().unwrap_or(0) as u32;
        let word = (first << 16) | (second << 8) | third;
        out.push(ALPHABET[(word >> 18) as usize & 63] as char);
        out.push(ALPHABET[(word >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(word >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[word as usize & 63] as char
        } else {
            '='
        });
    }
    out
}
