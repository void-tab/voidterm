//! Code blocks, fences and highlighting.

use super::*;

type AnsiResolver =
    std::sync::Arc<dyn Fn(&str) -> Option<std::sync::Arc<crate::ansi::AnsiText>> + Send + Sync>;

#[gpui::test]
fn code_fence_input_rule_and_code_editing(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "");
    type_text(cx, "```rust");
    keys(cx, "enter");
    assert_eq!(source(&editor, cx), "```rust\n\n```");
    type_text(cx, "fn a() {");
    keys(cx, "enter tab");
    type_text(cx, "x");
    keys(cx, "enter");
    type_text(cx, "}");
    assert_eq!(source(&editor, cx), "```rust\nfn a() {\n    x\n}\n```");
    // The renderer draws the code (highlighted) and reports its layout.
    draw(cx);
    assert!(editor.read_with(cx, |e, _| {
        let c = e.model().caret().unwrap();
        e.frame.borrow().caret_bounds(c, px(1.)).is_some()
    }));
    // IME inside code.
    cx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            e.replace_and_mark_text_in_range(None, "ni", None, window, cx);
            e.replace_and_mark_text_in_range(None, "你", None, window, cx);
            e.replace_text_in_range(None, "你", window, cx);
        })
    });
    assert_eq!(source(&editor, cx), "```rust\nfn a() {\n    x\n}你\n```");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "```rust\nfn a() {\n    x\n}\n```");
    // Arrow down goes to the closing fence line; the next one leaves the
    // block.
    keys(cx, "down");
    assert!(editor.read_with(cx, |e, _| e.fence_edit().is_some()));
    keys(cx, "down");
    type_text(cx, "after");
    assert_eq!(
        source(&editor, cx),
        "```rust\nfn a() {\n    x\n}\n```\n\nafter"
    );
}

#[gpui::test]
fn exiting_code_block_then_typing_is_two_undo_steps(cx: &mut TestAppContext) {
    for exit in ["enter enter", "down down"] {
        let (editor, cx) = open(cx, "```\ncode\n```");
        let id = editor.read_with(cx, |e, _| {
            e.model().document().leaves().next().unwrap().id()
        });
        editor.update(cx, |e, _| {
            e.model
                .set_selection(BlockSelection::caret(BlockPosition::new(id, 4)))
                .unwrap()
        });
        keys(cx, exit);
        type_text(cx, "after");
        assert_eq!(source(&editor, cx), "```\ncode\n```\n\nafter", "{exit}");
        keys(cx, "M-z");
        assert!(
            !source(&editor, cx).contains("after"),
            "{exit}: typing undone first"
        );
        assert_eq!(
            editor.read_with(cx, |e, _| e.model().document().leaves().count()),
            2,
            "{exit}"
        );
        keys(cx, "M-z");
        assert_eq!(
            editor.read_with(cx, |e, _| e.model().document().leaves().count()),
            1,
            "{exit}"
        );
    }
}

#[gpui::test]
fn code_block_highlighter_is_applied(cx: &mut TestAppContext) {
    use std::sync::{Arc, Mutex};
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let (editor, cx) = open(cx, "```rust\nfn a\n```");
    let log = seen.clone();
    cx.update(|_, cx| {
        gpui_kit::base::text::TextViewDefaults::new()
            .with_code_block_highlighter(move |block| {
                log.lock().unwrap().push(block.code().to_string());
                vec![(
                    0..2,
                    gpui::HighlightStyle {
                        color: Some(gpui::red()),
                        ..Default::default()
                    },
                )]
            })
            .install(cx)
    });
    editor.update(cx, |_, cx| cx.notify());
    draw(cx);
    assert!(
        seen.lock().unwrap().iter().any(|c| c == "fn a"),
        "the editor's code block is highlighted: {:?}",
        seen.lock().unwrap()
    );
    // Editing re-highlights the new code.
    let id = editor.read_with(cx, |e, _| {
        e.model().document().leaves().next().unwrap().id()
    });
    editor.update(cx, |e, _| {
        e.model
            .set_selection(BlockSelection::caret(BlockPosition::new(id, 4)))
            .unwrap()
    });
    type_text(cx, "()");
    draw(cx);
    assert!(seen.lock().unwrap().iter().any(|c| c == "fn a()"));
}

