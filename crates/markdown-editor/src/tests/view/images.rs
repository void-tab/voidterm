//! Inline atoms and image editing.

use super::*;

/// Phase 4d (#3113 semantics): an inline atom is one editing unit.
#[gpui::test]
fn inline_atom_is_one_unit(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "a![pic](x.png)b");
    caret_at(&editor, cx, 0, 1);
    // Shift+Right selects the whole atom; copy gives its Markdown.
    keys(cx, "shift-right");
    let (anchor, head) = editor.read_with(cx, |e, _| match e.model().selection() {
        BlockSelection::Text { anchor, head } => (anchor.offset, head.offset),
        _ => panic!("text selection"),
    });
    assert_eq!((anchor, head), (1, 4));
    keys(cx, "M-c");
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert_eq!(copied, "![pic](x.png)");
    // Right moves over it in one step; Backspace removes it whole; undo restores.
    caret_at(&editor, cx, 0, 1);
    keys(cx, "right");
    assert_eq!(
        editor.read_with(cx, |e, _| e.model().caret().unwrap().offset),
        4
    );
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "ab");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "a![pic](x.png)b");
    // Typing next to it never merges into it.
    caret_at(&editor, cx, 0, 4);
    type_text(cx, "c");
    assert_eq!(source(&editor, cx), "a![pic](x.png)cb");
    // Cut of a selection holding it, then paste, round-trips.
    caret_at(&editor, cx, 0, 0);
    keys(cx, "shift-right shift-right shift-right M-x");
    assert_eq!(source(&editor, cx), "b");
    keys(cx, "M-v");
    assert_eq!(source(&editor, cx), "a![pic](x.png)cb");
}

#[gpui::test]
fn image_paragraph_has_caret_clicks_and_atom_selection(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "ab![pic](x.png)cd\n\nnext");
    draw(cx);
    // Laid out: carets before and after the atom are distinct, text after
    // the image is right of it.
    let (before, after, end) = editor.read_with(cx, |e, _| {
        let id = e.model().document().leaves().next().unwrap().id();
        let f = e.frame.borrow();
        let leaf = f.leaf(id).expect("mixed paragraph reports its pieces");
        (
            leaf.caret_point(2),
            leaf.caret_point(5),
            leaf.caret_point(7),
        )
    });
    assert!(
        after.x >= before.x && end.x > after.x,
        "{before:?} {after:?} {end:?}"
    );
    // Click in the text after the image places the caret there.
    let at = gpui::point(end.x - px(1.), end.y + px(2.));
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    let caret = editor.read_with(cx, |e, _| e.model().caret().unwrap());
    assert_eq!(caret_leaf(&editor, cx), Some(0));
    assert!(caret.offset >= 6, "{caret:?}");
    // Down goes to the next paragraph, up comes back into the mixed one.
    keys(cx, "down");
    assert_eq!(caret_leaf(&editor, cx), Some(1));
    keys(cx, "up");
    assert_eq!(caret_leaf(&editor, cx), Some(0));
    // A click on the image selects it whole.
    assert!(after.x > before.x, "the image has width");
    {
        let at = atom_point(&editor, cx, 2);
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        let sel = editor.read_with(cx, |e, _| e.model().selection().clone());
        let BlockSelection::Text { anchor, head } = sel else {
            panic!("{sel:?}")
        };
        assert_eq!((anchor.offset, head.offset), (2, 5));
        // Selection paints on the text pieces too.
        keys(cx, "shift-right shift-right");
        assert!(!editor.update(cx, |e, _| e.selection_ranges()).is_empty());
    }
}

#[gpui::test]
fn copying_a_selected_image_uses_the_host_image_clipboard_item(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "![pic](assets/x.png)");
    let image = gpui::Image {
        format: gpui::ImageFormat::Png,
        bytes: b"png bytes".to_vec(),
        id: 7,
    };
    let item = gpui::ClipboardItem::new_image(&image);
    let expected = item.clone();
    editor.update(cx, |e, _| {
        e.set_image_clipboard_resolver(move |uri| {
            (uri == "assets/x.png").then(|| expected.clone())
        });
    });
    draw(cx);
    let at = atom_point(&editor, cx, 0);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    draw(cx);
    keys(cx, "M-c");
    let copied = cx.read_from_clipboard().expect("a clipboard item");
    assert!(
        copied.entries().iter().any(|entry| matches!(
            entry,
            gpui::ClipboardEntry::Image(image) if image.bytes == b"png bytes"
        )),
        "the image bytes did not reach the clipboard: {copied:?}"
    );

    // A URI the host cannot read still copies its Markdown atom.
    let (editor, cx) = open(cx, "![pic](https://example.test/x.png)");
    editor.update(cx, |e, _| {
        e.set_image_clipboard_resolver(|_| None);
    });
    draw(cx);
    let at = atom_point(&editor, cx, 0);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    draw(cx);
    keys(cx, "M-c");
    assert_eq!(clipboard_text(cx), "![pic](https://example.test/x.png)");
}

