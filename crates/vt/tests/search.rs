//! Search and hyperlink access against the real library.
#![cfg(not(miri))]

use vt::{Search, SearchStatus, SelectionPoint, Size, Space, Terminal, TerminalOptions};

fn terminal(cols: u16, rows: u16) -> Terminal {
    Terminal::new(TerminalOptions {
        size: Size::new(cols, rows, 8, 18),
        ..TerminalOptions::default()
    })
    .expect("terminal")
}

/// Six numbered lines in a three-row terminal: three in scrollback, three on screen.
fn numbered() -> Terminal {
    let mut t = terminal(20, 3);
    for line in 0..6 {
        t.write(format!("line {line}\r\n").as_bytes());
    }
    t
}

#[test]
fn a_search_finds_matches_in_the_scrollback_and_on_screen() {
    let t = numbered();
    let mut search = Search::new(&t).expect("search");
    search.set_needle("line").expect("needle");
    search.run().expect("run");

    assert_eq!(search.total_matches().expect("total"), 6);
    let matches = search.matches(&t).expect("matches");
    assert_eq!(matches.len(), 6);
    // Newest first: the last line written comes before the first, and every match is
    // the four characters of the needle on its own row.
    for (index, found) in matches.iter().enumerate() {
        assert_eq!(t.selection_text(*found).expect("text"), "line");
        assert_eq!(found.start.space, Space::Screen);
        assert_eq!(found.start.y, 5 - index as u32);
    }
}

#[test]
fn ascii_letters_match_case_insensitively() {
    let t = numbered();
    let mut search = Search::new(&t).expect("search");
    search.set_needle("LINE 2").expect("needle");
    search.run().expect("run");

    assert_eq!(search.total_matches().expect("total"), 1);
    let found = search.matches(&t).expect("matches");
    assert_eq!(t.selection_text(found[0]).expect("text"), "line 2");
}

#[test]
fn a_needle_with_no_match_selects_nothing() {
    let t = numbered();
    let mut search = Search::new(&t).expect("search");
    search.set_needle("absent").expect("needle");
    search.run().expect("run");

    assert_eq!(search.total_matches().expect("total"), 0);
    assert!(search.matches(&t).expect("matches").is_empty());
    assert!(!search.select_next().expect("select"));
    assert!(search.selected_match(&t).expect("selected").is_none());
    assert_eq!(search.selected_index().expect("index"), None);
}

#[test]
fn changing_the_needle_restarts_the_search() {
    let t = numbered();
    let mut search = Search::new(&t).expect("search");
    search.set_needle("line 1").expect("needle");
    search.run().expect("run");
    assert_eq!(search.total_matches().expect("total"), 1);

    search.set_needle("line").expect("needle");
    search.run().expect("run");
    assert_eq!(search.total_matches().expect("total"), 6);

    search.set_needle("").expect("needle");
    search.run().expect("run");
    assert_eq!(search.total_matches().expect("total"), 0);
    assert_eq!(search.needle(), "");
}

#[test]
fn selecting_a_match_reports_it_and_moves_the_viewport_to_it() {
    let t = numbered();
    let mut search = Search::new(&t).expect("search");
    search.set_needle("line 0").expect("needle");
    search.run().expect("run");

    // "Next" walks toward older content from the bottom, so the one match in the
    // scrollback is selected and the viewport leaves the live bottom for it.
    assert!(search.select_next().expect("select"));
    assert_eq!(search.selected_index().expect("index"), Some(0));
    let selected = search.selected_match(&t).expect("selected").expect("match");
    assert_eq!(t.selection_text(selected).expect("text"), "line 0");

    let bar = t.scrollbar().expect("scrollbar");
    assert_eq!(bar.offset, 0, "the viewport sits on the oldest row");
}

#[test]
fn selecting_wraps_around_both_ways() {
    let t = numbered();
    let mut search = Search::new(&t).expect("search");
    search.set_needle("line").expect("needle");
    search.run().expect("run");

    assert!(search.select_next().expect("select"));
    assert_eq!(search.selected_index().expect("index"), Some(0));
    assert!(search.select_previous().expect("select"));
    assert_eq!(search.selected_index().expect("index"), Some(5));
    assert!(search.select_next().expect("select"));
    assert_eq!(search.selected_index().expect("index"), Some(0));
}

#[test]
fn advancing_in_bounded_steps_reaches_the_same_result_as_running() {
    let t = numbered();
    let mut search = Search::new(&t).expect("search");
    search.set_needle("line").expect("needle");

    let mut status = SearchStatus::FeedRequired;
    for _ in 0..64 {
        status = search.advance(1).expect("advance");
        if status == SearchStatus::Complete {
            break;
        }
    }
    assert_eq!(status, SearchStatus::Complete);
    assert_eq!(search.total_matches().expect("total"), 6);
}

#[test]
fn viewport_matches_are_in_viewport_space_and_cover_what_is_on_screen() {
    let t = numbered();
    let mut search = Search::new(&t).expect("search");
    search.set_needle("line 4").expect("needle");
    search.run().expect("run");

    let matches = search.viewport_matches(&t).expect("viewport matches");
    assert_eq!(matches.len(), 1);
    let found = matches[0];
    assert_eq!(found.start.space, Space::Viewport);
    // The viewport sits on the live bottom: three rows, the last one blank after the
    // final newline, so "line 4" is its first row.
    assert_eq!(found.start.y, 0);
    assert_eq!(t.selection_text(found).expect("text"), "line 4");
}

#[test]
fn a_cell_with_an_osc8_hyperlink_reports_its_uri() {
    let mut t = terminal(20, 3);
    t.write(b"go \x1b]8;;https://example.com/a\x1b\\here\x1b]8;;\x1b\\ end");

    let linked = t
        .hyperlink_at(SelectionPoint::new(3, 0, Space::Screen))
        .expect("hyperlink");
    assert_eq!(linked.as_deref(), Some("https://example.com/a"));
    assert_eq!(
        t.hyperlink_at(SelectionPoint::new(4, 0, Space::Screen))
            .expect("hyperlink")
            .as_deref(),
        Some("https://example.com/a"),
        "every cell of the link carries it"
    );
    assert_eq!(
        t.hyperlink_at(SelectionPoint::new(1, 0, Space::Screen))
            .expect("hyperlink"),
        None,
        "text outside the link carries none"
    );
    assert_eq!(
        t.hyperlink_at(SelectionPoint::new(0, 2, Space::Screen))
            .expect("hyperlink"),
        None,
        "an empty cell carries none"
    );
}