#[gpui::test]
fn ansi_snippet_source_is_resolved_for_a_fenced_block(cx: &mut TestAppContext) {
    // The legacy bare id and the `id=` key both name the snippet.
    for info in [
        "01J8Z6Q3M2X4C9V7B1N0R5T8YD",
        "id=01J8Z6Q3M2X4C9V7B1N0R5T8YD",
    ] {
        assert_ansi_snippet_is_resolved(cx, info);
    }
}

/// Paint the block whose fence info string is `info` and report the ids the
/// host's snippet resolver was asked for.
fn assert_ansi_snippet_is_resolved(cx: &mut TestAppContext, info: &str) {
    use std::sync::{Arc, Mutex};

    use crate::ansi::{AnsiColor, AnsiRun, AnsiStyle, AnsiText};

    cx.update(crate::init_for_tests);
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let snippet = Arc::new(AnsiText {
        text: "fn a".into(),
        runs: vec![AnsiRun {
            range: 0..2,
            style: AnsiStyle {
                fg: AnsiColor::Indexed(1),
                ..Default::default()
            },
        }],
    });
    let source = snippet.clone();
    let log = seen.clone();
    let resolver: AnsiResolver = Arc::new(move |id| {
        log.lock().unwrap().push(id.to_owned());
        (id == "01J8Z6Q3M2X4C9V7B1N0R5T8YD").then(|| source.clone())
    });
    let fence = format!("```sh {info}\nfn a\n```");
    let (root, cx) = cx.add_window_view(move |window, cx| {
        SnippetRoot(
            cx.new(|cx| BlockEditorState::new(window, cx).with_source(&fence)),
            resolver,
        )
    });
    let _ = root;
    draw(cx);
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .any(|id| id == "01J8Z6Q3M2X4C9V7B1N0R5T8YD"),
        "the fence's info string names the snippet: {info:?} -> {:?}",
        seen.lock().unwrap()
    );
}

/// The painted width of the quads with the given background.
fn painted_width(cx: &mut VisualTestContext, color: u32) -> f32 {
    cx.update(|window, _| {
        let background: gpui::Background = gpui::rgb(color).into();
        window
            .painted_quads()
            .iter()
            .filter(|quad| quad.background == background)
            .map(|quad| quad.bounds.size.width.0)
            .sum()
    })
}

/// The underlines painted in the last frame.
fn painted_underlines(cx: &mut VisualTestContext) -> usize {
    cx.update(|window, _| window.painted_underlines().len())
}

/// The snippet's styles are painted, and they survive an edit of the block's
/// text: the snippet paints the text that is still its own.
#[gpui::test]
fn an_edited_snippet_block_keeps_its_styles(cx: &mut TestAppContext) {
    use crate::ansi::parse_ansi_str;

    cx.update(crate::init_for_tests);
    // The snippet's text has a background and an underline, so both are
    // painted and the test can see the snippet's styles on the screen. The
    // colour is the palette's system red.
    let snippet = std::sync::Arc::new(parse_ansi_str("\x1b[41;4munder\x1b[0m"));
    let resolver: AnsiResolver = std::sync::Arc::new(move |_| Some(snippet.clone()));
    let fence = "```sh id=01J8Z6Q3M2X4C9V7B1N0R5T8YD\nunder\n```";
    let (root, cx) = cx.add_window_view(move |window, cx| {
        SnippetRoot(
            cx.new(|cx| BlockEditorState::new(window, cx).with_source(fence)),
            resolver,
        )
    });
    let editor = root.read_with(cx, |root, _| root.0.clone());
    cx.update(|window, cx| {
        let focus = editor.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    });
    draw(cx);
    let painted = painted_width(cx, 0xcd3131);
    assert!(painted > 0., "the snippet's background is painted");
    assert_eq!(
        painted_underlines(cx),
        1,
        "the snippet's underline is painted"
    );

    // The user types at the end of the block's text.
    caret_at(&editor, cx, 0, 5);
    type_text(cx, "!");
    assert_eq!(
        source(&editor, cx),
        "```sh id=01J8Z6Q3M2X4C9V7B1N0R5T8YD\nunder!\n```"
    );
    assert!(
        painted_width(cx, 0xcd3131) > painted,
        "the background still covers the text, and the text the user added"
    );
    assert_eq!(
        painted_underlines(cx),
        1,
        "the underline still covers the text the user added"
    );
}

