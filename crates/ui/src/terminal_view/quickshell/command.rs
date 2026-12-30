//! Command capture and settling: Enter boundaries, pump cycles, output ranges,
//! progress, quiet detection, prompts, and the final settle.

use super::*;

impl Quickshell {
    /// The session's raw output, with the byte ranges of the commands in it.
    pub(crate) fn capture(&self) -> &term::Capture {
        self.session.capture()
    }

    /// Run the line the shell has: the Enter key, on its own.
    ///
    /// The user presses Enter in the quickshell; the host asks for the same thing
    /// when it runs a line for them.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn run_line(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.session.write_raw(b"\r") {
            tracing::error!(%error, "quickshell: could not run the line");
            return;
        }
        self.mark_command_start(cx);
    }

    /// A command runs from here; its output starts after the key.
    ///
    /// The command that ran before it ends here: without a shell integration
    /// the shell never says a command is done, so the next Enter is the only
    /// boundary there is. Two commands never share a capture range.
    pub(super) fn mark_command_start(&mut self, cx: &mut Context<Self>) {
        // The shell printed the prompt before it read this command: that is
        // the prompt the session shows.
        self.learn_prompt();
        self.pending.clear();
        if let Some(start) = self.window.take() {
            let total = self.session.capture().total();
            cx.emit(QuickshellEvent::Output {
                start,
                end: total,
                exit_code: None,
            });
        }
        self.window = Some(self.session.capture().total());
        self.last_output = Some(Instant::now());
        self.last_progress = None;
    }

    /// The session is over: hand the transcript to the host.
    ///
    /// The user leaves the terminal with Escape; the host asks for the same
    /// thing when it commits a session itself.
    pub(crate) fn settle(&mut self, cx: &mut Context<Self>) {
        if self.committed {
            return;
        }
        self.committed = true;
        cx.emit(QuickshellEvent::Settle);
    }

    /// Learn the shell's prompt from the line the session ends on.
    ///
    /// The prompt is the last thing the shell printed before it read the
    /// command; the command's own echo may already follow it. It is learned
    /// at every command, because the shell may not have printed anything yet
    /// when the first one is typed.
    fn learn_prompt(&mut self) {
        let capture = self.session.capture();
        let bytes = capture.range(0, capture.total()).unwrap_or(&[]);
        let text = markdown_editor::parse_ansi(bytes).text;
        let Some(line) = text.lines().rev().find(|line| !line.trim().is_empty()) else {
            return;
        };
        let line = match self.pending.trim_end() {
            "" => line,
            pending => line.strip_suffix(pending).unwrap_or(line),
        };
        // A prompt is what the shell prints; an empty line is nothing.
        if line.trim().is_empty() {
            return;
        }
        self.prompt = Some(line.to_owned());
    }

    /// Pump the session once, without waiting for the timer.
    ///
    /// The host asks for this when it reads the capture: the bytes a program
    /// produced are in the session's buffer until someone pumps it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn pump(&mut self, cx: &mut Context<Self>) {
        self.tick(cx);
    }

    /// One pump cycle; repaints only when something changed.
    pub(super) fn tick(&mut self, cx: &mut Context<Self>) {
        let effects = match self.session.pump() {
            Ok(effects) => effects,
            Err(error) => {
                tracing::error!(%error, "quickshell: pump failed");
                return;
            }
        };
        let mut changed = false;
        for effect in effects {
            match effect {
                vt::Effect::CommandFinished { exit_code } => {
                    // The shell reported the end: its own range is the truth.
                    if let Some(range) = self.session.capture().last_command() {
                        cx.emit(QuickshellEvent::Output {
                            start: range.start,
                            end: range.end,
                            exit_code,
                        });
                    }
                    self.window = None;
                }
                vt::Effect::Bell => tracing::debug!("quickshell: bell"),
                vt::Effect::Reset => changed = true,
                _ => {}
            }
        }

        // The shell exited: the session is over, whatever it produced.
        if self.session.closed() {
            self.settle(cx);
        }

        // The capture grew: the program produced output.
        let total = self.session.capture().total();
        if total != self.seen {
            self.seen = total;
            self.last_output = Some(Instant::now());
            // The session scrolls on: the newest output is what the user is
            // looking at. A shell in a tab keeps the user's place: only a
            // shell that already sits at the bottom follows the output.
            if (!self.in_tab || self.at_bottom())
                && let Err(error) = self.session.scroll(vt::ScrollViewport::Bottom)
            {
                tracing::debug!(%error, "quickshell: could not scroll to the end");
            }
            // The command's output grew: the note's block fills as it runs.
            if let Some(start) = self.window
                && self.last_progress.is_none_or(|at| at.elapsed() >= PROGRESS)
            {
                self.last_progress = Some(Instant::now());
                cx.emit(QuickshellEvent::Progress { start, end: total });
            }
        }

        // Without a shell integration the shell never says the command is
        // done, so the quiet of the output ends the window.
        if let Some(start) = self.window
            && self.last_output.is_some_and(|at| at.elapsed() >= QUIET)
        {
            self.window = None;
            cx.emit(QuickshellEvent::Output {
                start,
                end: total,
                exit_code: None,
            });
        }

        let outcome =
            self.surface
                .advance(&mut self.session, "quickshell", self.focused, |_, _| {});
        changed |= outcome.changed;
        if changed {
            cx.notify();
        }
    }

    /// How long the shell may sleep before it must pump again.
    ///
    /// The reader wakes it when output arrives; this covers the deadlines the tick owns:
    /// buffered output left by the pump budget, scrolling and image animations, cursor
    /// blink, the synchronized-output hold and the quiet window that ends a command.
    pub(super) fn next_wake(&self) -> Duration {
        let now = Instant::now();
        let mut wait = self
            .surface
            .idle_wait(self.session.buffered(), self.focused);
        if self.window.is_some()
            && let Some(last) = self.last_output
        {
            wait = wait.min((last + QUIET).saturating_duration_since(now));
        }
        wait
    }
}
