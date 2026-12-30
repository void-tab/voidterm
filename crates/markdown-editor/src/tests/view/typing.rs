//! Typing, structural keys and block-kind shortcuts.

use super::*;

#[gpui::test]
fn typing_and_enter_build_paragraphs(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "");
    type_text(cx, "hello");
    keys(cx, "enter");
    type_text(cx, "world");
    assert_eq!(source(&editor, cx), "hello\n\nworld");
    keys(cx, "home backspace");
    assert_eq!(source(&editor, cx), "helloworld");
}

#[gpui::test]
fn mark_shortcuts_toggle_stored_and_range_marks(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "ab");
    caret_at(&editor, cx, 0, 2);
    keys(cx, "M-b");
    type_text(cx, "c");
    keys(cx, "M-b M-i");
    type_text(cx, "d");
    assert_eq!(source(&editor, cx), "ab**c***d*");
    // Range toggle: select "ab" and make it code.
    keys(cx, "home shift-right shift-right M-e");
    assert_eq!(source(&editor, cx), "`ab`**c***d*");
}

#[gpui::test]
fn cross_block_selection_then_typing_joins(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "abc\n\ndef\n\nghi");
    caret_at(&editor, cx, 0, 1);
    keys(cx, "shift-down shift-right");
    let ranges = editor.read_with(cx, |e, _| e.selection_ranges().len());
    assert!(ranges >= 2, "selection spans blocks");
    type_text(cx, "X");
    let text = source(&editor, cx);
    assert!(text.starts_with("aX"), "{text}");
    assert!(text.ends_with("ghi"), "{text}");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "abc\n\ndef\n\nghi");
    keys(cx, "M-shift-z");
    assert_eq!(source(&editor, cx), text);
}

#[gpui::test]
fn typing_coalesces_and_undo_redo(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "");
    type_text(cx, "abc");
    keys(cx, "left");
    type_text(cx, "X");
    assert_eq!(source(&editor, cx), "abXc");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "abc");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "");
    keys(cx, "M-shift-z M-shift-z");
    assert_eq!(source(&editor, cx), "abXc");
}

#[gpui::test]
fn list_and_heading_commands(cx: &mut TestAppContext) {
    use crate::EditorCommand;
    let (editor, cx) = open(cx, "one\n\ntwo");
    editor.update(cx, |e, cx| {
        e.run(EditorCommand::ToggleList { ordered: false }, cx)
            .unwrap();
    });
    draw(cx);
    assert_eq!(source(&editor, cx), "- one\n\ntwo");
    caret_at(&editor, cx, 1, 0);
    editor.update(cx, |e, cx| {
        e.run(
            EditorCommand::SetBlockKind(BlockKind::Heading { level: 2 }),
            cx,
        )
        .unwrap();
    });
    draw(cx);
    assert_eq!(source(&editor, cx), "- one\n\n## two");
    // The list leaf is indented in the frame; the heading is not.
    editor.read_with(cx, |e, _| {
        let frame = e.frame.borrow();
        assert!(frame.leaves[0].bounds().left() > frame.leaves[1].bounds().left());
        assert!(frame.leaves[1].line_height() > frame.leaves[0].line_height());
    });
}

#[gpui::test]
fn no_change_event_on_noop_command(cx: &mut TestAppContext) {
    use crate::EditorCommand;
    let (editor, cx) = open(cx, "plain");
    let count = events(&editor, cx);
    editor.update(cx, |e, cx| {
        let _ = e.run(EditorCommand::Outdent, cx);
    });
    assert_eq!(*count.borrow(), 0);
    editor.update(cx, |e, cx| {
        e.run(EditorCommand::ToggleList { ordered: false }, cx)
            .unwrap();
    });
    assert_eq!(*count.borrow(), 1);
}

#[gpui::test]
fn backspace_and_delete_join_blocks(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "ab\n\ncd\n\nef");
    caret_at(&editor, cx, 1, 0);
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "abcd\n\nef");
    keys(cx, "end delete");
    assert_eq!(source(&editor, cx), "abcdef");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "abcd\n\nef");
}

