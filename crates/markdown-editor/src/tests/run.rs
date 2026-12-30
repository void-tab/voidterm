//! The editor's quickshell blocks: the marker, and the commit of a session.

use gpui::TestAppContext;

use super::support::*;
use crate::BlockId;

const NOTE: &str = "text\n\n```sh\nnmap -sC\n```";

/// The command block of the note, the one the caret can be in.
fn command_block(
    editor: &gpui::Entity<crate::BlockEditorState>,
    cx: &gpui::VisualTestContext,
) -> BlockId {
    editor.read_with(cx, |e, _| {
        e.model()
            .document()
            .leaves()
            .nth(1)
            .expect("the command block")
            .id()
    })
}

#[gpui::test]
fn the_caret_names_the_code_block_it_is_in(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    caret_in(cx, &editor, 1, 0);
    let info = editor
        .read_with(cx, |e, _| e.code_block_at_caret())
        .expect("the code block at the caret");
    assert_eq!(info.lang.as_deref(), Some("sh"));
    assert_eq!(info.text, "nmap -sC");
    assert_eq!(info.block, command_block(&editor, cx));

    // A paragraph is not a code block.
    caret_in(cx, &editor, 0, 0);
    assert!(
        editor
            .read_with(cx, |e, _| e.code_block_at_caret())
            .is_none(),
        "a paragraph is not a code block"
    );
}

#[gpui::test]
fn a_quickshell_block_says_so_in_its_fence(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    let block = command_block(&editor, cx);
    editor.update(cx, |editor, cx| {
        editor
            .set_quickshell(block, true, cx)
            .expect("make it live");
    });
    draw(cx);

    // The marker is the language, so the file reads ```qs.
    assert_eq!(
        source(&editor, cx),
        "text\n\n```qs\nnmap -sC\n```",
        "the marker is not in the fence"
    );
    assert_eq!(
        editor.read_with(cx, |e, _| e.quickshell_blocks()),
        vec![block],
        "the block is not live"
    );
}

#[gpui::test]
fn a_typed_fence_becomes_a_quickshell_block(cx: &mut TestAppContext) {
    // "```qs" then Enter: the block runs, and the file says so.
    let (editor, cx) = open(cx, "");
    type_text(cx, "```qs");
    keys(cx, "enter");
    draw(cx);
    assert_eq!(
        source(&editor, cx),
        "```qs\n\n```",
        "the typed fence did not become a quickshell block"
    );
    assert_eq!(
        editor.read_with(cx, |e, _| e.quickshell_blocks()).len(),
        1,
        "the typed block is not live"
    );
}

#[gpui::test]
fn a_committed_session_becomes_the_block_s_text(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, NOTE);
    let block = command_block(&editor, cx);
    editor.update(cx, |editor, cx| {
        editor
            .set_quickshell(block, true, cx)
            .expect("make it live");
    });
    draw(cx);
    editor.update(cx, |editor, cx| {
        editor
            .commit_terminal(
                block,
                Some("01J8Z6Q3M2X4C9V7B1N0R5T8YD"),
                "$ nmap -sC\n22/tcp open smtp\n",
                cx,
            )
            .expect("commit the session");
    });
    draw(cx);

    let source = source(&editor, cx);
    assert!(
        source.contains("22/tcp open smtp"),
        "the transcript is missing: {source}"
    );
    // The transcript carries the prompt and the command.
    assert!(source.contains("$ nmap -sC"), "{source}");
    // The marker is gone and the snippet's id is in the fence.
    assert!(!source.contains("```qs"), "{source}");
    assert!(
        source.contains("```sh id=01J8Z6Q3M2X4C9V7B1N0R5T8YD"),
        "{source}"
    );
    assert!(
        editor
            .read_with(cx, |e, _| e.quickshell_blocks())
            .is_empty(),
        "the block is still live"
    );
}
