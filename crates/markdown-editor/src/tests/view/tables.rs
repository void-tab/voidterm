//! Tables: cells, grips and table editing.

use super::*;

#[gpui::test]
fn table_cells_click_type_tab_and_cell_selection(cx: &mut TestAppContext) {
    // Leaves: a, x, y, 1, 2, b.
    let (editor, cx) = open(cx, TABLE_DOC);
    let original = source(&editor, cx);
    // Click in cell "1": a caret, not a node selection.
    let at = leaf_point(&editor, cx, 3, 1);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    assert_eq!(caret_leaf(&editor, cx), Some(3));
    type_text(cx, "0");
    keys(cx, "M-b");
    type_text(cx, "B");
    assert!(
        source(&editor, cx).contains("| 10**B** | 2 |"),
        "{}",
        source(&editor, cx)
    );
    // Arrows cross cell boundaries: right into "2", up into "y", down back.
    keys(cx, "right");
    assert_eq!(caret_leaf(&editor, cx), Some(4));
    keys(cx, "up");
    assert_eq!(caret_leaf(&editor, cx), Some(2));
    keys(cx, "down");
    assert_eq!(caret_leaf(&editor, cx), Some(4));
    // Shift+Tab / Tab move between cells; Tab in the last cell adds a row.
    keys(cx, "shift-tab");
    assert_eq!(caret_leaf(&editor, cx), Some(3));
    keys(cx, "tab tab");
    let s = source(&editor, cx);
    assert!(s.contains("| 10**B** | 2 |\n|  |  |"), "{s}");
    type_text(cx, "n");
    assert!(source(&editor, cx).contains("| n |  |"));
    keys(cx, "M-z M-z M-z M-z M-z");
    assert_eq!(source(&editor, cx), original);
    // Drag from "x" to "2": a cell selection; copy gives a table.
    let from = leaf_point(&editor, cx, 1, 0);
    let to = leaf_point(&editor, cx, 4, 1);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    assert!(editor.read_with(cx, |e, _| matches!(
        e.model().selection(),
        BlockSelection::Cells { .. }
    )));
    assert_eq!(editor.update(cx, |e, _| e.selection_ranges().len()), 4);
    keys(cx, "M-c");
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert_eq!(copied, "| x | y |\n| --- | --- |\n| 1 | 2 |");
    // Delete clears contents and keeps the table.
    keys(cx, "backspace");
    assert_eq!(
        source(&editor, cx),
        "a\n\n|  |  |\n| --- | --- |\n|  |  |\n\nb"
    );
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), original);
}

#[gpui::test]
fn backspace_after_table_selects_it_and_copy_round_trips(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, TABLE_DOC);
    let original = source(&editor, cx);
    let last = editor.read_with(cx, |e, _| e.model().document().leaves().count() - 1);
    caret_at(&editor, cx, last, 0);
    keys(cx, "backspace");
    assert_eq!(
        source(&editor, cx),
        original,
        "first Backspace only selects"
    );
    keys(cx, "M-c");
    let copied = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
    assert!(copied.starts_with("| x | y |"), "{copied:?}");
    assert!(original.contains(&copied));
    keys(cx, "M-x");
    assert_eq!(source(&editor, cx), "a\n\nb");
}

#[gpui::test]
fn table_rows_are_cached_per_row(cx: &mut TestAppContext) {
    let (editor, cx) = open(
        cx,
        "| a | b |\n| --- | --- |\n| 1 | 2 |\n| 3 | 4 |\n\nafter",
    );
    draw(cx);
    let steady = editor.read_with(cx, |e, _| e.projection.built());
    // Leaves: a, b, 1, 2, 3, 4, after. Typing into cell "3" rebuilds the
    // table and that one row.
    caret_at(&editor, cx, 4, 0);
    type_text(cx, "x");
    assert!(
        source(&editor, cx).contains("| x3 | 4 |"),
        "{}",
        source(&editor, cx)
    );
    let after = editor.read_with(cx, |e, _| e.projection.built());
    assert_eq!(after - steady, 2, "table + one row; other rows reused");
}

#[gpui::test]
fn copied_table_pastes_back_as_a_table(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, TABLE_DOC);
    let original = source(&editor, cx);
    let last = editor.read_with(cx, |e, _| e.model().document().leaves().count() - 1);
    caret_at(&editor, cx, last, 0);
    keys(cx, "backspace");
    keys(cx, "M-x");
    assert_eq!(source(&editor, cx), "a\n\nb");
    keys(cx, "M-v");
    assert_eq!(source(&editor, cx), original, "cut + paste round-trips");
    // Pasting again at the end of "b" appends a second copy and a paragraph.
    let last = editor.read_with(cx, |e, _| e.model().document().leaves().count() - 1);
    caret_at(&editor, cx, last, 1);
    keys(cx, "M-v");
    assert!(
        source(&editor, cx).ends_with("\n\nb\n\n| x | y |\n| --- | --- |\n| 1 | 2 |\n\n"),
        "{}",
        source(&editor, cx)
    );
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), original, "paste is one undo step");
}

/// Review fix: typing over a node-selected table replaces it with a
/// paragraph holding the text, as one undo step.
#[gpui::test]
fn typing_over_selected_table_replaces_it(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, TABLE_DOC);
    let original = source(&editor, cx);
    let last = editor.read_with(cx, |e, _| e.model().document().leaves().count() - 1);
    caret_at(&editor, cx, last, 0);
    keys(cx, "backspace");
    type_text(cx, "z");
    assert_eq!(source(&editor, cx), "a\n\nz\n\nb");
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), original, "one undo step");
    keys(cx, "M-shift-z");
    assert_eq!(source(&editor, cx), "a\n\nz\n\nb", "redo replays both");
}