#[gpui::test]
fn code_fence_with_space_converts(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "");
    type_text(cx, "``` ");
    type_text(cx, "code");
    assert_eq!(source(&editor, cx), "```\ncode\n```");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "```\n\n```");
    keys(cx, "M-z");
    assert_eq!(
        source(&editor, cx),
        "\\`\\`\\` ",
        "undo restores the typed fence"
    );
}

/// Paragraphs with inline code render through the single-`Inline` path in
/// the editor, so they report a layout (caret, clicks, up/down).
#[gpui::test]
fn inline_code_paragraph_is_laid_out(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "a `b` c");
    draw(cx);
    let at = editor.read_with(cx, |e, _| {
        let id = e.model().document().leaves().next().unwrap().id();
        let f = e.frame.borrow();
        let leaf = f
            .leaf(id)
            .expect("inline-code paragraph reports its layout");
        let p = leaf.caret_point(3);
        gpui::point(p.x + px(0.5), p.y + leaf.line_height() / 2.)
    });
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    assert_eq!(
        editor.read_with(cx, |e, _| e.model().caret().unwrap().offset),
        3
    );
}

/// Inline code keeps its pill (InlineFlow) in the editor, and the caret
/// geometry follows the padded text.
#[gpui::test]
fn inline_code_keeps_pill_and_caret_geometry(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "ab `cd` ef");
    draw(cx);
    let (b, c, d) = editor.read_with(cx, |e, _| {
        let id = e.model().document().leaves().next().unwrap().id();
        let f = e.frame.borrow();
        let leaf = f.leaf(id).unwrap();
        (
            leaf.caret_point(3),
            leaf.caret_point(4),
            leaf.caret_point(5),
        )
    });
    assert!(b.x < c.x && c.x < d.x, "{b:?} {c:?} {d:?}");
    // Clicking between `c` and `d` puts the caret at 4.
    let at = gpui::point(c.x, c.y + px(3.));
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    assert_eq!(
        editor.read_with(cx, |e, _| e.model().caret().unwrap().offset),
        4
    );
    type_text(cx, "X");
    assert_eq!(source(&editor, cx), "ab `cXd` ef");
}

#[gpui::test]
fn inline_mark_rules_do_not_fire_in_code_or_on_padding(cx: &mut TestAppContext) {
    // Inside an inline code span: literal.
    let (editor, cx) = open(cx, "`ab`");
    caret_at(&editor, cx, 0, 1);
    type_chars(cx, "*x*");
    assert_eq!(source(&editor, cx), "`a*x*b`");
    // Space-padded and half-bold: no rule.
    let (editor, cx) = open(cx, "");
    type_chars(cx, "2 * 3 *");
    assert_eq!(leaf_text(&editor, cx, 0), "2 * 3 *");
    let (editor, cx) = open(cx, "");
    type_chars(cx, "**a*");
    assert_eq!(leaf_text(&editor, cx, 0), "**a*");
    type_text(cx, "*");
    assert_eq!(source(&editor, cx), "**a**");
}

