use super::text_helpers::exit_below;
use super::*;

impl BlockEditorModel {
    /// Enter in a code block inserts a newline; Enter on a trailing empty
    /// line (caret at the end, text ending in a newline) leaves the block:
    /// the newline goes and an empty paragraph follows.
    pub(super) fn code_enter(&mut self, range: ResolvedSelection) -> Result<bool, CommandError> {
        self.transact(EditOrigin::Command("code_enter"), |tx| {
            let pos = if range.is_collapsed() {
                range.start
            } else {
                delete_range(tx, range)?
            };
            let Some(code) = tx.doc.plain(pos.block) else {
                return Err(CommandError::NotEditable(pos.block));
            };
            if pos.offset == code.len() && code.ends_with('\n') {
                tx.replace_plain(pos.block, pos.offset - 1..pos.offset, "")?;
                return Ok(caret(exit_below(tx, pos.block)?));
            }
            tx.replace_plain(pos.block, pos.offset..pos.offset, "\n")?;
            Ok(caret(BlockPosition::new(pos.block, pos.offset + 1)))
        })
    }

    /// Arrow down past the end of a code block that ends the document (or
    /// its container): add an empty paragraph after it and move there.
    pub(crate) fn exit_code_block(&mut self) -> Result<bool, CommandError> {
        let Some(pos) = self.caret() else {
            return Ok(false);
        };
        if self.doc.plain(pos.block).is_none() {
            return Ok(false);
        }
        self.transact(EditOrigin::Command("exit_code_block"), |tx| {
            Ok(caret(exit_below(tx, pos.block)?))
        })
    }

    /// Turn the caret's paragraph into a code block holding its text (or
    /// insert an empty code block when the caret is elsewhere).
    pub(super) fn set_code_block(&mut self, lang: Option<String>) -> Result<bool, CommandError> {
        self.set_code_block_info(lang, None)
    }

    /// Enter on a code block's fence line: the block gets an empty
    /// paragraph on the side its fence sits on — before it for the opening
    /// fence, after it for the closing one — and the caret goes there.
    ///
    /// The fence line leaves the block: the caret is no longer on the code
    /// block's source, so the block is not part of the fence edit any more.
    pub(crate) fn fence_enter(
        &mut self,
        block: BlockId,
        above: bool,
    ) -> Result<bool, CommandError> {
        self.transact(EditOrigin::Command("code_fence_enter"), |tx| {
            let (parent, index) = tx
                .doc
                .index_in_parent(block)
                .ok_or(PositionError::UnknownBlock(block))?;
            let paragraph = DetachedBlock::paragraph(InlineText::new());
            let id = paragraph.id;
            let at = if above { index } else { index + 1 };
            tx.insert(parent, at, vec![paragraph])?;
            Ok(caret(BlockPosition::new(id, 0)))
        })
    }

    /// Set a code block's info string by block id (the fence line's commit).
    pub(crate) fn set_code_fence_info(
        &mut self,
        block: BlockId,
        lang: Option<String>,
        meta: Option<String>,
    ) -> Result<bool, CommandError> {
        let lang = lang.filter(|l| !l.is_empty()).map(SharedString::from);
        let meta = meta.filter(|m| !m.is_empty()).map(SharedString::from);
        self.transact(EditOrigin::Command("code_fence"), |tx| {
            if !matches!(tx.doc.kind(block), Some(BlockKindData::CodeBlock { .. })) {
                return Err(CommandError::Unsupported("not a code block"));
            }
            tx.set_kind(block, BlockKindData::CodeBlock { lang, meta })?;
            Ok(None)
        })
    }

    /// Point a code block's fence at an ANSI snippet.
    ///
    /// The snippet id rides in the fence's meta, so the block paints from
    /// the snippet the host wrote.
    pub(crate) fn set_snippet_id(
        &mut self,
        block: BlockId,
        id: &str,
    ) -> Result<bool, CommandError> {
        self.transact(EditOrigin::Command("set_snippet_id"), |tx| {
            let (lang, meta) = match tx.doc.kind(block) {
                Some(BlockKindData::CodeBlock { lang, meta }) => (lang.clone(), meta.clone()),
                _ => return Err(CommandError::Unsupported("not a code block")),
            };
            let mut fence = crate::fence_meta::FenceMeta::parse(meta.as_deref().unwrap_or(""));
            fence.set_id(id);
            let rendered = fence.render();
            let meta = (!rendered.is_empty()).then(|| SharedString::from(rendered));
            tx.set_kind(block, BlockKindData::CodeBlock { lang, meta })?;
            Ok(None)
        })
    }

    /// Mark a code block a quickshell, or plain again.
    ///
    /// A quickshell block's fence says `qs` — ```qs — and the
    /// note shows a shell in the block's place. The language is the marker, so the
    /// fence stays one word and the user can type it.
    pub(crate) fn set_quickshell(
        &mut self,
        block: BlockId,
        quickshell: bool,
    ) -> Result<bool, CommandError> {
        self.transact(EditOrigin::Command("set_quickshell"), |tx| {
            let (lang, meta) = match tx.doc.kind(block) {
                Some(BlockKindData::CodeBlock { lang, meta }) => (lang.clone(), meta.clone()),
                _ => return Err(CommandError::Unsupported("not a code block")),
            };
            let lang = if quickshell {
                Some(SharedString::from(crate::language::QUICKSHELL))
            } else {
                lang.map(|lang| {
                    if lang == crate::language::QUICKSHELL {
                        SharedString::from(crate::language::SHELL)
                    } else {
                        lang
                    }
                })
            };
            tx.set_kind(block, BlockKindData::CodeBlock { lang, meta })?;
            Ok(None)
        })
    }

