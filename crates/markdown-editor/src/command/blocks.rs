use super::*;

impl BlockEditorModel {
    /// Insert an empty paragraph as the first block of the document and put
    /// the caret on it. Hosts that pull the first H1 out as a separate title
    /// use this to start the body on a new line below it.
    pub(crate) fn insert_empty_paragraph_at_start(&mut self) -> Result<bool, CommandError> {
        let root = self.doc.root;
        self.transact(EditOrigin::Command("insert_block"), |tx| {
            let paragraph = DetachedBlock::leaf(
                BlockKindData::Paragraph,
                BlockContent::Inline(InlineText::new()),
            );
            let id = paragraph.id;
            tx.insert(root, 0, vec![paragraph])?;
            Ok(Some(BlockSelection::caret(BlockPosition::new(id, 0))))
        })
    }

    /// Enter on an empty paragraph in a blockquote: the last child moves
    /// after the quote; one in the middle splits the quote around it.
    pub(super) fn exit_quote(&mut self, pos: BlockPosition) -> Result<bool, CommandError> {
        if !self.empty_paragraph_at(pos) {
            return Ok(false);
        }
        let doc = &self.doc;
        let Some((quote, index)) = doc.index_in_parent(pos.block) else {
            return Ok(false);
        };
        let Some(kind) = doc.kind(quote).filter(|kind| is_quote(kind)).cloned() else {
            return Ok(false);
        };
        let Some((outer, quote_index)) = doc.index_in_parent(quote) else {
            return Ok(false);
        };
        let count = doc.children(quote).len();
        let leaf = pos.block;
        self.transact(EditOrigin::Command("exit_quote"), |tx| {
            let rest = tx.remove(quote, index + 1..count)?;
            let para = tx.remove_block(leaf)?;
            let mut at = quote_index + 1;
            // A callout with nothing else in it keeps its marker line: it
            // stays where it is, with the empty paragraph after it.
            let keeps_marker = matches!(kind, BlockKindData::Callout { .. }) && rest.is_empty();
            if index == 0 && !keeps_marker {
                tx.remove(outer, quote_index..quote_index + 1)?;
                at = quote_index;
            }
            tx.insert(outer, at, vec![para])?;
            if !rest.is_empty() {
                // What follows stays in the same kind of quote, so a callout
                // split in two is two callouts with the same marker.
                let tail = DetachedBlock::container(kind, rest);
                tx.insert(outer, at + 1, vec![tail])?;
            }
            Ok(caret(BlockPosition::new(leaf, 0)))
        })?;
        Ok(true)
    }

    /// Backspace at the start of a blockquote's first paragraph: move it
    /// out before the quote (the quote goes when it empties).
    pub(super) fn lift_first_in_quote(&mut self, pos: BlockPosition) -> Result<bool, CommandError> {
        let doc = &self.doc;
        if doc.kind(pos.block) != Some(&BlockKindData::Paragraph) {
            return Ok(false);
        }
        let Some((quote, 0)) = doc.index_in_parent(pos.block) else {
            return Ok(false);
        };
        let Some(kind) = doc.kind(quote).filter(|kind| is_quote(kind)) else {
            return Ok(false);
        };
        let Some((outer, quote_index)) = doc.index_in_parent(quote) else {
            return Ok(false);
        };
        // A callout keeps its marker line, so it stays even when its last
        // block leaves.
        let only = doc.children(quote).len() == 1 && !matches!(kind, BlockKindData::Callout { .. });
        let leaf = pos.block;
        self.transact(EditOrigin::Command("lift_quote"), |tx| {
            let para = tx.remove_block(leaf)?;
            if only {
                tx.remove(outer, quote_index..quote_index + 1)?;
            }
            tx.insert(outer, quote_index, vec![para])?;
            Ok(caret(BlockPosition::new(leaf, 0)))
        })?;
        Ok(true)
    }

    /// The `---` input rule: the caret's (empty) paragraph becomes a
    /// horizontal rule followed by an empty paragraph holding the caret.
    pub(crate) fn paragraph_to_rule(&mut self) -> Result<bool, CommandError> {
        let leaf = self.caret_resolved()?.pos.block;
        self.transact(EditOrigin::Command("horizontal_rule"), |tx| {
            let (parent, index) = tx
                .doc
                .index_in_parent(leaf)
                .ok_or(StepError::UnknownBlock(leaf))?;
            let rule = DetachedBlock::leaf(
                BlockKindData::HorizontalRule,
                BlockContent::Atom(super::document::AtomData::None),
            );
            let para = DetachedBlock::paragraph(InlineText::new());
            let id = para.id;
            tx.remove_block(leaf)?;
            tx.insert(parent, index, vec![rule, para])?;
            Ok(caret(BlockPosition::new(id, 0)))
        })
    }

