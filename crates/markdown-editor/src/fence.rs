//! Editing a revealed code fence (Obsidian's Live Preview): the opening and
//! closing fence lines are real, editable lines while the caret is in the
//! block. Changing the opening line's info string changes the block's
//! language; removing the fence altogether turns the block back into the
//! Markdown text it stands for.
//!
//! The document model keeps a code block as `lang`/`meta` plus its body, so
//! the fence line lives here, next to the model's caret, until it is committed
//! by moving the caret out of the fence. The view renders this buffer as the
//! fence line and paints its caret.
//!
//! The info string's meta part holds the host's tokens (`id=`,
//! `out=`; see [`crate::FenceMeta`]). The editor keeps them opaque and out of
//! the fence line: the line shows the language alone, so a host's metadata
//! cannot be typed into by accident and a language edit leaves it alone.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{Bounds, Context, Pixels, Point, px};

use super::kind::BlockKindData;
use super::state::utf16_to_byte;
use super::{BlockEditorState, BlockPosition, BlockSelection, EditOrigin};

/// Which fence line of the block is being edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FenceLine {
    Opening,
    Closing,
}

/// A fence line being edited, in place of the serializer's text.
#[derive(Clone, Debug)]
pub(crate) struct FenceEdit {
    pub(crate) block: super::BlockId,
    pub(crate) line: FenceLine,
    /// The line's text, e.g. ` ```rust `.
    pub(crate) text: String,
    /// Byte offset of the caret inside `text`.
    pub(crate) caret: usize,
}

/// Last painted boxes of the two fence rows, in window space. Clicks on a
/// fence use them to enter editing; they are cleared when no fence shows.
#[derive(Clone, Default)]
pub(crate) struct FenceBounds {
    pub(crate) opening: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) closing: Rc<Cell<Bounds<Pixels>>>,
}

/// A press that started on a fence line. A click edits that line; dragging
/// away from it selects the whole code block source, fences included, so a
/// drag from the closing fence up to the opening one takes everything.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FenceDrag {
    pub(crate) block: super::BlockId,
    pub(crate) start: Point<Pixels>,
    /// The drag passed the click threshold and became a block selection.
    pub(crate) selected: bool,
}

impl FenceBounds {
    pub(crate) fn clear(&self) {
        self.opening.set(Bounds::default());
        self.closing.set(Bounds::default());
    }

    pub(crate) fn line_at(&self, at: Point<Pixels>) -> Option<FenceLine> {
        let opening = self.opening.get();
        if opening.size.width > px(0.) && opening.contains(&at) {
            return Some(FenceLine::Opening);
        }
        let closing = self.closing.get();
        if closing.size.width > px(0.) && closing.contains(&at) {
            return Some(FenceLine::Closing);
        }
        None
    }
}

/// The opening fence's delimiter run and info string, when `text` is a valid
/// opening fence.
fn opening_info(text: &str) -> Option<(Option<String>, Option<String>)> {
    let (run, rest) = fence_run(text)?;
    if run.len() < 3 {
        return None;
    }
    // A backtick fence's info string may not contain backticks (CommonMark);
    // the serializer switches to tildes in that case.
    if run.starts_with('`') && rest.contains('`') {
        return None;
    }
    let info = rest.trim();
    if info.is_empty() {
        return Some((None, None));
    }
    let (lang, meta) = match info.split_once(char::is_whitespace) {
        Some((lang, meta)) => (lang, Some(meta.trim().to_string())),
        None => (info, None),
    };
    Some((
        (!lang.is_empty()).then(|| lang.to_string()),
        meta.filter(|meta| !meta.is_empty()),
    ))
}

/// The opening line as the editor shows and edits it: the delimiter run and
/// the language, without the info string's meta. The meta is host metadata
/// (the snippet the block paints from), so it stays out of the fence and
/// cannot be typed into by accident.
fn fence_language_line(text: &str) -> String {
    let Some((run, rest)) = fence_run(text) else {
        return text.to_string();
    };
    let lang = rest.split_whitespace().next().unwrap_or("");
    format!("{run}{lang}")
}

