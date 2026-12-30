//! UI-slice tests: the entity, key bindings, frame seam, IME and perf
//! counters, driven through a real window in `TestAppContext`.

use gpui::{
    AppContext as _, Context, Entity, EntityInputHandler, InteractiveElement as _, IntoElement,
    Modifiers, MouseButton, ParentElement as _, Pixels, Render, StatefulInteractiveElement as _,
    Styled as _, TestAppContext, VisualTestContext, Window, div, px,
};

use crate::support::secondary_modifier;
use crate::{BlockEditor, BlockEditorState, BlockKind, BlockPosition, BlockSelection};

use crate::tests::support::*;

mod code_block;
mod find;
mod host;
mod images;
mod ime;
mod input_rules;
mod interaction;
mod layout;
mod navigation;
mod paste;
mod tables;
mod typing;

/// The clipboard metadata of the last copy.
fn copy_tag(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|c| c.metadata().cloned())
}

fn caret_text_and_kind(
    editor: &Entity<BlockEditorState>,
    cx: &VisualTestContext,
) -> (String, Option<BlockKind>) {
    editor.read_with(cx, |e, _| {
        let c = e.model().caret().unwrap();
        let leaf = e.model().document().block(c.block).unwrap();
        (
            leaf.text().unwrap_or("").to_string(),
            e.block_kind_at_caret(),
        )
    })
}

fn caret_leaf(editor: &Entity<BlockEditorState>, cx: &VisualTestContext) -> Option<usize> {
    editor.read_with(cx, |e, _| {
        let c = e.model().caret()?;
        e.model()
            .document()
            .leaves()
            .position(|l| l.id() == c.block)
    })
}

fn leaf_text(editor: &Entity<BlockEditorState>, cx: &VisualTestContext, ix: usize) -> String {
    editor.read_with(cx, |e, _| {
        let id = e.model().document().leaves().nth(ix).unwrap().id();
        e.model.doc.leaf_text(id).unwrap_or_default().to_string()
    })
}

fn type_chars(cx: &mut VisualTestContext, text: &str) {
    for ch in text.chars() {
        type_text(cx, &ch.to_string());
    }
}

fn ime_type(editor: &Entity<BlockEditorState>, cx: &mut VisualTestContext, typed: &str) {
    for ch in typed.chars() {
        cx.update(|window, cx| {
            editor.update(cx, |e, cx| {
                let r = e.selected_text_range(false, window, cx).map(|s| s.range);
                e.replace_text_in_range(r, &ch.to_string(), window, cx)
            })
        });
        draw(cx);
    }
}

fn caret_cell(editor: &Entity<BlockEditorState>, cx: &VisualTestContext) -> Option<(usize, usize)> {
    editor.read_with(cx, |e, _| {
        let (table, cell) = e.model.current_cell()?;
        crate::table::cell_coords(&e.model.doc, table, cell)
    })
}

/// Copy `from..to` of `doc`, then paste at the end of the document's last
/// leaf (a "T" paragraph appended to `doc`). Returns (clipboard, source).
fn copy_paste(
    cx: &mut TestAppContext,
    doc: &str,
    from: (usize, usize),
    to: (usize, usize),
) -> (String, String) {
    let (editor, cx) = open(cx, &format!("{doc}\n\nT"));
    select_in(&editor, cx, from, to);
    keys(cx, "M-c");
    let clip = clipboard_text(cx);
    let last = editor.read_with(cx, |e, _| e.model().document().leaves().count() - 1);
    caret_at(&editor, cx, last, 1);
    keys(cx, "M-v");
    (clip, source(&editor, cx))
}

/// The document ends in a paragraph "T"; make it an empty paragraph with the
/// caret in it.
fn empty_last_paragraph(editor: &Entity<BlockEditorState>, cx: &mut VisualTestContext) {
    let last = leaf_count(editor, cx) - 1;
    caret_at(editor, cx, last, 1);
    keys(cx, "backspace");
}

/// Copy `from..to` of `doc` and paste it into an empty paragraph after it.
fn leaf_count(editor: &Entity<BlockEditorState>, cx: &VisualTestContext) -> usize {
    editor.read_with(cx, |e, _| e.model().document().leaves().count())
}

fn copy_blocks_paste(
    cx: &mut TestAppContext,
    doc: &str,
    from: (usize, usize),
    to: (usize, usize),
) -> (String, String) {
    let (editor, cx) = open(cx, &format!("{doc}\n\nT"));
    select_in(&editor, cx, from, to);
    keys(cx, "M-c");
    let clip = clipboard_text(cx);
    empty_last_paragraph(&editor, cx);
    keys(cx, "M-v");
    (clip, source(&editor, cx))
}

const WD: &str = if cfg!(target_os = "macos") {
    "alt"
} else {
    "ctrl"
};

fn act(cx: &mut VisualTestContext, action: impl gpui::Action) {
    cx.update(|window, cx| window.dispatch_action(Box::new(action), cx));
    draw(cx);
}

fn caret_pos(editor: &Entity<BlockEditorState>, cx: &VisualTestContext) -> (usize, usize) {
    editor.read_with(cx, |e, _| {
        let c = e.model().caret().unwrap();
        let ix = e
            .model()
            .document()
            .leaves()
            .position(|l| l.id() == c.block)
            .unwrap();
        (ix, c.offset)
    })
}

fn top_bounds(
    editor: &Entity<BlockEditorState>,
    cx: &VisualTestContext,
) -> Vec<gpui::Bounds<Pixels>> {
    editor.read_with(cx, |e, _| {
        e.top_level_bounds()
            .into_iter()
            .map(|(_, _, b)| b)
            .collect()
    })
}

/// The part of the first table's corner handle inside the editor (the test
/// root has no padding, so the outer half is off-window).
fn table_handle_point(
    editor: &Entity<BlockEditorState>,
    cx: &mut VisualTestContext,
) -> gpui::Point<Pixels> {
    editor.read_with(cx, |e, _| {
        let (_, h) = e.table_handles()[0];
        gpui::point(h.right() - px(2.), h.bottom() - px(2.))
    })
}
