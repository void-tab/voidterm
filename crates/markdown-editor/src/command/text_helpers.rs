use super::*;

/// Split the text block at `pos`; returns the caret at the start of the new
/// block. In a list item's first paragraph this creates a new list item.
/// Delete a non-collapsed selection and leave the caret at its start.
fn delete_selection(
    tx: &mut TransactionBuilder<'_>,
    range: ResolvedSelection,
) -> Result<Option<BlockSelection>, CommandError> {
    let pos = delete_range(tx, range)?;
    drop_empty_heading(tx, pos.block)?;
    Ok(caret(pos))
}

/// The in-block part of a collapsed delete; joins at a text edge.
pub(super) fn delete_in_text(
    tx: &mut TransactionBuilder<'_>,
    range: ResolvedSelection,
    forward: bool,
) -> Result<Option<BlockSelection>, CommandError> {
    if !range.is_collapsed() {
        return delete_selection(tx, range);
    }
    let pos = range.start;
    let doc = &*tx.doc;
    if let Some(code) = doc.plain(pos.block) {
        let prev = code[..pos.offset].chars().next_back().map(char::len_utf8);
        let next = code[pos.offset..].chars().next().map(char::len_utf8);
        match (forward, prev, next) {
            (false, Some(n), _) => {
                tx.replace_plain(pos.block, pos.offset - n..pos.offset, "")?;
                return Ok(caret(BlockPosition::new(pos.block, pos.offset - n)));
            }
            (true, _, Some(n)) => {
                tx.replace_plain(pos.block, pos.offset..pos.offset + n, "")?;
                return Ok(caret(pos));
            }
            // Backspace at the start of an empty code block: back to
            // a paragraph.
            (false, None, None) => {
                let (parent, index) = doc
                    .index_in_parent(pos.block)
                    .ok_or(PositionError::UnknownBlock(pos.block))?;
                tx.remove_block(pos.block)?;
                let paragraph = DetachedBlock::paragraph(InlineText::new());
                let id = paragraph.id;
                tx.insert(parent, index, vec![paragraph])?;
                return Ok(caret(BlockPosition::new(id, 0)));
            }
            _ => return Ok(None),
        }
    }
    let Some(inline) = doc.inline(pos.block) else {
        // Caret on an atom or code block: delete the block.
        tx.remove_block(pos.block)?;
        return Ok(None);
    };
    if !forward && pos.offset > 0 {
        let prev = inline.prev_grapheme(pos.offset).unwrap_or(0);
        tx.replace_text(pos.block, prev..pos.offset, InlineText::new())?;
        drop_empty_heading(tx, pos.block)?;
        return Ok(caret(BlockPosition::new(pos.block, prev)));
    }
    if forward && pos.offset < inline.len() {
        let next = inline.next_grapheme(pos.offset).unwrap_or(inline.len());
        tx.replace_text(pos.block, pos.offset..next, InlineText::new())?;
        drop_empty_heading(tx, pos.block)?;
        return Ok(caret(pos));
    }
    if doc.kind(pos.block) == Some(&BlockKindData::TableCell) {
        return Ok(None);
    }
    join_leaves(tx, pos, forward)
}

/// Join a text leaf with the neighbouring leaf at a block edge.
fn join_leaves(
    tx: &mut TransactionBuilder<'_>,
    pos: BlockPosition,
    forward: bool,
) -> Result<Option<BlockSelection>, CommandError> {
    let doc = &*tx.doc;
    // At a block edge: join with the neighbouring leaf.
    let leaves = doc.walk_leaves();
    let Some(ix) = leaves.iter().position(|id| *id == pos.block) else {
        return Ok(None);
    };
    let (first, second) = if forward {
        match leaves.get(ix + 1) {
            Some(next) => (pos.block, *next),
            None => return Ok(None),
        }
    } else {
        match ix.checked_sub(1).and_then(|i| leaves.get(i)) {
            Some(prev) => (*prev, pos.block),
            None => return Ok(None),
        }
    };
    if doc.kind(first) == Some(&BlockKindData::TableCell)
        || doc.kind(second) == Some(&BlockKindData::TableCell)
    {
        return Ok(None);
    }
    match (doc.inline(first), doc.inline(second)) {
        (Some(a), Some(b)) => {
            let at = a.len();
            let moved = b.clone();
            tx.remove_block(second)?;
            tx.replace_text(first, at..at, moved)?;
            Ok(caret(BlockPosition::new(first, at)))
        }
        // A code block next door: step into it, never merge text into it. An
        // empty paragraph on the paragraph side is a newline that can go, so
        // Backspace/Delete removes it instead of leaving a line that cannot be
        // deleted.
        (None, Some(_)) if doc.plain(first).is_some() => {
            let remove = is_empty_paragraph(doc, second) && doc.parent(first) == doc.parent(second);
            let len = doc.leaf_len(first).unwrap_or(0);
            if remove {
                tx.remove_block(second)?;
            }
            Ok(caret(BlockPosition::new(first, len)))
        }
        (Some(_), None) if doc.plain(second).is_some() => {
            let remove = is_empty_paragraph(doc, first) && doc.parent(first) == doc.parent(second);
            if remove {
                tx.remove_block(first)?;
            }
            Ok(caret(BlockPosition::new(second, 0)))
        }
        // The neighbour is an atom: remove it.
        _ => {
            let other = if forward { second } else { first };
            tx.remove_block(other)?;
            Ok(caret(pos))
        }
    }
}