/// QA: a click anywhere in an empty cell's area puts the caret in that cell,
/// and Backspace after a table selects the table node, then deletes it.
#[gpui::test]
fn empty_cell_click_and_table_node_backspace(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "| x | y |\n| --- | --- |\n|  |  |\n\nb");
    let (cell, at) = editor.read_with(cx, |e, _| {
        let id = e.model().document().leaves().nth(3).unwrap().id();
        let b = e.frame.borrow().leaf(id).unwrap().bounds();
        (id, gpui::point(b.left() + px(2.), b.center().y))
    });
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    draw(cx);
    assert_eq!(
        editor.read_with(cx, |e, _| e.model().caret().map(|c| c.block)),
        Some(cell)
    );
    caret_at(&editor, cx, 4, 0);
    keys(cx, "backspace");
    assert!(editor.read_with(cx, |e, _| matches!(
        e.model().selection(),
        BlockSelection::Blocks { .. }
    )));
    assert!(
        source(&editor, cx).contains("| x |"),
        "first Backspace only selects"
    );
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), "b");
}

/// QA: the block handle. A click on a table's corner handle, or in the left
/// edge of a code block (left of its text), selects it as a node; Backspace then deletes it.
#[gpui::test]
fn left_edge_click_node_selects_table_and_code_block(cx: &mut TestAppContext) {
    for src in [
        "a\n\n| x | y |\n| --- | --- |\n| 1 | 2 |\n\nb",
        "a\n\n```\ncode\n```\n\nb",
    ] {
        let (editor, cx) = open(cx, src);
        let at = if src.contains('|') {
            table_handle_point(&editor, cx)
        } else {
            editor.read_with(cx, |e, _| {
                let id = e.model().document().leaves().nth(1).unwrap().id();
                let b = e.frame.borrow().leaf(id).unwrap().bounds();
                gpui::point(b.left() - px(4.), b.center().y)
            })
        };
        assert!(at.x > px(0.), "{src}: the handle is inside the editor");
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        draw(cx);
        assert!(
            editor.read_with(cx, |e, _| matches!(
                e.model().selection(),
                BlockSelection::Blocks { .. }
            )),
            "{src}"
        );
        keys(cx, "backspace");
        assert_eq!(source(&editor, cx), "a\n\nb", "{src}");
    }
}

#[gpui::test]
fn d13_table_rule_on_enter(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "Start");
    caret_at(&editor, cx, 0, 5);
    keys(cx, "end enter");
    ime_type(&editor, cx, "| Name | **Age** |");
    // Not on the closing '|': still a paragraph.
    assert_eq!(source(&editor, cx), "Start\n\n\\| Name \\| **Age** \\|");
    keys(cx, "enter");
    assert_eq!(
        source(&editor, cx).trim_end(),
        "Start\n\n| Name | **Age** |\n| --- | --- |\n|  |  |"
    );
    assert_eq!(caret_cell(&editor, cx), Some((1, 0)));
    ime_type(&editor, cx, "Ann");
    assert!(source(&editor, cx).contains("| Ann |  |"));
    keys(cx, &format!("{M}-z"));
    keys(cx, &format!("{M}-z"));
    assert_eq!(source(&editor, cx), "Start\n\n\\| Name \\| **Age** \\|");
    // A one-cell row and a non-row are handled; disabled rule types literally.
    let (editor, cx) = open(cx, "| solo |");
    caret_at(&editor, cx, 0, 8);
    keys(cx, "enter");
    assert_eq!(source(&editor, cx).trim_end(), "| solo |\n| --- |\n|  |");
    let (editor, cx) = open(cx, "a | b |");
    caret_at(&editor, cx, 0, 7);
    keys(cx, "enter");
    assert!(!source(&editor, cx).contains("---"));
}

#[gpui::test]
fn d13_enter_in_tables(cx: &mut TestAppContext) {
    let src = "| h1 | h2 |\n| --- | --- |\n| a | b |\n| c | d |";
    let (editor, cx) = open(cx, src);
    // Header (0,1) -> next row, same column; no undo step.
    caret_at(&editor, cx, 1, 1);
    keys(cx, "enter");
    assert_eq!(caret_cell(&editor, cx), Some((1, 1)));
    assert_eq!(source(&editor, cx).trim_end(), src);
    keys(cx, "enter");
    assert_eq!(caret_cell(&editor, cx), Some((2, 1)));
    // Last row: append an empty row, caret in its first cell.
    keys(cx, "enter");
    assert_eq!(caret_cell(&editor, cx), Some((3, 0)));
    assert_eq!(source(&editor, cx).trim_end(), format!("{src}\n|  |  |"));
    // All-empty row: removed, caret in a new paragraph after the table.
    keys(cx, "enter");
    assert_eq!(caret_cell(&editor, cx), None);
    ime_type(&editor, cx, "after");
    assert_eq!(source(&editor, cx).trim_end(), format!("{src}\n\nafter"));
    // One undo step each.
    keys(cx, &format!("{M}-z"));
    keys(cx, &format!("{M}-z"));
    assert_eq!(source(&editor, cx).trim_end(), format!("{src}\n|  |  |"));
    keys(cx, &format!("{M}-z"));
    assert_eq!(source(&editor, cx).trim_end(), src);
}

#[gpui::test]
fn d13_shift_enter_is_a_cell_soft_break(cx: &mut TestAppContext) {
    let src = "| h |\n| --- |\n| ab |";
    let (editor, cx) = open(cx, src);
    caret_at(&editor, cx, 1, 1);
    keys(cx, "shift-enter");
    assert_eq!(source(&editor, cx).trim_end(), "| h |\n| --- |\n| a<br>b |");
    keys(cx, &format!("{M}-z"));
    assert_eq!(source(&editor, cx).trim_end(), src);
    // Round trip.
    let br = "| x<br>y | z |\n| --- | --- |\n| 1<br>2<br>3 |  |";
    let (editor, cx) = open(cx, br);
    assert_eq!(source(&editor, cx).trim_end(), br);
    // Tab unchanged: next cell, text selected.
    caret_at(&editor, cx, 0, 0);
    keys(cx, "tab");
    assert_eq!(caret_cell(&editor, cx), Some((0, 1)));
}

