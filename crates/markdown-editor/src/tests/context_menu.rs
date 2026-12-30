//! Obsidian-parity seams: the code block's revealed fence and the right-click
//! context menu (opening, mouse routing, actions, dismissal).

use gpui::{Entity, Modifiers, MouseButton, Pixels, TestAppContext, VisualTestContext, point, px};

use super::support::*;
use crate::context_menu::ContextAction;
use crate::{BlockEditorState, BlockKind, BlockPosition, BlockSelection};

fn leaf_point(
    editor: &Entity<BlockEditorState>,
    cx: &mut VisualTestContext,
    leaf: usize,
) -> gpui::Point<Pixels> {
    super::support::leaf_point(editor, cx, leaf, 0)
}

#[gpui::test]
fn code_block_shows_its_fence_only_while_the_caret_is_inside(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "text\n\n```rust\nlet x = 1;\n```");
    // The caret starts in the paragraph: reading view, no fence.
    assert!(cx.debug_bounds("code-fence-open").is_none());
    assert!(cx.debug_bounds("code-fence-close").is_none());

    caret_in(cx, &editor, 1, 0);
    let open_fence = cx.debug_bounds("code-fence-open").expect("fence shown");
    let close_fence = cx.debug_bounds("code-fence-close").expect("fence shown");
    assert!(open_fence.bottom() < close_fence.top());
    // The fence sits above the code text it belongs to.
    let code = editor.read_with(cx, |e, _| e.frame.borrow().leaves[1].bounds());
    assert!(open_fence.bottom() <= code.top() + px(1.));
    assert!(close_fence.top() >= code.bottom() - px(1.));

    caret_in(cx, &editor, 0, 0);
    assert!(cx.debug_bounds("code-fence-open").is_none());
    assert!(cx.debug_bounds("code-fence-close").is_none());
}

#[gpui::test]
fn fence_text_matches_the_serializer(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "```rust\nlet x = 1;\n```");
    let (opening, closing) = editor.read_with(cx, |e, _| {
        let block = e.model().document().leaves().next().unwrap().id();
        e.code_fence_text(block).expect("code block")
    });
    assert_eq!(opening, "```rust");
    assert_eq!(closing, "```");

    // A body containing the fence uses a longer run, as saving does.
    let (editor, cx) = open(cx, "````\n```\n````");
    let (opening, closing) = editor.read_with(cx, |e, _| {
        let block = e.model().document().leaves().next().unwrap().id();
        e.code_fence_text(block).expect("code block")
    });
    assert_eq!(opening, "````");
    assert_eq!(closing, "````");
}

#[gpui::test]
fn right_click_opens_the_menu_and_moves_the_caret(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "first\n\nsecond");
    let at = leaf_point(&editor, cx, 1);
    let target = editor.read_with(cx, |e, _| {
        e.model().document().leaves().nth(1).unwrap().id()
    });
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    draw(cx);

    assert!(cx.debug_bounds("context-menu").is_some());
    let caret = editor.read_with(cx, |e, _| e.model().caret().unwrap());
    assert_eq!(caret.block, target, "the press moved the caret");
    assert!(editor.read_with(cx, |e, _| e.context_menu_open()));
}

#[gpui::test]
fn right_click_inside_a_selection_keeps_it(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "first\n\nsecond");
    caret_in(cx, &editor, 0, 0);
    editor.update(cx, |e, cx| {
        let id = e.model().document().leaves().next().unwrap().id();
        e.set_selection(
            BlockSelection::Text {
                anchor: BlockPosition::new(id, 0),
                head: BlockPosition::new(id, 5),
            },
            cx,
        )
        .unwrap();
    });
    draw(cx);

    let at = leaf_point(&editor, cx, 0);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    draw(cx);
    let selection = editor.read_with(cx, |e, _| e.selection().clone());
    assert!(!selection.is_collapsed(), "right click kept the selection");
}

#[gpui::test]
fn menu_rows_run_their_action_and_close(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "first\n\nsecond");
    let at = leaf_point(&editor, cx, 1);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    draw(cx);

    let row = cx.debug_bounds("cm-select-all").expect("row laid out");
    cx.simulate_mouse_down(row.center(), MouseButton::Left, Modifiers::none());
    draw(cx);
    assert!(!editor.read_with(cx, |e, _| e.context_menu_open()));
    assert!(!editor.read_with(cx, |e, _| e.selection().is_collapsed()));
}

