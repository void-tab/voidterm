//! Selection text against the real library.
#![cfg(not(miri))]

use vt::{Selection, SelectionPoint, Size, Space, Terminal, TerminalOptions};

fn terminal(cols: u16, rows: u16) -> Terminal {
    Terminal::new(TerminalOptions {
        size: Size::new(cols, rows, 8, 18),
        ..TerminalOptions::default()
    })
    .expect("terminal")
}

#[test]
fn a_screen_selection_spans_scrollback_and_screen() {
    let mut t = terminal(20, 3);
    for line in 0..6 {
        t.write(format!("line {line}\r\n").as_bytes());
    }

    // From the first scrollback row to the second visible row.
    let selection = Selection::new(
        SelectionPoint::new(0, 0, Space::Screen),
        SelectionPoint::new(6, 5, Space::Screen),
    );
    let text = t.selection_text(selection).expect("selection text");
    assert_eq!(text, "line 0\nline 1\nline 2\nline 3\nline 4\nline 5");
}

#[test]
fn a_selection_keeps_its_text_when_the_viewport_scrolls() {
    let mut t = terminal(20, 3);
    for line in 0..6 {
        t.write(format!("line {line}\r\n").as_bytes());
    }

    let selection = Selection::new(
        SelectionPoint::new(0, 1, Space::Screen),
        SelectionPoint::new(6, 2, Space::Screen),
    );
    let before = t.selection_text(selection).expect("selection text");

    t.scroll_viewport(vt::ScrollViewport::Top).expect("scroll");
    let after = t.selection_text(selection).expect("selection text");
    assert_eq!(before, after);
    assert_eq!(after, "line 1\nline 2");
}

#[test]
fn a_partial_row_selection_takes_only_the_columns_it_covers() {
    let mut t = terminal(20, 3);
    t.write(b"abcdef\r\nsecond");

    let selection = Selection::new(
        SelectionPoint::new(1, 0, Space::Screen),
        SelectionPoint::new(3, 0, Space::Screen),
    );
    assert_eq!(t.selection_text(selection).expect("selection text"), "bcd");
}

#[test]
fn select_word_takes_the_word_under_the_point() {
    let mut t = terminal(40, 3);
    t.write(b"echo hello-world here");

    let selection = t
        .select_word(SelectionPoint::new(9, 0, Space::Screen))
        .expect("select word")
        .expect("something selectable");
    assert_eq!(
        t.selection_text(selection).expect("selection text"),
        "hello-world"
    );
}

#[test]
fn select_line_takes_the_whole_row() {
    let mut t = terminal(40, 3);
    t.write(b"first line\r\nsecond line");

    let selection = t
        .select_line(SelectionPoint::new(3, 0, Space::Screen))
        .expect("select line")
        .expect("something selectable");
    assert_eq!(
        t.selection_text(selection).expect("selection text"),
        "first line"
    );
}

#[test]
fn select_all_covers_everything_the_screen_holds() {
    let mut t = terminal(20, 2);
    for line in 0..4 {
        t.write(format!("line {line}\r\n").as_bytes());
    }

    let selection = t
        .select_all()
        .expect("select all")
        .expect("something selectable");
    let text = t.selection_text(selection).expect("selection text");
    assert!(text.starts_with("line 0"), "{text:?}");
    assert!(text.ends_with("line 3"), "{text:?}");
}

#[test]
fn a_selection_on_an_empty_screen_is_empty_not_an_error() {
    let t = terminal(20, 3);
    let selection = Selection::new(
        SelectionPoint::new(0, 0, Space::Screen),
        SelectionPoint::new(0, 0, Space::Screen),
    );
    assert_eq!(t.selection_text(selection).expect("selection text"), "");
}

#[test]
fn shift_arrow_adjusts_a_selection_that_starts_at_the_cursor() {
    let mut t = terminal(20, 3);
    t.write(b"abcdef");

    // The cursor sits after the text; the first adjustment anchors the selection there.
    let cursor = t.cursor_point().expect("cursor");
    assert_eq!(cursor, SelectionPoint::new(6, 0, Space::Active));
    let anchor = t.point_in(cursor, Space::Screen).expect("screen point");
    let selection = Selection::new(anchor, anchor);

    let left = t
        .selection_adjust(selection, vt::SelectionAdjust::Left)
        .expect("adjust left");
    assert_eq!(t.selection_text(left).expect("selection text"), "f");

    let further = t
        .selection_adjust(left, vt::SelectionAdjust::Left)
        .expect("adjust left again");
    assert_eq!(t.selection_text(further).expect("selection text"), "ef");

    let back = t
        .selection_adjust(further, vt::SelectionAdjust::Right)
        .expect("adjust right");
    assert_eq!(t.selection_text(back).expect("selection text"), "f");
}