#[gpui::test]
fn inline_code_shortcut_button_paste_and_marks(cx: &mut TestAppContext) {
    // Cmd/Ctrl-E over a selection.
    let (editor, cx) = open(cx, "a x b");
    editor.update(cx, |e, cx| {
        let id = e.model().document().leaves().next().unwrap().id();
        e.set_selection(
            BlockSelection::Text {
                anchor: BlockPosition::new(id, 2),
                head: BlockPosition::new(id, 3),
            },
            cx,
        )
        .unwrap();
    });
    keys(cx, "M-e");
    assert_eq!(source(&editor, cx), "a `x` b");
    // The story toolbar button runs the same command.
    editor.update(cx, |e, cx| {
        e.run(crate::EditorCommand::ToggleMark(crate::MarkKind::Code), cx)
            .unwrap();
    });
    assert_eq!(source(&editor, cx), "a x b");
    // Bold over code leaves the code alone.
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), "a `x` b");
    keys(cx, "M-a M-b");
    assert_eq!(source(&editor, cx), "**a** `x` **b**");
    // Paste of `x` is code, and round-trips.
    let (editor, cx) = open(cx, "");
    cx.write_to_clipboard(gpui::ClipboardItem::new_string("`x`".into()));
    keys(cx, "M-v");
    assert_eq!(source(&editor, cx), "`x`");
    assert_eq!(leaf_text(&editor, cx, 0), "x");
}

#[gpui::test]
fn d17_inline_code_copy_and_paste_keeps_backticks(cx: &mut TestAppContext) {
    let (clip, src) = copy_paste(cx, "Hello `testing` world", (0, 0), (0, 19));
    assert_eq!(clip, "Hello `testing` world");
    assert_eq!(src, "Hello `testing` world\n\nTHello `testing` world");
}

#[gpui::test]
fn code_block_lines_are_newline_lines(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "```\nab cd\nef gh\n```");
    caret_at(&editor, cx, 0, 11);
    act(cx, crate::state::DeleteToLineStart);
    assert_eq!(source(&editor, cx), "```\nab cd\n\n```");
    // At a code line's start: a plain Backspace (removes the newline).
    act(cx, crate::state::DeleteToLineStart);
    assert_eq!(source(&editor, cx), "```\nab cd\n```");
    caret_at(&editor, cx, 0, 2);
    act(cx, crate::state::DeleteToLineEnd);
    assert_eq!(source(&editor, cx), "```\nab\n```");

    let (editor, cx) = open(cx, "```\nab cd\nef gh\n```");
    caret_at(&editor, cx, 0, 2);
    act(cx, crate::state::DeleteToLineEnd);
    assert_eq!(source(&editor, cx), "```\nab\nef gh\n```");
    caret_at(&editor, cx, 0, 2);
    keys(cx, &format!("{WD}-backspace"));
    assert_eq!(source(&editor, cx), "```\n\nef gh\n```");
}

struct SnippetRoot(Entity<BlockEditorState>, AnsiResolver);

impl Render for SnippetRoot {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let resolve = self.1.clone();
        div()
            .w(px(600.))
            .h(px(400.))
            .child(BlockEditor::new(&self.0).snippet_source(move |id| resolve(id)))
    }
}

/// An editor whose snippets resolve through `resolver`, both for the view
/// and for the editor itself.
fn open_with_snippets<'a>(
    cx: &'a mut TestAppContext,
    source: &str,
    resolver: AnsiResolver,
) -> (Entity<BlockEditorState>, &'a mut VisualTestContext) {
    cx.update(crate::init_for_tests);
    let source = source.to_string();
    let (root, cx) = cx.add_window_view(move |window, cx| {
        let state = cx.new(|cx| {
            let mut editor = BlockEditorState::new(window, cx).with_source(&source);
            let resolve = resolver.clone();
            editor.set_snippet_resolver(move |id| resolve(id));
            editor
        });
        SnippetRoot(state, resolver.clone())
    });
    let editor = root.read_with(cx, |root, _| root.0.clone());
    cx.update(|window, cx| {
        let focus = editor.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    });
    draw(cx);
    (editor, cx)
}

