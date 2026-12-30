//! Frame layout, projection caching and accessibility.

use super::*;

/// Perf (D9): steady frames rebuild nothing; a keystroke re-projects one
/// leaf, even in a long document.
#[gpui::test]
fn long_document_reprojects_one_leaf_per_keystroke(cx: &mut TestAppContext) {
    let mut doc = String::new();
    for i in 0..1200 {
        match i % 4 {
            0 => doc.push_str(&format!("## Heading {i}\n\n")),
            1 => doc.push_str(&format!("- item {i} with **bold** and `code`\n\n")),
            2 => doc.push_str(&format!("1. ordered {i}\n\n")),
            _ => doc.push_str(&format!(
                "Paragraph {i} with *italic* text that wraps a little.\n\n"
            )),
        }
    }
    let (editor, cx) = open(cx, &doc);
    let leaves = editor.read_with(cx, |e, _| e.model().document().leaves().count());
    assert!(leaves >= 1000, "{leaves}");
    let before = editor.read_with(cx, |e, _| (e.projection.built(), e.projection.rebuilds));
    draw(cx);
    let frame = std::time::Instant::now();
    cx.update(|window, cx| {
        window.refresh();
        let _ = window.draw(cx);
    });
    let frame = frame.elapsed();
    let steady = editor.read_with(cx, |e, _| (e.projection.built(), e.projection.rebuilds));
    assert_eq!(before, steady, "steady frames do not re-project");
    caret_at(&editor, cx, 500, 0);
    let t = std::time::Instant::now();
    type_text(cx, "x");
    let elapsed = t.elapsed();
    let after = editor.read_with(cx, |e, _| (e.projection.built(), e.projection.rebuilds));
    assert_eq!(after.0 - steady.0, 1, "one node re-projected");
    assert_eq!(after.1 - steady.1, 1);
    eprintln!(
        "perf: {leaves} leaves, full frame {frame:?}, keystroke+frame {elapsed:?} ({} build, test platform)",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
}

/// Culling (light virtualization): only blocks near the viewport are laid
/// out, and up/down still walks every block, including culled ones.
#[gpui::test]
fn culled_blocks_are_navigable(cx: &mut TestAppContext) {
    let doc: String = (0..600).map(|i| format!("paragraph {i}\n\n")).collect();
    let doc = doc.trim_end().to_string();
    let (editor, cx) = open(cx, &doc);
    draw(cx);
    draw(cx);
    let rendered = editor.read_with(cx, |e, _| e.cull.borrow().rendered);
    assert!(rendered < 200, "laid out {rendered} of 600");
    caret_at(&editor, cx, 0, 0);
    for _ in 0..450 {
        keys(cx, "down");
    }
    assert_eq!(caret_leaf(&editor, cx), Some(450));
    draw(cx);
    // The caret's block is laid out and has geometry.
    assert!(editor.read_with(cx, |e, _| {
        let c = e.model().caret().unwrap();
        e.frame.borrow().leaf(c.block).is_some()
    }));
    for _ in 0..450 {
        keys(cx, "up");
    }
    assert_eq!(caret_leaf(&editor, cx), Some(0));
    // Typing far down edits the right block.
    caret_at(&editor, cx, 599, 0);
    type_text(cx, "x");
    assert!(source(&editor, cx).ends_with("xparagraph 599"));
}

/// A long top-level list is culled in chunks; up/down crosses culled items
/// and ordered numbering continues across chunks.
#[gpui::test]
fn long_list_is_culled_in_chunks_and_navigable(cx: &mut TestAppContext) {
    let doc: String = (0..1000)
        .map(|i| format!("{}. item {i}\n", i + 1))
        .collect();
    let (editor, cx) = open(cx, &doc);
    draw(cx);
    draw(cx);
    let rendered = editor.read_with(cx, |e, _| e.cull.borrow().rendered);
    assert!(rendered < 10, "laid out {rendered} chunks of ~32");
    caret_at(&editor, cx, 0, 0);
    for _ in 0..300 {
        keys(cx, "down");
    }
    assert_eq!(caret_leaf(&editor, cx), Some(300));
    type_text(cx, "x");
    assert!(source(&editor, cx).contains("301. xitem 300\n"));
}

/// With a scroll handle, moving the caret into a culled block scrolls it
/// into view once the block is laid out.
#[gpui::test]
fn caret_is_scrolled_into_view(cx: &mut TestAppContext) {
    cx.update(crate::init_for_tests);
    let doc: String = (0..400).map(|i| format!("paragraph {i}\n\n")).collect();
    let handle = gpui::ScrollHandle::new();
    let scroll = handle.clone();
    let (root, cx) = cx.add_window_view(move |window, cx| {
        let editor = cx.new(|cx| {
            let mut state = BlockEditorState::new(window, cx).with_source(&doc);
            state.set_scroll_handle(scroll.clone());
            state
        });
        Scrolled(editor, scroll)
    });
    let editor = root.read_with(cx, |root, _| root.0.clone());
    cx.update(|window, cx| {
        let focus = editor.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    });
    draw(cx);
    draw(cx);
    let rendered = editor.read_with(cx, |e, _| e.cull.borrow().rendered);
    assert!(rendered < 100, "laid out {rendered} of 400");
    caret_at(&editor, cx, 0, 0);
    for _ in 0..200 {
        keys(cx, "down");
    }
    for _ in 0..4 {
        draw(cx);
    }
    assert_eq!(caret_leaf(&editor, cx), Some(200));
    let (caret, view) = editor.read_with(cx, |e, _| {
        let c = e.model().caret().unwrap();
        (e.frame.borrow().caret_bounds(c, px(1.)), handle.bounds())
    });
    let caret = caret.expect("caret block laid out");
    assert!(
        caret.top() >= view.top() - px(1.) && caret.bottom() <= view.bottom() + px(1.),
        "caret {caret:?} outside view {view:?}"
    );
    assert!(handle.offset().y < px(0.));
}

/// Phase 5 element-state reuse: a block culled while scrolled away keeps
/// its projected node and its shaped text, so scrolling back reshapes
/// nothing and rebuilds no node.
#[gpui::test]
fn scrolled_back_blocks_reuse_nodes_and_layouts(cx: &mut TestAppContext) {
    cx.update(crate::init_for_tests);
    let doc: String = (0..400).map(|i| format!("paragraph {i}\n\n")).collect();
    let handle = gpui::ScrollHandle::new();
    let scroll = handle.clone();
    let (root, cx) = cx.add_window_view(move |window, cx| {
        let editor = cx.new(|cx| {
            let mut state = BlockEditorState::new(window, cx).with_source(&doc);
            state.set_scroll_handle(scroll.clone());
            state
        });
        Scrolled(editor, scroll)
    });
    let editor = root.read_with(cx, |root, _| root.0.clone());
    for _ in 0..3 {
        draw(cx);
    }
    let built = editor.read_with(cx, |e, _| e.projection.built());
    // Scroll far down (the top blocks get culled), then back to the top.
    handle.set_offset(gpui::point(px(0.), px(-6000.)));
    for _ in 0..3 {
        draw(cx);
    }
    let culled_top = editor.read_with(cx, |e, _| {
        // Block 1 (block 0 holds the caret and stays pinned).
        let second = e.model().document().leaves().nth(1).unwrap().id();
        e.frame.borrow().leaf(second).is_none()
    });
    assert!(culled_top, "the top blocks are culled while scrolled away");
    handle.set_offset(gpui::point(px(0.), px(0.)));
    draw(cx);
    assert_eq!(
        editor.read_with(cx, |e, _| e.projection.built()),
        built,
        "no node rebuilt"
    );
}

/// Spacers are sized from top-to-next-top distances, so a block far down
/// sits at the same y whether the blocks above it are culled or not.
#[gpui::test]
fn culled_spacers_keep_block_positions(cx: &mut TestAppContext) {
    let doc: String = (0..300)
        .map(|i| match i % 3 {
            0 => format!("## Heading {i}\n\n"),
            1 => format!("- item {i}\n\n---\n\n"),
            _ => format!("paragraph {i}\n\n"),
        })
        .collect();
    let (editor, cx) = open(cx, &doc);
    // A text leaf well down the document (rules are atoms with no layout).
    let (target, id) = editor.read_with(cx, |e, _| {
        let doc = &e.model().doc;
        doc.leaves()
            .iter()
            .enumerate()
            .skip(250)
            .find(|(_, id)| doc.inline(**id).is_some())
            .map(|(ix, id)| (ix, *id))
            .unwrap()
    });
    caret_at(&editor, cx, target, 0);
    draw(cx);
    // A frame with culling off (no visible span yet) lays out everything.
    editor.update(cx, |e, cx| {
        e.cull.borrow_mut().visible = None;
        cx.notify();
    });
    cx.update(|window, cx| {
        let _ = window.draw(cx);
    });
    let full = editor.read_with(cx, |e, _| {
        e.frame.borrow().leaf(id).map(|l| l.bounds().top())
    });
    let full = full.expect("unculled frame");
    draw(cx);
    draw(cx);
    let (rendered, culled) = editor.read_with(cx, |e, _| {
        (
            e.cull.borrow().rendered,
            e.frame.borrow().leaf(id).map(|l| l.bounds().top()),
        )
    });
    assert!(rendered < 300, "culling active ({rendered})");
    let culled = culled.expect("caret block pinned");
    assert!((culled - full).abs() < px(0.5), "{culled:?} vs {full:?}");
}

#[gpui::test]
fn end_at_soft_wrap_stays_on_the_visual_line(cx: &mut TestAppContext) {
    let long = "word ".repeat(60);
    let (editor, cx) = open(cx, long.trim_end());
    caret_at(&editor, cx, 0, 0);
    draw(cx);
    keys(cx, "end");
    let (line_top, caret_top, offset) = editor.read_with(cx, |e, _| {
        let f = e.frame.borrow();
        let c = e.model().caret().unwrap();
        let leaf = f.leaf(c.block).unwrap();
        (
            leaf.caret_point(0).y,
            leaf.caret_point(c.offset).y,
            c.offset,
        )
    });
    assert!(offset > 0 && offset < long.trim_end().len(), "{offset}");
    assert_eq!(caret_top, line_top, "End stays on the first visual line");
    keys(cx, "home");
    assert_eq!(caret_leaf(&editor, cx), Some(0));
    assert_eq!(
        editor.read_with(cx, |e, _| e.model().caret().unwrap().offset),
        0
    );
}

/// With the default (editor-owned) scroll handle, caret-into-view is
/// consumed without a scroll owner (no panic, flag cleared).
#[gpui::test]
fn reveal_without_scroll_handle_is_a_noop(cx: &mut TestAppContext) {
    let doc: String = (0..400).map(|i| format!("p {i}\n\n")).collect();
    let (editor, cx) = open(cx, doc.trim_end());
    caret_at(&editor, cx, 399, 0);
    draw(cx);
    draw(cx);
    // The editor owns a default scroll handle (host-contract surface), so the
    // request is consumed against it; an owner may replace it.
    assert!(editor.read_with(cx, |e, _| !e.reveal.get()));
}

/// Phase 5: frames without an edit reuse the cached cull units and height
/// index (no per-frame walk of every block); an edit rebuilds them once.
#[gpui::test]
fn cull_units_are_cached_per_revision(cx: &mut TestAppContext) {
    let doc: String = (0..2000).map(|i| format!("paragraph {i}\n\n")).collect();
    let (editor, cx) = open(cx, &doc);
    draw(cx);
    draw(cx);
    let rebuilds =
        |cx: &mut VisualTestContext| editor.read_with(cx, |e, _| e.cull.borrow().index.rebuilds);
    let steady = rebuilds(cx);
    caret_at(&editor, cx, 1, 0);
    keys(cx, "down down right");
    draw(cx);
    assert_eq!(rebuilds(cx), steady, "selection changes do not rebuild");
    type_text(cx, "x");
    draw(cx);
    assert_eq!(rebuilds(cx), steady + 1, "one rebuild per edit");
    let rendered = editor.read_with(cx, |e, _| e.cull.borrow().rendered);
    assert!(rendered < 400, "culled: {rendered} of 2000 laid out");
}

/// Phase 5 accessibility: per-block roles and the D8 root value.
#[gpui::test]
fn accessibility_roles_and_cached_value(cx: &mut TestAppContext) {
    use gpui::Role;
    let (editor, cx) = open(
        cx,
        "# Title\n\ntext ![i](x.png)\n\n- a\n\n```\ncode\n```\n\n---",
    );
    draw(cx);
    let roles: Vec<_> = editor.update(cx, |e, _| {
        e.snapshot()
            .blocks
            .iter()
            .flat_map(|b| b.nodes.iter())
            .map(crate::element::block_role)
            .collect()
    });
    assert_eq!(
        roles,
        vec![
            Some((Role::Heading, Some(1))),
            Some((Role::Paragraph, None)),
            Some((Role::List, None)),
            Some((Role::Code, None)),
            Some((Role::Splitter, None)),
        ]
    );
    let value = editor.read_with(cx, |e, _| e.accessible_value());
    assert_eq!(value.as_ref(), "Title\ntext \na\ncode");
    // Cached for the current revision.
    let cached = editor.read_with(cx, |e, _| {
        e.a11y_value.borrow().as_ref().map(|(rev, _)| *rev) == Some(e.model().revision())
    });
    assert!(cached);
    caret_at(&editor, cx, 0, 5);
    type_text(cx, "!");
    let edited = editor.read_with(cx, |e, _| e.accessible_value());
    assert!(edited.starts_with("Title!\n"));
}

/// QA: empty paragraphs, list items, headings and table cells get a caret,
/// sized to the font (ascent + descent), not the full line box.
#[gpui::test]
fn empty_leaves_have_a_font_sized_caret(cx: &mut TestAppContext) {
    for (src, keys_) in [
        ("a", "end enter"),
        ("- a", "end enter"),
        ("# a", "end backspace"),
        ("| x | y |\n| --- | --- |\n|  | 2 |", ""),
    ] {
        let (editor, cx) = open(cx, src);
        caret_at(&editor, cx, if src.starts_with('|') { 2 } else { 0 }, 0);
        if !keys_.is_empty() {
            keys(cx, keys_);
        }
        draw(cx);
        let (caret, line) = editor.read_with(cx, |e, _| {
            let c = e.model().caret().unwrap();
            let f = e.frame.borrow();
            let leaf = f.leaf(c.block).expect("empty leaf is laid out");
            assert!(e.model().document().leaves().count() > 0);
            (f.caret_bounds(c, px(1.)).unwrap(), leaf.bounds())
        });
        assert!(caret.size.height > px(0.), "{src}");
        assert!(
            caret.size.height < line.size.height,
            "{src}: caret {caret:?} line {line:?}"
        );
        assert!(line.contains(&caret.center()), "{src}");
    }
}

#[gpui::test]
fn instance_typography_rewraps_heading_and_retains_caret(cx: &mut TestAppContext) {
    struct TypographyEditor {
        state: Entity<BlockEditorState>,
        font_size: Pixels,
        foreground: gpui::Hsla,
    }
    impl Render for TypographyEditor {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("typography-scroll")
                .w(px(320.))
                .h(px(160.))
                .overflow_y_scroll()
                .track_scroll(&self.state.read(cx).scroll_handle().unwrap())
                .child(
                    BlockEditor::new(&self.state)
                        .text_size(self.font_size)
                        .text_color(self.foreground),
                )
        }
    }

    cx.update(|cx| {
        cx.set_http_client(gpui::http_client::FakeHttpClient::create(|_| async {
            Err(anyhow::anyhow!(
                "outbound requests forbidden in editor test"
            ))
        }));
        crate::init_for_tests(cx);
    });
    let heading = "heading words that wrap over several visual lines";
    let tail = (0..80)
        .map(|i| format!("\n\nparagraph {i} has words that wrap over several visual lines"))
        .collect::<String>();
    let doc = format!("# {heading}{tail}");
    let (root, cx) = cx.add_window_view(|window, cx| TypographyEditor {
        state: cx.new(|cx| BlockEditorState::new(window, cx).with_source(&doc)),
        font_size: px(16.),
        foreground: gpui::black(),
    });
    let editor = root.read_with(cx, |root, _| root.state.clone());
    cx.update(|window, cx| {
        let focus = editor.read(cx).focus_handle.clone();
        window.focus(&focus, cx);
    });
    caret_at(&editor, cx, 0, 0);
    keys(cx, "end");
    let original_line_end = editor.read_with(cx, |state, _| state.model().caret().unwrap().offset);
    let last = editor.read_with(cx, |state, _| state.model().document().leaves().count() - 1);
    let len = editor.read_with(cx, |state, _| {
        state
            .model()
            .document()
            .leaves()
            .last()
            .unwrap()
            .text()
            .unwrap()
            .len()
    });
    caret_at(&editor, cx, last, len);
    draw(cx);
    let visible = |cx: &VisualTestContext| {
        editor.read_with(cx, |state, _| {
            let caret = state
                .frame
                .borrow()
                .caret_bounds(state.model().caret().unwrap(), px(1.))
                .unwrap();
            state
                .scroll_handle()
                .unwrap()
                .bounds()
                .contains(&caret.center())
        })
    };
    assert!(visible(cx));

    // Only the native element's instance text size changes. Width and rem
    // remain fixed; no explicit caret-reveal request repairs the result.
    root.update(cx, |root, cx| {
        root.font_size = px(32.);
        cx.notify();
    });
    draw(cx);
    draw(cx);
    assert!(
        visible(cx),
        "instance typography retains the caret in its owner"
    );
    assert_eq!(source(&editor, cx), doc);

    // A user may inspect another part of the document without moving the
    // caret. Paint-only changes and subsequent reflow must not pull them back.
    let scroll = editor.read_with(cx, |state, _| state.scroll_handle().unwrap());
    scroll.set_offset(gpui::point(px(0.), px(0.)));
    draw(cx);
    draw(cx);
    assert!(!visible(cx));
    let inspected_offset = scroll.offset();
    let selection = editor.read_with(cx, |state, _| state.model().selection().clone());
    root.update(cx, |root, cx| {
        root.foreground = gpui::white();
        cx.notify();
    });
    draw(cx);
    draw(cx);
    assert_eq!(
        scroll.offset(),
        inspected_offset,
        "color must not reveal the caret"
    );
    assert!(!visible(cx));
    root.update(cx, |root, cx| {
        root.font_size = px(40.);
        cx.notify();
    });
    draw(cx);
    draw(cx);
    assert_eq!(
        scroll.offset(),
        inspected_offset,
        "reflow must preserve manual scrolling"
    );
    assert!(!visible(cx));
    assert_eq!(
        editor.read_with(cx, |state, _| state.model().selection().clone()),
        selection
    );
    assert_eq!(source(&editor, cx), doc);

    caret_at(&editor, cx, 0, 0);
    keys(cx, "end");
    let wrapped_line_end = editor.read_with(cx, |state, _| state.model().caret().unwrap().offset);
    assert!(
        wrapped_line_end < original_line_end,
        "End follows the rewrapped body-relative heading"
    );
    type_text(cx, "X");
    assert_eq!(
        source(&editor, cx),
        format!(
            "# {}X{}{tail}",
            &heading[..wrapped_line_end],
            &heading[wrapped_line_end..]
        )
    );
}

