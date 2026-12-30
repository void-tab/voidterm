//! Copy, cut, paste and clipboard tagging.

use super::*;

use crate::ansi::{AnsiColor, AnsiRun, AnsiStyle};

/// What a copy carries: the text, and where it came from.
struct Copied {
    /// The text, as it goes on the clipboard.
    text: String,
    /// Where the text came from.
    kind: CopyKind,
    /// The styles over the text, when it came out of an ANSI code block.
    ansi: Option<Vec<AnsiRun>>,
}

impl BlockEditorState {
    pub(super) fn toggle_mark(&mut self, kind: MarkKind, cx: &mut Context<Self>) {
        let _ = self.run(EditorCommand::ToggleMark(kind), cx);
    }

    /// The selection as clipboard text, and whether it is the editor's own
    /// inline Markdown (D17): then the copy is tagged with
    /// [`COPY_TAG`] so paste parses it back.
    fn selected_copy(&self) -> Copied {
        if let Some(table) = self.model.cells_markdown() {
            return Copied {
                text: table,
                kind: CopyKind::Blocks,
                ansi: None,
            };
        }
        if let Some((parent, range)) = self.model.selected_blocks() {
            let ids = &self.model.doc.children(parent)[range];
            return Copied {
                text: crate::serialize::join_blocks(&self.model.doc, ids),
                kind: CopyKind::Blocks,
                ansi: None,
            };
        }
        let Ok(range) = self.model.doc.resolve_selection(self.model.selection()) else {
            return Copied {
                text: String::new(),
                kind: CopyKind::External,
                ansi: None,
            };
        };
        // Several blocks: Markdown for the whole selection (D18).
        if range.start.block != range.end.block
            && let Some(markdown) = crate::slice::selection_markdown(&self.model.doc, range)
        {
            return Copied {
                text: markdown,
                kind: CopyKind::Blocks,
                ansi: None,
            };
        }
        let mut inline_only = true;
        let text = self
            .model
            .text_ranges(range)
            .into_iter()
            .filter_map(|(id, lo, hi)| {
                // Marks and inline atoms copy as Markdown (an image as
                // `![alt](url)`, never the U+FFFC placeholder, #3113). A
                // partial selection serializes as its own inline, so
                // delimiters are always balanced at the cut edges.
                if let Some(inline) = self.model.doc.inline(id) {
                    return Some(crate::serialize::inline_markdown(&inline.slice(lo..hi)));
                }
                inline_only = false;
                let text = self.model.doc.leaf_text(id)?;
                text.get(lo..hi).map(str::to_string)
            })
            .collect::<Vec<_>>()
            .join("\n");
        // A code block painted from an ANSI snippet: the copy carries the
        // styles, so a paste into another code block keeps the colours.
        let ansi = if inline_only || range.start.block != range.end.block {
            None
        } else {
            self.ansi_runs(range.start.block, range.start.offset..range.end.offset)
        };
        Copied {
            text,
            kind: if ansi.is_some() {
                CopyKind::Ansi
            } else if inline_only {
                CopyKind::Inline
            } else {
                CopyKind::External
            },
            ansi,
        }
    }

    /// The styles of the text in `range` of a code block, when the block
    /// paints from an ANSI snippet.
    ///
    /// The runs are over the range: the styles the snippet paints the
    /// block with, clipped to it. A range the snippet paints plainly is
    /// not an ANSI copy.
    pub(crate) fn ansi_runs(&self, block: BlockId, range: Range<usize>) -> Option<Vec<AnsiRun>> {
        let text = self.model.doc.leaf_text(block)?;
        let snippet = self.snippet_for(block)?;
        let styles = crate::ansi::aligned_styles(&snippet, text);
        let runs: Vec<AnsiRun> = crate::ansi::runs_over(&styles, &range)
            .into_iter()
            .filter(|run| run.style != AnsiStyle::default())
            .collect();
        (!runs.is_empty()).then_some(runs)
    }

    // ---- action handlers --------------------------------------------------

