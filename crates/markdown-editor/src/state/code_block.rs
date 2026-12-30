//! Revealed code blocks and their fences.

use super::*;

/// A code block, as the host needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeBlockInfo {
    /// The block's id.
    pub block: BlockId,
    /// The fence's language, when it names one.
    pub lang: Option<String>,
    /// The fence's meta, verbatim: the `key=value` tokens.
    pub meta: Option<String>,
    /// The block's code, without its fences.
    pub text: String,
}

impl BlockEditorState {
    /// The code block the caret is in, when the caret is in one.
    ///
    /// The host needs this to run a block: which block it is, what it says,
    /// and what its fence carries.
    pub fn code_block_at_caret(&self) -> Option<CodeBlockInfo> {
        let caret = self.model.caret()?;
        self.code_block_at(caret.block)
    }

    /// The code block with this id, when it is one.
    ///
    /// The host needs this for a block it knows by id: what it says, and what
    /// its fence carries.
    pub fn code_block_at(&self, block: BlockId) -> Option<CodeBlockInfo> {
        let Some(crate::kind::BlockKindData::CodeBlock { lang, meta }) = self.model.doc.kind(block)
        else {
            return None;
        };
        Some(CodeBlockInfo {
            block,
            lang: lang.as_ref().map(|lang| lang.to_string()),
            meta: meta.as_ref().map(|meta| meta.to_string()),
            text: self.model.doc.plain(block).unwrap_or_default().to_string(),
        })
    }

    /// A top-level code block: the only kind whose fence the view reveals.
    pub(crate) fn source_code_block(&self, block: BlockId) -> Option<BlockId> {
        matches!(
            self.model.doc.kind(block),
            Some(crate::kind::BlockKindData::CodeBlock { .. })
        )
        .then_some(block)
        .filter(|_| self.model.doc.parent(block) == Some(self.model.doc.root))
    }

    /// The code block that shows its Markdown fence in the view: the one
    /// holding the caret, or one selected whole, while the editor is focused.
    /// Obsidian's Live Preview reveals a fenced block's source when the caret
    /// enters it; selecting the block keeps the source visible so the
    /// selection can cover the fences too.
    pub(crate) fn revealed_code_block(&self, window: &Window) -> Option<BlockId> {
        if !self.focus_handle.is_focused(window) {
            return None;
        }
        if let Some(caret) = self.model.caret()
            && let Some(block) = self.source_code_block(caret.block)
        {
            return Some(block);
        }
        match self.model.selection() {
            BlockSelection::Blocks { anchor, head } if anchor == head => {
                self.source_code_block(*anchor)
            }
            _ => None,
        }
    }

    /// Whether the whole source of `block` is selected, fences included: a
    /// whole-block selection, or a text selection that covers every byte of
    /// the block's code.
    pub(crate) fn code_block_selected(&self, block: BlockId) -> bool {
        match self.model.selection() {
            BlockSelection::Blocks { .. } => {
                self.model.selected_blocks().is_some_and(|(parent, range)| {
                    parent == self.model.doc.root
                        && self
                            .model
                            .doc
                            .children(parent)
                            .get(range)
                            .is_some_and(|ids| ids.contains(&block))
                })
            }
            BlockSelection::Text { .. } => {
                let Ok(range) = self.model.doc.resolve_selection(self.model.selection()) else {
                    return false;
                };
                let len = self.model.doc.leaf_len(block).unwrap_or(0);
                let at_or_before = |a: BlockPosition, b: BlockPosition| {
                    self.model
                        .doc
                        .cmp_positions(a, b)
                        .is_ok_and(|order| order != std::cmp::Ordering::Greater)
                };
                at_or_before(range.start, BlockPosition::new(block, 0))
                    && at_or_before(BlockPosition::new(block, len), range.end)
            }
            BlockSelection::Cells { .. } => false,
        }
    }

    /// The code blocks that ask for a quickshell.
    ///
    /// A fence that says `qs` — ```qs — is a quickshell block:
    /// the note shows a shell in its place. The host opens one per block.
    pub fn quickshell_blocks(&self) -> Vec<BlockId> {
        self.model
            .doc
            .leaves()
            .iter()
            .copied()
            .filter(|block| {
                matches!(
                    self.model.doc.kind(*block),
                    Some(crate::kind::BlockKindData::CodeBlock {
                        lang: Some(lang),
                        ..
                    }) if lang == crate::language::QUICKSHELL
                )
            })
            .collect()
    }

    /// Mark a code block a quickshell, or plain again.
    ///
    /// A quickshell block's fence says `qs` — ```qs — and the note shows a
    /// terminal in the block's place. The host asks for this when the user
    /// runs a block.
    pub fn set_quickshell(
        &mut self,
        block: BlockId,
        quickshell: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), CommandError> {
        if self.readonly {
            return Err(CommandError::Unsupported("the editor is read only"));
        }
        self.end_composition();
        self.commit_fence_edit(cx);
        let revision = self.model.revision();
        self.model.set_quickshell(block, quickshell)?;
        if self.model.revision() != revision {
            self.after_edit(EditOrigin::Command("set_quickshell"), cx);
        } else {
            cx.notify();
        }
        Ok(())
    }