#[gpui::test]
fn menu_actions_edit_undo_and_copy_code(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "first");
    editor.update(cx, |e, cx| {
        e.open_context_menu(point(px(10.), px(10.)), cx);
    });
    editor.update(cx, |e, cx| {
        e.context_menu_action(ContextAction::SetKind(BlockKind::Heading { level: 1 }), cx);
    });
    assert_eq!(source(&editor, cx), "# first");
    assert!(!editor.read_with(cx, |e, _| e.context_menu_open()));

    editor.update(cx, |e, cx| {
        e.open_context_menu(point(px(10.), px(10.)), cx);
        e.context_menu_action(ContextAction::Undo, cx);
    });
    assert_eq!(source(&editor, cx), "first");

    let (editor, cx) = open(cx, "```sh\necho hi\n```");
    editor.update(cx, |e, cx| {
        e.open_context_menu(point(px(10.), px(10.)), cx);
        e.context_menu_action(ContextAction::CopyCode, cx);
    });
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert_eq!(copied, "echo hi");
}

#[gpui::test]
fn hovering_a_trigger_opens_its_submenu_and_rows_run(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "first\n\nsecond");
    let at = leaf_point(&editor, cx, 1);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    draw(cx);

    let format = cx.debug_bounds("cm-format").expect("trigger row");
    cx.simulate_mouse_move(format.center(), None, Modifiers::none());
    draw(cx);
    assert!(cx.debug_bounds("context-submenu").is_some());

    let quote = cx.debug_bounds("cm-fmt-quote").expect("submenu row");
    cx.simulate_mouse_down(quote.center(), MouseButton::Left, Modifiers::none());
    draw(cx);
    assert!(!editor.read_with(cx, |e, _| e.context_menu_open()));
    assert_eq!(source(&editor, cx), "first\n\n> second");
}

#[gpui::test]
fn typing_dismisses_the_menu_and_edits(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "first");
    let at = leaf_point(&editor, cx, 0);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    draw(cx);
    assert!(editor.read_with(cx, |e, _| e.context_menu_open()));

    let target = editor.read_with(cx, |e, _| e.model().caret().unwrap().block);
    cx.simulate_keystrokes("x");
    draw(cx);
    assert!(!editor.read_with(cx, |e, _| e.context_menu_open()));
    // The keystroke edited at the caret rather than being swallowed.
    assert_eq!(source(&editor, cx), "xfirst");
    let caret = editor.read_with(cx, |e, _| e.model().caret().unwrap());
    assert_eq!(caret.block, target);
}

#[gpui::test]
fn a_quickshell_keeps_the_note_menu_off(cx: &mut TestAppContext) {
    use gpui::{
        AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, Window, div,
    };

    use crate::BlockEditor;

    /// A host that draws a quickshell in every block of the note.
    struct QuickshellRoot(Entity<BlockEditorState>);
    impl Render for QuickshellRoot {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(600.))
                .h(px(4000.))
                .child(BlockEditor::new(&self.0).quickshell_live(|_| true))
        }
    }

    cx.update(crate::init_for_tests);
    let source = "```qs\necho hi\n```".to_string();
    let (root, cx) = cx.add_window_view(move |window, cx| {
        QuickshellRoot(cx.new(|cx| BlockEditorState::new(window, cx).with_source(&source)))
    });
    let editor = root.read_with(cx, |root, _| root.0.clone());
    draw(cx);

    // The press lands on the quickshell: the host's menu opens over it, and
    // the note's menu stays shut.
    let at = leaf_point(&editor, cx, 0);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    draw(cx);
    assert!(
        !editor.read_with(cx, |e, _| e.context_menu_open()),
        "the note's menu opened over the quickshell"
    );
}

#[gpui::test]
fn escape_and_outside_clicks_close_the_menu(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "first\n\nsecond");
    let at = leaf_point(&editor, cx, 1);
    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    draw(cx);
    assert!(editor.read_with(cx, |e, _| e.context_menu_open()));

    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(!editor.read_with(cx, |e, _| e.context_menu_open()));

    cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    draw(cx);
    assert!(editor.read_with(cx, |e, _| e.context_menu_open()));
    // A press on the menu's padding keeps it open.
    let menu = cx.debug_bounds("context-menu").expect("menu laid out");
    cx.simulate_mouse_down(
        menu.origin + point(px(2.), px(2.)),
        MouseButton::Left,
        Modifiers::none(),
    );
    draw(cx);
    assert!(editor.read_with(cx, |e, _| e.context_menu_open()));
    // A press outside closes it.
    cx.simulate_mouse_down(point(px(1.), px(1.)), MouseButton::Left, Modifiers::none());
    draw(cx);
    assert!(!editor.read_with(cx, |e, _| e.context_menu_open()));
}
