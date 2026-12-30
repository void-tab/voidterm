//! Mouse drag, table handles and hit tests.

use super::*;

impl BlockEditorState {
    /// The task checkbox drawn left of a task item's first line under
    /// `at`: the item's text leaf and whether it is checked.
    /// Mouse-down on a task checkbox: toggle it, leaving the caret and
    /// selection alone. Returns whether it was one.
    pub(crate) fn click_checkbox(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        match self.task_checkbox_at(at) {
            Some((leaf, checked)) if !self.readonly => {
                self.end_composition();
                self.dragging = false;
                self.set_task_checked(leaf, !checked, cx);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn task_checkbox_at(&self, at: Point<Pixels>) -> Option<(BlockId, bool)> {
        use crate::kind::BlockKindData;
        use gpui::px;
        let frame = self.frame.borrow();
        frame.leaves.iter().find_map(|leaf| {
            let b = leaf.bounds();
            let line = px(28.).min(b.size.height);
            if !(at.y >= b.top()
                && at.y < b.top() + line
                && at.x < b.left()
                && at.x >= b.left() - px(28.))
            {
                return None;
            }
            let block = leaf.info.block;
            let (item, index) = self.model.doc.index_in_parent(block)?;
            match self.model.doc.kind(item) {
                Some(BlockKindData::ListItem {
                    checked: Some(c), ..
                }) if index == 0 => Some((block, *c)),
                _ => None,
            }
        })
    }

    /// Mouse: place or extend the caret at a window point.
    pub(crate) fn mouse_at(&mut self, at: Point<Pixels>, extend: bool, cx: &mut Context<Self>) {
        // Block handle: a click in the left edge beside a table or code
        // block (left of its text) selects the block as a node.
        if !extend && let Some(block) = self.block_handle_at(at) {
            self.goal_x = None;
            self.end_composition();
            let _ = self.model.set_selection(BlockSelection::Blocks {
                anchor: block,
                head: block,
            });
            self.dragging = false;
            self.selection_changed(cx);
            return;
        }
        let hit = self.frame.borrow().hit_test(at);
        // A click on an inline atom selects the whole atom (#3113).
        if !extend && let Some(pos) = hit.and_then(|pos| self.atom_under(pos, at)) {
            self.goal_x = None;
            self.end_composition();
            let _ = self.model.set_selection(BlockSelection::Text {
                anchor: pos,
                head: BlockPosition::new(pos.block, pos.offset + ATOM_CHAR.len_utf8()),
            });
            self.selection_changed(cx);
            return;
        }
        if let Some(pos) = hit {
            self.goal_x = None;
            let pos = self.model.doc.clamp(pos);
            self.move_to(pos, extend, cx);
        }
    }

    /// Double-click: the word at the caret; triple-click: the whole block
    /// (for a top-level code block, its whole source, fences included).
    pub(crate) fn select_unit(&mut self, block: bool, cx: &mut Context<Self>) {
        let Some(caret) = self.model.caret() else {
            return;
        };
        if block && let Some(id) = self.source_code_block(caret.block) {
            self.commit_fence_edit(cx);
            let _ = self.model.set_selection(BlockSelection::Blocks {
                anchor: id,
                head: id,
            });
            self.dragging = false;
            self.selection_changed(cx);
            return;
        }
        let Some(text) = self.model.doc.leaf_text(caret.block) else {
            return;
        };
        let range = if block {
            0..text.len()
        } else {
            match crate::support::word_range_at(text, caret.offset) {
                Some(r) => r,
                None => return,
            }
        };
        let _ = self.model.set_selection(BlockSelection::Text {
            anchor: BlockPosition::new(caret.block, range.start),
            head: BlockPosition::new(caret.block, range.end),
        });
        self.dragging = false;
        self.selection_changed(cx);
    }

    /// Top-level blocks with laid-out geometry, in document order, with the
    /// union of their leaves' bounds (D22).
    pub(crate) fn top_level_bounds(&self) -> Vec<(usize, BlockId, Bounds<Pixels>)> {
        let doc = &self.model.doc;
        let frame = self.frame.borrow();
        let children = doc.children(doc.root);
        let mut out: Vec<(usize, BlockId, Bounds<Pixels>)> = Vec::new();
        for leaf in &frame.leaves {
            let path = doc.path(leaf.info.block);
            let Some(top) = path.get(1).copied() else {
                continue;
            };
            let Some(ix) = children.iter().position(|c| *c == top) else {
                continue;
            };
            let b = leaf.bounds();
            match out.iter_mut().find(|(_, id, _)| *id == top) {
                Some(entry) => entry.2 = entry.2.union(&b),
                None => out.push((ix, top, b)),
            }
        }
        out.sort_by_key(|(ix, _, _)| *ix);
        out
    }

    /// D22: the top-level table or code block whose edge handle
    /// (`block_handle_at`) is under `at`; only those can be dragged.
    pub(crate) fn drag_handle_at(&self, at: Point<Pixels>) -> Option<BlockId> {
        if self.readonly {
            return None;
        }
        let block = self.block_handle_at(at)?;
        let doc = &self.model.doc;
        // A code block's handle is its leaf; tables report the table.
        let top = doc.path(block).get(1).copied()?;
        (top == block).then_some(block)
    }

    /// D22: the gap between top-level blocks nearest the pointer's `y`.
    fn drop_gap_at(&self, y: Pixels) -> Option<usize> {
        let blocks = self.top_level_bounds();
        let len = self.model.doc.children(self.model.doc.root).len();
        if blocks.is_empty() {
            return None;
        }
        Some(
            blocks
                .iter()
                .find(|(_, _, b)| y < b.center().y)
                .map_or_else(
                    || blocks.last().map_or(len, |(ix, _, _)| ix + 1),
                    |(ix, _, _)| *ix,
                ),
        )
    }

    /// D22: mouse-down on a handle arms a drag (the click itself is handled
    /// as before).
    pub(crate) fn arm_block_drag(&mut self, at: Point<Pixels>) {
        self.block_drag = self.drag_handle_at(at).map(|block| BlockDrag {
            block,
            start: at,
            active: false,
            drop: None,
        });
    }

    /// D22: pointer moved with the button down. Returns whether a block
    /// drag owns the move (no text selection then).
    pub(crate) fn block_drag_to(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        use gpui::px;
        let Some(mut drag) = self.block_drag else {
            return false;
        };
        if !drag.active {
            let d = at - drag.start;
            if d.x.abs().max(d.y.abs()) < px(4.) {
                return false;
            }
            drag.active = true;
            self.dragging = false;
            self.end_composition();
            let _ = self.model.set_selection(BlockSelection::Blocks {
                anchor: drag.block,
                head: drag.block,
            });
            self.selection_changed(cx);
        }
        drag.drop = self.drop_gap_at(at.y);
        self.block_drag = Some(drag);
        cx.notify();
        true
    }

    /// D22: button released. Drops an active drag (one undo step).
    pub(crate) fn finish_block_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.block_drag.take() else {
            return;
        };
        if drag.active {
            if let Some(to) = drag.drop {
                self.model.break_coalescing();
                self.edit(
                    EditOrigin::Command("move_block_to"),
                    |m| m.move_block_to(drag.block, to).map(|_| ()),
                    cx,
                );
                self.model.break_coalescing();
            }
            cx.notify();
        }
    }

    /// D22: where to paint the drop indicator of an active drag: a line in
    /// the gap, spanning the blocks' width.
    pub(crate) fn drop_indicator(&self) -> Option<Bounds<Pixels>> {
        use gpui::{point, px, size};
        let drag = self.block_drag.filter(|d| d.active)?;
        let to = drag.drop?;
        let blocks = self.top_level_bounds();
        let left = blocks
            .iter()
            .map(|(_, _, b)| b.left())
            .reduce(Pixels::min)?;
        let right = blocks
            .iter()
            .map(|(_, _, b)| b.right())
            .reduce(Pixels::max)?;
        let prev = blocks.iter().rev().find(|(ix, _, _)| *ix < to);
        let next = blocks.iter().find(|(ix, _, _)| *ix >= to);
        let y = match (prev, next) {
            (Some((_, _, a)), Some((_, _, b))) => (a.bottom() + b.top()) / 2.,
            (None, Some((_, _, b))) => b.top() - px(3.),
            (Some((_, _, a)), None) => a.bottom() + px(3.),
            (None, None) => return None,
        };
        Some(gpui::Bounds::new(
            point(left - px(8.), y - px(1.)),
            size(right - left + px(8.), px(2.)),
        ))
    }

    /// Whole-table handles: a square straddling each table frame's outer
    /// top-left corner, clear of the column grips (above the cells) and the
    /// row grips (left of the cells).
    pub(crate) fn table_handles(&self) -> Vec<(BlockId, Bounds<Pixels>)> {
        use gpui::{point, px, size};
        self.frame
            .borrow()
            .grids
            .iter()
            .map(|g| {
                let o = g.bounds.origin;
                let s = px(TABLE_HANDLE_SIZE);
                (
                    g.table,
                    Bounds::new(
                        point(o.x - px(TABLE_HANDLE_OUTSET), o.y - px(TABLE_HANDLE_OUTSET)),
                        size(s, s),
                    ),
                )
            })
            .collect()
    }

    /// The table whose corner handle (with a little slack) is under `at`.
    pub(crate) fn table_handle_at(&self, at: Point<Pixels>) -> Option<BlockId> {
        self.table_handles()
            .into_iter()
            .find(|(_, b)| b.dilate(gpui::px(2.)).contains(&at))
            .map(|(table, _)| table)
    }

    /// The table (by its corner handle) or code block (by the strip left of
    /// its text, inside the block's padding) whose handle is under `at`.
    pub(crate) fn block_handle_at(&self, at: Point<Pixels>) -> Option<BlockId> {
        use gpui::px;
        let in_edge = |b: &Bounds<Pixels>| {
            at.y >= b.top() && at.y < b.bottom() && at.x < b.left() && at.x >= b.left() - px(24.)
        };
        // Tables: only the corner handle, so the left edge stays free for
        // the row grips (no two "select" targets side by side).
        if let Some(table) = self.table_handle_at(at) {
            return Some(table);
        }
        let frame = self.frame.borrow();
        frame
            .leaves
            .iter()
            .find(|leaf| self.model.doc.plain(leaf.info.block).is_some() && in_edge(&leaf.bounds()))
            .map(|leaf| leaf.info.block)
    }

    /// The start of the inline atom drawn under the window point `at` in
    /// the leaf a hit test found.
    fn atom_under(&self, pos: BlockPosition, at: Point<Pixels>) -> Option<BlockPosition> {
        let frame = self.frame.borrow();
        let range = frame.leaf(pos.block)?.atom_at(at)?;
        Some(BlockPosition::new(pos.block, range.start))
    }

    // ---- image resize -----------------------------------------------------
}
