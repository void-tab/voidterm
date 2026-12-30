use super::text_helpers::{paragraph_inline, split_at};
use super::*;

impl BlockEditorModel {
    /// Paste Markdown as blocks, as one undo step. Text without a line
    /// break, or that parses to a single paragraph, is left to plain
    /// insertion (`insert_text`). Otherwise the text is parsed: a
    /// leading paragraph merges into the text before the caret, a trailing
    /// one into the text after it, and the blocks between are inserted
    /// between the two halves. Returns whether it applied (`false` for
    /// single-line text or when the caret is not in an editable text block;
    /// the caller then inserts plain text).
    pub fn paste_blocks(&mut self, text: &str) -> Result<bool, CommandError> {
        self.paste_block_markdown(text, false)
    }

    /// Paste the editor's own block copy: always parsed as blocks, even a
    /// single line (`# Title`).
    pub(crate) fn paste_blocks_markdown(&mut self, text: &str) -> Result<bool, CommandError> {
        self.paste_block_markdown(text, true)
    }

    /// Parse `text` as blocks, or `None` when it is plain text.
    fn classify_paste(
        &self,
        text: &str,
        own: bool,
    ) -> Result<Option<Vec<DetachedBlock>>, CommandError> {
        // Single-line text is plain unless it holds an inline atom's
        // Markdown (a copied image), which pastes back as the atom, or an
        // inline code span (`x`), which pastes back as code.
        if !own
            && !text.trim_end_matches('\n').contains('\n')
            && !text.contains("![")
            && !text.contains('`')
        {
            return Ok(None);
        }
        let Ok(parsed) =
            gpui_kit::base::text::editor_host::parse_markdown(text, self.doc.extensions.clone())
        else {
            return Ok(None);
        };
        let (blocks, _) = super::import::import_blocks(&parsed, text, &self.doc.extensions);
        // Nothing structural (one paragraph, soft line breaks only): plain
        // text, where each line becomes a block as typed.
        let has_atoms = |block: &DetachedBlock| {
            matches!(
                &block.content,
                DetachedContent::Leaf(BlockContent::Inline(inline))
                    if inline.text().contains(super::inline::ATOM_CHAR)
                        || inline.pieces().any(|(_, mark, _)| mark.code)
            )
        };
        if blocks.is_empty()
            || (blocks.len() == 1
                && blocks[0].kind == BlockKindData::Paragraph
                && !has_atoms(&blocks[0]))
        {
            return Ok(None);
        }
        Ok(Some(blocks))
    }

    fn paste_block_markdown(&mut self, text: &str, own: bool) -> Result<bool, CommandError> {
        let Some(blocks) = self.classify_paste(text, own)? else {
            return Ok(false);
        };

        let editable = |doc: &EditorDocument, pos: BlockPosition| {
            doc.inline(pos.block).is_some()
                && doc.kind(pos.block) != Some(&BlockKindData::TableCell)
        };
        let range = if let Some((parent, block_range)) = self.selected_blocks() {
            // `delete_blocks` lands the caret on the leaf after the removed
            // range, or the one before it: check that leaf can take the paste
            // before any block is removed.
            let start = block_range.start;
            let children = self.doc.children(parent);
            let lands_on = if let Some(next) = children.get(block_range.end) {
                Some(self.doc.first_leaf_in(*next))
            } else {
                start
                    .checked_sub(1)
                    .and_then(|ix| children.get(ix))
                    .map(|prev| self.doc.last_leaf_in(*prev))
            };
            if let Some(pos) = lands_on
                && !editable(&self.doc, pos)
            {
                return Ok(false);
            }
            self.delete_blocks()?;
            self.resolved()?
        } else {
            let range = self.resolved()?;
            if !editable(&self.doc, range.start) || !editable(&self.doc, range.end) {
                return Ok(false);
            }
            range
        };
        self.transact(EditOrigin::Paste, |tx| {
            insert_parsed_blocks(tx, range, blocks)
        })?;
        Ok(true)
    }
}

/// Insert parsed blocks at `range`, merging head and tail paragraphs.
fn insert_parsed_blocks(
    tx: &mut TransactionBuilder<'_>,
    range: ResolvedSelection,
    blocks: Vec<DetachedBlock>,
) -> Result<Option<BlockSelection>, CommandError> {
    let pos = if range.is_collapsed() {
        range.start
    } else {
        delete_range(tx, range)?
    };
    let mut blocks = blocks;
    let head = blocks.first().and_then(paragraph_inline);
    if head.is_some() {
        blocks.remove(0);
    }
    let tail = if blocks.is_empty() {
        None
    } else {
        blocks.last().and_then(paragraph_inline)
    };
    if tail.is_some() {
        blocks.pop();
    }
    // Only one paragraph: plain inline insertion with its marks.
    if blocks.is_empty() && tail.is_none() {
        let inline = head.unwrap_or_default();
        let len = inline.len();
        tx.replace_text(pos.block, pos.offset..pos.offset, inline)?;
        return Ok(caret(BlockPosition::new(pos.block, pos.offset + len)));
    }
    let at_doc_end = pos == tx.doc.last_caret();
    let left = pos.block;
    let right = split_at(tx, pos)?.block;
    let merged_head = head.is_some();
    if let Some(head) = head {
        let at = tx.doc.leaf_len(left).unwrap_or(0);
        tx.replace_text(left, at..at, head)?;
    }
    let mut caret_at = BlockPosition::new(right, 0);
    if let Some(tail) = tail.clone() {
        caret_at.offset = tail.len();
        tx.replace_text(right, 0..0, tail)?;
    }
    let (parent, index) = tx
        .doc
        .index_in_parent(left)
        .ok_or(PositionError::UnknownBlock(left))?;
    let last = blocks.last().map(|b| b.id);
    tx.insert(parent, index + 1, blocks)?;
    // Halves that stayed empty go away unless needed for typing on.
    if !merged_head && tx.doc.leaf_len(left) == Some(0) {
        tx.remove_block(left)?;
    }
    if tail.is_none()
        && tx.doc.leaf_len(right) == Some(0)
        && let Some(last) = last
    {
        if at_doc_end && tx.doc.kind(last).is_some_and(BlockKindData::is_container) {
            // Leave the pasted blocks in place, but continue typing
            // outside both the paste and any enclosing container.
            let root = tx.doc.root;
            if parent != root {
                tx.move_block(right, root, tx.doc.children(root).len())?;
            }
        } else {
            tx.remove_block(right)?;
            caret_at = tx.doc.last_leaf_in(last);
        }
    }
    Ok(caret(caret_at))
}
