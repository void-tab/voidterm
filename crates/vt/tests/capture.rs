//! Replaying bytes through the terminal core.
//!
//! libghostty-vt is native code, so these tests are skipped under Miri.
#![cfg(not(miri))]

use vt::{Rgb, capture};

/// The text of one row of the grid, cell by cell.
fn row_text(replay: &vt::Replay, row: u16) -> String {
    let width = replay.cols as usize;
    let start = row as usize * width;
    replay.grid.cells[start..start + width]
        .iter()
        .map(|cell| cell.ch)
        .collect()
}

#[test]
fn plain_bytes_land_on_the_first_row() {
    let replay = capture::replay(b"hello\r\n", 80, 24).expect("replay");

    assert_eq!(replay.cols, 80);
    assert_eq!(replay.rows, 24);
    assert!(
        row_text(&replay, 0).starts_with("hello"),
        "{:?}",
        row_text(&replay, 0)
    );
    assert!(replay.text.contains("hello"), "{:?}", replay.text);
    assert!(replay.row_text(0).starts_with("hello"));
}

#[test]
fn a_colored_cell_reports_its_foreground() {
    let replay = capture::replay(b"\x1b[31mred\x1b[0m", 80, 24).expect("replay");

    let cell = replay.grid.cells[0];
    assert_eq!(cell.ch, 'r');
    assert!(matches!(cell.fg, Some(Rgb { .. })), "{:?}", cell.fg);
}

#[test]
fn a_colored_cell_reports_its_background() {
    let replay = capture::replay(b"\x1b[41mX\x1b[0m", 80, 24).expect("replay");

    let cell = replay.grid.cells[0];
    assert_eq!(cell.ch, 'X');
    assert!(matches!(cell.bg, Some(Rgb { .. })), "{:?}", cell.bg);
}

#[test]
fn addressing_moves_the_text_to_the_row_it_names() {
    let replay = capture::replay(b"\x1b[2;1Hsecond", 80, 24).expect("replay");

    assert_eq!(row_text(&replay, 0).trim_end(), "");
    assert!(
        row_text(&replay, 1).starts_with("second"),
        "{:?}",
        row_text(&replay, 1)
    );
    assert_eq!(replay.row_text(1), "second");
    assert_eq!(replay.row_text(0), "");
}

#[test]
fn the_grid_always_has_one_cell_per_position() {
    let replay = capture::replay(b"", 10, 4).expect("replay");

    assert_eq!(replay.grid.cols, 10);
    assert_eq!(replay.grid.rows, 4);
    assert_eq!(replay.grid.cells.len(), 40);
    assert!(replay.grid.cells.iter().all(|cell| cell.ch == ' '));
}

#[test]
fn a_wide_character_occupies_two_cells() {
    let replay = capture::replay("你好".as_bytes(), 80, 24).expect("replay");

    assert_eq!(replay.grid.cells[0].ch, '你');
    // The second cell is the spacer that follows the wide character.
    assert_eq!(replay.grid.cells[1].ch, ' ');
    assert_eq!(replay.grid.cells[2].ch, '好');
    assert_eq!(replay.grid.cells[3].ch, ' ');
}

#[test]
fn the_html_is_self_contained() {
    let replay = capture::replay(b"hello\r\n", 80, 24).expect("replay");

    assert!(replay.html.contains("hello"), "{:?}", replay.html);
    // The styles are inline, so the page needs nothing else to show the screen.
    assert!(replay.html.starts_with("<style>"), "{:?}", replay.html);
    assert!(replay.html.contains("<div"), "{:?}", replay.html);
}