/// Per-node cache (§7.3): an edit inside a 1000-item list rebuilds only the
/// path from the edited paragraph to the list (paragraph, item, list).
#[gpui::test]
fn edit_inside_big_list_rebuilds_only_the_item_path(cx: &mut TestAppContext) {
    let doc: String = (0..1000).map(|i| format!("- item {i}\n")).collect();
    let (editor, cx) = open(cx, &doc);
    draw(cx);
    let frame = std::time::Instant::now();
    cx.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    let frame = frame.elapsed();
    let steady = editor.read_with(cx, |e, _| e.projection.built());
    caret_at(&editor, cx, 500, 0);
    let t = std::time::Instant::now();
    type_text(cx, "x");
    let elapsed = t.elapsed();
    let after = editor.read_with(cx, |e, _| e.projection.built());
    assert_eq!(after - steady, 3, "paragraph + item + list");
    assert!(source(&editor, cx).contains("- xitem 500\n"));
    eprintln!(
        "perf: 1000-item list, full frame {frame:?}, keystroke+frame {elapsed:?} ({} build, test platform)",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
}

#[gpui::test]
fn d14_set_task_checked_is_one_undo_step(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "- [ ] a");
    caret_at(&editor, cx, 0, 1);
    let leaf = editor.read_with(cx, |e, _| e.model.caret().unwrap().block);
    editor.update(cx, |e, cx| e.set_task_checked(leaf, true, cx));
    assert_eq!(source(&editor, cx).trim_end(), "- [x] a");
    keys(cx, &format!("{M}-z"));
    assert_eq!(source(&editor, cx).trim_end(), "- [ ] a");
}

#[gpui::test]
fn d14_task_and_link_round_trip(cx: &mut TestAppContext) {
    for src in [
        "- [ ] open\n- [x] done\n  - [ ] nested",
        "1. [x] first\n2. [ ] second",
        "see [docs](https://x.dev) and [t](https://u \"Title\")",
    ] {
        let (editor, cx) = open(cx, src);
        assert_eq!(source(&editor, cx).trim_end(), src, "round trip");
    }
    // D15: an unmodelled construct stays literal text and is escaped on save.
    let (editor, cx) = open(cx, "> [x] not a task");
    assert_eq!(source(&editor, cx).trim_end(), "> \\[x\\] not a task");
    {}
}

#[gpui::test]
fn d14_cmd_k_requests_popover_and_set_link_edits(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "hello world");
    let log = event_log(&editor, cx);
    // Add: select "world", Cmd/Ctrl+K, host calls set_link.
    editor.update(cx, |e, _| {
        let b = e.model.caret().unwrap().block;
        let _ = e.model.set_selection(BlockSelection::Text {
            anchor: BlockPosition::new(b, 6),
            head: BlockPosition::new(b, 11),
        });
    });
    keys(cx, &format!("{M}-k"));
    assert!(
        log.borrow()
            .iter()
            .any(|e| matches!(e, crate::BlockEditorEvent::EditLinkRequested { url: None }))
    );
    editor.update(cx, |e, cx| e.set_link(Some("https://a.dev"), cx));
    assert_eq!(
        source(&editor, cx).trim_end(),
        "hello [world](https://a.dev)"
    );
    // Edit: caret inside the link, Cmd/Ctrl+K reports the current url.
    caret_at(&editor, cx, 0, 8);
    keys(cx, &format!("{M}-k"));
    assert!(log.borrow().iter().any(|e| matches!(
        e,
        crate::BlockEditorEvent::EditLinkRequested { url: Some(u) } if u == "https://a.dev"
    )));
    editor.update(cx, |e, cx| e.set_link(Some("https://b.dev"), cx));
    assert_eq!(
        source(&editor, cx).trim_end(),
        "hello [world](https://b.dev)"
    );
    // Remove at caret, then undo is one step each.
    caret_at(&editor, cx, 0, 8);
    editor.update(cx, |e, cx| e.set_link(None, cx));
    assert_eq!(source(&editor, cx).trim_end(), "hello world");
    keys(cx, &format!("{M}-z"));
    assert_eq!(
        source(&editor, cx).trim_end(),
        "hello [world](https://b.dev)"
    );
    keys(cx, &format!("{M}-z"));
    assert_eq!(
        source(&editor, cx).trim_end(),
        "hello [world](https://a.dev)"
    );
}

