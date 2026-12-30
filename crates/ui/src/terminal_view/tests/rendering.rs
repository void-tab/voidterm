//! The frame model and paint: backgrounds, colors, block glyphs, the grid, the cursor, and the row cache.

use super::helpers::*;
use super::*;
use gpui_kit::test::TestWindowExt as _;

/// The bundled font has to cover the codepoints programs draw their UI with.
#[test]
fn underline_styles_and_overline_paint_through_decorations() {
    let frame = frame_from(b"\x1b[4:5mA\x1b[0;53mB\x1b[0;4:4mC\x1b[0;4;58:2::255:0:0mD");
    let row = frame.rows.iter().find(|row| row.y == 0).expect("row 0");
    use crate::terminal_view::DecorationKind;
    let kinds: Vec<DecorationKind> = row
        .decorations
        .iter()
        .map(|decoration| decoration.kind)
        .collect();
    assert!(
        kinds.contains(&DecorationKind::DashedUnderline),
        "{kinds:?}"
    );
    assert!(kinds.contains(&DecorationKind::Overline), "{kinds:?}");
    assert!(
        kinds.contains(&DecorationKind::DottedUnderline),
        "{kinds:?}"
    );

    // A single underline keeps the shaped underline but honors SGR 58's color.
    let red = crate::terminal_view::render::color(vt::Rgb { r: 255, g: 0, b: 0 });
    assert!(
        row.runs
            .iter()
            .any(|run| run.underline.and_then(|style| style.color) == Some(red)),
        "the explicit underline color did not reach the run"
    );
}

#[test]
fn a_program_background_changes_the_frame_and_a_reset_restores_the_theme() {
    let colored = frame_from(b"\x1b]11;rgb:14/08/0e\x1b\\");
    assert_eq!(
        colored.colors.background,
        vt::Rgb {
            r: 0x14,
            g: 0x08,
            b: 0x0e
        }
    );
    assert_eq!(colored.background, colored.colors.background);

    let reset = frame_from(b"\x1b]11;rgb:14/08/0e\x1b\\\x1b]111\x1b\\");
    assert_eq!(reset.colors.background, background());
    assert_eq!(reset.background, background());

    let bel = frame_from(b"\x1b]11;rgb:14/08/0e\x07");
    assert_eq!(
        bel.colors.background,
        vt::Rgb {
            r: 0x14,
            g: 0x08,
            b: 0x0e
        }
    );
}

#[test]
fn a_tui_painted_background_changes_the_frame_and_a_reset_restores_the_theme() {
    let mut painted = b"\x1b[48;2;20;8;14m".to_vec();
    painted.extend(std::iter::repeat_n(b' ', 20 * 4));
    let frame = frame_from(&painted);
    assert_eq!(
        frame.background,
        vt::Rgb {
            r: 0x14,
            g: 0x08,
            b: 0x0e
        }
    );
    assert_eq!(frame.colors.background, background());

    let mut reset = painted;
    reset.extend_from_slice(b"\x1b[0m\x1b[H");
    reset.extend(std::iter::repeat_n(b' ', 20 * 4));
    let frame = frame_from(&reset);
    assert_eq!(frame.background, background());

    let mut partial = b"\x1b[48;2;20;8;14m".to_vec();
    partial.extend(std::iter::repeat_n(b' ', 20));
    let frame = frame_from(&partial);
    assert_eq!(frame.background, background());

    // Three colored lines out of four are most of the grid but not all of it:
    // a TUI highlighting a few lines must not recolor the pane.
    let mut few = b"\x1b[48;2;20;8;14m".to_vec();
    few.extend(std::iter::repeat_n(b' ', 20 * 3));
    let frame = frame_from(&few);
    assert_eq!(frame.background, background());

    // Nearly every cell on every line is still not a full-screen paint: one
    // unpainted column per row keeps the pane on the theme background.
    let mut nearly_all = Vec::new();
    for _ in 0..4 {
        nearly_all.extend_from_slice(b"\x1b[48;2;20;8;14m");
        nearly_all.extend(std::iter::repeat_n(b' ', 19));
        nearly_all.extend_from_slice(b"\x1b[0m ");
    }
    let frame = frame_from(&nearly_all);
    assert_eq!(frame.background, background());
}

