//! Selection: selecting the whole screen, extending a selection from the keyboard, and
//! copying it as plain text with its captured colours beside it.

use super::super::*;
use crate::snippets::snippet_for_selection;
use vt::SelectionAdjust;

impl TerminalView {
    /// Select the whole screen, scrollback included.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.surface.selection = self.session.terminal().select_all().ok().flatten();
        cx.notify();
    }

    /// Whether the pane has a selection.
    pub fn has_selection(&self) -> bool {
        self.surface.selection.is_some()
    }

    /// The selection as plain text plus the VT bytes that recreate its
    /// colours and attributes, or `None` when nothing is selected.
    pub fn selection_snippet(&self) -> Option<TerminalSnippet> {
        snippet_for_selection(self.session.terminal(), self.surface.selection?)
    }

    /// Copy the current selection to the clipboard.
    ///
    /// The plain text goes to the clipboard, so every other app reads what
    /// the terminal showed. The capture travels beside it, in the clipboard's
    /// metadata: a note that receives it pastes the output as a code block
    /// that paints in colour.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.surface.selection else {
            return;
        };
        let terminal = self.session.terminal();
        let Some(snippet) = snippet_for_selection(terminal, selection) else {
            // Nothing to capture: the plain text is what the clipboard gets.
            if let Ok(text) = terminal.selection_text(selection)
                && !text.is_empty()
            {
                cx.write_to_primary(ClipboardItem::new_string(text.clone()));
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            return;
        };
        let item = match markdown_editor::encode_capture(&snippet.ansi) {
            Some(metadata) => {
                ClipboardItem::new_string_with_metadata(snippet.plain.clone(), metadata)
            }
            None => ClipboardItem::new_string(snippet.plain.clone()),
        };
        cx.write_to_primary(ClipboardItem::new_string(snippet.plain));
        cx.write_to_clipboard(item);
    }

    /// Extend the selection with Shift+arrow, starting at the cursor on the first press.
    ///
    /// The selection's moving end is kept inside the viewport: reaching the top or bottom
    /// edge scrolls the history so the highlighted row stays visible.
    pub(in crate::terminal_view) fn select_by_keyboard(
        &mut self,
        adjustment: SelectionAdjust,
        cx: &mut Context<Self>,
    ) {
        let selection = {
            let terminal = self.session.terminal();
            let current = match self.surface.selection {
                Some(selection) => selection,
                None => {
                    let anchor = match terminal.cursor_point() {
                        Ok(cursor) => match terminal.point_in(cursor, Space::Screen) {
                            Ok(point) => point,
                            Err(error) => {
                                tracing::debug!(%error, "terminal: cursor point");
                                return;
                            }
                        },
                        Err(error) => {
                            tracing::debug!(%error, "terminal: cursor position");
                            return;
                        }
                    };
                    Selection::new(anchor, anchor)
                }
            };
            match terminal.selection_adjust(current, adjustment) {
                Ok(selection) => selection,
                Err(error) => {
                    tracing::debug!(%error, "terminal: selection adjust");
                    return;
                }
            }
        };
        self.surface.selection = Some(selection);
        self.reveal_selection_end(selection, cx);
        cx.notify();
    }

    /// Scroll the minimum rows needed to bring the selection's moving end into view.
    fn reveal_selection_end(&mut self, selection: Selection, cx: &mut Context<Self>) {
        let delta = {
            let terminal = self.session.terminal();
            let Ok(end) = terminal.point_in(selection.end, Space::Screen) else {
                return;
            };
            let Ok(bar) = terminal.scrollbar() else {
                return;
            };
            if bar.len == 0 {
                return;
            }
            let top = bar.offset as i64;
            let bottom = bar.offset.saturating_add(bar.len - 1) as i64;
            let row = i64::from(end.y);
            if row < top {
                row - top
            } else if row > bottom {
                row - bottom
            } else {
                0
            }
        };
        if delta == 0 {
            return;
        }
        if let Err(error) = self
            .session
            .scroll(vt::ScrollViewport::Delta(delta as isize))
        {
            tracing::debug!(%error, "terminal: reveal selection");
            return;
        }
        self.surface.wake_tick();
        self.refresh(cx);
    }
}