    /// Wrap the caret's leaf in a blockquote (the `> ` input rule).
    pub(crate) fn wrap_in_blockquote(&mut self) -> Result<bool, CommandError> {
        let leaf = self.caret_resolved()?.pos.block;
        self.transact(EditOrigin::Command("blockquote"), |tx| {
            let (parent, index) = tx
                .doc
                .index_in_parent(leaf)
                .ok_or(StepError::UnknownBlock(leaf))?;
            let block = tx.remove_block(leaf)?;
            let quote = DetachedBlock::container(BlockKindData::Blockquote, vec![block]);
            tx.insert(parent, index, vec![quote])?;
            Ok(None)
        })
    }

    /// Whether the caret is inside a blockquote or a callout.
    pub fn in_blockquote(&self) -> bool {
        self.caret_resolved()
            .ok()
            .and_then(|r| r.nearest(&self.doc, is_quote))
            .is_some()
    }

    pub(super) fn toggle_blockquote(&mut self) -> Result<bool, CommandError> {
        let resolved = self.caret_resolved()?;
        let pos = resolved.pos;
        if let Some(quote) = resolved.nearest(&self.doc, is_quote) {
            let (outer, index) = self
                .doc
                .index_in_parent(quote)
                .ok_or(PositionError::UnknownBlock(quote))?;
            let count = self.doc.children(quote).len();
            // Outside a quote the marker line is no longer a callout, but
            // its text is kept as the first block that leaves.
            let marker = match self.doc.kind(quote) {
                Some(BlockKindData::Callout { callout }) => Some(callout.raw().to_string()),
                _ => None,
            };
            return self.transact(EditOrigin::Command("unquote"), |tx| {
                let mut blocks = tx.remove(quote, 0..count)?;
                tx.remove(outer, index..index + 1)?;
                if let Some(marker) = marker {
                    blocks.insert(
                        0,
                        DetachedBlock::paragraph(InlineText::plain(&marker, TextMark::default())),
                    );
                }
                tx.insert(outer, index, blocks)?;
                Ok(caret(pos))
            });
        }
        if !matches!(
            self.doc.kind(pos.block),
            Some(
                BlockKindData::Paragraph
                    | BlockKindData::Heading { .. }
                    | BlockKindData::CodeBlock { .. }
            )
        ) {
            return Err(CommandError::Unsupported("blockquote here"));
        }
        self.wrap_in_blockquote()?;
        let _ = self.set_selection(BlockSelection::caret(pos));
        Ok(true)
    }

    /// Move the top-level `block` to the gap `to` between the document's
    /// top-level blocks (0 = before the first, `len` = after the last),
    /// counted before the move (drag to reorder, D22). Nested blocks are
    /// refused with `Unsupported`; a move onto its own position is a no-op.
    pub(crate) fn move_block_to(
        &mut self,
        block: BlockId,
        to: usize,
    ) -> Result<bool, CommandError> {
        let root = self.doc.root;
        let Some((parent, index)) = self.doc.index_in_parent(block) else {
            return Err(CommandError::Position(PositionError::UnknownBlock(block)));
        };
        if parent != root {
            return Err(CommandError::Unsupported("move a nested block"));
        }
        let len = self.doc.children(root).len();
        if to > len {
            return Err(CommandError::Unsupported("gap out of range"));
        }
        let new_index = if to > index { to - 1 } else { to };
        if new_index == index {
            return Ok(false);
        }
        let selection = BlockSelection::Blocks {
            anchor: block,
            head: block,
        };
        self.transact(EditOrigin::Command("move_block_to"), |tx| {
            tx.move_block(block, root, new_index)?;
            Ok(Some(selection))
        })
    }

    pub(super) fn move_blocks(&mut self, down: bool) -> Result<bool, CommandError> {
        let target = match self.selected_blocks() {
            Some((parent, range)) if range.len() == 1 => self.doc.children(parent)[range.start],
            Some(_) => return Err(CommandError::Unsupported("move several blocks")),
            None => {
                let resolved = self.caret_resolved()?;
                resolved
                    .nearest(&self.doc, is_list_item)
                    .unwrap_or(resolved.pos.block)
            }
        };
        let Some((parent, index)) = self.doc.index_in_parent(target) else {
            return Ok(false);
        };
        let len = self.doc.children(parent).len();
        let new_index = if down {
            if index + 1 >= len {
                return Ok(false);
            }
            index + 1
        } else {
            if index == 0 {
                return Ok(false);
            }
            index - 1
        };
        let selection = self.selection.clone();
        self.transact(EditOrigin::Command("move_blocks"), |tx| {
            tx.move_block(target, parent, new_index)?;
            Ok(Some(selection))
        })
    }
}