/// Whether `text` is a valid closing fence: a run of at least three backticks
/// or tildes and nothing else.
fn closing_valid(text: &str) -> bool {
    fence_run(text).is_some_and(|(run, rest)| run.len() >= 3 && rest.trim().is_empty())
}

fn fence_run(text: &str) -> Option<(&str, &str)> {
    let first = text.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let len = text.chars().take_while(|c| *c == first).count();
    Some((&text[..len], &text[len..]))
}

impl BlockEditorState {
    /// The fence line being edited, if any.
    pub(crate) fn fence_edit(&self) -> Option<&FenceEdit> {
        self.fence_edit.as_ref()
    }

    /// The editable fence of the block at the caret, when the block is a
    /// top-level code block (only those render a fence).
    fn editable_fence_block(&self) -> Option<super::BlockId> {
        let caret = self.model.caret()?;
        let block = caret.block;
        if !matches!(
            self.model.doc.kind(block),
            Some(BlockKindData::CodeBlock { .. })
        ) {
            return None;
        }
        if self.model.doc.parent(block) != Some(self.model.doc.root) {
            return None;
        }
        Some(block)
    }

    /// Whether Up (opening) or Down (closing) should move onto a fence line.
    pub(crate) fn should_begin_fence(&self, line: FenceLine) -> bool {
        if self.fence_edit.is_some() || self.is_readonly() {
            return false;
        }
        if !self.model.selection().is_collapsed() {
            return false;
        }
        let Some(block) = self.editable_fence_block() else {
            return false;
        };
        let Some(caret) = self.model.caret() else {
            return false;
        };
        let len = self.model.doc.leaf_len(block).unwrap_or(0);
        match line {
            FenceLine::Opening => caret.offset == 0,
            FenceLine::Closing => caret.offset == len,
        }
    }

    /// Start editing a fence line, with the caret at its end.
    pub(crate) fn begin_fence_edit(&mut self, line: FenceLine, cx: &mut Context<Self>) {
        if self.is_readonly() {
            return;
        }
        let Some(block) = self.editable_fence_block() else {
            return;
        };
        self.begin_fence_line(block, line, None, cx);
    }

    pub(crate) fn begin_fence_line(
        &mut self,
        block: super::BlockId,
        line: FenceLine,
        at: Option<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some((opening, closing)) = self.code_fence_text(block) else {
            return;
        };
        let text = match line {
            FenceLine::Opening => fence_language_line(&opening),
            FenceLine::Closing => closing,
        };
        let caret = at
            .map(|x| self.fence_caret_at(line, x, &text))
            .unwrap_or(text.len());
        self.fence_edit = Some(FenceEdit {
            block,
            line,
            text,
            caret,
        });
        cx.notify();
    }

    /// The caret offset a click at window `x` lands on in `text`, using the
    /// monospace advance as a close estimate. Snaps to a char boundary.
    pub(crate) fn fence_caret_at(&self, line: FenceLine, x: Pixels, text: &str) -> usize {
        let bounds = match line {
            FenceLine::Opening => self.fence_bounds.opening.get(),
            FenceLine::Closing => self.fence_bounds.closing.get(),
        };
        let left = bounds.left() + px(16.);
        let advance = px(self.fence_font_size() * 0.6);
        let index = ((x - left) / advance).round().max(0.) as usize;
        let mut index = index.min(text.len());
        while index > 0 && !text.is_char_boundary(index) {
            index -= 1;
        }
        index
    }

    fn fence_font_size(&self) -> f32 {
        // The view uses the theme's mono body size; the click estimate only
        // needs the same ballpark. 13 px matches gpui-kit's `mono_md`.
        13.
    }

    /// The fence line under `at`, when the revealed fences are painted.
    pub(crate) fn fence_line_at(&self, at: Point<Pixels>) -> Option<FenceLine> {
        self.fence_bounds.line_at(at)
    }

