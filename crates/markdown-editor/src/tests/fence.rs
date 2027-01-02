//! Editing the revealed code fence: language via the opening line, and
//! deleting the fence turning the block back into plain Markdown.

use gpui::{Entity, Modifiers, MouseButton, TestAppContext, VisualTestContext, px};

use super::support::*;
use crate::{BlockEditorState, BlockKind, BlockSelection};

const NOTE: &str = "text\n\n```rust\nlet x = 1;\n```";

#[gpui::test]
fn up_on_the_first_code_line_edits_the_language(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    caret_in(cx, &editor, 1, 0);
    keys(cx, "up");
    assert!(
        editor.read_with(cx, |e, _| e.fence_edit().is_some()),
        "Up enters the opening fence"
    );

    // Deleting the identifier and typing a new one changes nothing until the
    // fence is committed.
    keys(cx, "backspace backspace backspace backspace");
    cx.simulate_input("bash");
    draw(cx);
    assert_eq!(source(&editor, cx), NOTE, "the document waits for commit");

    keys(cx, "down");
    assert!(
        editor.read_with(cx, |e, _| e.fence_edit().is_none()),
        "Down leaves the fence"
    );
    assert_eq!(source(&editor, cx), "text\n\n```bash\nlet x = 1;\n```");
}

#[gpui::test]
fn the_opening_fence_hides_the_info_string_meta(cx: &mut TestAppContext) {
    const SNIPPET: &str = "```sh 01J8Z6Q3M2X4C9V7B1N0R5T8YD\necho hi\n```";
    let (editor, cx) = open(cx, SNIPPET);
    let id = editor.read_with(cx, |e, _| {
        e.model().document().leaves().next().unwrap().id()
    });
    let shown = editor.read_with(cx, |e, _| {
        e.fence_display(id, crate::fence::FenceLine::Opening)
    });
    assert_eq!(
        shown,
        Some(("```sh".to_string(), None)),
        "the revealed fence shows the language, not the snippet id"
    );

    caret_in(cx, &editor, 0, 0);
    keys(cx, "up");
    let edit = editor.read_with(cx, |e, _| e.fence_edit().unwrap().text.clone());
    assert_eq!(edit, "```sh", "the id is not part of the editable line");
    keys(cx, "down");
    assert_eq!(
        source(&editor, cx),
        SNIPPET,
        "committing an unchanged language keeps the snippet id"
    );
}

#[gpui::test]
fn the_opening_fence_hides_the_key_value_meta(cx: &mut TestAppContext) {
    const SNIPPET: &str = "```sh id=01J8Z6Q3M2X4C9V7B1N0R5T8YD file=src/main.rs\necho hi\n```";
    let (editor, cx) = open(cx, SNIPPET);
    let id = editor.read_with(cx, |e, _| {
        e.model().document().leaves().next().unwrap().id()
    });
    let shown = editor.read_with(cx, |e, _| {
        e.fence_display(id, crate::fence::FenceLine::Opening)
    });
    assert_eq!(
        shown,
        Some(("```sh".to_string(), None)),
        "the revealed fence shows the language, not the meta tokens"
    );

    caret_in(cx, &editor, 0, 0);
    keys(cx, "up");
    let edit = editor.read_with(cx, |e, _| e.fence_edit().unwrap().text.clone());
    assert_eq!(
        edit, "```sh",
        "the meta tokens are not part of the editable line"
    );
    keys(cx, "down");
    assert_eq!(
        source(&editor, cx),
        SNIPPET,
        "committing an unchanged language keeps the meta tokens"
    );
}

#[gpui::test]
fn clicking_a_fence_line_edits_it(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    caret_in(cx, &editor, 1, 0);
    let fence = cx.debug_bounds("code-fence-open").expect("fence shown");
    cx.simulate_mouse_down(fence.center(), MouseButton::Left, Modifiers::none());
    draw(cx);
    assert!(editor.read_with(cx, |e, _| e.fence_edit().is_some()));

    cx.simulate_input("y");
    draw(cx);
    keys(cx, "escape");
    assert_eq!(source(&editor, cx), "text\n\n```rusty\nlet x = 1;\n```");
}