#[gpui::test]
fn d13_leave_table_with_down_or_secondary_enter(cx: &mut TestAppContext) {
    let src = "| h |\n| --- |\n| a |";
    // Cmd/Ctrl+Enter with no block after: creates a paragraph (undoable).
    let (editor, cx) = open(cx, src);
    caret_at(&editor, cx, 0, 1);
    keys(cx, &format!("{M}-enter"));
    assert_eq!(caret_cell(&editor, cx), None);
    ime_type(&editor, cx, "p");
    assert_eq!(source(&editor, cx).trim_end(), format!("{src}\n\np"));
    // Down past the last row into an existing paragraph: no new block.
    let (editor, cx) = open(cx, &format!("{src}\n\nnext"));
    caret_at(&editor, cx, 1, 1);
    keys(cx, "down");
    assert_eq!(caret_cell(&editor, cx), None);
    assert_eq!(source(&editor, cx).trim_end(), format!("{src}\n\nnext"));
    ime_type(&editor, cx, "X");
    assert_eq!(source(&editor, cx).trim_end(), format!("{src}\n\nXnext"));
    // Down with nothing after creates one; one undo removes it.
    let (editor, cx) = open(cx, src);
    caret_at(&editor, cx, 1, 1);
    keys(cx, "down");
    assert_eq!(caret_cell(&editor, cx), None);
    assert_eq!(source(&editor, cx).trim_end(), src);
    keys(cx, &format!("{M}-z"));
    assert_eq!(
        caret_cell(&editor, cx),
        Some((1, 0)).or(caret_cell(&editor, cx))
    );
}

#[gpui::test]
fn d18_a_table_the_selection_touches_is_copied_whole(cx: &mut TestAppContext) {
    let doc = "intro\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\noutro";
    // Leaves: intro, a, b, 1, 2, outro. Ends inside the first cell.
    let (clip, _) = copy_blocks_paste(cx, doc, (0, 2), (1, 1));
    assert_eq!(clip, "tro\n\n| a | b |\n| --- | --- |\n| 1 | 2 |");
    // Starts in a cell of the table.
    let (clip, _) = copy_blocks_paste(cx, doc, (4, 0), (5, 3));
    assert_eq!(clip, "| a | b |\n| --- | --- |\n| 1 | 2 |\n\nout");
}

#[gpui::test]
fn d17_table_cell_copy_still_copies_structure(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "| **x** | y |\n| --- | --- |\n| `1` | 2 |");
    let from = leaf_point(&editor, cx, 0, 0);
    let to = leaf_point(&editor, cx, 3, 1);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
    keys(cx, "M-c");
    assert_eq!(
        clipboard_text(cx),
        "| **x** | y |\n| --- | --- |\n| `1` | 2 |"
    );
    // Marks inside a single cell's text survive a copy/paste too.
    let (editor, cx) = open(cx, "| **x** y | z |\n| --- | --- |\n| a | b |");
    select_in(&editor, cx, (0, 0), (0, 3));
    keys(cx, "M-c");
    assert_eq!(clipboard_text(cx), "**x** y");
    caret_at(&editor, cx, 3, 1);
    keys(cx, "M-v");
    assert_eq!(
        source(&editor, cx),
        "| **x** y | z |\n| --- | --- |\n| a | b**x** y |"
    );
}

#[gpui::test]
fn d19_backspace_at_heading_start_after_a_table_keeps_the_table(cx: &mut TestAppContext) {
    let table = "| a | b |\n| --- | --- |\n| 1 | 2 |";
    let (editor, cx) = open(cx, &format!("{table}\n\n# H"));
    let last = editor.read_with(cx, |e, _| e.model().document().leaves().count() - 1);
    caret_at(&editor, cx, last, 0);
    keys(cx, "backspace");
    assert_eq!(source(&editor, cx), format!("{table}\n\nH"));
    // The table was neither selected nor deleted; the caret stays in the text.
    assert_eq!(
        caret_text_and_kind(&editor, cx),
        ("H".to_string(), Some(BlockKind::Paragraph))
    );
}

#[gpui::test]
fn d20_table_shortcuts_through_the_key_path(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, &format!("intro\n\n{TBL}"));
    caret_at(&editor, cx, 3, 0); // "1"
    keys(cx, "M-alt-right");
    let right = "| a |  | b |\n| --- | --- | --- |\n| 1 |  | 2 |";
    assert_eq!(source(&editor, cx), format!("intro\n\n{right}"));
    keys(cx, "M-z");
    assert_eq!(source(&editor, cx), format!("intro\n\n{TBL}"));
    keys(cx, "M-shift-z");
    assert_eq!(source(&editor, cx), format!("intro\n\n{right}"));
    keys(cx, "M-z");
    caret_at(&editor, cx, 3, 0);
    keys(cx, "M-alt-left");
    assert_eq!(
        source(&editor, cx),
        "intro\n\n|  | a | b |\n| --- | --- | --- |\n|  | 1 | 2 |"
    );
    keys(cx, "M-z");
    caret_at(&editor, cx, 3, 0);
    keys(cx, "M-alt-up");
    assert_eq!(
        source(&editor, cx),
        "intro\n\n| a | b |\n| --- | --- |\n|  |  |\n| 1 | 2 |"
    );
    keys(cx, "M-z");
    caret_at(&editor, cx, 3, 0);
    keys(cx, "M-alt-down");
    assert_eq!(source(&editor, cx), format!("intro\n\n{TBL}\n|  |  |"));
    // Delete: a body row goes; the caret moves to a neighbouring row.
    keys(cx, "M-alt-backspace");
    assert_eq!(source(&editor, cx), format!("intro\n\n{TBL}"));
    caret_at(&editor, cx, 3, 0);
    keys(cx, "M-alt-backspace");
    assert_eq!(source(&editor, cx), "intro\n\n| a | b |\n| --- | --- |");
    // In the header row it does nothing.
    keys(cx, "M-alt-backspace");
    assert_eq!(source(&editor, cx), "intro\n\n| a | b |\n| --- | --- |");
    keys(cx, "M-z");
    // A whole column selected: the column goes.
    let table = editor.read_with(cx, |e, _| e.frame.borrow().tables[0].0);
    editor.update(cx, |e, _| {
        e.model
            .select_table_line(table, crate::TableLine::Column(0))
            .unwrap();
    });
    keys(cx, "M-alt-backspace");
    assert_eq!(source(&editor, cx), "intro\n\n| b |\n| --- |\n| 2 |");
    // Outside a table the keys do nothing to the document.
    caret_at(&editor, cx, 0, 2);
    keys(cx, "M-alt-left M-alt-up M-alt-backspace");
    assert_eq!(source(&editor, cx), "intro\n\n| b |\n| --- |\n| 2 |");
}

