//! Markdown input rules.

use super::*;

#[gpui::test]
fn input_rules_make_headings_and_lists(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "");
    type_text(cx, "## ");
    type_text(cx, "Title");
    keys(cx, "enter");
    type_text(cx, "- ");
    type_text(cx, "item");
    assert_eq!(source(&editor, cx), "## Title\n\n- item");
}

#[gpui::test]
fn ordered_list_input_rule(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "");
    type_text(cx, "1. ");
    type_text(cx, "first");
    assert_eq!(source(&editor, cx), "1. first");
}

#[gpui::test]
fn undo_reverts_input_rule_but_keeps_typed_marker(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "");
    type_text(cx, "# ");
    assert_eq!(
        caret_text_and_kind(&editor, cx),
        (String::new(), Some(BlockKind::Heading { level: 1 }))
    );
    keys(cx, "M-z");
    assert_eq!(
        caret_text_and_kind(&editor, cx),
        ("# ".to_string(), Some(BlockKind::Paragraph))
    );
}

#[gpui::test]
fn inline_mark_input_rules(cx: &mut TestAppContext) {
    for (typed, expected) in [
        ("a `x`", "a `x`"),
        ("a **b**", "a **b**"),
        ("a *i*", "a *i*"),
        ("a ~~s~~", "a ~~s~~"),
    ] {
        let (editor, cx) = open(cx, "");
        type_chars(cx, typed);
        assert_eq!(source(&editor, cx), expected, "{typed}");
        let marked = &expected[2..];
        let plain = marked.trim_matches(['`', '*', '~']);
        assert_eq!(
            leaf_text(&editor, cx, 0),
            format!("a {plain}"),
            "delimiters dropped"
        );
        // Typing on is outside the span.
        type_text(cx, "z");
        assert_eq!(source(&editor, cx), format!("{expected}z"), "{typed}");
        // Undo: first the "z", then the rule (literal delimiters come back).
        keys(cx, "M-z");
        assert_eq!(source(&editor, cx), expected);
        keys(cx, "M-z");
        assert_eq!(leaf_text(&editor, cx, 0), typed, "undo restores {typed}");
    }
}

/// QA bold report: typing `**bold** and `code` and *it* end` one character
/// at a time through the platform input path (`replace_text_in_range` with
/// the range the platform read back), after a paragraph, after a heading,
/// into an emptied heading, and into a heading that was empty to begin with.
#[gpui::test]
fn inline_rules_through_the_platform_input_path(cx: &mut TestAppContext) {
    let typed = "**bold** and `code` and *it* end";
    let want = "**bold** and `code` and *it* end";
    for (src, leaf, off, prep, expected) in [
        (
            "Type here.\n\n## Lists\n\n- Bullet one",
            0,
            10,
            "end enter",
            format!("Type here.\n\n{want}\n\n## Lists\n\n- Bullet one"),
        ),
        (
            "Type here.\n\n## Lists\n\n- Bullet one",
            1,
            5,
            "end enter",
            format!("Type here.\n\n## Lists\n\n{want}\n\n- Bullet one"),
        ),
        // D19: Backspace that empties a heading leaves a paragraph.
        (
            "# Title\n\n## x\n\nUndo",
            1,
            1,
            "backspace",
            format!("# Title\n\n{want}\n\nUndo"),
        ),
        // An empty heading (from source) still takes the typed rules.
        (
            "# Title\n\n## \n\nUndo",
            1,
            0,
            "end",
            format!("# Title\n\n## {want}\n\nUndo"),
        ),
    ] {
        let (editor, cx) = open(cx, src);
        caret_at(&editor, cx, leaf, off);
        keys(cx, prep);
        for ch in typed.chars() {
            cx.update(|window, cx| {
                editor.update(cx, |e, cx| {
                    let r = e.selected_text_range(false, window, cx).map(|s| s.range);
                    e.replace_text_in_range(r, &ch.to_string(), window, cx)
                })
            });
            draw(cx);
        }
        assert_eq!(source(&editor, cx), expected);
    }
}

#[gpui::test]
fn d13_default_block_and_link_rules(cx: &mut TestAppContext) {
    for (typed, then, expected) in [
        ("[ ] todo", "", "Start\n\n- [ ] todo"),
        ("[x] done", "", "Start\n\n- [x] done"),
        ("- [ ] dash", "", "Start\n\n- [ ] dash"),
        ("> quoted", "", "Start\n\n> quoted"),
        ("---", "enter", "Start\n\n---"),
        (
            "see [docs](https://x.dev) now",
            "",
            "Start\n\nsee [docs](https://x.dev) now",
        ),
    ] {
        let (editor, cx) = open(cx, "Start");
        caret_at(&editor, cx, 0, 5);
        keys(cx, "end enter");
        ime_type(&editor, cx, typed);
        if !then.is_empty() {
            keys(cx, then);
        }
        assert_eq!(source(&editor, cx).trim_end(), expected, "typing {typed:?}");
    }
}