#[gpui::test]
fn removing_the_opening_fence_undoes_the_code_block(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    caret_in(cx, &editor, 1, 0);
    keys(cx, "up");
    // Backspace through "```rust".
    keys(
        cx,
        "backspace backspace backspace backspace backspace backspace backspace",
    );
    keys(cx, "down");

    let first = editor.read_with(cx, |e, _| {
        e.model().document().leaves().next().unwrap().kind()
    });
    assert_eq!(first, BlockKind::Paragraph, "the block is text again");
    let text = source(&editor, cx);
    assert!(text.contains("let x = 1;"), "{text}");
    assert!(!text.contains("```rust"), "{text}");

    // One undo brings the code block and its fence back.
    editor.update(cx, |e, cx| e.undo(cx));
    draw(cx);
    assert_eq!(source(&editor, cx), NOTE);
}

#[gpui::test]
fn a_rendered_code_block_puts_its_language_label_on_the_first_line(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "text\n\n```bash\necho hi\n```");
    // The caret is in the paragraph, so the block renders (not revealed).
    let block = cx
        .debug_bounds("code-block")
        .expect("the block is rendered");
    let code = editor.read_with(cx, |e, _| e.frame.borrow().leaves[1].bounds());
    assert!(block.top() <= code.top(), "the code sits inside the block");
    let room = code.top() - block.top();

    // Revealed (source) mode draws plain lines: no code surface and no
    // language label, and the code keeps its caret geometry.
    caret_in(cx, &editor, 1, 0);
    let laid_out = editor.read_with(cx, |e, _| {
        let id = e.model().document().leaves().nth(1).unwrap().id();
        e.frame.borrow().leaf(id).is_some()
    });
    assert!(laid_out, "the source lines still report caret geometry");

    // A block without a language has the same room above the code: the
    // language label sits on the first code line instead of above it.
    let (plain, cx) = open(cx, "text\n\n```\ncode\n```");
    let plain_block = cx
        .debug_bounds("code-block")
        .expect("the block is rendered");
    let plain_code = plain.read_with(cx, |e, _| e.frame.borrow().leaves[1].bounds());
    let plain_room = plain_code.top() - plain_block.top();
    assert_eq!(
        room, plain_room,
        "the language label adds no room above the code: {room:?} against {plain_room:?}"
    );
}

#[gpui::test]
fn backspace_removes_the_empty_line_below_a_code_block(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "```\ncode\n```\n\n");
    assert_eq!(source(&editor, cx), "```\ncode\n```\n\n");
    caret_in(cx, &editor, 1, 0);
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "```\ncode\n```");
    assert!(
        editor.read_with(cx, |e, _| e
            .fence_edit()
            .is_some_and(|edit| edit.line == crate::fence::FenceLine::Closing)),
        "the caret lands on the closing fence line, not inside the code"
    );
}

#[gpui::test]
fn moving_vertically_into_a_code_block_lands_on_its_fence(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "above\n\n```\ncode\n```\n\nbelow");
    // Up from the paragraph below lands on the closing fence, then the code.
    caret_in(cx, &editor, 2, 0);
    keys(cx, "up");
    assert!(
        editor.read_with(cx, |e, _| e
            .fence_edit()
            .is_some_and(|edit| edit.line == crate::fence::FenceLine::Closing)),
        "Up from below the code block skips into the code instead of its fence"
    );
    keys(cx, "up");
    assert!(
        editor.read_with(cx, |e, _| e.fence_edit().is_none()),
        "Up from the closing fence enters the code"
    );

    // Down from the paragraph above lands on the opening fence, then the code.
    caret_in(cx, &editor, 0, 0);
    keys(cx, "down");
    assert!(
        editor.read_with(cx, |e, _| e
            .fence_edit()
            .is_some_and(|edit| edit.line == crate::fence::FenceLine::Opening)),
        "Down from above the code block skips into the code instead of its fence"
    );
    keys(cx, "down");
    assert!(
        editor.read_with(cx, |e, _| e.fence_edit().is_none()),
        "Down from the opening fence enters the code"
    );
}