#[gpui::test]
fn d20_grips_show_on_hover_and_a_click_opens_the_menu(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, &format!("intro\n\n{TBL}\n\nafter"));
    let (table, b) = editor.read_with(cx, |e, _| e.frame.borrow().tables[0]);
    // Away from the table: no grips.
    cx.simulate_mouse_move(
        gpui::point(b.left() + px(4.), b.top() - px(60.)),
        None,
        Default::default(),
    );
    draw(cx);
    assert!(editor.read_with(cx, |e, _| e.table_hover.is_empty()));
    // Over the second column of the body row: its column and row grips.
    let over = gpui::point(b.right() - px(4.), b.bottom() - px(4.));
    cx.simulate_mouse_move(over, None, Default::default());
    draw(cx);
    assert_eq!(
        editor.read_with(cx, |e, _| e.table_hover.clone()),
        vec![
            (table, crate::TableLine::Column(1)),
            (table, crate::TableLine::Row(1))
        ]
    );
    let grip = editor.read_with(cx, |e, _| {
        e.table_grips_at(over)
            .into_iter()
            .find(|(_, l, _)| *l == crate::TableLine::Column(1))
            .unwrap()
            .2
    });
    cx.simulate_mouse_move(grip.center(), None, Default::default());
    cx.simulate_click(grip.center(), Default::default());
    draw(cx);
    editor.read_with(cx, |e, _| {
        assert!(e.table_menu_open());
        assert!(e.model.whole_columns_selected());
        assert_eq!(e.table_menu_align(), Some(crate::ColumnAlign::None));
    });
    // Alignment from the menu keeps it open and shows the new value.
    editor.update(cx, |e, cx| {
        e.table_menu_action(
            crate::TableEdit::SetColumnAlign(crate::ColumnAlign::Right),
            cx,
        )
    });
    draw(cx);
    assert_eq!(
        source(&editor, cx),
        "intro\n\n| a | b |\n| --- | ---: |\n| 1 | 2 |\n\nafter"
    );
    assert_eq!(
        editor.read_with(cx, |e, _| e.table_menu_align()),
        Some(crate::ColumnAlign::Right)
    );
    // Insert column left: one step, the menu closes.
    editor.update(cx, |e, cx| {
        e.table_menu_action(crate::TableEdit::AddColumnLeft, cx)
    });
    draw(cx);
    assert!(!editor.read_with(cx, |e, _| e.table_menu_open()));
    assert_eq!(
        source(&editor, cx),
        "intro\n\n| a |  | b |\n| --- | --- | ---: |\n| 1 |  | 2 |\n\nafter"
    );
    keys(cx, "M-z");
    assert_eq!(
        source(&editor, cx),
        "intro\n\n| a | b |\n| --- | ---: |\n| 1 | 2 |\n\nafter"
    );
    // Row menu on the header: Delete row is disabled.
    editor.update(cx, |e, cx| {
        e.open_table_menu_for(table, crate::TableLine::Row(0), cx)
    });
    draw(cx);
    editor.update(cx, |e, cx| {
        e.table_menu_action(crate::TableEdit::RemoveRow, cx)
    });
    draw(cx);
    assert!(editor.read_with(cx, |e, _| e.table_menu_open()));
    assert!(source(&editor, cx).contains("| a | b |"));
    // Escape closes it.
    keys(cx, "escape");
    assert!(!editor.read_with(cx, |e, _| e.table_menu_open()));
    // Body row menu: Delete row works.
    editor.update(cx, |e, cx| {
        e.open_table_menu_for(table, crate::TableLine::Row(1), cx)
    });
    editor.update(cx, |e, cx| {
        e.table_menu_action(crate::TableEdit::RemoveRow, cx)
    });
    draw(cx);
    assert_eq!(
        source(&editor, cx),
        "intro\n\n| a | b |\n| --- | ---: |\n\nafter"
    );
}

#[gpui::test]
fn d20_caret_x_follows_cell_alignment(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, ALIGNED);
    let cell_box = |ix: usize| {
        editor.read_with(cx, |e, _| {
            let f = e.frame.borrow();
            let id = f.leaves[ix].info.block;
            f.cell_boxes.get(&id).copied().expect("cell box")
        })
    };
    // Row 1: a (Left), "centred text" (Centre), 42 (Right), plain (None).
    let (b, x0, _) = cell_carets(&editor, cx, 4);
    assert_eq!(x0, b.left(), "left");
    // Centre: the text sits in the middle of its cell (the cell box also
    // holds the 1px column rule on its right).
    let (_, x0, x1c) = cell_carets(&editor, cx, 5);
    let cell = cell_box(5);
    assert!(
        ((x0 + x1c) / 2. - (cell.left() + cell.right()) / 2.).abs() < px(1.),
        "centre: text {x0:?}..{x1c:?} in cell {cell:?}"
    );
    // Right: the text ends at its element's right edge, against the cell's
    // right side, with the slack on its left.
    let (b, x0, x1r) = cell_carets(&editor, cx, 6);
    assert!(
        (x1r - b.right()).abs() < px(0.6),
        "right end at the right edge"
    );
    let cell = cell_box(6);
    assert!(
        x0 - cell.left() > cell.right() - x1r,
        "right start shifted: text {x0:?}..{x1r:?} in cell {cell:?}"
    );
    let (b, x0n, _) = cell_carets(&editor, cx, 7);
    assert_eq!(x0n, b.left(), "none");
}

