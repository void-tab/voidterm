//! Wiki links: the four `[[...]]` forms as inline atoms, and the text that
//! stays text.

use super::*;

use crate::inline::{ATOM_CHAR, InlineAtom};

fn round_trip(source: &str) -> String {
    model(source).source()
}

/// The atoms of the document's first leaf.
fn atoms(m: &BlockEditorModel) -> Vec<crate::inline::InlineAtom> {
    let leaf = m.document().leaves().next().unwrap().id();
    m.doc()
        .inline(leaf)
        .map(|inline| {
            inline
                .pieces()
                .filter_map(|(_, _, atom)| atom.cloned())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_four_forms_round_trip() {
    for source in [
        "see [[Target]] here",
        "see [[Target|Alias]] here",
        "see [[Target#Heading]] here",
        "see [[Target#Heading|Alias]] here",
    ] {
        let m = model(source);
        assert_eq!(m.source(), source, "{source}");
        assert_eq!(atoms(&m).len(), 1, "{source}");
    }
}

#[test]
fn a_link_is_one_atom_showing_its_alias() {
    let m = model("[[Target#Heading|Alias]]");
    let leaf = m.document().leaves().next().unwrap().id();
    let inline = m.doc().inline(leaf).unwrap();
    assert_eq!(inline.text(), ATOM_CHAR.to_string());
    let found = atoms(&m);
    let Some(InlineAtom::Custom(node)) = found.first() else {
        panic!("a wiki-link atom");
    };
    assert_eq!(node.as_text(), "Alias");
    assert_eq!(node.as_markdown(), "[[Target#Heading|Alias]]");
    let link = crate::wiki_link::WikiLink::of(node).unwrap();
    assert_eq!(link.target(), "Target");
    assert_eq!(link.heading(), Some("Heading"));
}

#[test]
fn spaces_around_the_separators_do_not_break_a_link() {
    // The parser folds runs of spaces the way HTML draws them, so the
    // written padding is not kept; the link is still one link.
    let m = model("[[ Target  #  Heading  |  Alias ]]");
    let found = atoms(&m);
    assert_eq!(found.len(), 1);
    let InlineAtom::Custom(node) = &found[0] else {
        panic!("a wiki-link atom");
    };
    let link = crate::wiki_link::WikiLink::of(node).unwrap();
    assert_eq!((link.target(), link.heading()), ("Target", Some("Heading")));
    assert_eq!(link.display(), "Alias");
    assert_eq!(m.source(), "[[ Target # Heading | Alias ]]");
}

#[test]
fn several_links_in_one_paragraph_round_trip() {
    let source = "[[a]] and [[b|c]] and [[d#e]]";
    let m = model(source);
    assert_eq!(m.source(), source);
    assert_eq!(atoms(&m).len(), 3);
}

#[test]
fn unbalanced_and_partial_brackets_stay_text() {
    for source in [
        "[[foo",
        "foo]]",
        "[[",
        "]]",
        "[[]]",
        "[[#Heading]]",
        "[[Target|]]",
        "[[a]b]]",
        "[ [foo]]",
    ] {
        let m = model(source);
        let leaf = m.document().leaves().next().unwrap().id();
        assert_eq!(m.doc().inline(leaf).unwrap().text(), source, "{source}");
        assert!(atoms(&m).is_empty(), "{source}");
        // Literal brackets are escaped on the way out, and reading that back
        // gives the same text.
        assert_eq!(model(&m.source()).source(), m.source(), "{source}");
    }
}

#[test]
fn a_link_inside_inline_code_stays_code() {
    let source = "`[[Target]]`";
    let m = model(source);
    assert_eq!(m.source(), source);
    assert!(atoms(&m).is_empty());
}

#[test]
fn a_link_keeps_the_marks_around_it() {
    let source = "**[[Target]]**";
    let m = model(source);
    assert_eq!(m.source(), source);
    assert_eq!(atoms(&m).len(), 1);
}

#[test]
fn a_link_in_a_heading_and_a_table_cell_round_trips() {
    assert_eq!(round_trip("# [[Target]]"), "# [[Target]]");
    assert_eq!(
        round_trip("| a |\n| --- |\n| [[Target]] |"),
        "| a |\n| --- |\n| [[Target]] |"
    );
}

#[test]
fn a_link_in_a_quote_round_trips() {
    assert_eq!(round_trip("> [[Target]]"), "> [[Target]]");
}