#[gpui::test]
fn horizontal_motion_leaves_a_fence_at_its_edges(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "above\n\n```\ncode\n```\n\nbelow");
    caret_in(cx, &editor, 1, 4);
    keys(cx, "down");
    assert!(editor.read_with(cx, |e, _| e.fence_edit().is_some()));
    keys(cx, "right");
    assert_eq!(
        caret_leaf_offset(&editor, cx),
        (2, 0),
        "Right at the end of the closing fence did not leave the block"
    );
    assert!(editor.read_with(cx, |e, _| e.fence_edit().is_none()));

    caret_in(cx, &editor, 1, 0);
    keys(cx, "up home left");
    assert_eq!(
        caret_leaf_offset(&editor, cx),
        (0, 5),
        "Left at the start of the opening fence did not leave the block"
    );
    assert!(editor.read_with(cx, |e, _| e.fence_edit().is_none()));

    // From the code body: Left enters the opening fence line, Right enters
    // the closing fence line, both as the adjacent source lines.
    caret_in(cx, &editor, 1, 0);
    keys(cx, "left");
    assert!(editor.read_with(cx, |e, _| {
        e.fence_edit()
            .is_some_and(|edit| edit.line == crate::fence::FenceLine::Opening)
    }));
    caret_in(cx, &editor, 1, 4);
    keys(cx, "right");
    assert!(
        editor.read_with(cx, |e, _| e.fence_edit().is_some_and(|edit| edit.line
            == crate::fence::FenceLine::Closing
            && edit.caret == 0))
    );
}

fn caret_leaf_offset(editor: &Entity<BlockEditorState>, cx: &VisualTestContext) -> (usize, usize) {
    editor.read_with(cx, |e, _| {
        let caret = e.model().caret().unwrap();
        let leaf = e
            .model()
            .document()
            .leaves()
            .position(|block| block.id() == caret.block)
            .unwrap();
        (leaf, caret.offset)
    })
}

const PRIMARY: &str = if cfg!(target_os = "macos") {
    "cmd"
} else {
    "ctrl"
};

#[gpui::test]
fn select_all_selects_a_code_block_source_fences_included(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    caret_in(cx, &editor, 1, 4);
    keys(cx, &format!("{PRIMARY}-a"));

    let selection = editor.read_with(cx, |e, _| e.selection().clone());
    assert!(
        matches!(selection, BlockSelection::Blocks { anchor, head } if anchor == head),
        "Ctrl+A inside a code block selects the block, got {selection:?}"
    );
    assert!(
        cx.debug_bounds("code-fence-open").is_some(),
        "the selected block keeps its source (fences) visible"
    );

    // Copy takes the whole Markdown, backticks included.
    keys(cx, &format!("{PRIMARY}-c"));
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("```rust\nlet x = 1;\n```"));

    // Backspace removes the block with its fences; one undo restores it.
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "text");
    keys(cx, &format!("{PRIMARY}-z"));
    assert_eq!(source(&editor, cx), NOTE);
}

#[gpui::test]
fn dragging_from_the_closing_fence_selects_the_whole_source(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    caret_in(cx, &editor, 1, 4);
    let open = cx.debug_bounds("code-fence-open").expect("opening fence");
    let close = cx.debug_bounds("code-fence-close").expect("closing fence");

    // Press at the bottom, drag all the way up past the opening fence.
    cx.simulate_mouse_down(close.center(), MouseButton::Left, Modifiers::none());
    draw(cx);
    assert!(
        editor.read_with(cx, |e, _| e.fence_edit().is_some()),
        "the press starts in the closing fence"
    );
    cx.simulate_mouse_move(open.center(), Some(MouseButton::Left), Modifiers::none());
    draw(cx);
    let selection = editor.read_with(cx, |e, _| e.selection().clone());
    assert!(
        matches!(selection, BlockSelection::Blocks { anchor, head } if anchor == head),
        "the drag selects the whole source block, got {selection:?}"
    );
    assert!(
        editor.read_with(cx, |e, _| e.fence_edit().is_none()),
        "the fence edit is committed by the drag"
    );
    assert!(cx.debug_bounds("code-fence-open").is_some());

    // The selection copies the backticks with it.
    cx.simulate_mouse_up(open.center(), MouseButton::Left, Modifiers::none());
    keys(cx, &format!("{PRIMARY}-c"));
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    assert_eq!(copied.as_deref(), Some("```rust\nlet x = 1;\n```"));
}