#[test]
fn the_bundled_font_covers_the_icon_codepoints() {
    let text_system = gpui_kit::platform::current_platform(true).text_system();
    text_system
        .add_fonts(vec![
            std::borrow::Cow::Borrowed(super::NERD_FONT),
            std::borrow::Cow::Borrowed(super::NERD_FONT_BOLD),
            std::borrow::Cow::Borrowed(super::FALLBACK_FONT),
        ])
        .expect("the bundled fonts load");

    let font_id = text_system
        .font_id(&font(super::NERD_FAMILY.to_owned()))
        .expect("the bundled family resolves");
    let fallback_id = text_system
        .font_id(&font(super::FALLBACK_FAMILY.to_owned()))
        .expect("the bundled fallback resolves");

    // A powerline separator, a file icon, a codicon and a letter: the grid draws
    // all of them.
    for icon in ['\u{e0b0}', '\u{f15b}', '\u{f31c}', 'm'] {
        assert!(
            text_system.glyph_for_char(font_id, icon).is_some(),
            "{icon:?} is not in the bundled font"
        );
    }

    // Symbols the Nerd Font patch leaves out come from the bundled Adwaita Mono
    // fallback instead of a proportional face the system picks.
    for icon in ['\u{21e1}', '\u{23fa}', '\u{273b}', '\u{2714}', '\u{2605}'] {
        assert!(
            text_system.glyph_for_char(fallback_id, icon).is_some(),
            "{icon:?} is not in the bundled fallback font"
        );
    }
}

#[test]
fn the_terminal_font_uses_the_bundled_fallback_for_missing_symbols() {
    let mut cx = crate::test_support::headless_context();
    cx.update(|cx| {
        let _ = cx.text_system().add_fonts(vec![
            std::borrow::Cow::Borrowed(super::NERD_FONT),
            std::borrow::Cow::Borrowed(super::NERD_FONT_BOLD),
            std::borrow::Cow::Borrowed(super::FALLBACK_FONT),
        ]);
        let font = super::super::metrics::terminal_font(cx);
        let fallbacks = font
            .fallbacks
            .as_ref()
            .expect("bundled fallbacks")
            .fallback_list();
        assert_eq!(
            fallbacks.first().map(String::as_str),
            Some(super::FALLBACK_FAMILY),
            "the terminal font does not try the bundled symbol face first"
        );
    });

    // Shaping a symbol the Nerd Font patch lacks picks the bundled fallback's face,
    // not a proportional face the system would choose.
    let font = cx.update(|cx| super::super::metrics::terminal_font(cx));
    let frame = Rc::new(terminal_frame(20, 4));
    cx.open_window(size(px(100.0), px(40.0)), move |window, cx| {
        let text = SharedString::from("\u{21e1}");
        let run = gpui_kit::TextRun {
            len: text.len(),
            font,
            ..gpui_kit::TextRun::default()
        };
        let line =
            window
                .text_system()
                .shape_line(text, px(14.0), std::slice::from_ref(&run), None);
        // Adwaita Mono's advance is 0.6em like JetBrains Mono; the proportional
        // system fallback would shape it at 0.838em.
        let expected = 0.6 * 14.0;
        let width = line.width().as_f32();
        assert!(
            (width - expected).abs() < 0.1,
            "the symbol shaped at {width}px instead of the {expected}px cell \
             (the bundled fallback did not take it)"
        );
        let frame = frame.clone();
        cx.new(|_| FrameView {
            frame,
            images: Rc::new(Vec::new()),
            selection: None,
            hover: None,
        })
    })
    .expect("window");
    cx.run_until_parked();
}

/// The color of the run that paints the byte at `offset` in a row.
fn color_at(frame: &Frame, row: usize, offset: usize) -> (f32, f32, f32) {
    let mut start = 0;
    for run in frame.rows[row].runs.iter() {
        let end = start + run.len;
        if offset >= start && offset < end {
            let rgb = run.color.to_rgb();
            return (rgb.r, rgb.g, rgb.b);
        }
        start = end;
    }
    panic!("no run paints byte {offset}");
}

