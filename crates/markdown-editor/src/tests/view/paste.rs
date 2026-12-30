//! Paste, copy and clipboard round trips.

use super::*;

#[gpui::test]
fn paste_multiline_splits_blocks(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "ab");
    caret_at(&editor, cx, 0, 1);
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("X\nY".into()));
    keys(cx, "M-v");
    assert_eq!(source(&editor, cx), "aX\n\nYb");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "ab");
}

#[gpui::test]
fn paste_converts_multi_block_markdown(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "xy");
    caret_at(&editor, cx, 0, 1);
    paste(cx, "**p1**\n\n# H\n\n- a\n- b\n\np2", false);
    assert_eq!(source(&editor, cx), "x**p1**\n\n# H\n\n- a\n- b\n\np2y");
    type_text(cx, "Z");
    assert_eq!(source(&editor, cx), "x**p1**\n\n# H\n\n- a\n- b\n\np2Zy");
    keys(cx, "M-z");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "xy", "paste is one undo step");
    // Structure only (no paragraph at either end).
    paste(cx, "# H\n\n- a", false);
    assert_eq!(source(&editor, cx), "x\n\n# H\n\n- a\n\ny");
}

#[gpui::test]
fn single_line_and_plain_paste_stay_inline(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "xy");
    caret_at(&editor, cx, 0, 1);
    paste(cx, "# not a heading", false);
    assert_eq!(source(&editor, cx), "x# not a headingy");
    keys(cx, "M-z");
    paste(cx, "# H\n\n- a", true);
    let src = source(&editor, cx);
    assert!(
        !src.contains("\n# H"),
        "plain paste keeps markers as text: {src:?}"
    );
    // The blank line of the pasted text is an empty paragraph, kept in the
    // source (canonical source fidelity).
    assert_eq!(src, "x# H\n\n\n\n\\- ay", "markers stay text");
}

#[gpui::test]
fn d17_whole_leaf_round_trips_each_mark(cx: &mut TestAppContext) {
    for md in [
        "Hello `testing` world",
        "a **bold** b",
        "an *it* x",
        "a ~~gone~~ b",
        "see [docs](https://x.dev \"T\") now",
        "***both*** end",
        "**bold and *nested* text**",
        "x `a*b` y **c_d** z",
        "<u>under</u> and <mark>hi</mark>",
    ] {
        let (editor, cx2) = open(cx, &format!("{md}\n\nT"));
        select_in(&editor, cx2, (0, 0), (0, usize::MAX));
        keys(cx2, "M-c");
        caret_at(&editor, cx2, 1, 1);
        keys(cx2, "M-v");
        // The pasted copy has exactly the marks of the original leaf.
        let (orig, pasted) = editor.read_with(cx2, |e, _| {
            let leaves = e.model.doc.leaves();
            let inline = |i: usize| e.model.doc.inline(leaves[i]).unwrap().clone();
            let pasted = inline(1);
            (inline(0), pasted.slice(1..pasted.len()))
        });
        assert_eq!(pasted, orig, "{md:?}");
    }
}

