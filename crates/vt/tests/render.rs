//! Render-state behavior against the real library.
//!
//! libghostty-vt is native code, so these tests are skipped under Miri.
#![cfg(not(miri))]

use vt::{
    Attributes, Dirty, RenderState, Rgb, RowInfo, Rows, Size, Terminal, TerminalOptions, Underline,
};

fn terminal(cols: u16, rows: u16) -> Terminal {
    Terminal::new(TerminalOptions {
        size: Size::new(cols, rows, 9, 18),
        ..TerminalOptions::default()
    })
    .expect("terminal")
}

/// One painted cell, as a renderer would read it.
#[derive(Debug, PartialEq)]
struct Cell {
    text: String,
    width: u8,
    attributes: Attributes,
    foreground: Option<Rgb>,
    background: Option<Rgb>,
}

/// Walk a snapshot and collect the cells of every row, the way a renderer would.
fn walk(state: &mut RenderState, which: Rows) -> Vec<(RowInfo, Vec<Cell>)> {
    state.begin_rows(which).expect("begin rows");
    let mut rows = Vec::new();
    let mut text = String::new();
    while let Some(info) = state.next_row().expect("next row") {
        let mut cells = state.cells().expect("cells");
        let mut row = Vec::new();
        while cells.next().expect("next cell") {
            cells.text(&mut text).expect("text");
            let attributes = cells.attributes().expect("attributes");
            let cell = Cell {
                text: text.clone(),
                width: cells.width().expect("width"),
                attributes,
                foreground: cells.foreground().expect("foreground"),
                background: cells.background().expect("background"),
            };
            row.push(cell);
        }
        rows.push((info, row));
    }
    rows
}

fn line(cells: &[Cell]) -> String {
    let mut line = String::new();
    for cell in cells {
        line.push_str(&cell.text);
        for _ in 1..cell.width {
            line.push(' ');
        }
    }
    line.trim_end().to_owned()
}

#[test]
fn cells_carry_text_width_and_style() {
    let mut t = terminal(10, 3);
    t.write(b"Hi \x1b[1;31mred\x1b[0m");

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    let palette = state.colors().expect("colors").palette;
    let rows = walk(&mut state, Rows::All);

    assert_eq!(line(&rows[0].1), "Hi red");
    let red = &rows[0].1[3];
    assert_eq!(red.text, "r");
    assert!(red.attributes.bold);
    assert_eq!(red.foreground, Some(palette[1]));
    assert!(!rows[0].1[0].attributes.bold);
}

#[test]
fn a_default_palette_colors_the_first_sixteen_entries() {
    let t = terminal(10, 3);
    let mut entries = [Rgb { r: 0, g: 0, b: 0 }; 16];
    entries[1] = Rgb {
        r: 0x12,
        g: 0x34,
        b: 0x56,
    };
    entries[15] = Rgb {
        r: 0xaa,
        g: 0xbb,
        b: 0xcc,
    };
    t.set_default_palette(&entries).expect("palette");

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    let palette = state.colors().expect("colors").palette;
    assert_eq!(palette[1], entries[1]);
    assert_eq!(palette[15], entries[15]);
    // Entries above the ANSI range keep Ghostty's defaults rather than matching our color.
    assert_ne!(palette[196], entries[1]);
}

#[test]
fn the_cursor_follows_the_write() {
    let mut t = terminal(10, 3);
    t.write(b"abc");

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");

    let cursor = state
        .cursor()
        .expect("cursor")
        .expect("inside the viewport");
    assert_eq!((cursor.x, cursor.y), (3, 0));
    assert!(cursor.visible);
    assert!(!cursor.password_input);
}

#[test]
fn dirty_tracking_is_full_then_partial_then_clean() {
    let mut t = terminal(10, 3);
    t.write(b"one");

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    assert_eq!(state.dirty().expect("dirty"), Dirty::Full);

    state.clean().expect("clean");
    assert_eq!(state.dirty().expect("dirty"), Dirty::Clean);

    t.write(b"\r\ntwo");
    state.update(&t).expect("update");
    assert_eq!(state.dirty().expect("dirty"), Dirty::Partial);

    let rows = walk(&mut state, Rows::Dirty);
    let text: Vec<String> = rows.iter().map(|(_, cells)| line(cells)).collect();
    assert!(text.iter().any(|line| line == "two"), "{text:?}");
}

#[test]
fn wide_characters_report_width_two_and_leave_a_spacer_cell() {
    let mut t = terminal(10, 3);
    t.write("日本".as_bytes());

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    let rows = walk(&mut state, Rows::All);

    assert_eq!(rows[0].1[0].text, "日");
    assert_eq!(rows[0].1[0].width, 2);
    assert_eq!(rows[0].1[2].text, "本");
    assert_eq!(rows[0].1[2].width, 2);
    // The cell between them is the spacer tail of the first character.
    assert_eq!(rows[0].1[1].text, "");
}

#[test]
fn the_viewport_follows_the_scroll_position() {
    let mut t = terminal(10, 3);
    for i in 0..6 {
        t.write(format!("line {i}\r\n").as_bytes());
    }

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    let bottom: Vec<String> = walk(&mut state, Rows::All)
        .iter()
        .map(|(_, cells)| line(cells))
        .filter(|line| !line.is_empty())
        .collect();
    assert_eq!(bottom, ["line 4", "line 5"]);

    t.scroll_viewport(vt::ScrollViewport::Top)
        .expect("scroll to top");
    state.update(&t).expect("update");
    let top: Vec<String> = walk(&mut state, Rows::All)
        .iter()
        .map(|(_, cells)| line(cells))
        .filter(|line| !line.is_empty())
        .collect();
    assert_eq!(top, ["line 0", "line 1", "line 2"]);
}

