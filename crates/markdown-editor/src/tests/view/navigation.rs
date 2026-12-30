//! Caret movement, scrolling and culling navigation.

use super::*;

#[gpui::test]
fn arrows_cross_blocks_and_vertical_uses_frame(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "# Title\n\n- one\n- two\n\n1. first");
    caret_at(&editor, cx, 0, 5);
    keys(cx, "end right");
    let (leaf, offset) = editor.read_with(cx, |e, _| {
        let caret = e.model().caret().unwrap();
        let ix = e
            .model()
            .document()
            .leaves()
            .position(|l| l.id() == caret.block)
            .unwrap();
        (ix, caret.offset)
    });
    assert_eq!((leaf, offset), (1, 0));
    keys(cx, "down down");
    let kind = editor.read_with(cx, |e, _| e.model().document().leaves().count());
    assert_eq!(kind, 4);
    let at = editor.read_with(cx, |e, _| {
        let caret = e.model().caret().unwrap();
        e.model()
            .document()
            .leaves()
            .position(|l| l.id() == caret.block)
    });
    assert_eq!(at, Some(3), "down twice from `one` lands in `first`");
    keys(cx, "up");
    let at = editor.read_with(cx, |e, _| {
        let caret = e.model().caret().unwrap();
        e.model()
            .document()
            .leaves()
            .position(|l| l.id() == caret.block)
    });
    assert_eq!(at, Some(2));
}

#[gpui::test]
fn ctrl_home_and_end_jump_to_the_document_edges(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "one\n\ntwo\n\nthree");
    caret_at(&editor, cx, 1, 1);
    keys(cx, "M-end");
    let caret = |editor: &Entity<BlockEditorState>, cx: &mut VisualTestContext| {
        editor.read_with(cx, |e, _| {
            let c = e.model().caret().unwrap();
            let ix = e
                .model()
                .document()
                .leaves()
                .position(|l| l.id() == c.block);
            (ix, c.offset)
        })
    };
    assert_eq!(caret(&editor, cx), (Some(2), 5));
    keys(cx, "M-home");
    assert_eq!(caret(&editor, cx), (Some(0), 0));
    keys(cx, "M-shift-end");
    editor.read_with(cx, |e, _| {
        assert!(
            matches!(e.selection(), BlockSelection::Text { anchor, head } if anchor != head),
            "extends to the end"
        );
    });
    type_text(cx, "X");
    assert_eq!(source(&editor, cx), "X");
}

#[gpui::test]
fn arrows_collapse_whole_block_selection(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "one\n\ntwo\n\nthree");
    editor.update(cx, |e, cx| {
        let ids: Vec<_> = e
            .model()
            .document()
            .root()
            .children()
            .map(|b| b.id())
            .collect();
        e.set_selection(
            BlockSelection::Blocks {
                anchor: ids[0],
                head: ids[1],
            },
            cx,
        )
        .unwrap();
    });
    keys(cx, "right");
    let caret = editor.read_with(cx, |e, _| {
        let c = e.model().caret().unwrap();
        let ix = e
            .model()
            .document()
            .leaves()
            .position(|l| l.id() == c.block);
        (ix, c.offset)
    });
    assert_eq!(caret, (Some(1), 3));
}

#[gpui::test]
fn readonly_blocks_edits_but_not_navigation(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "ab\n\ncd");
    editor.update(cx, |e, cx| e.set_readonly(true, cx));
    caret_at(&editor, cx, 0, 2);
    type_text(cx, "x");
    keys(cx, "backspace enter M-b");
    cx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            e.replace_and_mark_text_in_range(None, "n", None, window, cx)
        })
    });
    assert_eq!(source(&editor, cx), "ab\n\ncd");
    keys(cx, "right");
    let ix = editor.read_with(cx, |e, _| {
        let c = e.model().caret().unwrap();
        e.model()
            .document()
            .leaves()
            .position(|l| l.id() == c.block)
    });
    assert_eq!(ix, Some(1));
}

#[gpui::test]
fn a_selection_is_all_any_delete_shortcut_removes(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "hello world");
    for run in 0..4 {
        editor.update(cx, |e, cx| {
            let id = e.model().document().leaves().next().unwrap().id();
            e.set_selection(
                BlockSelection::Text {
                    anchor: BlockPosition::new(id, 2),
                    head: BlockPosition::new(id, 4),
                },
                cx,
            )
            .unwrap();
        });
        match run {
            0 => keys(cx, &format!("{WD}-backspace")),
            1 => keys(cx, &format!("{WD}-delete")),
            2 => act(cx, crate::state::DeleteToLineStart),
            _ => act(cx, crate::state::DeleteToLineEnd),
        }
        assert_eq!(source(&editor, cx), "heo world");
        keys(cx, "M-z");
        assert_eq!(source(&editor, cx), "hello world");
    }
}

#[gpui::test]
fn paragraph_motion_goes_to_block_edges(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "ab\n\ncd");
    caret_at(&editor, cx, 0, 1);
    act(cx, crate::state::MoveParagraphEnd);
    assert_eq!(caret_pos(&editor, cx), (0, 2));
    act(cx, crate::state::MoveParagraphEnd);
    assert_eq!(caret_pos(&editor, cx), (1, 2));
    act(cx, crate::state::MoveParagraphStart);
    assert_eq!(caret_pos(&editor, cx), (1, 0));
    act(cx, crate::state::MoveParagraphStart);
    assert_eq!(caret_pos(&editor, cx), (0, 0));
    act(cx, crate::state::SelectParagraphEnd);
    editor.read_with(cx, |e, _| match e.selection() {
        BlockSelection::Text { anchor, head } => {
            assert_eq!((anchor.offset, head.offset), (0, 2));
        }
        other => panic!("{other:?}"),
    });
}

#[gpui::test]
fn existing_home_end_bindings_cover_line_motion(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "one two");
    caret_at(&editor, cx, 0, 3);
    keys(cx, "shift-end");
    editor.read_with(cx, |e, _| match e.selection() {
        BlockSelection::Text { anchor, head } => {
            assert_eq!((anchor.offset, head.offset), (3, 7));
        }
        other => panic!("{other:?}"),
    });
    keys(cx, "home");
    assert_eq!(caret_pos(&editor, cx), (0, 0));
}

#[cfg(not(target_os = "macos"))]
#[gpui::test]
fn ctrl_up_and_down_move_by_paragraph(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "ab\n\ncd");
    caret_at(&editor, cx, 0, 1);
    keys(cx, "ctrl-down ctrl-down");
    assert_eq!(caret_pos(&editor, cx), (1, 2));
    keys(cx, "ctrl-up");
    assert_eq!(caret_pos(&editor, cx), (1, 0));
    keys(cx, "ctrl-shift-up");
    assert_eq!(caret_pos(&editor, cx), (0, 0));
    editor.read_with(cx, |e, _| match e.selection() {
        BlockSelection::Text { anchor, head } => assert_ne!(anchor, head),
        other => panic!("{other:?}"),
    });
}
