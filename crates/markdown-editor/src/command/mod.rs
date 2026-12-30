use super::{
    document,
    document::{BlockContent, EditorDocument},
    editor::BlockEditorModel,
    id::BlockId,
    import, inline,
    inline::InlineText,
    kind::{BlockKind, BlockKindData},
    marks::{MarkChange, MarkKind, MarkState},
    position::{BlockPosition, PositionError},
    selection::{BlockSelection, ResolvedSelection, SelectionError},
    step::{DetachedBlock, DetachedContent, StepError},
    transaction::{EditOrigin, TransactionBuilder},
};
use gpui::SharedString;

use gpui_kit::base::text::editor_host::TextMark;

#[non_exhaustive]
#[derive(Clone, PartialEq, Debug)]
pub enum EditorCommand {
    ToggleMark(MarkKind),
    ApplyMark(MarkChange),
    SetBlockKind(BlockKind),
    ToggleList {
        ordered: bool,
    },
    ToggleTask,
    /// Make the caret's list item a task item, checked or not (D14).
    SetTaskChecked(bool),
    Indent,
    Outdent,
    MoveBlocks {
        down: bool,
    },
    InsertBlock(BlockKind),
    /// Make the caret's paragraph a code block (its text becomes the code),
    /// or set the language of the code block holding the caret.
    SetCodeBlock {
        lang: Option<String>,
    },
    /// Insert an empty table (`rows` includes the header row) after the
    /// caret's block, replacing it when it is an empty paragraph.
    InsertTable {
        rows: usize,
        cols: usize,
    },
    /// Add or remove a row or column at the caret's cell.
    EditTable(super::table::TableEdit),
    SelectAll,
    DeleteSelection,
    /// Wrap the caret's paragraph, heading or code block in a blockquote,
    /// or, when the caret is already in one, unwrap the nearest quote
    /// (its blocks move out in place; nothing is lost).
    ToggleBlockquote,
}

impl EditorCommand {
    /// Stable name for undo origins and diagnostics.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::ToggleMark(_) => "toggle_mark",
            Self::ApplyMark(_) => "apply_mark",
            Self::SetBlockKind(_) => "set_block_kind",
            Self::ToggleList { .. } => "toggle_list",
            Self::ToggleTask => "toggle_task",
            Self::ToggleBlockquote => "toggle_blockquote",
            Self::SetTaskChecked(_) => "set_task_checked",
            Self::Indent => "indent",
            Self::Outdent => "outdent",
            Self::MoveBlocks { .. } => "move_blocks",
            Self::InsertBlock(_) => "insert_block",
            Self::SelectAll => "select_all",
            Self::DeleteSelection => "delete_selection",
            Self::SetCodeBlock { .. } => "code_block",
            Self::InsertTable { .. } => "insert_table",
            Self::EditTable(_) => "edit_table",
        }
    }
}

#[non_exhaustive]
#[derive(Clone, PartialEq, Debug)]
pub enum CommandError {
    Position(PositionError),
    Selection(SelectionError),
    /// The caret is in a block the spike cannot edit in place (code block,
    /// atom); Phase 4.
    NotEditable(BlockId),
    Unsupported(&'static str),
    /// A step failed; the transaction was rolled back.
    Internal(String),
}

impl From<StepError> for CommandError {
    fn from(error: StepError) -> Self {
        Self::Internal(format!("{error:?}"))
    }
}

impl From<SelectionError> for CommandError {
    fn from(error: SelectionError) -> Self {
        Self::Selection(error)
    }
}

impl From<PositionError> for CommandError {
    fn from(error: PositionError) -> Self {
        Self::Position(error)
    }
}

/// A position plus its path from the root, which commands walk to find
/// their target ("the nearest `ListItem`") at any nesting depth (R7).
pub(crate) struct ResolvedPosition {
    pub(crate) pos: BlockPosition,
    pub(crate) path: Vec<BlockId>,
}

impl ResolvedPosition {
    pub(crate) fn resolve(doc: &EditorDocument, pos: BlockPosition) -> Result<Self, PositionError> {
        let pos = doc.validate(pos)?;
        Ok(Self {
            pos,
            path: doc.path(pos.block),
        })
    }