/// The resolver for two snippets: the first is red, the second green.
fn two_snippets() -> AnsiResolver {
    std::sync::Arc::new(|id| {
        let text = match id {
            "one" => "\x1b[31mred\x1b[0m",
            "two" => "\x1b[32mgreen\x1b[0m",
            _ => return None,
        };
        Some(std::sync::Arc::new(crate::ansi::parse_ansi(
            text.as_bytes(),
        )))
    })
}

/// The snippet the editor asked the host to write.
fn requested_snippet(
    log: &std::rc::Rc<std::cell::RefCell<Vec<crate::BlockEditorEvent>>>,
) -> Option<(Option<String>, crate::ansi::AnsiText)> {
    log.borrow().iter().find_map(|event| match event {
        crate::BlockEditorEvent::SnippetWriteRequested { id, ansi, .. } => {
            Some((id.clone(), crate::ansi::parse_ansi(ansi)))
        }
        _ => None,
    })
}

/// Copying styled text out of an ANSI code block and pasting it into
/// another one keeps the styles: the paste is merged into the target
/// block's own snippet, which the host writes.
#[gpui::test]
fn styled_text_pasted_into_another_block_keeps_its_colours(cx: &mut TestAppContext) {
    use crate::ansi::AnsiColor;

    let (editor, cx) = open_with_snippets(
        cx,
        "```sh id=one\nred\n```\n\n```sh id=two\ngreen\n```",
        two_snippets(),
    );
    let log = event_log(&editor, cx);

    // Copy the red text out of the first block: the clipboard carries the
    // styles with the text.
    select_in(&editor, cx, (0, 0), (0, 3));
    keys(cx, "M-c");
    assert_eq!(clipboard_text(cx), "red");
    let metadata = copy_tag(cx).expect("the copy is tagged");
    assert!(
        metadata.starts_with("gpui-kit/block-editor/ansi/v1"),
        "{metadata:?}"
    );

    // Paste it at the end of the second block.
    caret_at(&editor, cx, 1, 5);
    keys(cx, "M-v");
    assert_eq!(
        source(&editor, cx),
        "```sh id=one\nred\n```\n\n```sh id=two\ngreenred\n```"
    );

    // The host is asked for the second block's snippet: the text around
    // the paste keeps its colour, and the pasted text takes the colour it
    // was copied with.
    let (id, snippet) = requested_snippet(&log).expect("the host is asked for the snippet");
    assert_eq!(id.as_deref(), Some("two"));
    assert_eq!(snippet.text, "greenred");
    assert_eq!(snippet.runs.len(), 2);
    assert_eq!(snippet.runs[0].range, 0..5);
    assert_eq!(snippet.runs[0].style.fg, AnsiColor::Indexed(2));
    assert_eq!(snippet.runs[1].range, 5..8);
    assert_eq!(snippet.runs[1].style.fg, AnsiColor::Indexed(1));
}

/// Styled text pasted into a plain code block makes that block an ANSI
/// block: the host writes a snippet and points the fence at it.
#[gpui::test]
fn styled_text_pasted_into_a_plain_block_asks_for_a_snippet(cx: &mut TestAppContext) {
    use crate::ansi::AnsiColor;

    let (editor, cx) = open_with_snippets(
        cx,
        "```sh id=one\nred\n```\n\n```sh\nplain\n```",
        two_snippets(),
    );
    let log = event_log(&editor, cx);

    select_in(&editor, cx, (0, 0), (0, 3));
    keys(cx, "M-c");
    caret_at(&editor, cx, 1, 5);
    keys(cx, "M-v");
    assert_eq!(
        source(&editor, cx),
        "```sh id=one\nred\n```\n\n```sh\nplainred\n```"
    );

    // The block named no snippet: the host writes one and points the
    // fence at it.
    let (id, snippet) = requested_snippet(&log).expect("the host is asked for the snippet");
    assert_eq!(id, None);
    assert_eq!(snippet.text, "plainred");
    let styled: Vec<_> = snippet
        .runs
        .iter()
        .filter(|run| run.style != crate::ansi::AnsiStyle::default())
        .collect();
    assert_eq!(styled.len(), 1);
    assert_eq!(styled[0].range, 5..8);
    assert_eq!(styled[0].style.fg, AnsiColor::Indexed(1));
}

