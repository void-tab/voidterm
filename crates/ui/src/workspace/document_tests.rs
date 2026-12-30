//! The note editor and the snippets its code blocks paint from.

use std::fs;

use gpui_kit::{Entity, HeadlessAppContext};

use markdown_editor::{BlockId, BlockPosition, BlockSelection};

use super::*;

/// The files a snippet project holds: the note with its code blocks, the
/// project's metadata, and the capture the first block paints from.
const PROJECT_FILES: &[(&str, &str)] = &[
    (
        "notes.md",
        "# Notes\n\n```sh id=one\nred\n```\n\n```sh\nplain\n```\n",
    ),
    ("voidterm.toml", "[project]\n"),
    (".voidterm/snippets/one", "\x1b[31mred\x1b[0m"),
];

/// The note's editor.
fn note_editor(
    workspace: &Entity<Workspace>,
    cx: &mut HeadlessAppContext,
) -> Entity<markdown_editor::BlockEditorState> {
    workspace.read_with(cx, |workspace, cx| {
        workspace
            .document(0, cx)
            .expect("a document editor")
            .state
            .clone()
    })
}

/// Copying styled text out of an ANSI block and pasting it into another
/// block keeps the styles: the host writes the snippet and points the
/// fence at it.
#[test]
fn a_styled_paste_writes_the_snippet_and_points_the_fence_at_it() {
    if gpui_kit::platform::current_headless_renderer()
        .ok()
        .flatten()
        .is_none()
    {
        eprintln!("no headless renderer; skipping");
        return;
    }

    let dir = crate::test_support::temp_project("voidterm-snippet", "styled-paste", PROJECT_FILES);
    let mut cx = crate::test_support::headless_context();
    cx.update(markdown_editor::init);

    let (handle, workspace) = crate::test_support::project_window(&mut cx, &dir);
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        workspace.update(cx, |workspace, cx| workspace.open_project(&dir, window, cx));
    })
    .expect("open the project");
    cx.run_until_parked();

    let editor = note_editor(&workspace, &mut cx);
    let blocks: Vec<BlockId> = editor.read_with(&cx, |editor, _| {
        editor
            .model()
            .document()
            .leaves()
            .map(|leaf| leaf.id())
            .filter(|id| editor.code_block_at(*id).is_some())
            .collect()
    });
    assert_eq!(blocks.len(), 2, "the note holds two code blocks");

    // Copy the red text out of the first block.
    editor.update(&mut cx, |editor, cx| {
        editor
            .set_selection(
                BlockSelection::Text {
                    anchor: BlockPosition::new(blocks[0], 0),
                    head: BlockPosition::new(blocks[0], 3),
                },
                cx,
            )
            .expect("select");
        editor.copy_selection(cx);
    });
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("red"));

    // Paste it at the end of the second block.
    editor.update(&mut cx, |editor, cx| {
        editor
            .set_selection(BlockSelection::caret(BlockPosition::new(blocks[1], 5)), cx)
            .expect("caret");
        editor.paste_clipboard(false, cx);
    });
    cx.run_until_parked();

    // The host wrote a snippet for the second block: the pasted text is in
    // the colour it was copied with.
    let snippets = dir.join(".voidterm/snippets");
    let written: Vec<(String, Vec<u8>)> = fs::read_dir(&snippets)
        .expect("the snippet directory")
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let bytes = fs::read(entry.path()).ok()?;
            Some((name, bytes))
        })
        .collect();
    let merged = written
        .iter()
        .find(|(name, _)| name != "one")
        .expect("a snippet for the pasted block");
    let parsed = markdown_editor::parse_ansi(&merged.1);
    assert_eq!(parsed.text, "plainred");
    let styled = parsed
        .runs
        .iter()
        .find(|run| run.style.fg == markdown_editor::AnsiColor::Indexed(1))
        .expect("the pasted text is red");
    assert_eq!(styled.range, 5..8);

    // The note's fence names the snippet the host wrote.
    let note = fs::read_to_string(dir.join("notes.md")).expect("note");
    assert!(
        note.contains(&format!("```sh id={}\nplainred\n```", merged.0)),
        "the fence does not name the snippet:\n{note}"
    );

    let _ = fs::remove_dir_all(&dir);
}
