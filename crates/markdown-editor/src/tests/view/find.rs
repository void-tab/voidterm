//! Finding in the note: the matches, the walk through them, and the case.

use super::*;

use crate::BlockEditorState;

/// The number of matches, and the index of the current one.
fn found(editor: &Entity<BlockEditorState>, cx: &VisualTestContext) -> (usize, usize) {
    editor.read_with(cx, |e, _| (e.find_count(), e.find_index()))
}

#[gpui::test]
fn the_needle_finds_every_occurrence(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "alpha beta alpha");
    let count = editor.update(cx, |e, cx| e.find("alpha", cx));
    assert_eq!(count, 2);
    assert_eq!(found(&editor, cx), (2, 0));
}

#[gpui::test]
fn the_search_is_case_insensitive_until_the_needle_has_a_capital(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "beta Beta");
    let count = editor.update(cx, |e, cx| e.find("beta", cx));
    assert_eq!(count, 2, "a lower-case needle folds the case");
    let count = editor.update(cx, |e, cx| e.find("Beta", cx));
    assert_eq!(count, 1, "a needle with a capital asks for an exact match");
}

#[gpui::test]
fn the_walk_moves_to_the_next_match_and_wraps(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "alpha beta alpha");
    editor.update(cx, |e, cx| e.find("alpha", cx));
    assert_eq!(found(&editor, cx), (2, 0));
    editor.update(cx, |e, cx| e.find_step(false, cx));
    assert_eq!(found(&editor, cx), (2, 1));
    editor.update(cx, |e, cx| e.find_step(false, cx));
    assert_eq!(found(&editor, cx), (2, 0), "the walk wraps around");
    editor.update(cx, |e, cx| e.find_step(true, cx));
    assert_eq!(
        found(&editor, cx),
        (2, 1),
        "backwards from the first is the last"
    );
}

#[gpui::test]
fn a_needle_that_would_cut_a_character_in_half_is_no_match(cx: &mut TestAppContext) {
    // `é` is two bytes; a one-byte needle cannot sit inside it.
    let (editor, cx) = open(cx, "café au lait");
    let count = editor.update(cx, |e, cx| e.find("a", cx));
    assert_eq!(count, 3, "the `a`s of `café`, `au` and `lait`");
    let count = editor.update(cx, |e, cx| e.find("é", cx));
    assert_eq!(count, 1, "the `é` is one match");
}

#[gpui::test]
fn closing_the_find_takes_the_matches_away(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "alpha beta alpha");
    editor.update(cx, |e, cx| e.find("alpha", cx));
    editor.update(cx, |e, cx| e.clear_find(cx));
    assert_eq!(found(&editor, cx), (0, 0));
}

#[gpui::test]
fn the_search_finds_text_in_every_leaf(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "# Title\n\n- one\n- two\n\nno more");
    let count = editor.update(cx, |e, cx| e.find("o", cx));
    assert_eq!(count, 4, "the `o` of `one`, `two`, `no` and `more`");
}

#[gpui::test]
fn replacing_the_current_match_changes_the_text_and_steps_to_the_next(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "alpha beta alpha");
    editor.update(cx, |e, cx| {
        e.find("alpha", cx);
        assert!(e.replace_current("gamma", cx));
    });
    assert_eq!(source(&editor, cx), "gamma beta alpha");
    assert_eq!(found(&editor, cx), (1, 0), "the remaining match is current");

    // The second replace takes the remaining match, and then there is nothing left.
    editor.update(cx, |e, cx| {
        assert!(e.replace_current("delta", cx));
        assert!(!e.replace_current("delta", cx));
    });
    assert_eq!(source(&editor, cx), "gamma beta delta");
    assert_eq!(found(&editor, cx), (0, 0));
}

#[gpui::test]
fn replacing_all_matches_is_one_undo_step(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "# Title\n\nalpha beta alpha\n\nalpha");
    let count = editor.update(cx, |e, cx| {
        e.find("alpha", cx);
        e.replace_all("gamma", cx)
    });
    assert_eq!(count, 3, "every match was replaced");
    assert_eq!(source(&editor, cx), "# Title\n\ngamma beta gamma\n\ngamma");

    // One undo restores the whole replace-all transaction.
    editor.update(cx, |e, cx| e.undo(cx));
    assert_eq!(source(&editor, cx), "# Title\n\nalpha beta alpha\n\nalpha");
}

#[gpui::test]
fn replacing_keeps_the_smart_case_that_found_the_matches(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "beta Beta");
    editor.update(cx, |e, cx| {
        e.find("beta", cx);
        assert_eq!(e.replace_all("x", cx), 2);
    });
    assert_eq!(source(&editor, cx), "x x");
}

#[gpui::test]
fn a_replacement_wears_the_marks_of_the_text_it_replaces(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "**alpha** beta");
    editor.update(cx, |e, cx| {
        e.find("alpha", cx);
        assert!(e.replace_current("gamma", cx));
    });
    assert_eq!(source(&editor, cx), "**gamma** beta");
}