#[gpui::test]
fn d17_partial_selections_have_balanced_markers(cx: &mut TestAppContext) {
    // Starts and ends inside a code span.
    let (clip, src) = copy_paste(cx, "Hello `testing` world", (0, 9), (0, 16));
    assert_eq!(clip, "`ting` wo");
    assert!(src.ends_with("\n\nT`ting` wo"), "{src:?}");
    // One word out of a bold run.
    let (clip, src) = copy_paste(cx, "a **bold phrase here** b", (0, 7), (0, 13));
    assert_eq!(clip, "**phrase**");
    assert!(src.ends_with("\n\nT**phrase**"), "{src:?}");
    // Starting mid-bold, ending in plain text after it.
    let (clip, _) = copy_paste(cx, "**bold** and more", (0, 2), (0, 9));
    assert_eq!(clip, "**ld** and ");
    // Italic partly, strikethrough partly, link partly.
    let (clip, _) = copy_paste(cx, "x *italic text* y", (0, 4), (0, 10));
    assert_eq!(clip, "*alic t*");
    let (clip, _) = copy_paste(cx, "x ~~struck out~~ y", (0, 4), (0, 9));
    assert_eq!(clip, "~~ruck~~ ");
    let (clip, src) = copy_paste(cx, "go [the docs](https://x.dev) ok", (0, 7), (0, 9));
    assert_eq!(clip, "[do](https://x.dev)");
    assert!(src.ends_with("\n\nT[do](https://x.dev)"), "{src:?}");
    // Nested bold-italic cut in the middle.
    let (clip, _) = copy_paste(cx, "***both marks***", (0, 1), (0, 6));
    assert!(
        clip.contains("oth m") && clip.starts_with(['*', '_']),
        "{clip:?}"
    );
    // Whitespace at the cut edges stays outside the markers.
    let (clip, _) = copy_paste(cx, "a **bold** b", (0, 1), (0, 6));
    assert_eq!(clip, " **bold**");
}

#[gpui::test]
fn d18_multi_block_selection_copies_markdown_and_merges_into_a_paragraph(cx: &mut TestAppContext) {
    let (clip, src) = copy_paste(cx, "**a** one\n\n# `h` two\n\n*b* three", (0, 0), (2, 7));
    assert_eq!(clip, "**a** one\n\n# `h` two\n\n*b* three");
    // The first block is a plain paragraph: it merges into "T"; the heading
    // is inserted as a block; the last paragraph merges into the right half.
    assert!(
        src.ends_with("\n\nT**a** one\n\n# `h` two\n\n*b* three"),
        "{src:?}"
    );
}

#[gpui::test]
fn d18_the_copy_is_tagged_as_our_own_block_markdown(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "one\n\ntwo");
    select_in(&editor, cx, (0, 0), (1, 3));
    keys(cx, "M-c");
    assert_eq!(
        copy_tag(cx).as_deref(),
        Some("gpui-kit/block-editor/blocks-markdown/v1")
    );
    // Inside one block it is still the inline copy.
    select_in(&editor, cx, (0, 0), (0, 2));
    keys(cx, "M-c");
    assert_eq!(
        copy_tag(cx).as_deref(),
        Some("gpui-kit/block-editor/inline-markdown/v1")
    );
}

#[gpui::test]
fn d18_select_all_copy_of_every_block_kind_round_trips(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, &format!("{MIX}\n\nT"));
    let leaves = leaf_count(&editor, cx) - 1;
    let canonical = MIX.to_string();
    select_in(&editor, cx, (0, 0), (leaves - 1, usize::MAX));
    keys(cx, "M-c");
    assert_eq!(clipboard_text(cx), canonical);
    empty_last_paragraph(&editor, cx);
    let before = source(&editor, cx);
    keys(cx, "M-v");
    let pasted = source(&editor, cx);
    assert_eq!(pasted, format!("{canonical}\n\n{canonical}\n\n"));
    assert_eq!(leaf_count(&editor, cx), leaves * 2 + 1);
    // One undo step removes the whole paste.
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), before);
    keys(cx, "M-shift-z");
    assert_eq!(source(&editor, cx), pasted);
}

#[gpui::test]
fn d18_partial_first_and_last_blocks_are_cut_with_balanced_marks(cx: &mut TestAppContext) {
    let doc = "# Title\n\nfirst para\n\n- one\n- two\n\n> quoted text";
    let (clip, src) = copy_blocks_paste(cx, doc, (0, 2), (4, 6));
    assert_eq!(clip, "# tle\n\nfirst para\n\n- one\n- two\n\n> quoted");
    assert_eq!(
        src,
        format!("{doc}\n\n# tle\n\nfirst para\n\n- one\n- two\n\n> quoted\n\n")
    );
    // Marks are closed at both cut edges.
    let (clip, _) = copy_blocks_paste(cx, "a **bold one** b\n\nx *it alic* y", (0, 4), (1, 7));
    assert_eq!(clip, "**ld one** b\n\nx *it al*");
}