    /// Commit a terminal's transcript into the block it ran in.
    ///
    /// The block's text becomes the transcript — the prompt, the commands and
    /// their output — and the quickshell marker leaves the fence: the block is
    /// ordinary Markdown from here on. The transcript's snippet id rides in
    /// the fence's meta, so the block paints in colour.
    pub(crate) fn commit_terminal(
        &mut self,
        block: BlockId,
        run_id: Option<&str>,
        text: &str,
    ) -> Result<bool, CommandError> {
        let text = text.strip_suffix('\n').unwrap_or(text);
        self.transact(EditOrigin::Command("commit_terminal"), |tx| {
            let meta = match tx.doc.kind(block) {
                Some(BlockKindData::CodeBlock { meta, .. }) => meta.clone(),
                _ => return Err(CommandError::Unsupported("not a code block")),
            };
            let mut fence = crate::fence_meta::FenceMeta::parse(meta.as_deref().unwrap_or(""));
            if let Some(run_id) = run_id {
                fence.set_id(run_id);
            }
            let rendered = fence.render();
            let meta = (!rendered.is_empty()).then(|| SharedString::from(rendered));
            // The block is no longer a quickshell: the shell is gone, and the
            // transcript is shell output.
            let lang = Some(SharedString::from(crate::language::SHELL));
            let len = tx.doc.leaf_len(block).unwrap_or(0);
            tx.replace_plain(block, 0..len, text)?;
            tx.set_kind(block, BlockKindData::CodeBlock { lang, meta })?;
            Ok(None)
        })
    }

    /// Replace one block with the blocks `source` parses to, as one undo
    /// step. Used when a code block's fence is removed: what the fence stood
    /// for becomes ordinary Markdown again. The caret lands at the start of
    /// the replacement.
    pub(crate) fn replace_block_with_markdown(
        &mut self,
        block: BlockId,
        source: &str,
    ) -> Result<bool, CommandError> {
        let parsed =
            gpui_kit::base::text::editor_host::parse_markdown(source, self.doc.extensions.clone())
                .map_err(|error| CommandError::Internal(format!("code fence: {error}")))?;
        let (mut blocks, _) = super::import::import_blocks(&parsed, source, &self.doc.extensions);
        if blocks.is_empty() {
            blocks.push(DetachedBlock::leaf(
                BlockKindData::Paragraph,
                BlockContent::Inline(InlineText::new()),
            ));
        }
        let first = blocks[0].id;
        self.transact(EditOrigin::Command("code_fence"), |tx| {
            let (parent, index) = tx
                .doc
                .index_in_parent(block)
                .ok_or(PositionError::UnknownBlock(block))?;
            tx.remove_block(block)?;
            tx.insert(parent, index, blocks)?;
            Ok(Some(BlockSelection::caret(tx.doc.first_leaf_in(first))))
        })
    }

    pub(crate) fn set_code_block_info(
        &mut self,
        lang: Option<String>,
        meta: Option<String>,
    ) -> Result<bool, CommandError> {
        let pos = self
            .caret()
            .ok_or(CommandError::Unsupported("block selection"))?;
        let lang = lang.filter(|l| !l.is_empty()).map(SharedString::from);
        let meta = meta.filter(|m| !m.is_empty()).map(SharedString::from);
        self.transact(EditOrigin::Command("code_block"), |tx| {
            let doc = &*tx.doc;
            let (parent, index) = doc
                .index_in_parent(pos.block)
                .ok_or(PositionError::UnknownBlock(pos.block))?;
            let (text, at) = match doc.kind(pos.block) {
                Some(BlockKindData::Paragraph | BlockKindData::Heading { .. }) => {
                    let text = doc
                        .inline(pos.block)
                        .map(|i| i.text().replace(super::inline::ATOM_CHAR, ""))
                        .unwrap_or_default();
                    tx.remove_block(pos.block)?;
                    (text, index)
                }
                Some(BlockKindData::CodeBlock { meta: old_meta, .. }) => {
                    let meta = meta.or_else(|| old_meta.clone());
                    tx.set_kind(pos.block, BlockKindData::CodeBlock { lang, meta })?;
                    return Ok(caret(pos));
                }
                _ => (String::new(), index + 1),
            };
            let offset = pos.offset.min(text.len());
            let code = DetachedBlock::leaf(
                BlockKindData::CodeBlock { lang, meta },
                BlockContent::Plain(text),
            );
            let id = code.id;
            tx.insert(parent, at, vec![code])?;
            Ok(caret(BlockPosition::new(id, offset)))
        })
    }

    /// Tab / Shift+Tab in a code block: indent or outdent the caret's line by
    /// four spaces.
    pub(super) fn code_indent(
        &mut self,
        pos: BlockPosition,
        outdent: bool,
    ) -> Result<bool, CommandError> {
        let Some(code) = self.doc.plain(pos.block) else {
            return Ok(false);
        };
        let line_start = code[..pos.offset].rfind('\n').map_or(0, |i| i + 1);
        if !outdent {
            return self.transact(EditOrigin::Command("indent"), |tx| {
                tx.replace_plain(pos.block, pos.offset..pos.offset, "    ")?;
                Ok(caret(BlockPosition::new(pos.block, pos.offset + 4)))
            });
        }
        let spaces = code[line_start..]
            .bytes()
            .take(4)
            .take_while(|b| *b == b' ')
            .count();
        if spaces == 0 {
            return Ok(false);
        }
        self.transact(EditOrigin::Command("outdent"), |tx| {
            tx.replace_plain(pos.block, line_start..line_start + spaces, "")?;
            let offset = pos.offset.saturating_sub(spaces).max(line_start);
            Ok(caret(BlockPosition::new(pos.block, offset)))
        })
    }
}