#[gpui::test]
fn a_second_select_all_widens_to_the_whole_document(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    caret_in(cx, &editor, 1, 4);
    keys(cx, &format!("{PRIMARY}-a"));
    keys(cx, &format!("{PRIMARY}-a"));
    let selection = editor.read_with(cx, |e, _| e.selection().clone());
    assert!(
        matches!(selection, BlockSelection::Text { .. }),
        "the second press selects the document, got {selection:?}"
    );
}

#[gpui::test]
fn shift_click_on_a_fence_selects_the_whole_block(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    caret_in(cx, &editor, 1, 0);
    let fence = cx.debug_bounds("code-fence-open").expect("fence shown");
    cx.simulate_mouse_down(
        fence.center(),
        MouseButton::Left,
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    draw(cx);
    let selection = editor.read_with(cx, |e, _| e.selection().clone());
    assert!(
        matches!(selection, BlockSelection::Blocks { anchor, head } if anchor == head),
        "Shift+click selects the source block, got {selection:?}"
    );
    assert!(cx.debug_bounds("code-fence-open").is_some());
}

#[gpui::test]
fn enter_on_the_opening_fence_inserts_a_paragraph_above(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    caret_in(cx, &editor, 1, 0);
    keys(cx, "up");
    assert!(
        editor.read_with(cx, |e, _| e.fence_edit().is_some()),
        "Up enters the opening fence"
    );

    keys(cx, "enter");
    assert_eq!(
        source(&editor, cx),
        "text\n\n\n\n```rust\nlet x = 1;\n```",
        "the block moved down, an empty paragraph is above it"
    );
    let caret = editor.read_with(cx, |e, _| e.model().caret().unwrap());
    assert_eq!(caret.offset, 0, "the caret is in the new paragraph");
    assert_eq!(
        editor.read_with(cx, |e, _| e.model().document().leaves().count()),
        3,
        "the paragraph is a block of its own"
    );

    // One undo takes the paragraph away again.
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), NOTE);
}

#[gpui::test]
fn enter_on_the_closing_fence_leaves_the_block_below(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    caret_in(cx, &editor, 1, 10);
    keys(cx, "down");
    assert!(
        editor.read_with(cx, |e, _| e.fence_edit().is_some()),
        "Down enters the closing fence"
    );

    keys(cx, "enter");
    assert_eq!(
        source(&editor, cx),
        "text\n\n```rust\nlet x = 1;\n```\n\n",
        "the caret left the block, an empty paragraph follows it"
    );
    let caret = editor.read_with(cx, |e, _| e.model().caret().unwrap());
    assert_eq!(caret.offset, 0, "the caret is in the new paragraph");

    // Typing lands in that paragraph, not in the code.
    type_text(cx, "after");
    assert_eq!(
        source(&editor, cx),
        "text\n\n```rust\nlet x = 1;\n```\n\nafter"
    );

    // One undo takes the paragraph away again.
    keys(cx, "M-z");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), NOTE);
}

#[gpui::test]
fn a_selected_code_block_is_one_band_over_fences_and_code(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    caret_in(cx, &editor, 1, 4);
    keys(cx, &format!("{PRIMARY}-a"));
    draw(cx);

    let open = cx.debug_bounds("code-fence-open").expect("opening fence");
    let close = cx.debug_bounds("code-fence-close").expect("closing fence");
    let block = cx
        .debug_bounds("code-fence-block")
        .expect("the selected block");
    assert!(
        block.top() <= open.top() + px(1.) && block.bottom() >= close.bottom() - px(1.),
        "the band covers the fences and the code between them: {block:?}"
    );
    assert!(
        block.left() <= open.left() + px(1.) && block.right() >= open.right() - px(1.),
        "the band spans the block's width: {block:?}"
    );
}