#[gpui::test]
fn d14_toolbar_task_toggle(cx: &mut TestAppContext) {
    // The story's Task button runs `EditorCommand::ToggleTask`.
    let (editor, cx) = open(cx, "- a");
    caret_at(&editor, cx, 0, 1);
    editor.update(cx, |e, cx| {
        let _ = e.run(crate::EditorCommand::ToggleTask, cx);
    });
    assert_eq!(source(&editor, cx).trim_end(), "- [ ] a");
    editor.update(cx, |e, cx| {
        let _ = e.run(crate::EditorCommand::ToggleTask, cx);
    });
    assert_eq!(source(&editor, cx).trim_end(), "- a");
}

#[gpui::test]
fn d16_blockquote_exit(cx: &mut TestAppContext) {
    // Enter twice at the end leaves the quote; one undo step back.
    let (editor, cx) = open(cx, "> a");
    caret_at(&editor, cx, 0, 1);
    assert_eq!(src_after(&editor, cx, "enter enter", "x"), "> a\n\nx");
    keys(cx, &format!("{M}-z"));
    keys(cx, &format!("{M}-z"));
    assert_eq!(src_after(&editor, cx, "", "y"), "> a\n>\n> y");
    // In the middle: split around a new paragraph.
    let (editor, cx) = open(cx, "> a\n>\n> b");
    caret_at(&editor, cx, 0, 1);
    assert_eq!(
        src_after(&editor, cx, "enter enter", "x"),
        "> a\n\nx\n\n> b"
    );
    // A list in a quote: the list first, then the quote.
    let (editor, cx) = open(cx, "> - a");
    caret_at(&editor, cx, 0, 1);
    keys(cx, "enter enter");
    assert_eq!(src_after(&editor, cx, "", "q"), "> - a\n>\n> q");
    keys(cx, "backspace");
    assert_eq!(src_after(&editor, cx, "enter", "x"), "> - a\n\nx");
    // Backspace at the start of the first paragraph lifts it out.
    let (editor, cx) = open(cx, "> a\n>\n> b");
    caret_at(&editor, cx, 0, 0);
    assert_eq!(src_after(&editor, cx, "backspace", ""), "a\n\n> b");
    keys(cx, &format!("{M}-z"));
    assert_eq!(source(&editor, cx).trim_end(), "> a\n>\n> b");
    let (editor, cx) = open(cx, "> only");
    caret_at(&editor, cx, 0, 0);
    assert_eq!(src_after(&editor, cx, "backspace", ""), "only");
}

#[gpui::test]
fn d16_list_item_trailing_empty_paragraph(cx: &mut TestAppContext) {
    // Enter: up one level (an empty item of its own), then out.
    let (editor, cx) = open(cx, "- a\n  - b\n\n    c");
    caret_at(&editor, cx, 2, 1);
    keys(cx, "backspace");
    assert_eq!(src_after(&editor, cx, "enter", "x"), "- a\n  - b\n  - x");
    keys(cx, &format!("{M}-z"));
    keys(cx, &format!("{M}-z"));
    assert_eq!(
        source(&editor, cx).trim_end(),
        "- a\n  - b\n\n    c".replace("c", "").trim_end()
    );
    keys(cx, "enter enter");
    assert_eq!(src_after(&editor, cx, "", "y"), "- a\n  - b\n- y");
    // After leaving a code block in an item.
    let (editor, cx) = open(cx, "- a\n\n  ```\n  code\n  ```");
    caret_at(&editor, cx, 1, 4);
    keys(cx, "enter enter");
    assert_eq!(
        src_after(&editor, cx, "enter", "x"),
        "- a\n\n  ```\n  code\n  ```\n\n- x"
    );
    // Shift+Tab and Backspace lift it too, one undo step each.
    for k in ["shift-tab", "backspace"] {
        let (editor, cx) = open(cx, "- a\n\n  b");
        caret_at(&editor, cx, 1, 1);
        keys(cx, "backspace");
        let before = source(&editor, cx);
        assert_eq!(src_after(&editor, cx, k, "x"), "- a\n- x", "{k}");
        keys(cx, &format!("{M}-z"));
        keys(cx, &format!("{M}-z"));
        assert_eq!(source(&editor, cx), before, "{k}");
    }
}