#[test]
fn overscan_captures_the_rows_outside_the_viewport() {
    let mut t = terminal(10, 3);
    for i in 0..6 {
        t.write(format!("line {i}\r\n").as_bytes());
    }
    t.scroll_viewport(vt::ScrollViewport::Top)
        .expect("scroll to top");

    let mut state = RenderState::new().expect("render state");
    // A renderer that paints at a fractional row offset needs the row that is about to
    // enter the bottom of the viewport while scrolling back down.
    state.set_overscan(0, 1).expect("overscan");
    state.update(&t).expect("update");
    let rows = walk(&mut state, Rows::All);

    let ys: Vec<i32> = rows.iter().map(|(info, _)| info.viewport_y).collect();
    assert_eq!(ys, [0, 1, 2, 3], "the row below the viewport is missing");
    assert_eq!(line(&rows[3].1), "line 3");
}

#[test]
fn the_alternate_screen_replaces_the_rows() {
    let mut t = terminal(10, 3);
    t.write(b"main");
    t.write(b"\x1b[?1049halt");

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    let rows = walk(&mut state, Rows::All);

    assert_eq!(line(&rows[0].1).trim_start(), "alt");
}

#[test]
fn underline_and_reverse_video_are_reported() {
    let mut t = terminal(10, 3);
    t.write(b"\x1b[4;7mU\x1b[0m");

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    let rows = walk(&mut state, Rows::All);

    assert_eq!(rows[0].1[0].attributes.underline, Underline::Single);
    assert!(rows[0].1[0].attributes.inverse);
    assert_eq!(rows[0].1[0].attributes.underline_color, None);
}

#[test]
fn underline_styles_and_color_are_reported() {
    let mut t = terminal(10, 3);
    // Double underline with an explicit RGB underline color, then an overline.
    t.write(b"\x1b[21mD\x1b[0;53mO\x1b[0;58:2::1:2:3;4mC\x1b[0m");

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    let rows = walk(&mut state, Rows::All);

    assert_eq!(rows[0].1[0].attributes.underline, Underline::Double);
    assert!(rows[0].1[1].attributes.overline);
    assert_eq!(rows[0].1[2].attributes.underline, Underline::Single);
    assert_eq!(
        rows[0].1[2].attributes.underline_color,
        Some(Rgb { r: 1, g: 2, b: 3 })
    );
}

#[test]
fn colors_resolve_through_the_palette() {
    let mut t = terminal(10, 3);
    t.write(b"\x1b[44;37mX\x1b[0m");

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    let colors = state.colors().expect("colors");
    let rows = walk(&mut state, Rows::All);

    assert_eq!(rows[0].1[0].foreground, Some(colors.palette[7]));
    assert_eq!(rows[0].1[0].background, Some(colors.palette[4]));
    // No explicit cursor color means the renderer falls back to the foreground.
    assert_eq!(colors.cursor, None);
}

#[test]
fn default_colors_reach_the_render_state() {
    let t = terminal(20, 3);
    t.set_default_colors(
        vt::Rgb {
            r: 0xc5,
            g: 0xc8,
            b: 0xc6,
        },
        vt::Rgb {
            r: 0x1d,
            g: 0x1f,
            b: 0x21,
        },
        None,
    )
    .expect("colors");

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    let colors = state.colors().expect("colors");
    assert_eq!(
        colors.background,
        vt::Rgb {
            r: 0x1d,
            g: 0x1f,
            b: 0x21
        }
    );
    assert_eq!(
        colors.foreground,
        vt::Rgb {
            r: 0xc5,
            g: 0xc8,
            b: 0xc6
        }
    );
}

#[test]
fn probe_resize_render_rows() {
    let mut t = terminal(20, 5);
    for i in 0..20 {
        t.write(format!("line {i}\r\n").as_bytes());
    }
    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    println!("before resize: rows={} ", state.viewport_rows().unwrap());
    t.resize(Size::new(10, 3, 9, 18)).expect("resize");
    state.update(&t).expect("update");
    let bar = t.scrollbar().expect("bar");
    let rows = walk(&mut state, Rows::All);
    println!(
        "after resize: vp_rows={} bar={bar:?} ys={:?}",
        state.viewport_rows().unwrap(),
        rows.iter().map(|(i, _)| i.viewport_y).collect::<Vec<_>>()
    );
}

#[test]
fn row_ids_identify_the_same_content_across_a_viewport_move() {
    let mut t = terminal(10, 4);
    for i in 0..6 {
        let end = if i < 5 { "\r\n" } else { "" };
        t.write(format!("line {i}{end}").as_bytes());
    }

    let mut state = RenderState::new().expect("render state");
    state.update(&t).expect("update");
    let bottom = walk(&mut state, Rows::All);
    let id_of = |rows: &[(RowInfo, Vec<Cell>)], text: &str| {
        rows.iter()
            .find(|(_, cells)| line(cells) == text)
            .map(|(info, _)| info.id)
            .unwrap_or_else(|| panic!("{text:?} is not on screen"))
    };
    // The viewport overlaps at both positions, so this row is visible in each.
    let line_two = id_of(&bottom, "line 2");

    // Scrolling moves the rows but the library keeps their identity, so a renderer can
    // reuse the text it already built for the row wherever it lands.
    t.scroll_viewport(vt::ScrollViewport::Top)
        .expect("scroll to top");
    state.update(&t).expect("update");
    let top = walk(&mut state, Rows::All);
    assert_eq!(id_of(&top, "line 2"), line_two);

    // Nothing changed, so the next snapshot reports every row clean even after a move.
    state.clean().expect("clean");
    state.update(&t).expect("update");
    let clean = walk(&mut state, Rows::All);
    assert!(clean.iter().all(|(info, _)| !info.dirty), "{clean:?}");
}