#[gpui::test]
fn image_only_paragraph_is_laid_out(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "a\n\n![pic](x.png)\n\nb");
    draw(cx);
    let laid_out = editor.read_with(cx, |e, _| {
        let id = e.model().document().leaves().nth(1).unwrap().id();
        e.frame.borrow().leaf(id).is_some()
    });
    assert!(laid_out);
    caret_at(&editor, cx, 0, 1);
    keys(cx, "down");
    assert_eq!(caret_leaf(&editor, cx), Some(1));
    keys(cx, "down");
    assert_eq!(caret_leaf(&editor, cx), Some(2));
}

/// A selected image shows a resize grip at its bottom-right corner; dragging
/// it previews the new width and writes one `![alt|W](url)` atom on release,
/// undoable as a single step.
#[gpui::test]
fn image_resize_grip_previews_and_persists_pipe_width(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "![pic|200](x.png)");
    draw(cx);
    // Select the image: a click on it selects the atom whole.
    let at = atom_point(&editor, cx, 0);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    draw(cx);
    let (image, handle) = editor.read_with(cx, |e, _| {
        let (_, _, image, handle) = e.selected_image_handle().expect("image is selected");
        (image, handle)
    });
    assert!(
        (image.size.width - px(200.)).abs() < px(1.),
        "explicit width is laid out: {image:?}"
    );
    let start = handle.center();
    let end = gpui::point(start.x + px(120.), start.y);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    draw(cx);
    // The drag previews the width; the document is untouched until release.
    let preview = editor.read_with(cx, |e, _| {
        e.selected_image_handle().expect("image selected").2
    });
    assert!(
        (preview.size.width - px(320.)).abs() < px(1.),
        "preview width: {preview:?}"
    );
    assert_eq!(source(&editor, cx), "![pic|200](x.png)");
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    draw(cx);
    assert_eq!(source(&editor, cx), "![pic|320](x.png)");
    // One undo restores the previous width.
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "![pic|200](x.png)");
}

/// An image among text resizes as the atom's own box: the surrounding text
/// and the leaf's other atoms stay put.
#[gpui::test]
fn image_resize_works_beside_text(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "before ![pic|200](x.png) after");
    draw(cx);
    let atom_offset = "before ".len();
    let at = atom_point(&editor, cx, atom_offset);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    draw(cx);
    let (_, _, image, handle) = editor.read_with(cx, |e, _| {
        e.selected_image_handle()
            .expect("the image atom is selected")
    });
    assert!(
        (image.size.width - px(200.)).abs() < px(1.),
        "the atom's own box, not the paragraph's: {image:?}"
    );
    let start = handle.center();
    let end = gpui::point(start.x + px(60.), start.y);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    draw(cx);
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    draw(cx);
    assert_eq!(source(&editor, cx), "before ![pic|260](x.png) after");
}

/// Hosts insert images as Markdown atoms in one undo step; several images
/// become adjacent paragraphs.
#[gpui::test]
fn inserted_images_are_markdown_atoms_in_one_undo_step(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "");
    let inserted = editor.update(cx, |e, cx| {
        e.insert_images(
            &[
                ("assets/shot.png".to_owned(), "shot".to_owned()),
                ("assets/plan.png".to_owned(), "plan".to_owned()),
            ],
            cx,
        )
    });
    assert!(inserted);
    assert_eq!(
        source(&editor, cx),
        "![shot](assets/shot.png)\n\n![plan](assets/plan.png)"
    );
    // The atoms render (a paragraph with pieces, not a plain image box only).
    draw(cx);
    let laid_out = editor.read_with(cx, |e, _| {
        let id = e.model().document().leaves().next().unwrap().id();
        e.frame.borrow().leaf(id).is_some()
    });
    assert!(laid_out);
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "", "one undo removes both");
}

#[gpui::test]
fn word_deletes_stop_at_atoms_and_ignore_marks(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "a b![pic](x.png)cd ef");
    // Text: "a b" U+FFFC "cd ef"; caret after "cd".
    caret_at(&editor, cx, 0, 8);
    keys(cx, &format!("{WD}-backspace"));
    assert_eq!(source(&editor, cx), "a b![pic](x.png) ef");
    keys(cx, &format!("{WD}-backspace"));
    assert_eq!(source(&editor, cx), "a b ef");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "a b![pic](x.png)cd ef");
    caret_at(&editor, cx, 0, 2);
    keys(cx, &format!("{WD}-delete"));
    assert_eq!(source(&editor, cx), "a ![pic](x.png)cd ef");
    keys(cx, &format!("{WD}-delete"));
    assert_eq!(source(&editor, cx), "a cd ef");

    // A word split across marks goes as one word; the marks of what stays
    // are kept.
    let (editor, cx) = open(cx, "x ab**cd** **ef**");
    caret_at(&editor, cx, 0, 6);
    keys(cx, &format!("{WD}-backspace"));
    assert_eq!(source(&editor, cx), "x  **ef**");
}