#[gpui::test]
fn d18_a_cut_that_ends_exactly_at_a_block_edge_drops_the_empty_part(cx: &mut TestAppContext) {
    // From the end of the first paragraph into the second.
    let (clip, _) = copy_blocks_paste(cx, "one\n\ntwo three", (0, 3), (1, 3));
    assert_eq!(clip, "two");
    // To the start of the second paragraph.
    let (clip, _) = copy_blocks_paste(cx, "one two\n\nthree", (0, 4), (1, 0));
    assert_eq!(clip, "two");
}

#[gpui::test]
fn d18_nested_lists_and_selections_starting_mid_list(cx: &mut TestAppContext) {
    let doc = "- a\n  - b\n  - c\n- d";
    // Leaves: a, b, c, d. The whole list keeps its nesting.
    let (clip, src) = copy_blocks_paste(cx, doc, (0, 0), (3, 1));
    assert_eq!(clip, doc);
    // The empty paragraph the paste replaced sat between two lists, which
    // then join into one, with a new paragraph after the merged list.
    assert_eq!(src, format!("{doc}\n{doc}\n\n"));
    // Starting inside the nested list: "a" was not selected, so the nested
    // items are lifted out rather than copied as an empty item.
    let (clip, _) = copy_blocks_paste(cx, doc, (1, 0), (3, 1));
    assert_eq!(clip, "- b\n- c\n- d");
    // Starting mid-item keeps the item and cuts its text.
    let (clip, _) = copy_blocks_paste(cx, doc, (1, 0), (2, 0));
    assert_eq!(clip, "- b");
}

#[gpui::test]
fn d18_task_items_keep_their_state(cx: &mut TestAppContext) {
    let doc = "- [ ] one\n- [x] two\n\nafter";
    let (clip, src) = copy_blocks_paste(cx, doc, (0, 0), (2, 5));
    assert_eq!(clip, doc);
    assert_eq!(src, format!("{doc}\n\n{doc}"));
    // Cut mid-item: the checkbox stays with the item.
    let (clip, _) = copy_blocks_paste(cx, doc, (1, 1), (2, 2));
    assert_eq!(clip, "- [x] wo\n\naf");
}

#[gpui::test]
fn d18_pasting_blocks_mid_paragraph_splits_it(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "x\n\n- l\n\nz\n\nhello world");
    select_in(&editor, cx, (0, 0), (2, 1));
    keys(cx, "M-c");
    let last = leaf_count(&editor, cx) - 1;
    caret_at(&editor, cx, last, 5);
    keys(cx, "M-v");
    assert_eq!(
        source(&editor, cx),
        "x\n\n- l\n\nz\n\nhellox\n\n- l\n\nz world"
    );
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "x\n\n- l\n\nz\n\nhello world");
}

#[gpui::test]
fn d18_paste_into_an_empty_paragraph_inserts_blocks_without_a_stray_one(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "# H\n\n- item\n\n");
    select_in(&editor, cx, (0, 0), (1, 4));
    keys(cx, "M-c");
    keys(cx, "M-end");
    keys(cx, "M-v");
    assert_eq!(
        source(&editor, cx).trim_end(),
        "# H\n\n- item\n\n# H\n\n- item"
    );
}