/// The caret is the input's one-pixel line (main #3515), snapped to whole
/// device pixels like the input caret.
#[gpui::test]
fn caret_is_the_shared_one_pixel_line(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "hello");
    caret_at(&editor, cx, 0, 2);
    let width = editor.read_with(cx, |e, _| e.style.caret_width());
    assert_eq!(width, px(1.));
    let b = editor.read_with(cx, |e, _| {
        let c = e.model().caret().unwrap();
        e.frame
            .borrow()
            .caret_bounds(c, e.style.caret_width())
            .unwrap()
    });
    assert_eq!(b.size.width, px(1.));
    for scale in [1.0_f32, 1.5, 2.0] {
        let s = crate::support::snap_caret_to_device_pixels(
            gpui::Bounds::new(gpui::point(px(10.3), px(4.)), gpui::size(px(1.), px(18.))),
            scale,
        );
        let device = |p: gpui::Pixels| f32::from(p) * scale;
        assert!(
            (device(s.origin.x) - device(s.origin.x).round()).abs() < 1e-3,
            "{scale}"
        );
        assert!(device(s.size.width) >= 1.0 - 1e-3, "{scale}");
    }
}

struct Scrolled(Entity<BlockEditorState>, gpui::ScrollHandle);

impl Render for Scrolled {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("scroll")
            .w(px(600.))
            .h(px(300.))
            .overflow_y_scroll()
            .track_scroll(&self.1)
            .child(BlockEditor::new(&self.0))
    }
}