    /// Copy the selection (inline Markdown within one block, block Markdown
    /// across blocks) with the editor's own clipboard tag. Returns whether
    /// anything was copied; a collapsed selection copies nothing.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        // A selected image copies as the image itself when the host can load
        // it; the Markdown atom remains the fallback (and what tests and hosts
        // without a resolver receive).
        if let Some((block, offset)) = self.selected_image()
            && let Some(InlineAtom::Image(image)) = self
                .model
                .doc
                .inline(block)
                .and_then(|inline| inline.atom_at(offset))
            && let Some(resolve) = self.image_clipboard.as_ref()
            && let Some(item) = resolve(&image.url)
        {
            cx.write_to_clipboard(item);
            return true;
        }
        let copied = self.selected_copy();
        if copied.text.is_empty() {
            return false;
        }
        let item = match &copied.ansi {
            // The styles travel with the text: a paste into another code
            // block keeps the colours.
            Some(runs) => {
                ClipboardItem::new_string_with_metadata(copied.text, encode_ansi_runs(runs))
            }
            None => match copied.kind.tag() {
                Some(tag) => ClipboardItem::new_string_with_metadata(copied.text, tag.to_string()),
                None => ClipboardItem::new_string(copied.text),
            },
        };
        cx.write_to_clipboard(item);
        true
    }

    /// Copy the selection, then delete it as one undo step.
    pub fn cut_selection(&mut self, cx: &mut Context<Self>) {
        self.end_composition();
        let copied = self.copy_selection(cx);
        if copied {
            self.edit(
                EditOrigin::Cut,
                |m| m.run(EditorCommand::DeleteSelection).map(|_| ()),
                cx,
            );
        }
    }

    /// Paste the system clipboard. `plain` bypasses Markdown import.
    pub fn paste_clipboard(&mut self, plain: bool, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        if let Some(item) = cx.read_from_clipboard() {
            self.paste(item, plain, cx);
        }
    }

    pub(crate) fn on_copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection(cx);
    }

    pub(crate) fn on_cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        self.cut_selection(cx);
    }

    pub(crate) fn on_paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        self.paste_clipboard(false, cx);
    }

    pub(crate) fn on_native_paste(
        &mut self,
        _: &gpui_kit::base::input::Paste,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paste_clipboard(false, cx);
    }

    pub(crate) fn on_paste_plain(
        &mut self,
        _: &PastePlain,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.paste_clipboard(true, cx);
    }

    /// Deliver semantic clipboard content. `plain` bypasses Markdown import.
    /// With Host policy this emits one request; there is no fallback insertion
    /// until the owner resolves it, so mixed image/text entries cannot double
    /// insert. This method itself never reads the system clipboard.
    pub fn paste(&mut self, item: ClipboardItem, plain: bool, cx: &mut Context<Self>) {
        if self.readonly {
            return;
        }
        if self.fence_edit.is_some() {
            if let Some(text) = item.text() {
                self.fence_replace(None, &text, cx);
            }
            return;
        }
        self.end_composition();
        let copy = CopyKind::of(&item);
        let ansi = ansi_runs_of(&item);
        if self.clipboard_policy == ClipboardPolicy::Host {
            self.paste_sequence += 1;
            self.pending_paste = Some(self.paste_sequence);
            let request = PasteRequest {
                range: self.model.capture(self.model.selection.clone()),
                plain,
                copy,
                sequence: self.paste_sequence,
                ansi,
            };
            cx.emit(BlockEditorEvent::PasteRequested { request, item });
        } else if let Some(text) = item.text() {
            self.paste_text(&text, plain, copy, ansi.as_deref(), cx);
        }
    }

    /// Paste Markdown at the caret without the clipboard policy: structural
    /// text is parsed as blocks, everything else inserted as plain text. One
    /// undo step. Hosts that hold the Markdown themselves (a settled
    /// quickshell) use this so the paste is applied before they release the
    /// document.
    pub fn paste_markdown(
        &mut self,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), CommandError> {
        if self.readonly {
            return Err(CommandError::Unsupported("the editor is read only"));
        }
        self.end_composition();
        self.commit_fence_edit(cx);
        let revision = self.model.revision();
        if !self.model.paste_blocks(text)? {
            self.model.insert_text(text, EditOrigin::Paste)?;
        }
        if self.model.revision() != revision {
            self.after_edit(EditOrigin::Paste, cx);
        } else {
            cx.notify();
        }
        Ok(())
    }

    /// Resolve an intercepted paste with text not consumed by the host's other
    /// admissions (e.g. image attachments). `None` means wholly handled or
    /// rejected. Returns false when navigation/edits made the request stale.
    pub fn is_paste_current(&self, request: &PasteRequest) -> bool {
        !self.readonly
            && self.pending_paste == Some(request.sequence)
            && self.model.is_capture_current(&request.range)
    }

    pub fn apply_paste(
        &mut self,
        request: &PasteRequest,
        text: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_paste_current(request) {
            return false;
        }
        self.pending_paste = None;
        if let Some(text) = text {
            self.paste_text(
                text,
                request.plain,
                request.copy,
                request.ansi.as_deref(),
                cx,
            );
        }
        true
    }

    fn paste_text(
        &mut self,
        text: &str,
        plain: bool,
        copy: CopyKind,
        ansi: Option<&[AnsiRun]>,
        cx: &mut Context<Self>,
    ) {
        // Styled text pasted into a code block keeps its styles.
        if !plain
            && let Some(runs) = ansi
            && self.paste_ansi(text, runs, cx)
        {
            return;
        }
        // The ANSI copy is plain text: it is not the editor's own Markdown.
        // A capture is terminal output: it is not Markdown either.
        let copy = if matches!(copy, CopyKind::Ansi | CopyKind::Capture) {
            CopyKind::External
        } else {
            copy
        };
        self.edit(
            EditOrigin::Paste,
            |model| {
                if !plain && copy == CopyKind::Blocks && model.paste_blocks_markdown(text)? {
                    return Ok(());
                }
                if !plain && copy != CopyKind::External && model.paste_inline_markdown(text)? {
                    return Ok(());
                }
                if !plain && model.paste_blocks(text)? {
                    return Ok(());
                }
                model.insert_text(text, EditOrigin::Paste)
            },
            cx,
        );
    }
}