#[gpui::test]
fn d20_clicks_in_aligned_cells_land_where_the_text_is(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, ALIGNED);
    // Click just right of the "42" text: caret after "42" in that cell.
    let (b, _, end) = cell_carets(&editor, cx, 6);
    let y = b.center().y;
    cx.simulate_click(gpui::point(end - px(1.), y), Modifiers::none());
    draw(cx);
    let id42 = editor.read_with(cx, |e, _| e.frame.borrow().leaves[6].info.block);
    assert_eq!(
        editor.read_with(cx, |e, _| e.model().caret()),
        Some(BlockPosition::new(id42, 2))
    );
    // Click in the empty space left of "42" (the cell's slack and padding):
    // still that cell, at its start.
    let cells = editor.read_with(cx, |e, _| e.frame.borrow().cell_boxes.get(&id42).copied());
    let cell = cells.unwrap();
    cx.simulate_click(gpui::point(cell.left() + px(3.), y), Modifiers::none());
    draw(cx);
    assert_eq!(
        editor.read_with(cx, |e, _| e.model().caret()),
        Some(BlockPosition::new(id42, 0))
    );
    // The centred cell: a click on its first glyph's left half is offset 0.
    let (b5, x0, _) = cell_carets(&editor, cx, 5);
    cx.simulate_click(gpui::point(x0 + px(1.), b5.center().y), Modifiers::none());
    draw(cx);
    let idc = editor.read_with(cx, |e, _| e.frame.borrow().leaves[5].info.block);
    assert_eq!(
        editor.read_with(cx, |e, _| e.model().caret()),
        Some(BlockPosition::new(idc, 0))
    );
}

#[gpui::test]
fn d20_grips_and_hits_match_cells_for_aligned_uneven_wrapped_tables(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, ALIGNED);
    assert_grips_match_cells(&editor, cx, "aligned + wrapped");
    let (editor, cx) = open(
        cx,
        "| k | value |\n| --- | ---: |\n| one | 1 |\n| two | 22 |",
    );
    assert_grips_match_cells(&editor, cx, "left + right, uneven");
    let (editor, cx) = open(
        cx,
        "| a | b | c |\n| :---: | :---: | :---: |\n| 1 | 22 | 333 |",
    );
    assert_grips_match_cells(&editor, cx, "all centred");
    // gpui-kit 0.10 shrinks aligned cell text to its width: a centred
    // column of empty cells still tiles between its neighbours.
    let (editor2, cx2) = open(cx, "| a | | c |\n| --- | :---: | ---: |\n| one | | 3 |");
    assert_grips_match_cells(&editor2, cx2, "empty centred column");
    // After inserting and deleting columns the grid follows.
    caret_at(&editor, cx, 3, 0);
    keys(cx, "M-alt-right");
    assert_grips_match_cells(&editor, cx, "column inserted");
    keys(cx, "M-alt-left");
    assert_grips_match_cells(&editor, cx, "two inserted");
    let table = editor.read_with(cx, |e, _| e.frame.borrow().grids[0].table);
    editor.update(cx, |e, _| {
        e.model
            .select_table_line(table, crate::TableLine::Column(0))
            .unwrap();
    });
    keys(cx, "M-alt-backspace");
    assert_grips_match_cells(&editor, cx, "column deleted");
}

#[gpui::test]
fn d20_grips_follow_resize_and_scroll(cx: &mut TestAppContext) {
    cx.update(crate::init_for_tests);
    let src = format!(
        "{}\n\n{ALIGNED}\n\n{}",
        "para\n\n".repeat(12),
        "tail\n\n".repeat(12)
    );
    let scroll = gpui::ScrollHandle::new();
    let s2 = scroll.clone();
    let (root, cx) = cx.add_window_view(move |window, cx| {
        let editor = cx.new(|cx| BlockEditorState::new(window, cx).with_source(&src));
        Resizable(editor, s2, 700.)
    });
    let editor = root.read_with(cx, |r, _| r.0.clone());
    draw(cx);
    // Scroll the table into view, then check.
    scroll.set_offset(gpui::point(px(0.), px(-300.)));
    draw(cx);
    draw(cx);
    assert_grips_match_cells(&editor, cx, "scrolled");
    let top_before = editor.read_with(cx, |e, _| e.frame.borrow().grids[0].bounds.top());
    scroll.set_offset(gpui::point(px(0.), px(-340.)));
    draw(cx);
    draw(cx);
    let top_after = editor.read_with(cx, |e, _| e.frame.borrow().grids[0].bounds.top());
    assert!(
        (top_before - top_after - px(40.)).abs() < px(1.),
        "{top_before:?} {top_after:?}"
    );
    assert_grips_match_cells(&editor, cx, "scrolled further");
    root.update(cx, |r, cx| {
        r.2 = 420.;
        cx.notify();
    });
    draw(cx);
    draw(cx);
    assert_grips_match_cells(&editor, cx, "narrower window");
}

#[gpui::test]
fn d20_grab_cursor_over_a_grip(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, ALIGNED);
    let over = editor.read_with(cx, |e, _| {
        let g = e.frame.borrow().grids[0].clone();
        gpui::point(
            (g.cols[2].0 + g.cols[2].1) / 2.,
            (g.rows[1].0 + g.rows[1].1) / 2.,
        )
    });
    cx.simulate_mouse_move(over, None, Modifiers::none());
    draw(cx);
    assert!(!editor.read_with(cx, |e, _| e.grip_hover));
    let grip = editor.read_with(cx, |e, _| e.table_grips_at(over)[0].2);
    cx.simulate_mouse_move(grip.center(), None, Modifiers::none());
    draw(cx);
    assert!(editor.read_with(cx, |e, _| e.grip_hover));
}

