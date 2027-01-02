//! Edit application, transactions and input rules.

use super::links::link_rule;
use super::*;

impl BlockEditorState {
    /// Put the caret on an empty first line of the body, creating one above
    /// the current first block when that block has content. A host that
    /// renders the note's H1 as a separate inline title calls this when Enter
    /// is pressed on an unchanged title, so a new line opens between the
    /// title and the body.
    pub fn insert_line_at_start(&mut self, cx: &mut Context<Self>) -> bool {
        if self.readonly {
            return false;
        }
        self.commit_fence_edit(cx);
        let doc = &self.model.doc;
        if let Some(first) = doc.children(doc.root).first().copied()
            && doc.leaf_text(first).is_some_and(str::is_empty)
        {
            let _ = self.set_selection(BlockSelection::caret(BlockPosition::new(first, 0)), cx);
            return true;
        }
        match self.model.insert_empty_paragraph_at_start() {
            Ok(changed) => {
                if changed {
                    self.after_edit(EditOrigin::Command("insert_block"), cx);
                }
                changed
            }
            Err(_) => false,
        }
    }

    /// Run a model command as one transaction.
    pub fn run(
        &mut self,
        command: EditorCommand,
        cx: &mut Context<Self>,
    ) -> Result<bool, CommandError> {
        if self.readonly {
            return Ok(false);
        }
        self.commit_fence_edit(cx);
        let name = command.name();
        self.end_composition();
        let revision = self.model.revision();
        let changed = self.model.run(command)?;
        if self.model.revision() != revision {
            self.after_edit(EditOrigin::Command(name), cx);
        } else {
            // Stored-mark toggles change no text but show in the toolbar.
            cx.notify();
        }
        Ok(changed)
    }