#[gpui::test]
fn d19_backspace_at_heading_start_makes_a_paragraph_with_undo(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "intro\n\n## Title");
    caret_at(&editor, cx, 1, 0);
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "intro\n\nTitle");
    // Not a join: the paragraph stays separate and the caret stays put.
    assert_eq!(
        caret_text_and_kind(&editor, cx),
        ("Title".to_string(), Some(BlockKind::Paragraph))
    );
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "intro\n\n## Title");
    keys(cx, "M-shift-z");
    assert_eq!(source(&editor, cx), "intro\n\nTitle");
    // A second Backspace is now an ordinary join.
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "introTitle");
}

#[gpui::test]
fn d19_backspace_in_the_first_block_heading_keeps_marks(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "# Hello **bold** and *it* `c`\n\nnext");
    caret_at(&editor, cx, 0, 0);
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "Hello **bold** and *it* `c`\n\nnext");
    type_text(cx, "Z");
    assert_eq!(source(&editor, cx), "ZHello **bold** and *it* `c`\n\nnext");
    keys(cx, "M-z M-z");
    assert_eq!(source(&editor, cx), "# Hello **bold** and *it* `c`\n\nnext");
}

#[gpui::test]
fn d19_backspace_at_heading_start_inside_a_quote(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "> # H\n>\n> text");
    caret_at(&editor, cx, 0, 0);
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "> H\n>\n> text");
}

#[gpui::test]
fn d19_backspace_mid_heading_and_other_blocks_are_unchanged(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "## Title\n\ntext");
    caret_at(&editor, cx, 0, 3);
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "## Tile\n\ntext");
    // A paragraph at the start of the document: nothing happens.
    caret_at(&editor, cx, 1, 0);
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "## Tiletext");
    let (editor, cx) = open(cx, "plain");
    caret_at(&editor, cx, 0, 0);
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "plain");
    // A selection starting in a heading is an ordinary range delete.
    let (editor, cx) = open(cx, "# Head\n\nbody");
    select_in(&editor, cx, (0, 0), (0, 2));
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "# ad\n\nbody");
}

#[gpui::test]
fn d19_enter_in_an_empty_heading_makes_a_paragraph(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "");
    type_text(cx, "## ");
    assert_eq!(
        caret_text_and_kind(&editor, cx),
        (String::new(), Some(BlockKind::Heading { level: 2 }))
    );
    keys(cx, "enter");
    assert_eq!(
        caret_text_and_kind(&editor, cx),
        (String::new(), Some(BlockKind::Paragraph))
    );
    assert_eq!(leaf_kinds(&editor, cx).len(), 1);
    type_text(cx, "x");
    assert_eq!(source(&editor, cx), "x");
    // Undo restores the empty heading in one step.
    keys(cx, "M-z M-z");
    assert_eq!(
        caret_text_and_kind(&editor, cx),
        (String::new(), Some(BlockKind::Heading { level: 2 }))
    );
}

#[gpui::test]
fn d19_enter_in_an_empty_heading_between_blocks(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "a\n\n# \n\nb");
    let kinds = leaf_kinds(&editor, cx);
    assert_eq!(kinds.len(), 3, "{kinds:?}");
    caret_at(&editor, cx, 1, 0);
    keys(cx, "enter");
    let kinds = leaf_kinds(&editor, cx);
    assert_eq!(kinds.len(), 3, "{kinds:?}");
    assert_eq!(
        caret_text_and_kind(&editor, cx),
        (String::new(), Some(BlockKind::Paragraph))
    );
}