#[gpui::test]
fn table_cell_deletes_stay_in_the_cell(cx: &mut TestAppContext) {
    let src = "| ab cd | x |\n| --- | --- |\n| y | z |";
    let (editor, cx) = open(cx, src);
    caret_at(&editor, cx, 0, 5);
    keys(cx, &format!("{WD}-backspace"));
    assert_eq!(source(&editor, cx), "| ab | x |\n| --- | --- |\n| y | z |");
    keys(cx, &format!("{WD}-backspace"));
    assert_eq!(source(&editor, cx), "|  | x |\n| --- | --- |\n| y | z |");
    let emptied = source(&editor, cx);
    // At the cell's edges: nothing, never a join.
    keys(cx, &format!("{WD}-backspace {WD}-delete"));
    act(cx, crate::state::DeleteToLineStart);
    act(cx, crate::state::DeleteToLineEnd);
    assert_eq!(source(&editor, cx), emptied);
    assert_eq!(caret_pos(&editor, cx), (0, 0));

    let (editor, cx) = open(cx, src);
    for (leaf, off) in [(1, 0), (1, 1), (0, 5), (2, 0)] {
        caret_at(&editor, cx, leaf, off);
        if off == 0 {
            keys(cx, &format!("{WD}-backspace"));
            act(cx, crate::state::DeleteToLineStart);
        } else {
            keys(cx, &format!("{WD}-delete"));
            act(cx, crate::state::DeleteToLineEnd);
        }
        assert_eq!(source(&editor, cx), src, "cell {leaf} at {off}");
    }
    // Inside a cell, line deletes take the cell's text on that side.
    caret_at(&editor, cx, 0, 2);
    act(cx, crate::state::DeleteToLineEnd);
    assert_eq!(source(&editor, cx), "| ab | x |\n| --- | --- |\n| y | z |");
}

/// The whole-table handle is a square at the frame's outer top-left corner,
/// clear of the row and column grips; the table's left edge (where the row
/// grips are) no longer node-selects the table.
#[gpui::test]
fn table_corner_handle_is_separate_from_row_and_column_grips(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "a\n\n| x | y |\n| --- | --- |\n| 1 | 2 |\n\nb");
    let (table, handle, grid) = editor.read_with(cx, |e, _| {
        let (table, handle) = e.table_handles()[0];
        (table, handle, e.frame.borrow().grids[0].bounds)
    });
    assert_eq!(handle.size.width, handle.size.height, "square");
    assert!(
        handle.left() < grid.left() && handle.top() < grid.top(),
        "outside, top-left"
    );
    // No grip of any row or column overlaps it, wherever the pointer is.
    for at in [handle.center(), grid.origin, grid.center()] {
        for (_, _, grip) in editor.read_with(cx, |e, _| e.table_grips_at(at)) {
            assert!(!grip.intersects(&handle), "{grip:?} vs {handle:?}");
        }
    }
    let row_grip_spot = gpui::point(grid.left() + px(2.), grid.center().y);
    assert!(editor.read_with(cx, |e, _| e.block_handle_at(row_grip_spot).is_none()));
    let on_handle = table_handle_point(&editor, cx);
    assert_eq!(
        editor.read_with(cx, |e, _| e.drag_handle_at(on_handle)),
        Some(table)
    );
}

const TABLE_DOC: &str = "a\n\n| x | y |\n| --- | --- |\n| 1 | 2 |\n\nb";

const TBL: &str = "| a | b |\n| --- | --- |\n| 1 | 2 |";

const ALIGNED: &str = "| Left | Centre | Right | None |\n| :--- | :---: | ---: | --- |\n| a | centred text | 42 | plain |\n| a longer left cell whose text should wrap onto a second line in the column | x | 1234567 | y |";

/// Leaf `ix`: its text bounds, unshifted text width, and caret x at 0 / end.
fn cell_carets(
    editor: &Entity<BlockEditorState>,
    cx: &VisualTestContext,
    ix: usize,
) -> (gpui::Bounds<Pixels>, Pixels, Pixels) {
    editor.read_with(cx, |e, _| {
        let f = e.frame.borrow();
        let leaf = &f.leaves[ix];
        (
            leaf.bounds(),
            leaf.caret_point(0).x,
            leaf.caret_point(leaf.info.len).x,
        )
    })
}

/// Every probe point inside the table: the hovered column / row (grips)
/// match the cell a click there would hit, and grips sit centred above the
/// column / beside the row.
fn assert_grips_match_cells(editor: &Entity<BlockEditorState>, cx: &VisualTestContext, what: &str) {
    editor.read_with(cx, |e, _| {
        let f = e.frame.borrow();
        assert!(!f.grids.is_empty(), "{what}: a table grid");
        let g = f.grids[0].clone();
        // Columns and rows tile the table.
        for w in g.cols.windows(2) {
            assert!(
                (w[0].1 - w[1].0).abs() < px(1.5),
                "{what}: columns touch {:?}",
                g.cols
            );
        }
        for w in g.rows.windows(2) {
            assert!(
                (w[0].1 - w[1].0).abs() < px(1.5),
                "{what}: rows touch {:?}",
                g.rows
            );
        }
        let grid = crate::table::grid(&e.model.doc, g.table);
        drop(f);
        for (r, (t, bt)) in g.rows.iter().enumerate() {
            for (c, (l, rt)) in g.cols.iter().enumerate() {
                for fx in [0.1f32, 0.5, 0.9] {
                    let at = gpui::point(*l + (*rt - *l) * fx, (*t + *bt) / 2.);
                    let grips = e.table_grips_at(at);
                    assert_eq!(grips.len(), 2, "{what}");
                    assert_eq!(grips[0].1, crate::TableLine::Column(c), "{what} at {at:?}");
                    assert_eq!(grips[1].1, crate::TableLine::Row(r), "{what} at {at:?}");
                    let mid = (*l + *rt) / 2.;
                    assert!(
                        (grips[0].2.center().x - mid).abs() < px(1.),
                        "{what}: column grip centred"
                    );
                    assert!(
                        grips[0].2.bottom() <= g.bounds.top(),
                        "{what}: column grip above"
                    );
                    assert!(
                        grips[1].2.right() <= g.bounds.left(),
                        "{what}: row grip left"
                    );
                    let hit = e.frame.borrow().hit_test(at).unwrap();
                    assert_eq!(hit.block, grid[r][c], "{what}: hit test at {at:?}");
                }
            }
        }
    });
}

