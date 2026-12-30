//! Mouse interaction and drag handles.

use super::*;

#[gpui::test]
fn mouse_click_and_drag_select(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "first block\n\nsecond block");
    let (a, b) = editor.read_with(cx, |e, _| {
        let f = e.frame.borrow();
        let l0 = &f.leaves[0];
        let l1 = &f.leaves[1];
        (
            l0.bounds().origin + gpui::point(px(1.), l0.line_height() / 2.),
            l1.bounds().origin + gpui::point(px(1000.), l1.line_height() / 2.),
        )
    });
    cx.simulate_mouse_down(a, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(b, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(b, MouseButton::Left, Modifiers::none());
    draw(cx);
    type_text(cx, "Z");
    assert_eq!(source(&editor, cx), "Z");
}

#[gpui::test]
fn double_and_triple_click_select_word_and_block(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "hello brave world");
    let at = editor.read_with(cx, |e, _| {
        let id = e.model().document().leaves().next().unwrap().id();
        let p = e.frame.borrow().leaf(id).unwrap().caret_point(8);
        gpui::point(p.x, p.y + px(4.))
    });
    cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    keys(cx, "M-c");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).unwrap(),
        "brave"
    );
    cx.simulate_event(gpui::MouseDownEvent {
        position: at,
        button: MouseButton::Left,
        click_count: 3,
        ..Default::default()
    });
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    keys(cx, "M-c");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).unwrap(),
        "hello brave world"
    );
}

#[gpui::test]
fn word_motion_and_word_selection(cx: &mut TestAppContext) {
    let w = if cfg!(target_os = "macos") {
        "alt"
    } else {
        "ctrl"
    };
    let (editor, cx) = open(cx, "hello brave world");
    caret_at(&editor, cx, 0, 0);
    keys(cx, &format!("{w}-right"));
    assert_eq!(
        editor.read_with(cx, |e, _| e.model().caret().unwrap().offset),
        5
    );
    keys(cx, &format!("{w}-shift-right M-b"));
    assert_eq!(source(&editor, cx), "hello **brave** world");
    keys(cx, &format!("end {w}-left"));
    assert_eq!(
        editor.read_with(cx, |e, _| e.model().caret().unwrap().offset),
        12
    );
}

#[gpui::test]
fn d14_click_task_checkbox_toggles_in_one_undo_step(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "- [ ] a\n- [x] b");
    let p = first_line_point(&editor, cx, 0, px(-10.));
    cx.simulate_click(p, Modifiers::none());
    draw(cx);
    assert_eq!(source(&editor, cx).trim_end(), "- [x] a\n- [x] b");
    let p = first_line_point(&editor, cx, 1, px(-10.));
    cx.simulate_click(p, Modifiers::none());
    draw(cx);
    assert_eq!(source(&editor, cx).trim_end(), "- [x] a\n- [ ] b");
    keys(cx, &format!("{M}-z"));
    assert_eq!(source(&editor, cx).trim_end(), "- [x] a\n- [x] b");
    keys(cx, &format!("{M}-z"));
    assert_eq!(source(&editor, cx).trim_end(), "- [ ] a\n- [x] b");
    // A click in the text still places the caret.
    let p = first_line_point(&editor, cx, 0, px(1.));
    cx.simulate_click(p, Modifiers::none());
    assert_eq!(source(&editor, cx).trim_end(), "- [ ] a\n- [x] b");
}

