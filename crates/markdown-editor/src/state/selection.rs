//! Selection setting and whole-block collapse.

use super::*;

impl BlockEditorState {
    /// Set the selection; emits `SelectionChanged`.
    pub fn set_selection(
        &mut self,
        selection: BlockSelection,
        cx: &mut Context<Self>,
    ) -> Result<(), crate::SelectionError> {
        self.model.set_selection(selection)?;
        self.selection_changed(cx);
        Ok(())
    }

    /// A whole-block selection collapses to its start or end.
    pub(super) fn collapse_blocks(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        if !matches!(
            self.model.selection(),
            BlockSelection::Blocks { .. } | BlockSelection::Cells { .. }
        ) {
            return false;
        }
        if let Ok(range) = self.model.doc.resolve_selection(self.model.selection()) {
            let target = if forward { range.end } else { range.start };
            self.move_to(target, false, cx);
        }
        true
    }

    pub(super) fn head_anchor(&self) -> Option<(BlockPosition, BlockPosition)> {
        match self.model.selection() {
            BlockSelection::Text { anchor, head } => Some((*anchor, *head)),
            BlockSelection::Blocks { .. } => None,
            BlockSelection::Cells { anchor, head } => {
                Some((BlockPosition::new(*anchor, 0), BlockPosition::new(*head, 0)))
            }
        }
    }

    pub(super) fn move_to(&mut self, head: BlockPosition, extend: bool, cx: &mut Context<Self>) {
        let anchor = match (extend, self.head_anchor()) {
            (true, Some((anchor, _))) => anchor,
            _ => head,
        };
        self.end_composition();
        // A drag or Shift+arrow from one cell into another of the same table
        // selects cells, not text.
        let doc = &self.model.doc;
        let selection = match (
            crate::table::table_of(doc, anchor.block),
            crate::table::table_of(doc, head.block),
        ) {
            (Some(a), Some(b)) if a == b && anchor.block != head.block => BlockSelection::Cells {
                anchor: anchor.block,
                head: head.block,
            },
            _ => BlockSelection::Text { anchor, head },
        };
        let _ = self.model.set_selection(selection);
        self.selection_changed(cx);
    }

    /// Cmd/Ctrl+A: select the whole top-level code block holding the caret
    /// (fences included, so the source copies, cuts and deletes whole); a
    /// second press selects the whole document. Anywhere else it selects the
    /// whole document at once.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.commit_fence_edit(cx);
        let code = self
            .model
            .caret()
            .and_then(|caret| self.source_code_block(caret.block));
        match code {
            Some(block)
                if !matches!(
                    self.model.selection(),
                    BlockSelection::Blocks { anchor, head } if *anchor == block && *head == block
                ) =>
            {
                let _ = self.model.set_selection(BlockSelection::Blocks {
                    anchor: block,
                    head: block,
                });
            }
            _ => {
                let _ = self.model.run(EditorCommand::SelectAll);
            }
        }
        self.selection_changed(cx);
    }

    pub(crate) fn on_select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.end_composition();
        self.select_all(cx);
    }
}