struct Resizable(Entity<BlockEditorState>, gpui::ScrollHandle, f32);

impl Render for Resizable {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("scroller")
            .w(px(self.2))
            .h(px(200.))
            .overflow_y_scroll()
            .track_scroll(&self.1)
            .child(BlockEditor::new(&self.0))
    }
}

/// Dragging the line between two columns resizes the left column, and the
/// width is written into the delimiter row as dashes.
#[gpui::test]
fn dragging_a_column_boundary_resizes_the_column(cx: &mut TestAppContext) {
    let (editor, cx) = open(cx, "| a | b |\n| --- | --- |\n| 1 | 2 |");
    draw(cx);
    let (edge, top, bottom, width) = editor.read_with(cx, |e, _| {
        let grid = &e.frame.borrow().grids[0];
        let (left, right) = grid.cols[0];
        (
            right,
            grid.bounds.top(),
            grid.bounds.bottom(),
            f32::from(right - left),
        )
    });
    let at = gpui::point(edge, (top + bottom) / 2.);
    cx.simulate_mouse_move(at, None, Modifiers::none());
    draw(cx);
    assert!(
        editor.read_with(cx, |e, _| e.pointer_table_resize),
        "the boundary does not show a resize cursor"
    );

    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    let moved = gpui::point(edge + px(40.), at.y);
    cx.simulate_mouse_move(moved, Some(MouseButton::Left), Modifiers::none());
    draw(cx);
    cx.simulate_mouse_up(moved, MouseButton::Left, Modifiers::none());
    draw(cx);

    let resized = editor.read_with(cx, |e, _| {
        let grid = &e.frame.borrow().grids[0];
        let (left, right) = grid.cols[0];
        f32::from(right - left)
    });
    assert!(
        resized > width + 30.,
        "the column did not follow the pointer: {width} -> {resized}"
    );
    let source = source(&editor, cx);
    let delimiter = source.lines().nth(1).expect("the delimiter row");
    let dashes = delimiter
        .split('|')
        .nth(1)
        .expect("the first column")
        .chars()
        .filter(|c| *c == '-')
        .count();
    assert!(
        dashes > 3,
        "the width was not written as dashes: {source:?}"
    );
}

#[gpui::test]
fn dragging_a_column_boundary_twice_inside_scroll_resizes_further(cx: &mut TestAppContext) {
    cx.update(crate::init_for_tests);
    let src = format!(
        "{}\n\n| a | b |\n| --- | --- |\n| 1 | 2 |",
        "para\n\n".repeat(8)
    );
    let scroll = gpui::ScrollHandle::new();
    let s2 = scroll.clone();
    let (root, cx) = cx.add_window_view(move |window, cx| {
        let editor = cx.new(|cx| BlockEditorState::new(window, cx).with_source(&src));
        Resizable(editor, s2, 600.)
    });
    let editor = root.read_with(cx, |r, _| r.0.clone());
    draw(cx);
    scroll.set_offset(gpui::point(px(0.), px(-320.)));
    draw(cx);
    draw(cx);
    for round in 0..2 {
        let (edge, top, bottom, width) = editor.read_with(cx, |e, _| {
            let grid = &e.frame.borrow().grids[0];
            let (left, right) = grid.cols[0];
            (
                right,
                grid.bounds.top(),
                grid.bounds.bottom(),
                f32::from(right - left),
            )
        });
        let at = gpui::point(edge, (top + bottom) / 2.);
        cx.simulate_mouse_move(at, None, Modifiers::none());
        draw(cx);
        assert!(
            editor.read_with(cx, |e, _| e.pointer_table_resize),
            "round {round}: no resize cursor at {at:?}"
        );
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        let moved = gpui::point(edge + px(40.), at.y);
        cx.simulate_mouse_move(moved, Some(MouseButton::Left), Modifiers::none());
        draw(cx);
        cx.simulate_mouse_up(moved, MouseButton::Left, Modifiers::none());
        draw(cx);
        let resized = editor.read_with(cx, |e, _| {
            let grid = &e.frame.borrow().grids[0];
            let (left, right) = grid.cols[0];
            f32::from(right - left)
        });
        assert!(resized > width + 20., "round {round}: {width} -> {resized}");
    }
}

/// The table's outer right edge is a whole-table resize handle: dragging it
/// scales every column proportionally instead of resizing an edge column
/// divider, and the table frame shrinks with it.
#[gpui::test]
fn dragging_the_table_edge_resizes_the_whole_table(cx: &mut TestAppContext) {
    let src = "| alpha beta gamma | delta epsilon | zeta eta theta |\n| --- | --- | --- |\n| one two three | four five | six seven eight |";
    let (editor, cx) = open(cx, src);
    draw(cx);
    let before = editor.read_with(cx, |e, _| {
        let grid = e.frame.borrow().grids[0].clone();
        (
            f32::from(grid.bounds.size.width),
            grid.cols
                .iter()
                .map(|(left, right)| f32::from(*right - *left))
                .collect::<Vec<_>>(),
        )
    });
    let (edge, top, bottom) = editor.read_with(cx, |e, _| {
        let grid = &e.frame.borrow().grids[0];
        (grid.bounds.right(), grid.bounds.top(), grid.bounds.bottom())
    });
    let at = gpui::point(edge, (top + bottom) / 2.);
    cx.simulate_mouse_move(at, None, Modifiers::none());
    draw(cx);
    assert!(
        editor.read_with(cx, |e, _| e.pointer_table_resize),
        "the table edge does not show a resize cursor"
    );
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    let moved = gpui::point(edge - px(120.), at.y);
    cx.simulate_mouse_move(moved, Some(MouseButton::Left), Modifiers::none());
    draw(cx);
    cx.simulate_mouse_up(moved, MouseButton::Left, Modifiers::none());
    draw(cx);
    let after = editor.read_with(cx, |e, _| {
        let grid = e.frame.borrow().grids[0].clone();
        (
            f32::from(grid.bounds.size.width),
            grid.cols
                .iter()
                .map(|(left, right)| f32::from(*right - *left))
                .collect::<Vec<_>>(),
            match e.model.doc.kind(grid.table) {
                Some(crate::kind::BlockKindData::Table { widths, .. }) => widths.clone(),
                _ => panic!("a table"),
            },
        )
    });
    assert!(
        ((before.0 - after.0) - 120.).abs() < 2.,
        "the table frame did not follow the edge: {} -> {}",
        before.0,
        after.0
    );
    let total_before: f32 = before.1.iter().sum();
    let total_after: f32 = after.1.iter().sum();
    let factor = total_after / total_before;
    for (ix, (&old, &new)) in before.1.iter().zip(after.1.iter()).enumerate() {
        assert!(
            (new - old * factor).abs() < 2.5,
            "column {ix} did not scale with the table: {old} * {factor} != {new}: {:?} -> {:?}",
            before.1,
            after.1
        );
    }
    assert!(
        after.2.iter().all(Option::is_some),
        "the whole-table width is stored on every column: {:?}",
        after.2
    );
}