    /// Undo the last transaction (or IME composition) group.
    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        self.commit_fence_edit(cx);
        if self.model.undo() {
            self.after_edit(EditOrigin::Undo, cx);
        }
    }

    /// Redo the last undone group.
    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        self.commit_fence_edit(cx);
        if self.model.redo() {
            self.after_edit(EditOrigin::Redo, cx);
        }
    }

    pub(crate) fn on_backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        if self.fence_backspace(cx) {
            return;
        }
        self.end_composition();
        let closing = self.code_block_before_empty_paragraph();
        let revision = self.model.revision();
        self.edit(EditOrigin::Backspace, |m| m.delete(false), cx);
        if let Some(block) = closing
            && self.model.revision() != revision
            && self.source_code_block(block).is_some()
        {
            // The empty line below the code block is gone: the caret waits on
            // the closing fence, the next line up, like a source editor.
            self.enter_fence_line(block, FenceLine::Closing, cx);
        }
    }

    /// The top-level code block immediately before an empty paragraph the
    /// caret sits at the start of.
    fn code_block_before_empty_paragraph(&self) -> Option<BlockId> {
        let caret = self.model.caret()?;
        if caret.offset != 0
            || self.model.doc.kind(caret.block) != Some(&crate::kind::BlockKindData::Paragraph)
            || self
                .model
                .doc
                .inline(caret.block)
                .is_none_or(|inline| !inline.is_empty())
        {
            return None;
        }
        let leaves = self.model.doc.walk_leaves();
        let ix = leaves.iter().position(|id| *id == caret.block)?;
        let previous = ix.checked_sub(1).and_then(|i| leaves.get(i)).copied()?;
        let block = self.source_code_block(previous)?;
        (self.model.doc.parent(previous) == self.model.doc.parent(caret.block)).then_some(block)
    }

    /// Put the caret on a fence line of `block`, revealing it for editing.
    pub(crate) fn enter_fence_line(
        &mut self,
        block: BlockId,
        line: FenceLine,
        cx: &mut Context<Self>,
    ) {
        self.enter_fence_line_at(block, line, None, cx);
    }

    /// Put the caret on a fence line, at `caret` in its line (the end when
    /// `None`).
    pub(crate) fn enter_fence_line_at(
        &mut self,
        block: BlockId,
        line: FenceLine,
        caret: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let offset = match line {
            FenceLine::Opening => 0,
            FenceLine::Closing => self.model.doc.leaf_len(block).unwrap_or(0),
        };
        let position = BlockPosition::new(block, offset);
        let moved = self.model.caret() != Some(position);
        let _ = self.model.set_selection(BlockSelection::caret(position));
        self.begin_fence_line(block, line, None, cx);
        if let Some(caret) = caret
            && let Some(edit) = self.fence_edit.as_mut()
        {
            let mut at = caret.min(edit.text.len());
            while at > 0 && !edit.text.is_char_boundary(at) {
                at -= 1;
            }
            edit.caret = at;
        }
        self.goal_x = None;
        self.reveal.set(true);
        if moved {
            cx.emit(BlockEditorEvent::SelectionChanged);
        }
        cx.notify();
    }

    pub(crate) fn on_delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        if self.fence_delete(cx) {
            return;
        }
        self.end_composition();
        self.edit(EditOrigin::DeleteForward, |m| m.delete(true), cx);
    }

    pub(crate) fn on_enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        if self.readonly || self.is_composing() {
            return;
        }
        if self.submit_policy == SubmitPolicy::Enter {
            cx.emit(BlockEditorEvent::SubmitRequested);
            return;
        }
        self.newline(cx);
    }

    pub(crate) fn on_structural_enter(
        &mut self,
        _: &StructuralEnter,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.readonly || self.is_composing() {
            return;
        }
        self.newline(cx);
    }

    fn newline(&mut self, cx: &mut Context<Self>) {
        if let Some(edit) = &self.fence_edit {
            // Enter on a fence line: the code block gets an empty paragraph
            // on the side the fence sits on — above for the opening fence,
            // below for the closing one — and the caret goes there.
            let (block, line) = (edit.block, edit.line);
            self.commit_fence_edit(cx);
            self.edit(
                EditOrigin::Command("code_fence_enter"),
                |m| m.fence_enter(block, line == FenceLine::Opening).map(|_| ()),
                cx,
            );
            return;
        }
        self.end_composition();
        // "```lang" then Enter: a code block.
        if !self.readonly
            && self.rule_on(RuleKind::CodeFence)
            && let Some(caret) = self.model.caret()
            && self.model.doc.kind(caret.block) == Some(&crate::kind::BlockKindData::Paragraph)
            && caret.offset == self.model.doc.leaf_len(caret.block).unwrap_or(0)
            && let Some(lang) = self
                .model
                .doc
                .inline(caret.block)
                .and_then(|i| code_fence(i.text()))
        {
            self.fence_to_code_block(caret.block, lang, cx);
            return;
        }
        // Enter in a table cell (D13).
        if !self.readonly && self.model.current_cell().is_some() {
            self.model.break_coalescing();
            self.edit(
                EditOrigin::Command("table_enter"),
                |m| m.table_enter().map(|_| ()),
                cx,
            );
            self.model.break_coalescing();
            return;
        }
        // "| a | b |" then Enter at the end of a paragraph: a table.
        if !self.readonly
            && self.rule_on(RuleKind::Table)
            && let Some(caret) = self.model.caret()
            && caret.offset == self.model.doc.leaf_len(caret.block).unwrap_or(0)
            && self
                .model
                .doc
                .inline(caret.block)
                .is_some_and(|i| crate::table::table_row_cells(i.text()).is_some())
        {
            let block = caret.block;
            self.model.break_coalescing();
            self.edit(
                EditOrigin::InputRule("table"),
                |m| m.paragraph_to_table(block).map(|_| ()),
                cx,
            );
            self.model.break_coalescing();
            return;
        }
        // "---" then Enter in an otherwise empty paragraph: a rule.
        if !self.readonly
            && self.rule_on(RuleKind::HorizontalRule)
            && let Some(caret) = self.model.caret()
            && self.model.doc.kind(caret.block) == Some(&crate::kind::BlockKindData::Paragraph)
            && self.model.doc.inline(caret.block).map(|i| i.text()) == Some("---")
        {
            let block = caret.block;
            self.model.break_coalescing();
            self.model.history.begin_transaction();
            let _ = self.model.set_selection(BlockSelection::Text {
                anchor: BlockPosition::new(block, 0),
                head: BlockPosition::new(block, 3),
            });
            let _ = self.model.delete(false);
            let _ = self.model.paragraph_to_rule();
            self.model.history.commit_transaction();
            self.model.break_coalescing();
            self.after_edit(EditOrigin::InputRule("horizontal_rule"), cx);
            return;
        }
        self.edit(EditOrigin::Command("split_block"), |m| m.split_block(), cx);
    }

    /// Shift+Enter (Ctrl+Enter in composer mode): a cell soft break;
    /// structural Enter elsewhere, without submission.
    pub(crate) fn on_soft_break(&mut self, _: &SoftBreak, _: &mut Window, cx: &mut Context<Self>) {
        if self.readonly || self.is_composing() {
            return;
        }
        self.end_composition();
        if self.model.current_cell().is_some() {
            self.model.break_coalescing();
            self.edit(
                EditOrigin::Command("cell_soft_break"),
                |m| m.cell_soft_break().map(|_| ()),
                cx,
            );
            self.model.break_coalescing();
        } else {
            self.newline(cx);
        }
    }

    /// Cmd/Ctrl+Enter: run the code block holding the caret, or leave a table
    /// to the block after it.
    pub(crate) fn on_exit_block(&mut self, _: &ExitBlock, _: &mut Window, cx: &mut Context<Self>) {
        if self.readonly || self.is_composing() {
            return;
        }
        if matches!(
            self.submit_policy,
            SubmitPolicy::Enter | SubmitPolicy::ModifiedEnter
        ) {
            cx.emit(BlockEditorEvent::SubmitRequested);
            return;
        }
        // A code block takes the chord: the editor asks the host to run it.
        if self.code_block_at_caret().is_some() {
            self.request_run_code(cx);
            return;
        }
        self.end_composition();
        if self.readonly || self.model.current_cell().is_none() {
            cx.propagate();
            return;
        }
        self.model.break_coalescing();
        self.edit(
            EditOrigin::Command("table_exit"),
            |m| m.exit_table().map(|_| ()),
            cx,
        );
        self.model.break_coalescing();
    }

    pub(crate) fn on_undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        self.end_composition();
        self.undo(cx);
    }

    pub(crate) fn on_redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        self.end_composition();
        self.redo(cx);
    }

    pub(crate) fn on_normal_text(
        &mut self,
        _: &NormalText,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.readonly {
            return;
        }
        self.end_composition();
        self.model.break_coalescing();
        let _ = self.run(EditorCommand::SetBlockKind(BlockKind::Paragraph), cx);
        self.model.break_coalescing();
    }

    pub(crate) fn on_close_table_menu(
        &mut self,
        _: &CloseTableMenu,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_table_menu(cx);
    }

    pub(crate) fn on_close_context_menu(
        &mut self,
        _: &CloseContextMenu,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_context_menu(cx);
    }

    fn table_key(&mut self, edit: Option<crate::TableEdit>, cx: &mut Context<Self>) {
        if self.readonly || self.model.current_cell().is_none() {
            cx.propagate();
            return;
        }
        self.end_composition();
        self.close_table_menu(cx);
        if let Some(edit) = edit {
            self.model.break_coalescing();
            let _ = self.run(EditorCommand::EditTable(edit), cx);
            self.model.break_coalescing();
        }
    }

    pub(crate) fn on_table_insert_column_left(
        &mut self,
        _: &TableInsertColumnLeft,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.table_key(Some(crate::TableEdit::AddColumnLeft), cx);
    }

    pub(crate) fn on_table_insert_column_right(
        &mut self,
        _: &TableInsertColumnRight,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.table_key(Some(crate::TableEdit::AddColumnRight), cx);
    }

    pub(crate) fn on_table_insert_row_above(
        &mut self,
        _: &TableInsertRowAbove,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.table_key(Some(crate::TableEdit::AddRowAbove), cx);
    }

    pub(crate) fn on_table_insert_row_below(
        &mut self,
        _: &TableInsertRowBelow,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.table_key(Some(crate::TableEdit::AddRowBelow), cx);
    }

    /// Cmd/Ctrl+Alt+Backspace: whole column(s) selected → delete them;
    /// otherwise delete the row(s) of the caret / cell selection, unless
    /// that includes the header row (then nothing happens).
    pub(crate) fn on_table_delete_line(
        &mut self,
        _: &TableDeleteLine,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let edit = self.table_delete_edit();
        self.table_key(edit, cx);
    }

    /// What Cmd/Ctrl+Alt+Backspace does here (`None`: nothing).
    pub fn table_delete_edit(&self) -> Option<crate::TableEdit> {
        if self.model.whole_columns_selected() {
            return Some(crate::TableEdit::RemoveColumn);
        }
        let (_, rows, _) = self.model.table_span()?;
        (*rows.start() > 0).then_some(crate::TableEdit::RemoveRow)
    }

    pub(crate) fn on_toggle_bold(
        &mut self,
        _: &ToggleBold,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_mark(MarkKind::Bold, cx);
    }

    pub(crate) fn on_toggle_italic(
        &mut self,
        _: &ToggleItalic,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_mark(MarkKind::Italic, cx);
    }

    pub(crate) fn on_toggle_code(
        &mut self,
        _: &ToggleCode,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_mark(MarkKind::Code, cx);
    }

    pub(crate) fn on_indent(&mut self, _: &Indent, _: &mut Window, cx: &mut Context<Self>) {
        let _ = self.run(EditorCommand::Indent, cx);
    }

    pub(crate) fn on_outdent(&mut self, _: &Outdent, _: &mut Window, cx: &mut Context<Self>) {
        let _ = self.run(EditorCommand::Outdent, cx);
    }

    /// Markdown input rules (design §5.3): `# `..`###### `, `- `/`* `/`+ `
    /// and `1. ` at the start of a plain paragraph. The conversion is its own
    /// undo group after the typing, so one undo reverts it and keeps the
    /// typed text.
    pub(super) fn apply_input_rule(&mut self, cx: &mut Context<Self>) {
        use crate::kind::BlockKindData;
        let Some(caret) = self.model.caret() else {
            return;
        };
        let doc = &self.model.doc;
        if doc.kind(caret.block) != Some(&BlockKindData::Paragraph) {
            return;
        }
        // "```lang " typed into an otherwise empty paragraph.
        if self.rule_on(RuleKind::CodeFence)
            && let Some(lang) = doc
                .inline(caret.block)
                .and_then(|i| code_fence(i.text().strip_suffix(' ')?))
                .filter(|_| caret.offset == doc.leaf_len(caret.block).unwrap_or(0))
        {
            self.fence_to_code_block(caret.block, lang, cx);
            return;
        }
        let in_list = doc
            .parent(caret.block)
            .and_then(|parent| doc.kind(parent))
            .is_some_and(|kind| matches!(kind, BlockKindData::ListItem { .. }));
        let Some(text) = doc.inline(caret.block).map(|i| i.text().to_string()) else {
            return;
        };
        let prefix = &text[..caret.offset.min(text.len())];
        let Some(marker) = prefix.strip_suffix(' ') else {
            return;
        };
        let task = match marker {
            "[ ]" => Some(false),
            "[x]" | "[X]" => Some(true),
            _ => None,
        };
        let (commands, rule) = if self.rule_on(RuleKind::Heading)
            && !marker.is_empty()
            && marker.len() <= 6
            && marker.bytes().all(|b| b == b'#')
        {
            let level = marker.len() as u8;
            (
                vec![EditorCommand::SetBlockKind(BlockKind::Heading { level })],
                "heading",
            )
        } else if self.rule_on(RuleKind::BulletList)
            && !in_list
            && matches!(marker, "-" | "*" | "+")
        {
            (
                vec![EditorCommand::ToggleList { ordered: false }],
                "bullet_list",
            )
        } else if self.rule_on(RuleKind::OrderedList)
            && !in_list
            && marker.len() >= 2
            && marker.ends_with('.')
            && marker[..marker.len() - 1]
                .bytes()
                .all(|b| b.is_ascii_digit())
        {
            (
                vec![EditorCommand::ToggleList { ordered: true }],
                "ordered_list",
            )
        } else if self.rule_on(RuleKind::TaskItem)
            && let Some(checked) = task
        {
            let mut commands = Vec::new();
            if !in_list {
                commands.push(EditorCommand::ToggleList { ordered: false });
            }
            commands.push(EditorCommand::SetTaskChecked(checked));
            (commands, "task_item")
        } else if self.rule_on(RuleKind::Blockquote) && marker == ">" {
            (Vec::new(), "blockquote")
        } else {
            return;
        };
        let block = caret.block;
        let len = prefix.len();
        self.model.break_coalescing();
        self.model.history.begin_transaction();
        let _ = self.model.set_selection(BlockSelection::Text {
            anchor: BlockPosition::new(block, 0),
            head: BlockPosition::new(block, len),
        });
        let _ = self.model.delete(false);
        if commands.is_empty() {
            let _ = self.model.wrap_in_blockquote();
        }
        for command in commands {
            let _ = self.model.run(command);
        }
        self.model.history.commit_transaction();
        self.model.break_coalescing();
        self.after_edit(EditOrigin::InputRule(rule), cx);
    }

    /// Link input rule: `[text](url)` typed, on the closing `)`, becomes
    /// `text` with a link mark. One undo group: undo restores the source.
    pub(super) fn apply_link_rule(&mut self, cx: &mut Context<Self>) {
        let Some(caret) = self.model.caret() else {
            return;
        };
        let Some(inline) = self.model.doc.inline(caret.block) else {
            return;
        };
        let Some((start, text, url)) = link_rule(inline.text(), caret.offset) else {
            return;
        };
        let block = caret.block;
        let pos = |offset| BlockPosition::new(block, offset);
        let text_end = start + 1 + text.len();
        self.model.break_coalescing();
        self.model.history.begin_transaction();
        // Drop "](url)" then "[".
        let _ = self.model.set_selection(BlockSelection::Text {
            anchor: pos(text_end),
            head: pos(caret.offset),
        });
        let _ = self.model.delete(false);
        let _ = self.model.set_selection(BlockSelection::Text {
            anchor: pos(start),
            head: pos(start + 1),
        });
        let _ = self.model.delete(false);
        let end = start + text.len();
        let _ = self.model.set_selection(BlockSelection::Text {
            anchor: pos(start),
            head: pos(end),
        });
        let _ = self.model.run(EditorCommand::ApplyMark(
            crate::marks::MarkChange::new().with_link(url, None),
        ));
        let _ = self.model.set_selection(BlockSelection::caret(pos(end)));
        let after = crate::marks::MarkChange::new()
            .clear(crate::marks::MarkKind::Link)
            .apply(&self.model.active_marks().0);
        self.model.history.commit_transaction();
        self.model.break_coalescing();
        self.model.stored_marks = Some(after);
        self.after_edit(EditOrigin::InputRule("link"), cx);
    }

    /// Wiki-link input rule: the `]]` that closes `[[target]]` turns what
    /// was typed into one wiki-link atom. One undo group of its own: undo
    /// restores the brackets. Nothing fires while the link is unclosed, or
    /// inside inline code or another link.
    pub(super) fn apply_wiki_link_rule(&mut self, cx: &mut Context<Self>) {
        let Some(caret) = self.model.caret() else {
            return;
        };
        let Some(inline) = self.model.doc.inline(caret.block) else {
            return;
        };
        let text = inline.text();
        let Some(before) = text
            .get(..caret.offset)
            .filter(|before| before.ends_with("]]"))
        else {
            return;
        };
        let Some(span) = crate::wiki_link::spans(before)
            .pop()
            .filter(|span| span.end == caret.offset)
        else {
            return;
        };
        let marked = inline.pieces().any(|(range, marks, _)| {
            (marks.code || marks.link.is_some()) && range.start < span.end && range.end > span.start
        });
        if marked {
            return;
        }
        let source = text[span.clone()].to_string();
        let block = caret.block;
        self.model.break_coalescing();
        let _ = self.model.set_selection(BlockSelection::Text {
            anchor: BlockPosition::new(block, span.start),
            head: BlockPosition::new(block, span.end),
        });
        // The editor's own inline paste parses the source back, so the
        // typed link and a pasted one end up the same atom.
        let _ = self.model.paste_inline_markdown(&source);
        self.model.break_coalescing();
        self.after_edit(EditOrigin::InputRule("wiki_link"), cx);
    }

    /// Inline-mark input rules: a closing `` ` ``, `*`, `**` or `~~` typed
    /// after an opening one in the same leaf turns the text between into
    /// code, italic, bold or strikethrough and drops the delimiters. One undo
    /// group of its own: undo restores the literal delimiters.
    pub(super) fn apply_mark_rule(&mut self, cx: &mut Context<Self>) {
        let Some(caret) = self.model.caret() else {
            return;
        };
        let Some(inline) = self.model.doc.inline(caret.block) else {
            return;
        };
        let Some((open, close, kind, typed_opening)) = mark_rule(inline, caret.offset) else {
            return;
        };
        let block = caret.block;
        let d = close.len();
        let pos = |offset| BlockPosition::new(block, offset);
        self.model.break_coalescing();
        self.model.history.begin_transaction();
        let _ = self.model.set_selection(BlockSelection::Text {
            anchor: pos(close.start),
            head: pos(close.end),
        });
        let _ = self.model.delete(false);
        let _ = self.model.set_selection(BlockSelection::Text {
            anchor: pos(open.start),
            head: pos(open.end),
        });
        let _ = self.model.delete(false);
        let end = close.start - d;
        let _ = self.model.set_selection(BlockSelection::Text {
            anchor: pos(open.start),
            head: pos(end),
        });
        let _ = self.model.run(EditorCommand::ApplyMark(
            crate::marks::MarkChange::new().set(kind),
        ));
        // The caret stays where the user typed: after the span when the
        // closing delimiter came last, before it when the opening one did.
        let caret_at = if typed_opening { open.start } else { end };
        let _ = self
            .model
            .set_selection(BlockSelection::caret(pos(caret_at)));
        // Text typed next is outside the new span.
        let after = crate::marks::MarkChange::new()
            .clear(kind)
            .apply(&self.model.active_marks().0);
        self.model.history.commit_transaction();
        self.model.break_coalescing();
        self.model.stored_marks = Some(after);
        self.after_edit(EditOrigin::InputRule("inline_mark"), cx);
    }

    /// Replace a typed code fence with an empty code block, caret inside,
    /// as its own undo group (one undo restores the typed fence).
    fn fence_to_code_block(&mut self, block: BlockId, lang: String, cx: &mut Context<Self>) {
        let len = self.model.doc.leaf_len(block).unwrap_or(0);
        self.model.break_coalescing();
        self.model.history.begin_transaction();
        let _ = self.model.set_selection(BlockSelection::Text {
            anchor: BlockPosition::new(block, 0),
            head: BlockPosition::new(block, len),
        });
        let _ = self.model.delete(false);
        let (lang, meta) = lang
            .split_once(char::is_whitespace)
            .map_or((lang.as_str(), None), |(lang, meta)| {
                (lang, Some(meta.trim_start().to_owned()))
            });
        let _ = self.model.set_code_block_info(Some(lang.to_owned()), meta);
        self.model.history.commit_transaction();
        self.model.break_coalescing();
        self.after_edit(EditOrigin::InputRule("code_block"), cx);
    }

    // ---- IME ---------------------------------------------------------------
}