    /// A Shift+press on a revealed fence selects the whole code block's
    /// source, fences included, instead of entering the fence line.
    pub(crate) fn select_fence_block(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if self.is_readonly() || self.fence_line_at(at).is_none() {
            return false;
        }
        let Some(block) = self.editable_fence_block() else {
            return false;
        };
        self.commit_fence_edit(cx);
        let _ = self.model.set_selection(BlockSelection::Blocks {
            anchor: block,
            head: block,
        });
        self.selection_changed(cx);
        true
    }

    /// A press on a fence line starts editing it; any other press commits an
    /// active fence edit and returns false (the press then moves the caret).
    pub(crate) fn click_fence(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if self.is_readonly() {
            return false;
        }
        let Some(line) = self.fence_line_at(at) else {
            self.commit_fence_edit(cx);
            return false;
        };
        let Some(block) = self.editable_fence_block() else {
            return false;
        };
        if self
            .fence_edit
            .as_ref()
            .is_some_and(|edit| edit.block == block && edit.line == line)
        {
            self.begin_fence_line(block, line, Some(at.x), cx);
            self.arm_fence_drag(block, at);
            return true;
        }
        self.commit_fence_edit(cx);
        self.begin_fence_line(block, line, Some(at.x), cx);
        self.arm_fence_drag(block, at);
        true
    }

    /// A press on a fence still edits it on click; a drag past the click
    /// threshold selects the block's whole source instead.
    fn arm_fence_drag(&mut self, block: super::BlockId, at: Point<Pixels>) {
        self.dragging = true;
        self.fence_drag = Some(FenceDrag {
            block,
            start: at,
            selected: false,
        });
    }

    /// Mouse moved with the button down after a press on a fence. Returns
    /// whether the fence drag owns the move. Once it passes the threshold the
    /// source block is selected whole (fences included) and stays selected
    /// until release; a click with no movement keeps the fence edit.
    pub(crate) fn drag_fence_selection(
        &mut self,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(drag) = self.fence_drag else {
            return false;
        };
        if drag.selected {
            return true;
        }
        let delta = at - drag.start;
        if delta.x.abs().max(delta.y.abs()) < px(4.) {
            return true;
        }
        if let Some(drag) = &mut self.fence_drag {
            drag.selected = true;
        }
        self.commit_fence_edit(cx);
        if self.source_code_block(drag.block).is_some() {
            let _ = self.model.set_selection(BlockSelection::Blocks {
                anchor: drag.block,
                head: drag.block,
            });
            self.selection_changed(cx);
        }
        true
    }

    /// The text and caret to draw for `line` of `block`: the edit buffer when
    /// that line is being edited, the serializer's text otherwise. `None`
    /// when the block has no fence.
    pub(crate) fn fence_display(
        &self,
        block: super::BlockId,
        line: FenceLine,
    ) -> Option<(String, Option<usize>)> {
        if let Some(edit) = &self.fence_edit
            && edit.block == block
            && edit.line == line
        {
            return Some((edit.text.clone(), Some(edit.caret)));
        }
        let (opening, closing) = self.code_fence_text(block)?;
        Some((
            match line {
                // The info string's meta (an ANSI snippet id) is not shown.
                FenceLine::Opening => fence_language_line(&opening),
                FenceLine::Closing => closing,
            },
            None,
        ))
    }

