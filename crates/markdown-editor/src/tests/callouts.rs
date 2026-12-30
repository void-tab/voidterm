//! Obsidian callouts: the marker line in the quote's kind, and what the
//! serializer writes back.

use super::*;

fn round_trip(source: &str) -> String {
    model(source).source()
}

/// Every type the editor knows, in the order Obsidian lists them.
const TYPES: &[&str] = &[
    "note",
    "abstract",
    "summary",
    "tldr",
    "info",
    "todo",
    "tip",
    "hint",
    "important",
    "question",
    "help",
    "faq",
    "warning",
    "caution",
    "attention",
    "failure",
    "fail",
    "missing",
    "danger",
    "error",
    "bug",
    "example",
    "quote",
    "cite",
    "success",
    "check",
    "done",
];

#[test]
fn every_callout_type_round_trips() {
    for kind in TYPES {
        let source = format!("> [!{kind}] Title\n> body");
        assert_eq!(round_trip(&source), source, "{kind}");
    }
}

#[test]
fn an_unknown_type_round_trips_and_takes_the_note_style() {
    let source = "> [!Whatever] Kept as written\n> body";
    let m = model(source);
    assert_eq!(m.source(), source);
    let quote = m.document().root().children().next().unwrap();
    assert_eq!(quote.kind(), BlockKind::Callout);
    assert!(m.in_blockquote());
}

#[test]
fn fold_markers_round_trip() {
    for source in [
        "> [!note]- Collapsed\n> body",
        "> [!note]+ Expanded\n> body",
        "> [!note]-",
        "> [!note]+",
    ] {
        assert_eq!(round_trip(source), source, "{source}");
    }
}

#[test]
fn a_callout_without_a_title_round_trips() {
    assert_eq!(round_trip("> [!note]\n> body"), "> [!note]\n> body");
    assert_eq!(round_trip("> [!note]"), "> [!note]");
}

#[test]
fn the_marker_line_is_written_back_as_written() {
    for source in [
        "> [!NOTE] Title",
        "> [!note]   Padded title",
        "> [!note] A \\* B",
        "> [!note] **bold** title",
        ">   [!note] Indented marker",
    ] {
        assert_eq!(round_trip(source), source, "{source}");
    }
}

#[test]
fn a_quote_that_is_not_a_callout_stays_a_quote() {
    for source in [
        "> plain quote",
        "> text\n> [!note] not the first line",
        "> # heading",
        "> [!note]x",
    ] {
        let m = model(source);
        let quote = m.document().root().children().next().unwrap();
        assert_ne!(quote.kind(), BlockKind::Callout, "{source}");
    }
    assert_eq!(round_trip("> plain quote"), "> plain quote");
}

#[test]
fn a_callout_body_is_ordinary_blocks() {
    let m = model("> [!note] Title\n> body\n>\n> - one\n> - two");
    assert_eq!(m.source(), "> [!note] Title\n> body\n>\n> - one\n> - two");
    let leaves: Vec<_> = m
        .document()
        .leaves()
        .map(|leaf| leaf.text().unwrap_or("").to_string())
        .collect();
    assert_eq!(leaves, ["body", "one", "two"]);
}

#[test]
fn a_callout_with_no_body_still_has_a_leaf_to_type_in() {
    let m = model("> [!note]");
    assert_eq!(m.source(), "> [!note]");
    let leaves: Vec<_> = m.document().leaves().collect();
    assert_eq!(leaves.len(), 1);
    assert_eq!(leaves[0].text(), Some(""));
    assert_invariants(&m);
}

#[test]
fn editing_inside_a_callout_writes_plain_markdown() {
    let mut m = model("> [!note] Title\n> body");
    let body = m.document().leaves().next().unwrap().id();
    m.set_selection(BlockSelection::caret(BlockPosition::new(body, 4)))
        .unwrap();
    m.insert_text("!", EditOrigin::Typing).unwrap();
    assert_eq!(m.source(), "> [!note] Title\n> body!");
    // The marker line is untouched by an edit to the body.
    let quote = m.document().root().children().next().unwrap();
    assert_eq!(quote.kind(), BlockKind::Callout);
}

#[test]
fn typing_a_new_line_into_an_empty_callout_adds_a_body() {
    let mut m = model("> [!tip]");
    let body = m.document().leaves().next().unwrap().id();
    m.set_selection(BlockSelection::caret(BlockPosition::new(body, 0)))
        .unwrap();
    m.insert_text("first", EditOrigin::Typing).unwrap();
    assert_eq!(m.source(), "> [!tip]\n> first");
}

#[test]
fn unquoting_a_callout_keeps_its_marker_text() {
    let mut m = model("> [!note] Title\n> body");
    let body = m.document().leaves().next().unwrap().id();
    m.set_selection(BlockSelection::caret(BlockPosition::new(body, 0)))
        .unwrap();
    m.run(EditorCommand::ToggleBlockquote).unwrap();
    // Outside a quote the marker is plain text, and stays escaped text.
    assert_eq!(m.source(), "\\[!note\\] Title\n\nbody");
    assert!(!m.in_blockquote());
}