/// The language of a typed code fence (```` ``` ```` plus an optional word).
///
/// A fence's info string may carry more than the language — the snippet id —
/// but the space after the language ends the typed fence: the rule fires there
/// and the rest lands in the block. The quickshell marker is a word of its
/// own, so it types like any language.
pub(super) fn code_fence(text: &str) -> Option<String> {
    let lang = text.strip_prefix("```")?;
    lang.chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '+' | '-' | '_' | '#' | '.'))
        .then(|| lang.to_string())
}

/// The `(opening delimiter, closing delimiter, mark, typed_opening)` of an
/// inline-mark input rule completed by the delimiter just typed before
/// `caret`. Either order works: the closing delimiter typed after the text
/// (`*it*`), or, when the text already ends with one, the opening delimiter
/// typed in front of it (`it*`, caret moved back, `*`). Nothing fires inside
/// inline code, across an atom, around empty / space-padded content, or for
/// an escaped (`\`) delimiter.
fn mark_rule(
    inline: &crate::inline::InlineText,
    caret: usize,
) -> Option<(Range<usize>, Range<usize>, MarkKind, bool)> {
    let text = inline.text();
    let prefix = text.get(..caret)?;
    let (delim, kind) = typed_delimiter(prefix)?;
    let typed = caret - delim.len()..caret;
    let pair = closing_pair(text, typed.clone(), delim)
        .map(|open| (open, typed.clone(), false))
        .or_else(|| opening_pair(text, typed.clone(), delim).map(|close| (typed, close, true)))?;
    let (open, close, typed_opening) = pair;
    let content = &text[open.end..close.start];
    if content.is_empty()
        || content.contains(ATOM_CHAR)
        || (kind != MarkKind::Code
            && (content.starts_with(char::is_whitespace) || content.ends_with(char::is_whitespace)))
    {
        return None;
    }
    let in_code = inline
        .pieces()
        .any(|(r, m, _)| m.code && r.start < close.end && r.end > open.start);
    (!in_code).then_some((open, close, kind, typed_opening))
}