/// The styles the clipboard item carries, when it carries any.
fn ansi_runs_of(item: &ClipboardItem) -> Option<Vec<AnsiRun>> {
    let metadata = item.metadata()?;
    if metadata.starts_with(ANSI_COPY_TAG) {
        return decode_ansi_runs(metadata);
    }
    // A capture carries the terminal's own bytes: its styles are read from
    // them, the way they are read from a snippet file.
    let capture = decode_capture(metadata)?;
    Some(crate::ansi::parse_ansi(&capture).runs)
}

/// The clipboard metadata for a copy that carries a raw ANSI capture.
///
/// The tag comes first, then the capture's bytes as text: a terminal wrote
/// them as text, and the clipboard carries text on every platform. `None`
/// when the capture is not text.
pub fn encode_capture(capture: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(capture).ok()?;
    Some(format!("{CAPTURE_COPY_TAG}\n{text}"))
}

/// The capture a clipboard item carries, when it carries one.
pub fn decode_capture(metadata: &str) -> Option<Vec<u8>> {
    let (tag, capture) = metadata.split_once('\n')?;
    if tag != CAPTURE_COPY_TAG {
        return None;
    }
    Some(capture.as_bytes().to_vec())
}

/// The clipboard metadata for a copy of styled text.
///
/// The tag comes first, then one line per run: the byte range it covers,
/// the foreground, the background and the attributes.
pub(crate) fn encode_ansi_runs(runs: &[AnsiRun]) -> String {
    let mut out = String::from(ANSI_COPY_TAG);
    for run in runs {
        out.push('\n');
        out.push_str(&run.range.start.to_string());
        out.push(':');
        out.push_str(&run.range.end.to_string());
        out.push(':');
        out.push_str(&encode_color(run.style.fg));
        out.push(':');
        out.push_str(&encode_color(run.style.bg));
        out.push(':');
        out.push_str(&encode_flags(run.style));
    }
    out
}

/// The runs the clipboard metadata carries, when it carries any.
fn decode_ansi_runs(metadata: &str) -> Option<Vec<AnsiRun>> {
    let mut lines = metadata.split('\n');
    if lines.next()? != ANSI_COPY_TAG {
        return None;
    }
    let mut runs = Vec::new();
    for line in lines {
        let mut parts = line.split(':');
        let start = parts.next()?.parse().ok()?;
        let end = parts.next()?.parse().ok()?;
        let fg = decode_color(parts.next()?)?;
        let bg = decode_color(parts.next()?)?;
        let flags = parts.next()?;
        if parts.next().is_some() || start > end {
            return None;
        }
        runs.push(AnsiRun {
            range: start..end,
            style: AnsiStyle {
                fg,
                bg,
                ..decode_flags(flags)
            },
        });
    }
    Some(runs)
}

/// A colour, as the clipboard metadata writes it.
fn encode_color(color: AnsiColor) -> String {
    match color {
        AnsiColor::Default => "-".to_string(),
        AnsiColor::Indexed(index) => format!("i{index}"),
        AnsiColor::Rgb(red, green, blue) => format!("r{red},{green},{blue}"),
    }
}

/// A colour, as the clipboard metadata writes it.
fn decode_color(text: &str) -> Option<AnsiColor> {
    let mut chars = text.chars();
    match chars.next()? {
        '-' => Some(AnsiColor::Default),
        'i' => Some(AnsiColor::Indexed(chars.as_str().parse().ok()?)),
        'r' => {
            let mut parts = chars.as_str().split(',');
            let red = parts.next()?.parse().ok()?;
            let green = parts.next()?.parse().ok()?;
            let blue = parts.next()?.parse().ok()?;
            if parts.next().is_some() {
                return None;
            }
            Some(AnsiColor::Rgb(red, green, blue))
        }
        _ => None,
    }
}

/// The attributes of a run, as the clipboard metadata writes them.
fn encode_flags(style: AnsiStyle) -> String {
    let mut out = String::new();
    if style.bold {
        out.push('b');
    }
    if style.faint {
        out.push('f');
    }
    if style.italic {
        out.push('i');
    }
    if style.underline {
        out.push('u');
    }
    if style.strikethrough {
        out.push('s');
    }
    if style.inverse {
        out.push('v');
    }
    out
}

/// The attributes of a run, as the clipboard metadata writes them.
fn decode_flags(flags: &str) -> AnsiStyle {
    let mut style = AnsiStyle::default();
    for flag in flags.chars() {
        match flag {
            'b' => style.bold = true,
            'f' => style.faint = true,
            'i' => style.italic = true,
            'u' => style.underline = true,
            's' => style.strikethrough = true,
            'v' => style.inverse = true,
            _ => {}
        }
    }
    style
}
