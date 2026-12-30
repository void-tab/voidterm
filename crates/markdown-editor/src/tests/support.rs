//! Shared UI-slice harness: window, frame loop, input, clipboard and
//! selection helpers used by the view, fence and context-menu tests.

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, Styled as _,
    TestAppContext, VisualTestContext, Window, div, px,
};

use crate::{BlockEditor, BlockEditorState, BlockPosition, BlockSelection};

pub(super) struct Root(pub(super) Entity<BlockEditorState>);

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(px(600.))
            .h(px(4000.))
            .child(BlockEditor::new(&self.0))
    }
}

pub(super) const M: &str = if cfg!(target_os = "macos") {
    "cmd"
} else {
    "ctrl"
};

pub(super) fn open<'a>(
    cx: &'a mut TestAppContext,
    source: &str,
) -> (Entity<BlockEditorState>, &'a mut VisualTestContext) {
    cx.update(crate::init_for_tests);
    let source = source.to_string();
    let (root, cx) = cx.add_window_view(move |window, cx| {
        Root(cx.new(|cx| BlockEditorState::new(window, cx).with_source(&source)))
    });
    let editor = root.read_with(cx, |root, _| root.0.clone());
    cx.update(|window, cx| {
        let focus = editor.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    });
    draw(cx);
    (editor, cx)
}

/// One frame of a real frame loop: draw, then deliver the next-frame callbacks
/// the frame scheduled. Upstream GPUI re-renders the whole window on every
/// draw, but GPUI Fast reuses unchanged frames, so the editor's follow-up
/// frames (culling after a scroll, a reveal after rewrapping) only happen
/// once those callbacks run.
pub(super) fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| {
        let _ = window.draw(cx);
        window.simulate_next_frame(cx);
    });
}

pub(super) fn source(editor: &Entity<BlockEditorState>, cx: &VisualTestContext) -> String {
    editor.read_with(cx, |e, _| e.source())
}

pub(super) fn caret_at(
    editor: &Entity<BlockEditorState>,
    cx: &mut VisualTestContext,
    leaf: usize,
    offset: usize,
) {
    editor.update(cx, |e, cx| {
        let id = e.model().document().leaves().nth(leaf).unwrap().id();
        e.set_selection(BlockSelection::caret(BlockPosition::new(id, offset)), cx)
            .unwrap();
    });
}

pub(super) fn caret_in(
    cx: &mut VisualTestContext,
    editor: &Entity<BlockEditorState>,
    leaf: usize,
    offset: usize,
) {
    caret_at(editor, cx, leaf, offset);
    draw(cx);
}

pub(super) fn type_text(cx: &mut VisualTestContext, text: &str) {
    cx.simulate_input(text);
    draw(cx);
}

pub(super) fn keys(cx: &mut VisualTestContext, keys: &str) {
    cx.simulate_keystrokes(&keys.replace("M-", &format!("{M}-")));
    draw(cx);
}

/// Window point of `offset` in the `ix`-th document leaf (cells included).
pub(super) fn leaf_point(
    editor: &Entity<BlockEditorState>,
    cx: &mut VisualTestContext,
    ix: usize,
    offset: usize,
) -> gpui::Point<gpui::Pixels> {
    draw(cx);
    editor.read_with(cx, |e, _| {
        let id = e.model().document().leaves().nth(ix).unwrap().id();
        let b = e
            .frame
            .borrow()
            .caret_bounds(BlockPosition::new(id, offset), px(1.))
            .expect("leaf laid out");
        gpui::point(b.origin.x + px(1.), b.center().y)
    })
}

pub(super) fn paste(cx: &mut VisualTestContext, text: &str, plain: bool) {
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.into()));
    keys(cx, if plain { "M-shift-v" } else { "M-v" });
}

pub(super) fn select_in(
    editor: &Entity<BlockEditorState>,
    cx: &mut VisualTestContext,
    from: (usize, usize),
    to: (usize, usize),
) {
    editor.update(cx, |e, cx| {
        let leaves: Vec<_> = e.model().document().leaves().map(|l| l.id()).collect();
        e.set_selection(
            BlockSelection::Text {
                anchor: BlockPosition::new(leaves[from.0], from.1),
                head: BlockPosition::new(
                    leaves[to.0],
                    to.1.min(e.model.doc.leaf_len(leaves[to.0]).unwrap()),
                ),
            },
            cx,
        )
        .unwrap();
    });
}

pub(super) fn clipboard_text(cx: &mut VisualTestContext) -> String {
    cx.read_from_clipboard().and_then(|c| c.text()).unwrap()
}

pub(super) fn event_log(
    editor: &Entity<BlockEditorState>,
    cx: &mut VisualTestContext,
) -> std::rc::Rc<std::cell::RefCell<Vec<crate::BlockEditorEvent>>> {
    let log = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let l = log.clone();
    cx.update(|_, cx| {
        cx.subscribe(editor, move |_, event: &crate::BlockEditorEvent, _| {
            l.borrow_mut().push(event.clone());
        })
        .detach();
    });
    log
}