/// The delimiter ending `prefix` and its mark (longest first).
fn typed_delimiter(prefix: &str) -> Option<(&'static str, MarkKind)> {
    if prefix.ends_with('`') {
        Some(("`", MarkKind::Code))
    } else if prefix.ends_with("~~") {
        Some(("~~", MarkKind::Strikethrough))
    } else if prefix.ends_with("**") {
        Some(("**", MarkKind::Bold))
    } else if prefix.ends_with('*') {
        Some(("*", MarkKind::Italic))
    } else {
        None
    }
}

/// Forward order: the opening `delim` before the just-typed closing one.
fn closing_pair(text: &str, close: Range<usize>, delim: &str) -> Option<Range<usize>> {
    let before = &text[..close.start];
    let start = before.rfind(delim)?;
    // `*` must not be half of a `**`.
    if delim == "*" && (before[..start].ends_with('*') || before.ends_with('*')) {
        return None;
    }
    Some(start..start + delim.len())
}

/// Reverse order: `delim` was just typed in front of text that already ends
/// with a matching closing `delim`. Both delimiters must sit on word edges
/// (so `2*3` or `snake_case*` style punctuation inside words stays literal),
/// neither may be escaped or half of a longer run of the same character, and
/// the closing one is the nearest after the caret.
fn opening_pair(text: &str, open: Range<usize>, delim: &str) -> Option<Range<usize>> {
    let ch = delim.chars().next()?;
    let before = &text[..open.start];
    let after = &text[open.end..];
    if before.ends_with(ch) || before.ends_with('\\') || after.starts_with(ch) {
        return None;
    }
    if before
        .chars()
        .next_back()
        .is_some_and(char::is_alphanumeric)
    {
        return None;
    }
    let rel = after.find(delim)?;
    let close = open.end + rel..open.end + rel + delim.len();
    let (inner, tail) = (&text[open.end..close.start], &text[close.end..]);
    if inner.ends_with(ch) || inner.ends_with('\\') || tail.starts_with(ch) {
        return None;
    }
    if tail.chars().next().is_some_and(char::is_alphanumeric) {
        return None;
    }
    Some(close)
}