    /// Insert typed text into the fence line (newlines and tabs are dropped;
    /// a fence is one line). Returns false when no fence is being edited.
    pub(crate) fn fence_replace(
        &mut self,
        range16: Option<Range<usize>>,
        text: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_readonly() {
            return false;
        }
        let Some(edit) = &mut self.fence_edit else {
            return false;
        };
        let insert: String = text
            .chars()
            .filter(|c| !matches!(c, '\n' | '\r' | '\t'))
            .collect();
        let (start, end) = match range16 {
            Some(range) => (
                utf16_to_byte(&edit.text, range.start),
                utf16_to_byte(&edit.text, range.end),
            ),
            None => (edit.caret, edit.caret),
        };
        let start = start.min(edit.text.len());
        let end = end.min(edit.text.len()).max(start);
        let mut start = start;
        while start > 0 && !edit.text.is_char_boundary(start) {
            start -= 1;
        }
        let mut end = end;
        while end < edit.text.len() && !edit.text.is_char_boundary(end) {
            end += 1;
        }
        edit.text.replace_range(start..end, &insert);
        edit.caret = start + insert.len();
        cx.notify();
        true
    }

    pub(crate) fn fence_backspace(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_readonly() {
            return false;
        }
        let Some(edit) = &mut self.fence_edit else {
            return false;
        };
        if edit.caret == 0 {
            // Backspace at the start of the opening fence leaves the fence,
            // the way Backspace at the start of any other line joins upward.
            return edit.line != FenceLine::Opening;
        }
        let mut start = edit.caret - 1;
        while start > 0 && !edit.text.is_char_boundary(start) {
            start -= 1;
        }
        edit.text.replace_range(start..edit.caret, "");
        edit.caret = start;
        cx.notify();
        true
    }

    pub(crate) fn fence_delete(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_readonly() {
            return false;
        }
        let Some(edit) = &mut self.fence_edit else {
            return false;
        };
        if edit.caret >= edit.text.len() {
            // Delete at the end of the closing fence leaves the fence, the
            // way Delete at the end of any other line joins downward.
            return edit.line != FenceLine::Closing;
        }
        let mut end = edit.caret + 1;
        while end < edit.text.len() && !edit.text.is_char_boundary(end) {
            end += 1;
        }
        edit.text.replace_range(edit.caret..end, "");
        cx.notify();
        true
    }

    /// Word deletes and line deletes while editing a fence line.
    pub(crate) fn fence_delete_by(
        &mut self,
        line: bool,
        forward: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_readonly() {
            return false;
        }
        let Some(edit) = &mut self.fence_edit else {
            return false;
        };
        let len = edit.text.len();
        let caret = edit.caret.min(len);
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let (start, end) = if line {
            if forward { (caret, len) } else { (0, caret) }
        } else if forward {
            let mut end = caret;
            while end < len {
                let c = edit.text[end..].chars().next().unwrap_or(' ');
                if is_word(c) {
                    break;
                }
                end += c.len_utf8();
            }
            while end < len {
                let c = edit.text[end..].chars().next().unwrap_or(' ');
                if !is_word(c) {
                    break;
                }
                end += c.len_utf8();
            }
            (caret, end)
        } else {
            let mut start = caret;
            while start > 0 {
                let c = edit.text[..start].chars().next_back().unwrap_or(' ');
                if is_word(c) {
                    break;
                }
                start -= c.len_utf8();
            }
            while start > 0 {
                let c = edit.text[..start].chars().next_back().unwrap_or(' ');
                if !is_word(c) {
                    break;
                }
                start -= c.len_utf8();
            }
            (start, caret)
        };
        if start == end {
            return true;
        }
        edit.text.replace_range(start..end, "");
        edit.caret = start;
        cx.notify();
        true
    }

    /// Move the fence caret. Returns false when no fence is being edited.
    pub(crate) fn fence_move(
        &mut self,
        forward: bool,
        to_edge: Option<bool>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = &mut self.fence_edit else {
            return false;
        };
        match to_edge {
            Some(end) => {
                edit.caret = if end { edit.text.len() } else { 0 };
                cx.notify();
                true
            }
            None if forward && edit.caret < edit.text.len() => {
                let mut next = edit.caret + 1;
                while next < edit.text.len() && !edit.text.is_char_boundary(next) {
                    next += 1;
                }
                edit.caret = next;
                cx.notify();
                true
            }
            None if !forward && edit.caret > 0 => {
                let mut prev = edit.caret - 1;
                while prev > 0 && !edit.text.is_char_boundary(prev) {
                    prev -= 1;
                }
                edit.caret = prev;
                cx.notify();
                true
            }
            None => false,
        }
    }