#[gpui::test]
fn d19_enter_in_a_non_empty_heading_is_unchanged(cx: &mut TestAppContext) {
    // End of a heading: a paragraph below.
    let (editor, cx) = open(cx, "# Title");
    caret_at(&editor, cx, 0, 5);
    keys(cx, "enter");
    assert_eq!(
        caret_text_and_kind(&editor, cx),
        (String::new(), Some(BlockKind::Paragraph))
    );
    type_text(cx, "body");
    assert_eq!(source(&editor, cx), "# Title\n\nbody");
    // Mid-heading: the tail becomes the next block, as before.
    let (editor, cx) = open(cx, "# Title");
    caret_at(&editor, cx, 0, 2);
    keys(cx, "enter");
    assert_eq!(source(&editor, cx).matches("Ti").count(), 1);
    assert_eq!(leaf_kinds(&editor, cx).len(), 2);
    // Start of a non-empty heading: an empty block above, heading stays.
    let (editor, cx) = open(cx, "# Title");
    caret_at(&editor, cx, 0, 0);
    keys(cx, "enter");
    assert_eq!(leaf_kinds(&editor, cx).len(), 2);
    assert!(
        source(&editor, cx).ends_with("# Title"),
        "{}",
        source(&editor, cx)
    );
}

#[gpui::test]
fn d19_normal_text_shortcut_through_the_key_path(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "# One *x*\n\n### Two\n\nthree");
    caret_at(&editor, cx, 0, 3);
    keys(cx, "M-alt-0");
    assert_eq!(source(&editor, cx), "One *x*\n\n### Two\n\nthree");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "# One *x*\n\n### Two\n\nthree");
    // On a paragraph: nothing to do, and no undo step is added.
    caret_at(&editor, cx, 2, 1);
    keys(cx, "M-alt-0");
    assert_eq!(source(&editor, cx), "# One *x*\n\n### Two\n\nthree");
    // Each block of a selection becomes a paragraph, in one undo step.
    select_in(&editor, cx, (0, 1), (2, 2));
    keys(cx, "M-alt-0");
    assert_eq!(source(&editor, cx), "One *x*\n\nTwo\n\nthree");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "# One *x*\n\n### Two\n\nthree");
}

#[gpui::test]
fn d19_normal_text_command_matches_the_shortcut(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "- ## in a list\n\n> ## quoted");
    select_in(&editor, cx, (0, 0), (1, 3));
    editor.update(cx, |e, cx| {
        e.run(crate::EditorCommand::SetBlockKind(BlockKind::Paragraph), cx)
            .unwrap();
    });
    assert_eq!(source(&editor, cx), "- in a list\n\n> quoted");
}