/// Window point at the middle of the inline atom starting at `offset` in the
/// first leaf.
fn atom_point(
    editor: &Entity<BlockEditorState>,
    cx: &mut VisualTestContext,
    offset: usize,
) -> gpui::Point<gpui::Pixels> {
    draw(cx);
    editor.read_with(cx, |e, _| {
        let id = e.model().document().leaves().next().unwrap().id();
        let f = e.frame.borrow();
        let leaf = f.leaf(id).expect("mixed paragraph reports its pieces");
        let l = leaf.caret_point(offset);
        let r = leaf.caret_point(offset + 3);
        gpui::point((l.x + r.x) / 2., l.y + leaf.line_height() / 2.)
    })
}

/// Resizing an image with its real aspect ratio keeps that ratio, and the
/// grip can be grabbed at its center even when the image is the last block
/// (the corner sits on the editor's bottom-right edge, outside its hitbox).
#[gpui::test]
fn image_resize_keeps_aspect_ratio_from_the_grip_center(cx: &mut TestAppContext) {
    use gpui::{
        AppContext as _, Context, Entity, ParentElement as _, Render, Styled as _, Window, div, px,
    };

    struct ImageRoot(Entity<BlockEditorState>);
    impl Render for ImageRoot {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let image = gpui_kit::base::test_support::sized_image_source(300, 150);
            div()
                .w(px(600.))
                .h(px(4000.))
                .child(crate::BlockEditor::new(&self.0).image_source(move |uri| image(uri)))
        }
    }

    cx.update(crate::init_for_tests);
    let (root, cx) = cx.add_window_view(|window, cx| {
        ImageRoot(cx.new(|cx| BlockEditorState::new(window, cx).with_source("![pic](x.png)")))
    });
    let editor = root.read_with(cx, |root, _| root.0.clone());
    cx.update(|window, cx| {
        let focus = editor.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    });
    draw(cx);
    let at = atom_point(&editor, cx, 0);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    draw(cx);
    let (image, handle) = editor.read_with(cx, |e, _| {
        let (_, _, image, handle) = e.selected_image_handle().expect("image is selected");
        (image, handle)
    });
    assert!(
        (image.size.width - px(300.)).abs() < px(1.)
            && (image.size.height - px(150.)).abs() < px(1.),
        "the intrinsic size is laid out: {image:?}"
    );
    // The grip center is the image's bottom-right corner: on the editor's
    // right/bottom edge for an image-only note, so it must still accept the
    // press.
    let start = handle.center();
    let end = gpui::point(start.x + px(100.), start.y);
    cx.simulate_mouse_move(start, None, Modifiers::none());
    draw(cx);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    draw(cx);
    let preview = editor.read_with(cx, |e, _| {
        e.selected_image_handle().expect("image selected").2
    });
    assert!(
        (preview.size.width - px(400.)).abs() < px(1.)
            && (preview.size.height - px(200.)).abs() < px(1.),
        "preview width and ratio: {preview:?}"
    );
    assert_eq!(source(&editor, cx), "![pic](x.png)");
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::none());
    draw(cx);
    assert_eq!(source(&editor, cx), "![pic|400](x.png)");
    let resized = editor.read_with(cx, |e, _| {
        e.selected_image_handle().expect("image selected").2
    });
    assert!(
        (resized.size.width - px(400.)).abs() < px(1.)
            && (resized.size.height - px(200.)).abs() < px(1.),
        "committed width and ratio: {resized:?}"
    );
}

/// Releasing the pointer outside the window leaves no mouse-up to see: the
/// next move without a button commits the previewed width instead of
/// leaving a ghost preview behind.
#[gpui::test]
fn image_resize_commits_when_the_release_is_missed(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "![pic|200](x.png)");
    draw(cx);
    let at = atom_point(&editor, cx, 0);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    draw(cx);
    let start = editor.read_with(cx, |e, _| {
        e.selected_image_handle()
            .expect("image selected")
            .3
            .center()
    });
    let end = gpui::point(start.x + px(60.), start.y);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::none());
    draw(cx);
    assert_eq!(source(&editor, cx), "![pic|200](x.png)");
    // No mouse-up: the pointer comes back with no button held.
    cx.simulate_mouse_move(end, None, Modifiers::none());
    draw(cx);
    assert_eq!(source(&editor, cx), "![pic|260](x.png)");
    assert!(
        !editor.read_with(cx, |e, _| e.image_resize.is_some()),
        "the drag state is cleared"
    );
}
