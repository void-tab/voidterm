//! The command line the shell is typing: the input-start marker anchors it, and
//! finished commands become blocks.

use super::super::*;

impl TerminalView {
    /// End the command line the shell was reading.
    pub(in crate::terminal_view) fn end_input(&mut self) {
        self.input = None;
    }

    /// Anchor a new command line when the shell's input-start marker is parsed, then
    /// report the text from that anchor to the cursor whenever it changes.
    ///
    /// The capture sees the marker's bytes before the VT parses them, so the anchor is
    /// only taken once the parser has reached the marker's offset: otherwise the cursor
    /// still sits inside the prompt the marker follows.
    pub(in crate::terminal_view) fn watch_input(&mut self) {
        let Some(capture) = self.session.capture() else {
            return;
        };
        let Some(parsed) = self.session.parsed() else {
            return;
        };
        let marker = capture
            .markers()
            .iter()
            .rev()
            .find(|marker| {
                marker.kind == MarkerKind::InputStart
                    && marker.end > self.input_marker
                    && marker.end <= parsed
            })
            .copied();
        if let Some(marker) = marker {
            self.input_marker = marker.end;
            if let Ok(anchor) = self.session.terminal().cursor_point() {
                self.input = Some(CommandInput {
                    anchor,
                    line: String::new(),
                });
            }
        }
        let Some(input) = self.input.as_mut() else {
            return;
        };
        let Some(text) = input_text(self.session.terminal(), input.anchor) else {
            return;
        };
        if text == input.line {
            return;
        }
        input.line = text.clone();
    }

    /// The last command that ran to completion, when the terminal has one.
    pub fn last_command_block(&self) -> Option<&CommandBlock> {
        self.command_blocks.back()
    }

    /// The recent commands that ran to completion, oldest first.
    pub fn command_blocks(&self) -> impl DoubleEndedIterator<Item = &CommandBlock> {
        self.command_blocks.iter()
    }

    /// Write the last command line to the child and run it.
    pub fn rerun_last_command(&mut self, cx: &mut Context<Self>) {
        let Some(command) = self
            .command_blocks
            .back()
            .map(|block| block.command.clone())
            .filter(|command| !command.is_empty())
        else {
            return;
        };
        self.run_command(&command, cx);
    }

    /// Write `command` to the child, press Enter, and let the pane catch up.
    ///
    /// Control characters in the composed line are neutralized first: the interactive shell's
    /// line editor consumes them before parsing, so a control byte from a path or argument
    /// could otherwise replace the command line with attacker-chosen input.
    pub fn run_command(&mut self, command: &str, cx: &mut Context<Self>) {
        if command.is_empty() {
            return;
        }
        let command: String = command
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        let mut bytes = command.as_bytes().to_vec();
        bytes.push(b'\r');
        self.surface.scroll.snap_to_bottom();
        self.refresh(cx);
        if let Err(error) = self.session.write_raw(&bytes) {
            tracing::error!(%error, "terminal: could not run the command");
            return;
        }
        self.tick(cx);
    }

    /// Turn the finished command's marker range into a block.
    ///
    /// Returns whether the end marker belonged to a real command: an empty command line
    /// with no output is a transcript or prompt mark, not something the shell ran (a
    /// full-screen program may emit bare OSC 133 markers for its own bookkeeping).
    pub(in crate::terminal_view) fn finish_command(&mut self, exit_code: Option<i32>) -> bool {
        let output = self.take_command_output();
        let Some(pending) = self.pending_command.take() else {
            return false;
        };
        if pending.command.trim().is_empty() && output.is_empty() {
            return false;
        }
        let (output, truncated) = cap_output(output);
        let plain = markdown_editor::parse_ansi(&output).text;
        let block = CommandBlock {
            command: pending.command,
            exit_code,
            output,
            plain,
            duration: Some(pending.started.elapsed()),
            truncated,
        };
        self.command_blocks.push_back(block);
        while self.command_blocks.len() > MAX_COMMAND_BLOCKS {
            self.command_blocks.pop_front();
        }
        true
    }

    /// The output bytes of the next command-end marker in the capture.
    ///
    /// The capture records every marker before the VT parses it, so the effects are
    /// matched to their own `C`..`D` ranges by walking the marker list once.
    pub(in crate::terminal_view) fn take_command_output(&mut self) -> Vec<u8> {
        let Some(capture) = self.session.capture() else {
            return Vec::new();
        };
        next_command_output(
            capture,
            &mut self.command_marker_cursor,
            &mut self.command_output_start,
        )
        .unwrap_or_default()
    }
}
