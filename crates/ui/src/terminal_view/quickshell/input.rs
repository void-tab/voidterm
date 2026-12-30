//! Keyboard, pointer, scroll, and clipboard handling for the quickshell.

use super::*;

impl Quickshell {
    /// Write text into the shell's input line, without running it.
    ///
    /// The text is reduced to a single printable line: CR/LF and every other control
    /// character are replaced with spaces. A Markdown block or expanded project variable
    /// therefore cannot submit a command (or steer the line editor) when the shell is seeded.
    pub(crate) fn write_input(&mut self, text: &str) {
        let text: String = text
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        if text.is_empty() {
            return;
        }
        if let Err(error) = self.session.write_raw(text.as_bytes()) {
            tracing::error!(%error, "quickshell: could not write the command");
            return;
        }
        // The shell echoes what it reads: the text is part of the prompt that
        // follows it.
        self.pending.push_str(&text);
    }

    /// The user scrolled the shell's history.
    pub(super) fn on_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        if !self.surface.wheel(event.delta) {
            return;
        }
        self.surface.wake_tick();
        self.refresh();
        cx.notify();
    }

    /// The user pressed the pointer on the shell.
    pub(super) fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        if event.button != MouseButton::Left {
            return;
        }
        self.surface.select_at(
            self.session.size(),
            self.session.terminal(),
            self.origin,
            event.position,
            event.click_count,
            event.modifiers.alt,
        );
        cx.notify();
    }

    /// The user moved the pointer over the shell.
    pub(super) fn on_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.on_window_mouse_move(event, cx);
    }

    /// Extend a live selection drag to the event's position and update edge
    /// auto-scroll. A window-level listener calls this even while the pointer is
    /// outside the shell.
    pub(super) fn on_window_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.surface.drag.is_none() {
            return;
        }
        // A release outside the shell never reaches `on_mouse_up`, which only
        // fires while its element is hovered. A move with no button held is
        // never part of the drag, so it ends the drag here.
        if event.pressed_button != Some(MouseButton::Left) {
            self.surface.end_drag();
            return;
        }
        let changed = self.surface.drag_to(
            self.session.size(),
            self.session.terminal(),
            self.origin,
            event.position,
        );
        if let Some(bounds) = self.bounds {
            self.surface
                .auto_scroll_for(event.position, bounds, cx, Self::auto_scroll_tick);
        }
        if changed {
            cx.notify();
        }
    }

    /// One auto-scroll frame: move the viewport toward the pointer and extend the
    /// selection to the rows that scrolled into view.
    pub(super) fn auto_scroll_tick(&mut self, delta: Pixels, cx: &mut Context<Self>) {
        if self.surface.drag.is_none() || !self.surface.scroll_drag(delta) {
            return;
        }
        self.refresh();
        if let Some(position) = self.surface.auto_scroll.last_drag_position {
            let _ = self.surface.drag_to(
                self.session.size(),
                self.session.terminal(),
                self.origin,
                position,
            );
        }
        cx.notify();
    }

    /// The user released the pointer.
    pub(super) fn on_mouse_up(&mut self, _event: &MouseUpEvent, _cx: &mut Context<Self>) {
        // Selecting is not copying: the clipboard changes only on an explicit
        // copy.
        self.surface.end_drag();
    }

    /// Whether the user selected anything.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn has_selection(&self) -> bool {
        self.surface.selection.is_some()
    }

    /// What the user selected.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn selected_text(&self) -> Option<String> {
        self.surface.selected_text(self.session.terminal())
    }

    /// Where the shell's grid starts, and how big a cell is: the tests need
    /// them to point at the shell.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn surface(&self) -> (Point<Pixels>, Size<Pixels>) {
        (self.origin, self.surface.cell)
    }

    /// Copy what the user selected.
    ///
    /// The plain text goes to the clipboard, and the capture travels beside
    /// it: a note that receives it pastes the output as a code block that
    /// paints in colour.
    pub(crate) fn copy_selection(&mut self, cx: &mut Context<Self>) {
        self.surface.copy_selection(self.session.terminal(), cx);
    }

    /// Write the key to the shell, the way the terminal pane does.
    pub(crate) fn on_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        // The shell's own chords come first: copying the selection is not
        // typing into the shell. Ctrl+C without a selection falls through and
        // reaches the shell as an interrupt.
        match crate::shortcuts::reserved_chord(&event.keystroke) {
            Some(crate::shortcuts::Chord::Terminal(crate::shortcuts::TerminalChord::Copy)) => {
                self.copy_selection(cx);
                return;
            }
            Some(crate::shortcuts::Chord::Terminal(crate::shortcuts::TerminalChord::SmartCopy))
                if self.surface.selection.is_some() =>
            {
                self.copy_selection(cx);
                return;
            }
            _ => {}
        }
        let enter = event.keystroke.key.as_str() == "enter";
        if let Some(text) = &event.keystroke.key_char
            && !text.is_empty()
            && !text.chars().any(char::is_control)
        {
            self.pending.push_str(text);
        }
        if event.keystroke.key.as_str() == "escape" {
            // The user leaves the terminal: the session becomes the block.
            self.settle(cx);
            return;
        }
        match super::super::input::key_event(&event.keystroke, vt::key::KeyAction::Press) {
            Ok(key) => {
                // Typing while scrolled back snaps to the live screen, like
                // every terminal.
                self.surface.scroll.snap_to_bottom();
                if let Err(error) = self.session.key(&key) {
                    tracing::error!(%error, "quickshell: key write failed");
                }
            }
            Err(error) => tracing::debug!(%error, "quickshell: key not encoded"),
        }
        if enter {
            // The key wrote the newline; the command's output starts here.
            self.mark_command_start(cx);
        }
        cx.notify();
    }
}