#[test]
fn faint_text_is_drawn_at_half_strength() {
    let frame = frame_from(b"\x1b[38;2;255;0;0mA\x1b[0m \x1b[38;2;255;0;0;2mB");

    // The plain cell is the program's red.
    let plain = color_at(&frame, 0, 0);
    assert!((plain.0 - 1.0).abs() < 0.01, "{plain:?}");

    // The faint one is that red at half strength against the cell's background.
    let bg = background();
    let half = |fg: u8, bg: u8| (f32::from(fg) + f32::from(bg)) / 2.0 / 255.0;
    let faint = color_at(&frame, 0, 2);
    assert!((faint.0 - half(255, bg.r)).abs() < 0.01, "{faint:?}");
    assert!((faint.1 - half(0, bg.g)).abs() < 0.01, "{faint:?}");
    assert!((faint.2 - half(0, bg.b)).abs() < 0.01, "{faint:?}");
}

#[test]
fn reverse_video_swaps_the_two_colors() {
    let frame = frame_from(b"\x1b[7;38;2;255;0;0;48;2;0;0;255mX");

    // The cell is drawn in the background's blue...
    let drawn = color_at(&frame, 0, 0);
    assert!(drawn.0 < 0.01 && drawn.1 < 0.01, "{drawn:?}");
    assert!((drawn.2 - 1.0).abs() < 0.01, "{drawn:?}");

    // ...over the foreground's red.
    let backgrounds = &frame.rows[0].backgrounds;
    assert_eq!(backgrounds.len(), 1, "{backgrounds:?}");
    let painted = backgrounds[0].1.to_rgb();
    assert!((painted.r - 1.0).abs() < 0.01, "{backgrounds:?}");
}

#[test]
fn block_elements_become_sprites_and_hold_their_columns() {
    let frame = frame_from("\x1b[38;2;255;0;0mA\u{2588}B\u{2591}C".as_bytes());

    // The block cells keep their column with a space so the rest of the row
    // still lands on the grid, and their geometry waits for the paint pass.
    assert!(
        frame.rows[0].text.starts_with("A B C"),
        "{}",
        frame.rows[0].text
    );
    assert_eq!(
        frame.rows[0].sprites.len(),
        2,
        "{:?}",
        frame.rows[0].sprites
    );

    let full = &frame.rows[0].sprites[0];
    assert_eq!(full.column, 1);
    assert_eq!(
        full.shape,
        BlockShape {
            rects: [[0, 0, 8, 8], [0; 4]],
            count: 1,
            alpha: 0xff,
        }
    );
    let rgb = full.color.to_rgb();
    assert!(rgb.r > 0.99 && rgb.g < 0.01 && rgb.b < 0.01, "{rgb:?}");

    let shade = &frame.rows[0].sprites[1];
    assert_eq!(shade.column, 3);
    assert_eq!(shade.shape.rects[0], [0, 0, 8, 8]);
    assert_eq!(shade.shape.alpha, 0x40);
}