#[gpui::test]
fn d19_all_levels_backspace_at_start_and_when_emptied(cx: &mut TestAppContext) {
    for level in 1..=6u8 {
        let l = level as usize;
        // (a) Backspace at offset 0 of a non-empty heading.
        let (editor, cx) = open(cx, &format!("{}\n\nafter", heading_src(l, "Title")));
        caret_at(&editor, cx, 0, 0);
        keys(cx, "backspace");
        assert_eq!(source(&editor, cx), "Title\n\nafter", "level {level}");
        keys(cx, "M-z");
        assert_eq!(
            source(&editor, cx),
            format!("{}\n\nafter", heading_src(l, "Title"))
        );

        // (b) One character left: Backspace empties it into a paragraph, one undo step.
        let (editor, cx) = open(cx, &format!("{}\n\nafter", heading_src(l, "X")));
        caret_at(&editor, cx, 0, 1);
        keys(cx, "backspace");
        assert_eq!(
            caret_text_and_kind(&editor, cx),
            (String::new(), Some(BlockKind::Paragraph)),
            "level {level}"
        );
        keys(cx, "M-z");
        assert_eq!(
            caret_text_and_kind(&editor, cx),
            ("X".to_string(), Some(BlockKind::Heading { level })),
            "level {level}"
        );

        // Delete (forward) that empties it, and a selection delete, do the same.
        let (editor, cx) = open(cx, &format!("{}\n\nafter", heading_src(l, "X")));
        caret_at(&editor, cx, 0, 0);
        keys(cx, "backspace");
        // (offset 0 with text: paragraph with "X"; now Delete the char.)
        keys(cx, "delete");
        assert_eq!(
            caret_text_and_kind(&editor, cx),
            (String::new(), Some(BlockKind::Paragraph))
        );
        let (editor, cx) = open(cx, &format!("{}\n\nafter", heading_src(l, "Word")));
        caret_at(&editor, cx, 0, 0);
        keys(cx, "delete delete delete");
        assert_eq!(
            caret_text_and_kind(&editor, cx),
            ("d".to_string(), Some(BlockKind::Heading { level })),
            "level {level}"
        );
        keys(cx, "delete");
        assert_eq!(
            caret_text_and_kind(&editor, cx),
            (String::new(), Some(BlockKind::Paragraph)),
            "level {level}"
        );
        let (editor, cx) = open(cx, &format!("{}\n\nafter", heading_src(l, "Word")));
        select_in(&editor, cx, (0, 0), (0, 4));
        keys(cx, "backspace");
        assert_eq!(
            caret_text_and_kind(&editor, cx),
            (String::new(), Some(BlockKind::Paragraph)),
            "level {level}"
        );
        keys(cx, "M-z");
        assert_eq!(
            source(&editor, cx),
            format!("{}\n\nafter", heading_src(l, "Word"))
        );

        // (c) Enter in an empty heading, all levels, typed through the rule.
        let (editor, cx) = open(cx, "");
        type_text(cx, &format!("{} ", "#".repeat(l)));
        assert_eq!(
            caret_text_and_kind(&editor, cx),
            (String::new(), Some(BlockKind::Heading { level }))
        );
        keys(cx, "enter");
        assert_eq!(
            caret_text_and_kind(&editor, cx),
            (String::new(), Some(BlockKind::Paragraph)),
            "level {level}"
        );
        assert_eq!(leaf_kinds(&editor, cx).len(), 1);
    }
}

#[gpui::test]
fn d19_typing_a_heading_then_backspacing_through_exits_heading_mode(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "");
    type_text(cx, "# ");
    type_text(cx, "Hi");
    keys(cx, "backspace");
    assert_eq!(
        caret_text_and_kind(&editor, cx),
        ("H".to_string(), Some(BlockKind::Heading { level: 1 }))
    );
    keys(cx, "backspace");
    assert_eq!(
        caret_text_and_kind(&editor, cx),
        (String::new(), Some(BlockKind::Paragraph))
    );
    type_text(cx, "plain");
    assert_eq!(source(&editor, cx), "plain");
    // A run of Backspaces is one undo step (as ever), and it also restores
    // the heading level: the level change is part of the emptying edit.
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "# Hi");
}

#[gpui::test]
fn word_delete_in_a_paragraph_coalesces_and_undoes(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "hello brave world");
    caret_at(&editor, cx, 0, 11);
    keys(cx, &format!("{WD}-backspace"));
    assert_eq!(source(&editor, cx), "hello  world");
    caret_at(&editor, cx, 0, 6);
    // The caret move breaks coalescing: a separate undo step.
    keys(cx, &format!("{WD}-delete"));
    assert_eq!(source(&editor, cx), "hello ");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "hello  world");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "hello brave world");
}

#[gpui::test]
fn consecutive_word_deletes_are_one_undo_step(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "one two three four");
    caret_at(&editor, cx, 0, 13);
    keys(cx, &format!("{WD}-backspace {WD}-backspace"));
    assert_eq!(source(&editor, cx), "one  four");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "one two three four");
}

#[gpui::test]
fn line_deletes_are_their_own_undo_step(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "alpha beta gamma");
    caret_at(&editor, cx, 0, 10);
    act(cx, crate::state::DeleteToLineStart);
    assert_eq!(source(&editor, cx), " gamma");
    act(cx, crate::state::DeleteToLineEnd);
    assert_eq!(source(&editor, cx), "");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), " gamma");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "alpha beta gamma");
}