    /// Nearest ancestor-or-self matching `pred`, innermost first.
    pub(crate) fn nearest(
        &self,
        doc: &EditorDocument,
        pred: impl Fn(&BlockKindData) -> bool,
    ) -> Option<BlockId> {
        self.path
            .iter()
            .rev()
            .copied()
            .find(|id| doc.kind(*id).is_some_and(&pred))
    }
}

fn is_list_item(kind: &BlockKindData) -> bool {
    matches!(kind, BlockKindData::ListItem { .. })
}

/// A blockquote, or a callout — a quote with a marker line.
fn is_quote(kind: &BlockKindData) -> bool {
    matches!(
        kind,
        BlockKindData::Blockquote | BlockKindData::Callout { .. }
    )
}

fn caret(pos: BlockPosition) -> Option<BlockSelection> {
    Some(BlockSelection::caret(pos))
}

/// Delete a resolved range and return where the caret goes. Atoms and code
/// blocks between (or at fully covered ends of) the range are removed.
fn delete_range(
    tx: &mut TransactionBuilder<'_>,
    range: ResolvedSelection,
) -> Result<BlockPosition, CommandError> {
    let (start, end) = (range.start, range.end);
    let doc = &*tx.doc;
    if start.block == end.block {
        if doc.inline(start.block).is_some() {
            tx.replace_text(start.block, start.offset..end.offset, InlineText::new())?;
        } else if doc.plain(start.block).is_some() {
            tx.replace_plain(start.block, start.offset..end.offset, "")?;
        } else if start.offset == 0 && end.offset == 1 {
            tx.remove_block(start.block)?;
        }
        return Ok(start);
    }
    // Select-all followed by an edit starts a fresh document (R2 repro):
    // every leaf is fully covered, including the code block.
    if start == doc.first_caret()
        && end.block == doc.last_caret().block
        && end.offset == doc.last_caret().offset
    {
        let root = doc.root;
        let len = doc.children(root).len();
        tx.remove(root, 0..len)?;
        let paragraph = DetachedBlock::paragraph(InlineText::new());
        let id = paragraph.id;
        tx.insert(root, 0, vec![paragraph])?;
        return Ok(BlockPosition::new(id, 0));
    }
    let leaves = doc.walk_leaves();
    let (Some(si), Some(ei)) = (
        leaves.iter().position(|id| *id == start.block),
        leaves.iter().position(|id| *id == end.block),
    ) else {
        return Err(CommandError::Position(PositionError::UnknownBlock(
            start.block,
        )));
    };
    let is_cell =
        |doc: &EditorDocument, id: BlockId| doc.kind(id) == Some(&BlockKindData::TableCell);

    // Start leaf.
    let start_code = doc.plain(start.block).map(str::len);
    let start_kept = if let Some(inline) = doc.inline(start.block) {
        let len = inline.len();
        tx.replace_text(start.block, start.offset..len, InlineText::new())?;
        true
    } else if let Some(len) = start_code {
        // Code keeps its head; it never joins with text.
        tx.replace_plain(start.block, start.offset..len, "")?;
        true
    } else if start.offset == 0 {
        tx.remove_block(start.block)?;
        false
    } else {
        false
    };
    let start_inline = start_kept && start_code.is_none();
    // Leaves in between.
    for id in &leaves[si + 1..ei] {
        if is_cell(tx.doc, *id) {
            let len = tx.doc.leaf_len(*id).unwrap_or(0);
            tx.replace_text(*id, 0..len, InlineText::new())?;
        } else if tx.doc.get(*id).is_some() {
            tx.remove_block(*id)?;
        }
    }
    // End leaf.
    if let Some(inline) = tx.doc.inline(end.block) {
        let tail = inline.slice(end.offset..inline.len());
        let joinable = start_inline && !is_cell(tx.doc, end.block) && !is_cell(tx.doc, start.block);
        if joinable {
            tx.remove_block(end.block)?;
            tx.replace_text(start.block, start.offset..start.offset, tail)?;
        } else {
            tx.replace_text(end.block, 0..end.offset, InlineText::new())?;
            if !start_kept {
                return Ok(BlockPosition::new(end.block, 0));
            }
        }
    } else if tx.doc.plain(end.block).is_some() {
        tx.replace_plain(end.block, 0..end.offset, "")?;
    } else if end.offset == 1 {
        tx.remove_block(end.block)?;
    }
    if start_kept {
        Ok(start)
    } else {
        Ok(tx.doc.first_caret())
    }
}

mod blocks;
mod code;
mod list;
mod paste;
mod table;
mod text;
mod text_helpers;

impl BlockEditorModel {
    /// Run an [`EditorCommand`]; returns whether the document or selection changed.
    pub fn run(&mut self, command: EditorCommand) -> Result<bool, CommandError> {
        match command {
            EditorCommand::SelectAll => self.run_select_all(),
            EditorCommand::DeleteSelection => self.run_delete_selection(),
            EditorCommand::ToggleMark(kind) => self.run_toggle_mark(kind),
            EditorCommand::ApplyMark(change) => self.apply_mark(change),
            EditorCommand::SetBlockKind(kind) => self.set_block_kind(kind),
            EditorCommand::ToggleList { ordered } => self.toggle_list(ordered),
            EditorCommand::ToggleTask => self.run_toggle_task(),
            EditorCommand::SetTaskChecked(on) => self.run_set_task_checked(on),
            EditorCommand::Indent => self.run_indent(false),
            EditorCommand::Outdent => self.run_indent(true),
            EditorCommand::InsertTable { rows, cols } => self.insert_table(rows, cols),
            EditorCommand::EditTable(edit) => self.edit_table(edit),
            EditorCommand::SetCodeBlock { lang } => self.set_code_block(lang),
            EditorCommand::ToggleBlockquote => self.toggle_blockquote(),
            EditorCommand::MoveBlocks { down } => self.move_blocks(down),
            EditorCommand::InsertBlock(kind) => self.run_insert_block(kind),
        }
    }
    fn run_select_all(&mut self) -> Result<bool, CommandError> {
        let selection = BlockSelection::Text {
            anchor: self.doc.first_caret(),
            head: self.doc.last_caret(),
        };
        self.set_selection(selection)?;
        Ok(true)
    }
    fn run_delete_selection(&mut self) -> Result<bool, CommandError> {
        if self.selected_cells().is_some() {
            return self.clear_cells(EditOrigin::Command("clear_cells"));
        }
        if self.selected_blocks().is_some() {
            return self.delete_blocks();
        }
        let range = self.resolved()?;
        if range.is_collapsed() {
            return Ok(false);
        }
        self.transact(EditOrigin::Command("delete_selection"), |tx| {
            Ok(caret(delete_range(tx, range)?))
        })
    }
    fn run_toggle_mark(&mut self, kind: MarkKind) -> Result<bool, CommandError> {
        if kind == MarkKind::Link {
            return Err(CommandError::Unsupported("toggle link: use ApplyMark"));
        }
        let change = if self.mark_state(kind) == MarkState::On {
            MarkChange::new().clear(kind)
        } else {
            MarkChange::new().set(kind)
        };
        self.apply_mark(change)
    }
    fn run_toggle_task(&mut self) -> Result<bool, CommandError> {
        // On a paragraph the Task button makes it a task item (a bullet list
        // item with an empty checkbox), like Bullets.
        let in_item = {
            let resolved = self.caret_resolved()?;
            resolved.nearest(&self.doc, is_list_item).is_some()
        };
        if !in_item && !self.toggle_list(false)? {
            return Ok(false);
        }
        self.toggle_task_item()
    }
    fn run_set_task_checked(&mut self, on: bool) -> Result<bool, CommandError> {
        self.with_item("set_task_checked", |tx, item| {
            if let Some(BlockKindData::ListItem { spread, .. }) = tx.doc.kind(item).cloned() {
                tx.set_kind(
                    item,
                    BlockKindData::ListItem {
                        checked: Some(on),
                        spread,
                    },
                )?;
            }
            Ok(())
        })
    }
    fn run_indent(&mut self, outdent: bool) -> Result<bool, CommandError> {
        if self
            .caret()
            .is_some_and(|c| self.doc.plain(c.block).is_some())
        {
            let pos = self.caret().unwrap_or_else(|| self.doc.first_caret());
            return self.code_indent(pos, outdent);
        }
        if self.current_cell().is_some() {
            return self.tab_cell(outdent);
        }
        if outdent {
            self.outdent()
        } else {
            self.indent()
        }
    }
    fn run_insert_block(&mut self, kind: BlockKind) -> Result<bool, CommandError> {
        let BlockKind::HorizontalRule = kind else {
            return Err(CommandError::Unsupported("insert_block kind"));
        };
        let pos = self
            .caret()
            .ok_or(CommandError::Unsupported("block selection"))?;
        self.transact(EditOrigin::Command("insert_block"), |tx| {
            let (parent, index) = tx
                .doc
                .index_in_parent(pos.block)
                .ok_or(PositionError::UnknownBlock(pos.block))?;
            let rule = DetachedBlock::leaf(
                BlockKindData::HorizontalRule,
                BlockContent::Atom(super::document::AtomData::None),
            );
            tx.insert(parent, index + 1, vec![rule])?;
            Ok(None)
        })
    }
    fn apply_mark(&mut self, change: MarkChange) -> Result<bool, CommandError> {
        let range = self.resolved()?;
        if range.is_collapsed() {
            let current = self.active_marks().0;
            self.stored_marks = Some(change.apply(&current));
            return Ok(false);
        }
        let ranges = match self.selected_cells() {
            Some(cells) => cells
                .into_iter()
                .flatten()
                .map(|c| (c, 0, self.doc.leaf_len(c).unwrap_or(0)))
                .collect(),
            None => self.text_ranges(range),
        };
        let selection = self.selection.clone();
        self.transact(EditOrigin::Command("toggle_mark"), |tx| {
            for (block, lo, hi) in ranges {
                let Some(inline) = tx.doc.inline(block) else {
                    continue;
                };
                if lo >= hi {
                    continue;
                }
                let mut marked = inline.slice(lo..hi);
                let len = marked.len();
                marked.map_marks(0..len, |mark| change.apply(mark));
                if marked != inline.slice(lo..hi) {
                    tx.replace_text(block, lo..hi, marked)?;
                }
            }
            Ok(Some(selection))
        })
    }
    fn set_block_kind(&mut self, kind: BlockKind) -> Result<bool, CommandError> {
        let data = match kind {
            BlockKind::Paragraph => BlockKindData::Paragraph,
            BlockKind::Heading { level } if (1..=6).contains(&level) => {
                BlockKindData::Heading { level }
            }
            _ => return Err(CommandError::Unsupported("set_block_kind target")),
        };
        if let Some(pos) = self.caret()
            && matches!(
                self.doc.kind(pos.block),
                Some(BlockKindData::CodeBlock { .. })
            )
        {
            return self.code_block_to_text(pos, data);
        }
        let range = self.resolved()?;
        let blocks: Vec<BlockId> = self
            .text_ranges(range)
            .into_iter()
            .map(|(id, _, _)| id)
            .filter(|id| {
                matches!(
                    self.doc.kind(*id),
                    Some(BlockKindData::Paragraph | BlockKindData::Heading { .. })
                )
            })
            .collect();
        self.transact(EditOrigin::Command("set_block_kind"), |tx| {
            for id in blocks {
                tx.set_kind(id, data.clone())?;
            }
            Ok(None)
        })
    }
    /// Turn the caret's code block back into text blocks of `data`'s kind,
    /// one per code line, so no content is lost; the caret keeps its line
    /// and column. The text stays literal (no Markdown re-parse).
    fn code_block_to_text(
        &mut self,
        pos: BlockPosition,
        data: BlockKindData,
    ) -> Result<bool, CommandError> {
        let code = self.doc.plain(pos.block).unwrap_or_default().to_string();
        self.transact(EditOrigin::Command("set_block_kind"), |tx| {
            let (parent, index) = tx
                .doc
                .index_in_parent(pos.block)
                .ok_or(PositionError::UnknownBlock(pos.block))?;
            tx.remove_block(pos.block)?;
            let mut start = 0;
            let mut after = None;
            let blocks: Vec<DetachedBlock> = code
                .split('\n')
                .map(|line| {
                    let block = DetachedBlock::leaf(
                        data.clone(),
                        BlockContent::Inline(InlineText::plain(line, TextMark::default())),
                    );
                    let end = start + line.len();
                    if after.is_none() && pos.offset <= end {
                        after = Some(BlockPosition::new(block.id, pos.offset - start));
                    }
                    start = end + 1;
                    block
                })
                .collect();
            tx.insert(parent, index, blocks)?;
            Ok(after.map(BlockSelection::caret))
        })
    }
    fn caret_resolved(&self) -> Result<ResolvedPosition, CommandError> {
        let pos = self
            .caret()
            .ok_or(CommandError::Unsupported("block selection"))?;
        Ok(ResolvedPosition::resolve(&self.doc, pos)?)
    }
    fn with_item(
        &mut self,
        name: &'static str,
        f: impl FnOnce(&mut TransactionBuilder<'_>, BlockId) -> Result<(), CommandError>,
    ) -> Result<bool, CommandError> {
        let resolved = self.caret_resolved()?;
        let Some(item) = resolved.nearest(&self.doc, is_list_item) else {
            return Ok(false);
        };
        self.transact(EditOrigin::Command(name), |tx| {
            f(tx, item)?;
            Ok(None)
        })
    }
}