#[test]
fn block_element_geometry_covers_the_block_range() {
    // Every codepoint in Block Elements has non-empty, in-range, disjoint
    // rectangles; a neighbour outside the range is not a sprite.
    for cp in 0x2580..=0x259f {
        let ch = char::from_u32(cp).expect("character");
        let shape = block_shape(ch).unwrap_or_else(|| panic!("{ch:?} has no shape"));
        let count = usize::from(shape.count);
        assert!((1..=2).contains(&count), "{ch:?}: {shape:?}");
        assert!(shape.alpha > 0, "{ch:?}: {shape:?}");
        for (index, rect) in shape.rects[..count].iter().enumerate() {
            let [x0, y0, x1, y1] = *rect;
            assert!(
                x1 > x0 && x1 <= 8 && y1 > y0 && y1 <= 8,
                "{ch:?}: {shape:?}"
            );
            for other in &shape.rects[..index] {
                let [a0, b0, a1, b1] = *other;
                assert!(
                    !(x0 < a1 && a0 < x1 && y0 < b1 && b0 < y1),
                    "{ch:?} has overlapping rects: {shape:?}"
                );
            }
        }
    }
    assert_eq!(block_shape(' '), None);
    assert_eq!(block_shape('\u{2500}'), None);

    // Shades fill the whole cell at Ghostty's shade alphas.
    for (ch, alpha) in [('\u{2591}', 0x40), ('\u{2592}', 0x80), ('\u{2593}', 0xc0)] {
        let shape = block_shape(ch).expect("shade");
        assert_eq!(shape.alpha, alpha, "{ch:?}");
        assert_eq!(shape.rects[0], [0, 0, 8, 8], "{ch:?}");
    }

    // Orientation: a point in each eighth-cell quadrant says which are inked.
    let inked = |shape: BlockShape, x: u8, y: u8| {
        shape.rects[..usize::from(shape.count)]
            .iter()
            .any(|&[x0, y0, x1, y1]| x >= x0 && x < x1 && y >= y0 && y < y1)
    };
    let quadrants = |shape: BlockShape| {
        [
            inked(shape, 1, 1),
            inked(shape, 6, 1),
            inked(shape, 1, 6),
            inked(shape, 6, 6),
        ]
    };
    assert_eq!(quadrants(shape('\u{2580}')), [true, true, false, false]);
    assert_eq!(quadrants(shape('\u{2584}')), [false, false, true, true]);
    assert_eq!(quadrants(shape('\u{258c}')), [true, false, true, false]);
    assert_eq!(quadrants(shape('\u{2590}')), [false, true, false, true]);
    assert_eq!(quadrants(shape('\u{2599}')), [true, false, true, true]);
    assert_eq!(quadrants(shape('\u{259a}')), [true, false, false, true]);
    assert_eq!(quadrants(shape('\u{259b}')), [true, true, true, false]);
    assert_eq!(quadrants(shape('\u{259c}')), [true, true, false, true]);
    assert_eq!(quadrants(shape('\u{259e}')), [false, true, true, false]);
    assert_eq!(quadrants(shape('\u{259f}')), [false, true, true, true]);

    fn shape(ch: char) -> BlockShape {
        block_shape(ch).unwrap_or_else(|| panic!("{ch:?} has no shape"))
    }
}