/// Whether `id` is an empty paragraph: the editable line between blocks.
pub(super) fn is_empty_paragraph(doc: &crate::document::EditorDocument, id: BlockId) -> bool {
    doc.kind(id) == Some(&BlockKindData::Paragraph)
        && doc.inline(id).is_some_and(|inline| inline.is_empty())
}

/// The inline content of a parsed paragraph block, when it is one.
pub(super) fn paragraph_inline(block: &DetachedBlock) -> Option<InlineText> {
    match (&block.kind, &block.content) {
        (BlockKindData::Paragraph, DetachedContent::Leaf(BlockContent::Inline(inline))) => {
            Some(inline.clone())
        }
        _ => None,
    }
}

pub(super) fn split_at(
    tx: &mut TransactionBuilder<'_>,
    pos: BlockPosition,
) -> Result<BlockPosition, CommandError> {
    let doc = &*tx.doc;
    let Some(inline) = doc.inline(pos.block) else {
        return Err(CommandError::NotEditable(pos.block));
    };
    let kind = doc.kind(pos.block).cloned();
    if kind == Some(BlockKindData::TableCell) {
        return Err(CommandError::NotEditable(pos.block));
    }
    let tail = inline.slice(pos.offset..inline.len());
    let len = inline.len();
    let (parent, index) = doc
        .index_in_parent(pos.block)
        .ok_or(PositionError::UnknownBlock(pos.block))?;
    let new_kind = match kind {
        Some(BlockKindData::Heading { level }) if pos.offset < len => {
            BlockKindData::Heading { level }
        }
        _ => BlockKindData::Paragraph,
    };
    let parent_kind = doc.kind(parent).cloned();
    tx.replace_text(pos.block, pos.offset..len, InlineText::new())?;
    let block = DetachedBlock::leaf(new_kind, BlockContent::Inline(tail));
    let id = block.id;
    match parent_kind {
        Some(BlockKindData::ListItem { checked, spread }) if index == 0 => {
            let item = DetachedBlock::container(
                BlockKindData::ListItem {
                    checked: checked.map(|_| false),
                    spread,
                },
                vec![block],
            );
            let (list, item_index) = tx
                .doc
                .index_in_parent(parent)
                .ok_or(StepError::UnknownBlock(parent))?;
            tx.insert(list, item_index + 1, vec![item])?;
        }
        _ => tx.insert(parent, index + 1, vec![block])?,
    }
    Ok(BlockPosition::new(id, 0))
}

/// Insert an empty paragraph right after `block` and return its caret.
pub(super) fn exit_below(
    tx: &mut TransactionBuilder<'_>,
    block: BlockId,
) -> Result<BlockPosition, CommandError> {
    let (parent, index) = tx
        .doc
        .index_in_parent(block)
        .ok_or(PositionError::UnknownBlock(block))?;
    let paragraph = DetachedBlock::paragraph(InlineText::new());
    let id = paragraph.id;
    tx.insert(parent, index + 1, vec![paragraph])?;
    Ok(BlockPosition::new(id, 0))
}

/// A heading that a delete has emptied becomes a paragraph, in the same
/// transaction (one undo step restores both text and level).
fn drop_empty_heading(tx: &mut TransactionBuilder<'_>, block: BlockId) -> Result<(), CommandError> {
    if matches!(tx.doc.kind(block), Some(BlockKindData::Heading { .. }))
        && tx.doc.leaf_len(block) == Some(0)
    {
        tx.set_kind(block, BlockKindData::Paragraph)?;
    }
    Ok(())
}