/// An internal divider keeps the table's total width: it trades pixels with
/// the next column, and a two-column table stays as wide as before.
#[gpui::test]
fn an_internal_divider_keeps_the_table_width(cx: &mut TestAppContext) {
    let src = "| alpha beta | delta epsilon |\n| --- | --- |\n| one two | three four |";
    let (editor, cx) = open(cx, src);
    draw(cx);
    let before = editor.read_with(cx, |e, _| {
        let grid = e.frame.borrow().grids[0].clone();
        (
            f32::from(grid.bounds.size.width),
            grid.cols
                .iter()
                .map(|(left, right)| f32::from(*right - *left))
                .collect::<Vec<_>>(),
        )
    });
    let (edge, top, bottom) = editor.read_with(cx, |e, _| {
        let grid = &e.frame.borrow().grids[0];
        (grid.cols[0].1, grid.bounds.top(), grid.bounds.bottom())
    });
    let at = gpui::point(edge, (top + bottom) / 2.);
    cx.simulate_mouse_move(at, None, Modifiers::none());
    draw(cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    let moved = gpui::point(edge + px(60.), at.y);
    cx.simulate_mouse_move(moved, Some(MouseButton::Left), Modifiers::none());
    draw(cx);
    cx.simulate_mouse_up(moved, MouseButton::Left, Modifiers::none());
    draw(cx);
    let after = editor.read_with(cx, |e, _| {
        let grid = e.frame.borrow().grids[0].clone();
        (
            f32::from(grid.bounds.size.width),
            grid.cols
                .iter()
                .map(|(left, right)| f32::from(*right - *left))
                .collect::<Vec<_>>(),
        )
    });
    assert!(
        (after.0 - before.0).abs() < 1.5,
        "the table width changed: {} -> {}",
        before.0,
        after.0
    );
    assert!(
        (after.1[0] - before.1[0] - 60.).abs() < 2. && (after.1[1] - before.1[1] + 60.).abs() < 2.,
        "the divider did not trade pixels: {:?} -> {:?}",
        before.1,
        after.1
    );
}

/// Dragging a column boundary resizes only that column and the one after
/// it: the shared boundary moves with the pointer while every other column
/// boundary stays where it was.
#[gpui::test]
fn resizing_a_column_boundary_leaves_other_columns_alone(cx: &mut TestAppContext) {
    let src = "| alpha beta gamma | delta epsilon zeta | eta theta |\n| --- | --- | --- |\n| one two three | four five six | seven eight |";
    let (editor, cx) = open(cx, src);
    draw(cx);
    let before = editor.read_with(cx, |e, _| {
        let grid = e.frame.borrow().grids[0].clone();
        grid.cols
            .iter()
            .map(|(left, right)| (f32::from(*left), f32::from(*right)))
            .collect::<Vec<_>>()
    });
    let (edge, top, bottom) = editor.read_with(cx, |e, _| {
        let grid = &e.frame.borrow().grids[0];
        (grid.cols[0].1, grid.bounds.top(), grid.bounds.bottom())
    });
    let at = gpui::point(edge, (top + bottom) / 2.);
    cx.simulate_mouse_move(at, None, Modifiers::none());
    draw(cx);
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    let moved = gpui::point(edge + px(80.), at.y);
    cx.simulate_mouse_move(moved, Some(MouseButton::Left), Modifiers::none());
    draw(cx);
    cx.simulate_mouse_up(moved, MouseButton::Left, Modifiers::none());
    draw(cx);
    let after = editor.read_with(cx, |e, _| {
        let grid = e.frame.borrow().grids[0].clone();
        grid.cols
            .iter()
            .map(|(left, right)| (f32::from(*left), f32::from(*right)))
            .collect::<Vec<_>>()
    });
    let width = |cols: &[(f32, f32)], ix: usize| cols[ix].1 - cols[ix].0;
    assert!(
        (width(&after, 0) - width(&before, 0) - 80.).abs() < 1.5,
        "the dragged column did not follow the pointer: {before:?} -> {after:?}"
    );
    assert!(
        (width(&after, 1) - width(&before, 1) + 80.).abs() < 1.5,
        "the next column did not make room for it: {before:?} -> {after:?}"
    );
    assert!(
        (width(&after, 2) - width(&before, 2)).abs() < 1.5,
        "an unrelated column changed width: {before:?} -> {after:?}"
    );
    assert!(
        (after[1].1 - before[1].1).abs() < 1.5,
        "a boundary other than the dragged one moved: {before:?} -> {after:?}"
    );
    // The table still tiles and the next drag hits the moved boundary.
    assert_grips_match_cells(&editor, cx, "after resizing the first column");
}