    /// Put the model caret inside the fence's code block (fence editing then
    /// ends).
    pub(crate) fn place_in_code(
        &mut self,
        block: super::BlockId,
        offset: usize,
        cx: &mut Context<Self>,
    ) {
        let _ = self
            .model
            .set_selection(BlockSelection::caret(BlockPosition::new(block, offset)));
        self.selection_changed(cx);
    }

    /// Apply or discard the fence edit. A valid opening fence sets the
    /// block's language/info; a missing or broken fence writes the block back
    /// as the Markdown text it stands for (the code block is undone).
    pub(crate) fn commit_fence_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.fence_edit.take() else {
            return;
        };
        if self.is_readonly() {
            cx.notify();
            return;
        }
        let block = edit.block;
        if !matches!(
            self.model.doc.kind(block),
            Some(BlockKindData::CodeBlock { .. })
        ) {
            cx.notify();
            return;
        }
        let code = self.model.doc.plain(block).unwrap_or_default().to_string();
        let (current_lang, current_meta) = match self.model.doc.kind(block) {
            Some(BlockKindData::CodeBlock { lang, meta }) => (lang.clone(), meta.clone()),
            _ => (None, None),
        };
        match edit.line {
            FenceLine::Opening => match opening_info(&edit.text) {
                Some((lang, typed_meta)) => {
                    // The fence shows the language and the flags the user set;
                    // the info string's snippet id is host data. A typed meta
                    // says what the user wants; the id survives it.
                    let meta = match typed_meta {
                        Some(typed) => {
                            let mut fence = crate::fence_meta::FenceMeta::parse(&typed);
                            if fence.id.is_none() {
                                fence.id = crate::fence_meta::FenceMeta::parse(
                                    current_meta.as_deref().unwrap_or(""),
                                )
                                .id;
                            }
                            let rendered = fence.render();
                            (!rendered.is_empty()).then_some(rendered)
                        }
                        None => (lang.as_deref() == current_lang.as_deref())
                            .then(|| current_meta.as_ref().map(|meta| meta.to_string()))
                            .flatten(),
                    };
                    let changed = self
                        .model
                        .set_code_fence_info(block, lang, meta)
                        .unwrap_or(false);
                    if changed {
                        self.after_fence_edit(EditOrigin::Command("code_fence"), cx);
                    } else {
                        cx.notify();
                    }
                }
                None => {
                    let closing = self
                        .code_fence_text(block)
                        .map(|(_, closing)| closing)
                        .unwrap_or_else(|| "```".to_string());
                    self.fence_to_text(block, &edit.text, &closing, &code, cx);
                }
            },
            FenceLine::Closing => {
                if closing_valid(&edit.text) {
                    cx.notify();
                } else {
                    let opening = self
                        .code_fence_text(block)
                        .map(|(opening, _)| opening)
                        .unwrap_or_else(|| "```".to_string());
                    self.fence_to_text(block, &opening, &edit.text, &code, cx);
                }
            }
        }
    }

    /// Replace the code block with the Markdown its fence lines and body spell,
    /// parsed back into blocks. One undo step.
    fn fence_to_text(
        &mut self,
        block: super::BlockId,
        opening: &str,
        closing: &str,
        code: &str,
        cx: &mut Context<Self>,
    ) {
        let source = format!("{opening}\n{code}\n{closing}");
        if self
            .model
            .replace_block_with_markdown(block, &source)
            .unwrap_or(false)
        {
            self.after_fence_edit(EditOrigin::Command("code_fence"), cx);
        } else {
            cx.notify();
        }
    }

    fn after_fence_edit(&mut self, origin: EditOrigin, cx: &mut Context<Self>) {
        self.after_edit(origin, cx);
    }
}