#[gpui::test]
fn d14_hover_and_secondary_click_on_link(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "[docs](https://x.dev) tail");
    let log = event_log(&editor, cx);
    let on = first_line_point(&editor, cx, 0, px(4.));
    cx.simulate_mouse_move(on, None, Modifiers::none());
    assert_eq!(
        editor.read_with(cx, |e, _| e.hovered_link().cloned()),
        Some("https://x.dev".into())
    );
    let off = first_line_point(&editor, cx, 0, px(500.));
    cx.simulate_mouse_move(off, None, Modifiers::none());
    assert_eq!(editor.read_with(cx, |e, _| e.hovered_link().cloned()), None);
    // A plain click edits; Cmd/Ctrl+click emits LinkClicked, no edit.
    let before = editor.read_with(cx, |e, _| e.model.selection.clone());
    cx.simulate_click(on, secondary_modifier());
    let clicked: Vec<_> = log
        .borrow()
        .iter()
        .filter_map(|e| match e {
            crate::BlockEditorEvent::LinkClicked { url } => Some(url.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(clicked, vec![gpui::SharedString::from("https://x.dev")]);
    assert_eq!(
        editor.read_with(cx, |e, _| e.model.selection.clone()),
        before
    );
    cx.simulate_click(on, Modifiers::none());
    assert_eq!(
        log.borrow()
            .iter()
            .filter(|e| matches!(e, crate::BlockEditorEvent::LinkClicked { .. }))
            .count(),
        1
    );
}

#[gpui::test]
fn d16_checkbox_click_keeps_caret_and_shows_hand(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "- [ ] a\n- [ ] bc\n\n[l](u)");
    caret_at(&editor, cx, 1, 1);
    let before = editor.read_with(cx, |e, _| e.model.selection.clone());
    let p = first_line_point(&editor, cx, 0, px(-10.));
    cx.simulate_mouse_move(p, None, Modifiers::none());
    assert!(editor.read_with(cx, |e, _| e.pointer_hand));
    cx.simulate_mouse_down(p, MouseButton::Left, Modifiers::none());
    let q = first_line_point(&editor, cx, 1, px(200.));
    cx.simulate_mouse_move(q, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(q, MouseButton::Left, Modifiers::none());
    draw(cx);
    assert!(source(&editor, cx).starts_with("- [x] a\n- [ ] bc"));
    assert_eq!(
        editor.read_with(cx, |e, _| e.model.selection.clone()),
        before
    );
    // Text over a link: I-beam, hand only with Cmd/Ctrl held.
    let l = first_line_point(&editor, cx, 2, px(2.));
    cx.simulate_mouse_move(l, None, Modifiers::none());
    assert!(!editor.read_with(cx, |e, _| e.pointer_hand));
    cx.simulate_mouse_move(l, None, secondary_modifier());
    assert!(editor.read_with(cx, |e, _| e.pointer_hand));
}

#[gpui::test]
fn clicking_below_the_text_focuses_and_puts_the_caret_at_the_end(cx: &mut TestAppContext) {
    cx.update(crate::init_for_tests);
    let (root, cx) = cx.add_window_view(|window, cx| {
        Tall(cx.new(|cx| BlockEditorState::new(window, cx).with_source("# Hello\n\nType here.")))
    });
    let editor = root.read_with(cx, |root, _| root.0.clone());
    draw(cx);
    // Well below the last line, inside the editor's own minimum height.
    let at = gpui::point(px(120.), px(400.));
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    draw(cx);
    type_text(cx, "!");
    assert_eq!(source(&editor, cx), "# Hello\n\nType here.!");
}

/// D22 after review: only tables and code blocks have drag handles; their
/// edge shows the open hand, a drag shows the drop line, a drop is one undo
/// step.
#[gpui::test]
fn dragging_a_code_block_by_its_handle_with_a_drop_indicator(cx: &mut TestAppContext) {
    let src = "first\n\n## second\n\n```\ncode\n```\n\nfourth";
    let (editor, cx) = open(cx, src);
    let b = top_bounds(&editor, cx);
    assert_eq!(b.len(), 4);
    let start = gpui::point(b[2].left() - px(4.), b[2].center().y);
    cx.simulate_mouse_move(start, None, Modifiers::none());
    draw(cx);
    assert!(
        editor.read_with(cx, |e, _| e.grip_hover),
        "open hand on the handle"
    );
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    let over = gpui::point(start.x, b[0].center().y + px(2.));
    cx.simulate_mouse_move(over, Some(MouseButton::Left), Modifiers::none());
    draw(cx);
    let (indicator, drop) = editor.read_with(cx, |e, _| {
        (e.drop_indicator(), e.block_drag.and_then(|d| d.drop))
    });
    assert_eq!(drop, Some(1));
    let line = indicator.expect("a drop indicator while dragging");
    assert!(line.top() > b[0].bottom() - px(1.) && line.bottom() < b[1].top() + px(1.));
    cx.simulate_mouse_up(over, MouseButton::Left, Modifiers::none());
    draw(cx);
    assert_eq!(
        source(&editor, cx),
        "first\n\n```\ncode\n```\n\n## second\n\nfourth"
    );
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), src);
}

#[gpui::test]
fn dragging_a_table_by_its_handle_moves_it_whole(cx: &mut TestAppContext) {
    let src = "a\n\n| x | y |\n| --- | --- |\n| 1 | 2 |\n\nb";
    let (editor, cx) = open(cx, src);
    let b = top_bounds(&editor, cx);
    assert_eq!(b.len(), 3);
    let start = table_handle_point(&editor, cx);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    let over = gpui::point(start.x, b[0].top() + px(1.));
    cx.simulate_mouse_move(over, Some(MouseButton::Left), Modifiers::none());
    cx.simulate_mouse_up(over, MouseButton::Left, Modifiers::none());
    draw(cx);
    assert_eq!(
        source(&editor, cx),
        "| x | y |\n| --- | --- |\n| 1 | 2 |\n\na\n\nb"
    );
}

fn first_line_point(
    editor: &Entity<BlockEditorState>,
    cx: &VisualTestContext,
    leaf: usize,
    dx: Pixels,
) -> gpui::Point<Pixels> {
    editor.read_with(cx, |e, _| {
        let f = e.frame.borrow();
        let l = &f.leaves[leaf];
        l.bounds().origin + gpui::point(dx, l.line_height() / 2.)
    })
}

struct Tall(Entity<BlockEditorState>);

impl Render for Tall {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("scroll")
            .w(px(600.))
            .h(px(800.))
            .overflow_y_scroll()
            .child(BlockEditor::new(&self.0).min_h(px(500.)).p_4())
    }
}