/// At a block's start, word and line deletes are a plain Backspace (join,
/// lift, heading to paragraph), and Delete-forward at the end a plain Delete.
#[gpui::test]
fn at_block_edges_the_shortcuts_are_plain_backspace_and_delete(cx: &mut TestAppContext) {
    let cases: [(&str, usize, usize, bool); 6] = [
        ("one\n\ntwo", 1, 0, false),
        ("# Title", 0, 0, false),
        ("intro\n\n## Title", 1, 0, false),
        ("- a\n- b", 1, 0, false),
        ("> quoted\n\nafter", 0, 0, false),
        ("one\n\ntwo", 0, 3, true),
    ];
    for (src, leaf, off, forward) in cases {
        let plain = {
            let (editor, cx) = open(cx, src);
            caret_at(&editor, cx, leaf, off);
            keys(cx, if forward { "delete" } else { "backspace" });
            source(&editor, cx)
        };
        assert_ne!(plain, src);
        for run in 0..2 {
            let (editor, cx) = open(cx, src);
            caret_at(&editor, cx, leaf, off);
            match (run, forward) {
                (0, false) => keys(cx, &format!("{WD}-backspace")),
                (0, true) => keys(cx, &format!("{WD}-delete")),
                (_, false) => act(cx, crate::state::DeleteToLineStart),
                (_, true) => act(cx, crate::state::DeleteToLineEnd),
            }
            assert_eq!(source(&editor, cx), plain, "{src:?} run {run}");
        }
    }
}

#[gpui::test]
fn word_and_line_deletes_inside_headings_lists_and_quotes(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "# Hello world");
    caret_at(&editor, cx, 0, 6);
    act(cx, crate::state::DeleteToLineStart);
    assert_eq!(source(&editor, cx), "# world");

    let (editor, cx) = open(cx, "- one two three\n- next");
    caret_at(&editor, cx, 0, 7);
    keys(cx, &format!("{WD}-backspace"));
    assert_eq!(source(&editor, cx), "- one  three\n- next");
    act(cx, crate::state::DeleteToLineEnd);
    assert_eq!(source(&editor, cx), "- one \n- next");

    let (editor, cx) = open(cx, "> one two\n\nafter");
    caret_at(&editor, cx, 0, 4);
    act(cx, crate::state::DeleteToLineStart);
    assert_eq!(source(&editor, cx), "> two\n\nafter");
    keys(cx, &format!("{WD}-delete"));
    assert_eq!(caret_pos(&editor, cx), (0, 0));
}

#[gpui::test]
fn line_deletes_follow_the_visual_line(cx: &mut TestAppContext) {
    let long = "word ".repeat(60);
    let long = long.trim_end();
    let (editor, cx) = open(cx, long);
    caret_at(&editor, cx, 0, 0);
    keys(cx, "end");
    let (_, first_end) = caret_pos(&editor, cx);
    assert!(first_end > 0 && first_end < long.len());
    let at = first_end + 12;
    caret_at(&editor, cx, 0, at);
    act(cx, crate::state::DeleteToLineStart);
    let after = source(&editor, cx);
    let removed = long.len() - after.len();
    assert!(removed > 0 && removed <= 13, "removed {removed}");
    assert!(after.starts_with(&long[..first_end]));
    assert_eq!(&after[at - removed..], &long[at..]);

    let (editor, cx) = open(cx, long);
    caret_at(&editor, cx, 0, 3);
    act(cx, crate::state::DeleteToLineEnd);
    let after = source(&editor, cx);
    assert!(after.starts_with("wor"));
    assert!(
        after.len() > long.len() / 2,
        "only the first visual line goes"
    );
}