#[gpui::test]
fn d18_paste_plain_stays_literal_and_external_text_is_conservative(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "# Title\n\n- one\n\nT");
    select_in(&editor, cx, (0, 0), (1, 3));
    keys(cx, "M-c");
    assert_eq!(clipboard_text(cx), "# Title\n\n- one");
    let last = leaf_count(&editor, cx) - 1;
    caret_at(&editor, cx, last, 1);
    keys(cx, "M-shift-v");
    // Raw characters: no heading, no list.
    let src = source(&editor, cx);
    assert!(src.contains("T# Title"), "{src:?}");
    assert!(src.ends_with("\\- one"), "{src:?}");
    assert!(!src[8..].contains("\n# Title"), "{src:?}");
    // The same text without our tag is the conservative import: multi-block
    // Markdown becomes blocks, a single line stays text.
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("# x".into())));
    caret_at(&editor, cx, 0, 0);
    keys(cx, "M-v");
    // (Inside the heading "Title" the single line is inserted literally.)
    assert!(
        source(&editor, cx).starts_with("# \\# xTitle"),
        "{:?}",
        source(&editor, cx)
    );
}

#[gpui::test]
fn d17_paste_plain_stays_literal_and_external_text_is_conservative(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "**bold** x\n\nT");
    select_in(&editor, cx, (0, 0), (0, 4));
    keys(cx, "M-c");
    assert_eq!(clipboard_text(cx), "**bold**");
    caret_at(&editor, cx, 1, 1);
    keys(cx, "M-shift-v");
    // Raw characters, no marks.
    assert_eq!(source(&editor, cx), "**bold** x\n\nT\\*\\*bold\\*\\*");
    // External plain text (no tag) is not parsed as inline Markdown.
    cx.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("2*3*4 and **x**".into()))
    });
    caret_at(&editor, cx, 1, 0);
    keys(cx, "M-v");
    assert_eq!(
        source(&editor, cx),
        "**bold** x\n\n2\\*3\\*4 and \\*\\*x\\*\\*T\\*\\*bold\\*\\*"
    );
    // The same text, tagged as our own copy, is parsed.
    cx.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string_with_metadata(
            "**y**".into(),
            "gpui-kit/block-editor/inline-markdown/v1".into(),
        ))
    });
    caret_at(&editor, cx, 0, 6);
    keys(cx, "M-v");
    assert!(
        source(&editor, cx).starts_with("**bold** x**y**"),
        "{}",
        source(&editor, cx)
    );
}

#[gpui::test]
fn d17_own_copy_of_special_characters_pastes_literally_and_undoes_once(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "2\\*3\\*4 and snake\\_case # \\[x\\]\n\nT");
    select_in(&editor, cx, (0, 0), (0, usize::MAX));
    keys(cx, "M-c");
    caret_at(&editor, cx, 1, 1);
    keys(cx, "M-v");
    let leaf_text = editor.read_with(cx, |e, _| {
        let id = e.model().document().leaves().nth(1).unwrap().id();
        e.model.doc.leaf_text(id).unwrap().to_string()
    });
    assert_eq!(leaf_text, "T2*3*4 and snake_case # [x]");
    keys(cx, "M-z");
    // An intraword underscore needs no escape, so it is written without one.
    assert_eq!(
        source(&editor, cx),
        "2\\*3\\*4 and snake_case # \\[x\\]\n\nT"
    );
}

#[gpui::test]
fn d18_paste_ending_in_a_paragraph_into_an_empty_paragraph_leaves_no_stray(
    cx: &mut TestAppContext,
) {
    let (editor, cx) = open(cx, "# H\n\ntail\n\nT");
    select_in(&editor, cx, (0, 0), (1, 4));
    keys(cx, "M-c");
    empty_last_paragraph(&editor, cx);
    keys(cx, "M-v");
    assert_eq!(source(&editor, cx), "# H\n\ntail\n\n# H\n\ntail");
}

const MIX: &str = "# Title\n\nA **bold** para with `code`.\n\n- one\n- [ ] task\n  - nested\n\n1. first\n2. second\n\n> quoted *text*\n\n```rust\nfn main() {}\n```\n\n| a | b |\n| --- | --- |\n| 1 | **2** |";