#[gpui::test]
fn d13_each_rule_is_one_undo_step(cx: &mut TestAppContext) {
    for (typed, literal) in [("[x] ", "\\[x\\]"), ("> ", "\\>"), ("[a](u)", "\\[a\\](u)")] {
        let (editor, cx) = open(cx, "Start");
        caret_at(&editor, cx, 0, 5);
        keys(cx, "end enter");
        ime_type(&editor, cx, typed);
        keys(cx, &format!("{M}-z"));
        let got = source(&editor, cx);
        assert_eq!(
            got.trim_end(),
            format!("Start\n\n{literal}"),
            "undo {typed:?}"
        );
    }
}

#[gpui::test]
fn d13_rules_can_be_disabled(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "Start");
    editor.update(cx, |e, _| e.set_input_rules([]));
    caret_at(&editor, cx, 0, 5);
    keys(cx, "end enter");
    ime_type(&editor, cx, "# **b** ");
    let got = source(&editor, cx);
    assert!(!got.contains("\n# "), "{got:?}");
    assert!(
        got.contains("\\*\\*b\\*\\*") || got.contains("\\*\\*b"),
        "{got:?}"
    );
}

/// Richard (8 Nov 2026): type the closing delimiter first, move back, type
/// the opening one. Word and phrase, every mark, Unicode, and undo.
#[gpui::test]
fn inline_mark_rules_fire_closing_first(cx: &mut TestAppContext) {
    for (typed, back, delim, expected, plain) in [
        ("a word`", 5, "`", "a `word`", "a word"),
        ("a two words`", 10, "`", "a `two words`", "a two words"),
        ("a café ünï*", 9, "*", "a *café ünï*", "a café ünï"),
        ("a bold**", 6, "**", "a **bold**", "a bold"),
        ("a gone~~", 6, "~~", "a ~~gone~~", "a gone"),
    ] {
        let (editor, cx) = open(cx, "");
        type_chars(cx, typed);
        assert_eq!(leaf_text(&editor, cx, 0), typed, "no early rule: {typed}");
        keys(cx, &vec!["left"; back].join(" "));
        type_chars(cx, delim);
        assert_eq!(source(&editor, cx), expected, "{typed}");
        assert_eq!(leaf_text(&editor, cx, 0), plain, "delimiters dropped");
        // The caret stays in front of the span; typing there is unmarked.
        type_text(cx, "z");
        assert_eq!(
            source(&editor, cx),
            format!("a z{}", &expected[2..]),
            "{typed}"
        );
        keys(cx, "M-z");
        assert_eq!(source(&editor, cx), expected);
        keys(cx, "M-z");
        let restored = format!("a {delim}{}", &typed[2..]);
        assert_eq!(
            leaf_text(&editor, cx, 0),
            restored,
            "undo restores the delimiters"
        );
        keys(cx, "M-shift-z");
        assert_eq!(source(&editor, cx), expected, "redo");
    }
}

/// Closing-first stays literal where it should: inside words, escaped,
/// unmatched, space-padded, in code, and half of a `**` run.
#[gpui::test]
fn closing_first_rules_leave_literal_punctuation(cx: &mut TestAppContext) {
    for (src, offset, typed, want) in [
        ("ab*", 1, "*", "a*b*"),       // opening inside a word
        ("a b*c", 2, "*", "a *b*c"),   // closing inside a word
        ("a \\b*", 3, "*", "a \\*b*"), // escaped opening (typed after `\`)
        ("a b", 2, "*", "a *b"),       // nothing to close
        ("a  b*", 2, "*", "a * b*"),   // space-padded content
        ("a b**", 2, "*", "a *b**"),   // first star of a bold pair waits
    ] {
        let (editor, cx) = open(cx, "");
        type_chars(cx, src);
        caret_at(&editor, cx, 0, offset);
        type_chars(cx, typed);
        assert_eq!(leaf_text(&editor, cx, 0), want, "{src}");
    }
    let (editor, cx) = open(cx, "`a b*`");
    caret_at(&editor, cx, 0, 2);
    type_chars(cx, "*");
    assert_eq!(source(&editor, cx), "`a *b*`", "inside inline code");
}