/// D21 review: word deletes coalesce with each other, never with plain
/// Backspace / Delete.
#[gpui::test]
fn word_deletes_do_not_coalesce_with_plain_deletes(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "one two three four");
    caret_at(&editor, cx, 0, 18);
    keys(
        cx,
        &format!("backspace {WD}-backspace {WD}-backspace backspace"),
    );
    assert_eq!(source(&editor, cx), "one two");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "one two ");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "one two three fou");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "one two three four");

    let (editor, cx) = open(cx, "one two three");
    caret_at(&editor, cx, 0, 0);
    keys(cx, &format!("delete {WD}-delete"));
    assert_eq!(source(&editor, cx), " two three");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "ne two three");
}

#[gpui::test]
fn text_blocks_have_no_drag_handle(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "first\n\n- item\n\n> quote\n\n# head");
    for b in top_bounds(&editor, cx) {
        let at = gpui::point(b.left() - px(4.), b.center().y);
        assert!(editor.read_with(cx, |e, _| e.drag_handle_at(at).is_none()));
        let inside = gpui::point(b.left() + px(2.), b.center().y);
        cx.simulate_mouse_down(inside, MouseButton::Left, Modifiers::none());
        let far = gpui::point(inside.x, inside.y + px(60.));
        cx.simulate_mouse_move(far, Some(MouseButton::Left), Modifiers::none());
        cx.simulate_mouse_up(far, MouseButton::Left, Modifiers::none());
        draw(cx);
        assert!(editor.read_with(cx, |e, _| e.block_drag.is_none() && !e.grip_hover));
        assert_eq!(source(&editor, cx), "first\n\n- item\n\n> quote\n\n# head");
    }
}

#[gpui::test]
fn insert_line_at_start_opens_a_line_above_the_body(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "first\n\nsecond");
    editor.update(cx, |e, cx| assert!(e.insert_line_at_start(cx)));
    draw(cx);
    // The new line is a blank line between the title's H1 and the body.
    assert_eq!(source(&editor, cx), "\n\nfirst\n\nsecond");
    let (caret, first) = editor.read_with(cx, |e, _| {
        (
            e.model().caret().unwrap(),
            e.model().document().leaves().next().unwrap().id(),
        )
    });
    assert_eq!(caret.block, first, "the caret is on the new first line");

    type_text(cx, "intro");
    assert_eq!(source(&editor, cx), "intro\n\nfirst\n\nsecond");
}

#[gpui::test]
fn insert_line_at_start_reuses_an_empty_first_line(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "");
    let leaves = editor.read_with(cx, |e, _| e.model().document().leaves().count());
    editor.update(cx, |e, cx| assert!(e.insert_line_at_start(cx)));
    draw(cx);
    assert_eq!(
        editor.read_with(cx, |e, _| e.model().document().leaves().count()),
        leaves,
        "no second empty line is stacked"
    );
    type_text(cx, "intro");
    assert_eq!(source(&editor, cx), "intro");
}

fn events(
    editor: &Entity<BlockEditorState>,
    cx: &mut VisualTestContext,
) -> std::rc::Rc<std::cell::RefCell<usize>> {
    let count = std::rc::Rc::new(std::cell::RefCell::new(0));
    let c = count.clone();
    cx.update(|_, cx| {
        cx.subscribe(editor, move |_, event: &crate::BlockEditorEvent, _| {
            if matches!(event, crate::BlockEditorEvent::Changed { .. }) {
                *c.borrow_mut() += 1;
            }
        })
        .detach();
    });
    count
}

fn src_after(
    editor: &Entity<BlockEditorState>,
    cx: &mut VisualTestContext,
    ks: &str,
    typed: &str,
) -> String {
    if !ks.is_empty() {
        keys(cx, ks);
    }
    ime_type(editor, cx, typed);
    source(editor, cx).trim_end().to_string()
}

fn leaf_kinds(editor: &Entity<BlockEditorState>, cx: &VisualTestContext) -> Vec<String> {
    editor.read_with(cx, |e, _| {
        e.model()
            .document()
            .leaves()
            .map(|l| format!("{:?}", l.kind()))
            .collect()
    })
}

fn heading_src(level: usize, text: &str) -> String {
    format!("{} {text}", "#".repeat(level))
}