    /// Commit a terminal's transcript into the block it ran in.
    ///
    /// The block's text becomes the transcript — the prompt, the commands and
    /// their output — and the quickshell marker leaves the fence: the block is
    /// ordinary Markdown from here on. The host writes the capture to a
    /// snippet file first and passes its id, so the block paints in colour.
    ///
    /// The error is the host's to log: the editor keeps no log of its own.
    pub fn commit_terminal(
        &mut self,
        block: BlockId,
        run_id: Option<&str>,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), CommandError> {
        if self.readonly {
            return Err(CommandError::Unsupported("the editor is read only"));
        }
        self.end_composition();
        self.commit_fence_edit(cx);
        let revision = self.model.revision();
        self.model.commit_terminal(block, run_id, text)?;
        if self.model.revision() != revision {
            self.after_edit(EditOrigin::Command("commit_terminal"), cx);
        } else {
            cx.notify();
        }
        Ok(())
    }

    /// Ask the host to run the code block holding the caret.
    ///
    /// The editor runs nothing: it asks the host, which owns the terminal,
    /// the capture and the snippet file.
    pub fn request_run_code(&mut self, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        let Some(info) = self.code_block_at_caret() else {
            return;
        };
        self.end_composition();
        self.context_menu = None;
        cx.emit(BlockEditorEvent::RunCodeRequested {
            block: info.block,
            code: info.text,
        });
        cx.notify();
    }

    /// The opening fence and the bare fence of `block`'s Markdown form, using
    /// the same delimiter rule as the serializer, so the shown source is what
    /// saving writes. `None` for anything but a code block.
    pub(crate) fn code_fence_text(&self, block: BlockId) -> Option<(String, String)> {
        let (lang, meta) = match self.model.doc.kind(block)? {
            crate::kind::BlockKindData::CodeBlock { lang, meta } => (lang.clone(), meta.clone()),
            _ => return None,
        };
        let code = self.model.doc.plain(block).unwrap_or_default();
        Some(crate::serialize::code_fence(
            lang.as_deref(),
            meta.as_deref(),
            code,
        ))
    }

    /// The snippet a code block's fence names.
    pub(crate) fn snippet_id_of(&self, block: BlockId) -> Option<String> {
        let Some(crate::kind::BlockKindData::CodeBlock { meta, .. }) = self.model.doc.kind(block)
        else {
            return None;
        };
        crate::fence_meta::snippet_id(meta.as_deref()?).map(str::to_string)
    }

    /// The ANSI snippet a code block paints from.
    pub(crate) fn snippet_for(&self, block: BlockId) -> Option<Arc<crate::ansi::AnsiText>> {
        let resolve = self.snippet_source.as_ref()?;
        let id = self.snippet_id_of(block)?;
        resolve(&id)
    }

    /// The code block a styled paste lands in, and the text it replaces.
    fn ansi_paste_target(&self) -> Option<(BlockId, Range<usize>)> {
        let range = self
            .model
            .doc
            .resolve_selection(self.model.selection())
            .ok()?;
        if range.start.block != range.end.block {
            return None;
        }
        let block = range.start.block;
        // A code block, not a paragraph: only a code block has a snippet.
        self.model.doc.plain(block)?;
        Some((block, range.start.offset..range.end.offset))
    }

    /// Paste styled text into a code block, keeping the styles.
    ///
    /// The styles of a code block live in the snippet its fence names, so a
    /// styled paste is merged into that snippet: the text around the paste
    /// keeps the styles it had, and the pasted text takes the styles it was
    /// copied with. The host writes the snippet; the editor asks for it.
    ///
    /// Returns whether the paste was a styled one. A paste outside a code
    /// block is left to the caller.
    pub(crate) fn paste_ansi(
        &mut self,
        text: &str,
        runs: &[crate::ansi::AnsiRun],
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((block, range)) = self.ansi_paste_target() else {
            return false;
        };
        let Some(block_text) = self.model.doc.leaf_text(block) else {
            return false;
        };
        // The styles are over the pasted text: they must fit it.
        if runs.iter().any(|run| run.range.end > text.len()) {
            return false;
        }
        // The styles the block has now: the snippet's, aligned with the
        // text the block holds.
        let styles = self
            .snippet_for(block)
            .map(|snippet| crate::ansi::aligned_styles(&snippet, block_text))
            .unwrap_or_default();
        let merged = crate::ansi::merge_paste(block_text, &styles, range, text, runs);
        let bytes = crate::ansi::encode_ansi(&merged);
        let revision = self.model.revision();
        self.edit(
            EditOrigin::Paste,
            |model| model.insert_text(text, EditOrigin::Paste),
            cx,
        );
        if self.model.revision() == revision {
            // The paste did not land: the caller pastes it as plain text.
            return false;
        }
        cx.emit(BlockEditorEvent::SnippetWriteRequested {
            block,
            id: self.snippet_id_of(block),
            ansi: bytes,
        });
        true
    }

    /// Point a code block's fence at an ANSI snippet.
    ///
    /// The host writes the snippet file and calls this, so the block paints
    /// from it. The fence keeps its language and the tokens of its meta
    /// this grammar does not interpret.
    pub fn set_snippet_id(
        &mut self,
        block: BlockId,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), CommandError> {
        if self.readonly {
            return Err(CommandError::Unsupported("the editor is read only"));
        }
        self.end_composition();
        self.commit_fence_edit(cx);
        let revision = self.model.revision();
        self.model.set_snippet_id(block, id)?;
        if self.model.revision() != revision {
            self.after_edit(EditOrigin::Command("set_snippet_id"), cx);
        } else {
            cx.notify();
        }
        Ok(())
    }
}