/// Terminal output copied from a shell carries its capture: pasted into a
/// code block, the text keeps the colours it was printed with.
#[gpui::test]
fn a_capture_pasted_into_a_block_keeps_its_colours(cx: &mut TestAppContext) {
    use crate::ansi::AnsiColor;

    let (editor, cx) = open_with_snippets(cx, "```sh id=two\ngreen\n```", two_snippets());
    let log = event_log(&editor, cx);

    // The clipboard holds what the terminal printed: the text, and the
    // capture it was printed with.
    let metadata = crate::encode_capture(b"\x1b[31mred\x1b[0m").expect("the capture is text");
    cx.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string_with_metadata(
            "red".into(),
            metadata,
        ))
    });
    caret_at(&editor, cx, 0, 5);
    keys(cx, "M-v");
    assert_eq!(source(&editor, cx), "```sh id=two\ngreenred\n```");

    // The host is asked for the block's snippet: the pasted text takes the
    // colour it was printed with.
    let (id, snippet) = requested_snippet(&log).expect("the host is asked for the snippet");
    assert_eq!(id.as_deref(), Some("two"));
    assert_eq!(snippet.text, "greenred");
    let styled: Vec<_> = snippet
        .runs
        .iter()
        .filter(|run| run.style != crate::ansi::AnsiStyle::default())
        .collect();
    assert_eq!(styled.len(), 2);
    assert_eq!(styled[1].range, 5..8);
    assert_eq!(styled[1].style.fg, AnsiColor::Indexed(1));
}

/// Text that is not styled copies as plain text: there is nothing to keep.
#[gpui::test]
fn a_copy_out_of_a_plain_block_carries_no_styles(cx: &mut TestAppContext) {
    let (editor, cx) = open_with_snippets(
        cx,
        "```sh id=one\nred\n```\n\n```sh\nplain\n```",
        two_snippets(),
    );
    select_in(&editor, cx, (1, 0), (1, 5));
    keys(cx, "M-c");
    assert_eq!(clipboard_text(cx), "plain");
    assert_eq!(copy_tag(cx), None);
}

/// Styled text pasted into a paragraph is plain text: a paragraph has no
/// styles to keep.
#[gpui::test]
fn styled_text_pasted_into_a_paragraph_stays_plain(cx: &mut TestAppContext) {
    let (editor, cx) = open_with_snippets(cx, "```sh id=one\nred\n```\n\ntail", two_snippets());
    select_in(&editor, cx, (0, 0), (0, 3));
    keys(cx, "M-c");
    caret_at(&editor, cx, 1, 4);
    keys(cx, "M-v");
    assert_eq!(source(&editor, cx), "```sh id=one\nred\n```\n\ntailred");
}

/// Copying the code of an ANSI block carries its styles: the code is
/// copied with the colours it paints with.
#[gpui::test]
fn copying_the_code_of_an_ansi_block_carries_its_styles(cx: &mut TestAppContext) {
    use crate::context_menu::ContextAction;

    let (editor, cx) = open_with_snippets(cx, "```sh id=one\nred\n```", two_snippets());
    caret_at(&editor, cx, 0, 0);
    editor.update(cx, |editor, cx| {
        editor.context_menu_action(ContextAction::CopyCode, cx);
    });
    assert_eq!(clipboard_text(cx), "red");
    let metadata = copy_tag(cx).expect("the copy carries the styles");
    assert!(
        metadata.starts_with("gpui-kit/block-editor/ansi/v1"),
        "{metadata:?}"
    );
}