#[test]
fn block_elements_paint_as_seamless_cells() {
    // The headless renderer needs a working GPU stack; skip where there is none
    // rather than failing a machine that cannot paint at all.
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the block paint check");
        return;
    }

    // Two rows of full blocks and a light shade; the trailing newline puts the
    // cursor on a row outside the window.
    let frame = Rc::new(frame_from(
        b"\x1b[38;2;255;0;0m\xe2\x96\x88\xe2\x96\x88\xe2\x96\x91\r\n\xe2\x96\x88\xe2\x96\x88\r\n",
    ));
    let mut cx = crate::test_support::headless_context();
    let handle = cx
        .open_window(size(px(24.0), px(38.0)), {
            let frame = frame.clone();
            move |_, cx| {
                cx.new(|_| FrameView {
                    frame,
                    images: Rc::new(Vec::new()),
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
    let scale = image.dimensions().0 as f32 / 24.0;
    let sample = |x: f32, y: f32| image.get_pixel((x * scale) as u32, (y * scale) as u32).0;

    // A full block fills its cell solidly, and the shared corner of four blocks
    // has no seam: the old font glyph left a gap inside the 1.35em cell.
    let center = sample(4.0, 9.0);
    assert!(
        center[0] > 240 && center[1] < 10 && center[2] < 10,
        "full block: {center:?}"
    );
    let seam = sample(8.0, 19.0);
    assert!(
        seam[0] > 240 && seam[1] < 10 && seam[2] < 10,
        "seam between blocks: {seam:?}"
    );

    // A light shade covers the full cell at partial strength instead of the
    // font's dot dither.
    let bg = background();
    let shade = sample(20.0, 9.0);
    assert!(
        shade[0] > bg.r + 20 && shade[0] < 220 && shade[1] < 40,
        "light shade: {shade:?}"
    );
}

#[test]
fn invisible_text_is_not_drawn() {
    let frame = frame_from(b"\x1b[8;38;2;255;0;0mX");

    // The glyph is drawn in the cell's own background: it holds its place in
    // the grid and shows nothing.
    let drawn = color_at(&frame, 0, 0);
    let bg = background();
    assert!(
        (drawn.0 - f32::from(bg.r) / 255.0).abs() < 0.01,
        "{drawn:?}"
    );
    assert!(
        (drawn.1 - f32::from(bg.g) / 255.0).abs() < 0.01,
        "{drawn:?}"
    );
    assert!(
        (drawn.2 - f32::from(bg.b) / 255.0).abs() < 0.01,
        "{drawn:?}"
    );
}

#[test]
fn the_grid_paints_text_and_background() {
    // The headless renderer needs a working GPU stack; skip where there is none
    // rather than failing a machine that cannot paint at all.
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the paint check");
        return;
    }

    let frame = Rc::new(terminal_frame(40, 6));
    assert!(frame.rows[0].text.starts_with("voidterm ready"));

    let mut cx = crate::test_support::headless_context();
    let handle = cx
        .open_window(size(px(320.0), px(114.0)), {
            let frame = frame.clone();
            move |_, cx| {
                cx.new(|_| FrameView {
                    frame,
                    images: Rc::new(Vec::new()),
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
    let (width, height) = image.dimensions();

    // The corner is the terminal background.
    let corner = image.get_pixel(1, 1).0;
    assert_eq!(
        [corner[0], corner[1], corner[2]],
        [background().r, background().g, background().b]
    );

    // Somewhere in the first row there has to be text: a pixel brighter than the
    // background and not the background color.
    let bright = (0..width)
        .flat_map(|x| (0..40).map(move |y| (x, y)))
        .any(|(x, y)| {
            let pixel = image.get_pixel(x, y).0;
            pixel[0] > 120 && pixel[1] > 120
        });
    assert!(bright, "no text pixels painted; {width}x{height}");

    // The cursor is a two-pixel bar at the end of the prompt, not a block.
    let scale = width as f32 / 320.0;
    let bar = image
        .get_pixel((17.0 * scale) as u32, (24.0 * scale) as u32)
        .0;
    assert!(bar[0] > 150, "the cursor bar did not paint: {bar:?}");
    let after = image
        .get_pixel((22.0 * scale) as u32, (24.0 * scale) as u32)
        .0;
    assert_eq!(
        [after[0], after[1], after[2]],
        [background().r, background().g, background().b],
        "the cursor is wider than a bar"
    );

    // Keep the frame for a human to look at; it is our window, not the screen.
    if let Ok(dir) = std::env::var("UI_FRAME_DIR") {
        image
            .save(format!("{dir}/terminal-frame.png"))
            .expect("save frame");
    }
}

#[test]
fn an_unfocused_pane_shows_a_steady_hollow_cursor() {
    let mut terminal = vt::Terminal::new(vt::TerminalOptions {
        size: TerminalSize::new(20, 4, 8, 19),
        ..vt::TerminalOptions::default()
    })
    .expect("terminal");
    terminal
        .set_default_colors(foreground(), background(), None)
        .expect("colors");
    terminal
        .set_default_cursor(vt::CursorStyle::Bar, true)
        .expect("cursor style");
    terminal.write(b"$ ");

    let mut render = RenderState::new().expect("render state");
    render.update(&terminal).expect("update");
    let font = font("Noto Sans Mono");
    let cell = Size {
        width: px(8.0),
        height: px(19.0),
    };
    let frame = build_frame(
        &mut render,
        cell,
        px(14.0),
        &font,
        0,
        px(0.0),
        &mut super::RowCache::new(),
    );
    let cursor = frame.cursor.as_ref();

    // An unfocused pane draws the outline whatever the blink phase says.
    for blink_on in [false, true] {
        assert!(
            super::paint::shows_cursor(cursor, false, blink_on),
            "unfocused, blink_on = {blink_on}"
        );
    }

    // A focused pane keeps the program's blinking bar.
    assert!(!super::paint::shows_cursor(cursor, true, false));
    assert!(super::paint::shows_cursor(cursor, true, true));
}

#[test]
fn a_fallback_glyph_does_not_push_the_rest_of_the_row_sideways() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping the text alignment check");
        return;
    }

    let mut cx = crate::test_support::headless_context();
    let font = font("Noto Sans Mono");
    let cell_width = cx.update(|cx| {
        let system = cx.text_system();
        let font_id = system.resolve_font(&font);
        system
            .advance(font_id, px(14.0), 'M')
            .map(|size| size.width)
            .unwrap_or(px(8.0))
    });
    let mut terminal = vt::Terminal::new(vt::TerminalOptions {
        size: TerminalSize::new(20, 4, cell_width.as_f32() as u32, 19),
        ..vt::TerminalOptions::default()
    })
    .expect("terminal");
    terminal
        .set_default_colors(foreground(), background(), None)
        .expect("colors");
    terminal
        .set_default_cursor(vt::CursorStyle::Bar, false)
        .expect("cursor style");
    // `⇡` is not in the terminal's bundled or fallback mono faces; the system
    // fallback that carries it is proportional and advances wider than one cell.
    terminal.write("aaaaaaaaaaaaaaaaaa|\r\n⇡aaaaaaaaaaaaaaaaa|\x1b[?25l".as_bytes());

    let mut render = RenderState::new().expect("render state");
    render.update(&terminal).expect("update");
    let cell = Size {
        width: cell_width,
        height: px(19.0),
    };
    let frame = Rc::new(build_frame(
        &mut render,
        cell,
        px(14.0),
        &font,
        0,
        px(0.0),
        &mut super::RowCache::new(),
    ));

    let width = cell_width.as_f32() * 20.0;
    let height = 19.0 * 4.0;
    let handle = cx
        .open_window(size(px(width), px(height)), {
            let frame = frame.clone();
            move |_, cx| {
                cx.new(|_| FrameView {
                    frame,
                    images: Rc::new(Vec::new()),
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
    let scale = image.dimensions().0 as f32 / width;
    let plain = background();
    let right_edge = |row: u32| -> i32 {
        let top = (19.0 * row as f32 * scale).floor() as u32;
        let bottom = (19.0 * (row + 1) as f32 * scale).ceil() as u32;
        let mut right = -1;
        for y in top..bottom.min(image.dimensions().1) {
            for x in 0..image.dimensions().0 {
                let pixel = image.get_pixel(x, y).0;
                let ink = (pixel[0] as i32 - plain.r as i32).abs()
                    + (pixel[1] as i32 - plain.g as i32).abs()
                    + (pixel[2] as i32 - plain.b as i32).abs();
                if ink > 30 {
                    right = right.max(x as i32);
                }
            }
        }
        right
    };
    let ascii_edge = right_edge(0);
    let fallback_edge = right_edge(1);
    assert!(ascii_edge >= 0 && fallback_edge >= 0, "no text painted");
    assert_eq!(
        ascii_edge, fallback_edge,
        "a fallback glyph shifted the right border: {ascii_edge} vs {fallback_edge}"
    );
}

#[test]
fn an_unchanged_row_keeps_the_text_built_for_it() {
    let mut terminal = vt::Terminal::new(vt::TerminalOptions {
        size: TerminalSize::new(20, 4, 8, 19),
        ..vt::TerminalOptions::default()
    })
    .expect("terminal");
    terminal
        .set_default_colors(foreground(), background(), None)
        .expect("colors");
    terminal.write(b"one\r\ntwo\r\nthree");

    let mut render = RenderState::new().expect("render state");
    render.update(&terminal).expect("update");
    let font = font("Noto Sans Mono");
    let cell = Size {
        width: px(8.0),
        height: px(19.0),
    };
    let mut cache = super::RowCache::new();
    let first = build_frame(&mut render, cell, px(14.0), &font, 0, px(0.0), &mut cache);
    render.clean().expect("clean");

    // A snapshot with no new output reuses every row instead of walking its cells.
    render.update(&terminal).expect("update");
    let second = build_frame(&mut render, cell, px(14.0), &font, 0, px(0.0), &mut cache);
    assert_eq!(first.rows.len(), second.rows.len());
    for (before, after) in first.rows.iter().zip(&second.rows) {
        assert_eq!(before.text, after.text);
        assert!(
            Rc::ptr_eq(&before.runs, &after.runs),
            "{:?} was rebuilt",
            after.text
        );
    }

    // A changed row is rebuilt; the rows above it keep what they had.
    terminal.write(b"\r\nfour");
    render.update(&terminal).expect("update");
    let third = build_frame(&mut render, cell, px(14.0), &font, 0, px(0.0), &mut cache);
    assert!(Rc::ptr_eq(&first.rows[0].runs, &third.rows[0].runs));
    assert!(
        third.rows.iter().any(|row| row.text.contains("four")),
        "the changed row did not reach the frame"
    );
}
