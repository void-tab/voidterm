//! The pane's periodic work: pumping the session, reacting to terminal effects,
//! reading the foreground process, and scheduling the next wake.

use std::{
    os::unix::process::ExitStatusExt,
    time::{Duration, Instant},
};

use gpui_kit::*;

use super::super::input::clipboard_text;
use super::super::zoom;
use super::super::{PROCESS_POLL, PendingCommand, TerminalEvent, TerminalView, lock, stats};

impl TerminalView {
    /// One pump cycle; repaints only when something actually changed.
    pub(in crate::terminal_view) fn tick(&mut self, cx: &mut Context<Self>) {
        let pump_started = stats::enabled().then(Instant::now);
        let effects = match self.session.pump() {
            Ok(effects) => effects,
            Err(error) => {
                tracing::error!(%error, "terminal: pump failed");
                cx.notify();
                return;
            }
        };
        if let Some(started) = pump_started {
            self.stats.pump(started.elapsed());
        }

        let mut changed = false;
        for effect in effects {
            match effect {
                vt::Effect::Bell => {
                    tracing::debug!("terminal: bell");
                    cx.emit(TerminalEvent::Bell);
                }
                vt::Effect::CommandStarted { text } => {
                    // The shell moved from its input line to running a command. A shell
                    // that reports no command line still has one in the input we watched.
                    let input = self
                        .input
                        .as_ref()
                        .map(|input| input.line.clone())
                        .filter(|line| !line.trim().is_empty());
                    self.end_input();
                    let command = if text.is_empty() {
                        input.unwrap_or_default()
                    } else {
                        text
                    };
                    self.pending_command = Some(PendingCommand {
                        command: command.clone(),
                        started: Instant::now(),
                    });
                    cx.emit(TerminalEvent::CommandStarted { text: command });
                }
                vt::Effect::PromptBoundary { kind } => {
                    // A new main prompt ends the command line before it; a continuation
                    // or secondary prompt is still inside a multi-line command.
                    if kind == vt::PromptKind::Primary {
                        self.end_input();
                        self.pending_command = None;
                        self.command_output_start = None;
                    }
                }
                vt::Effect::CommandFinished { exit_code } => {
                    if self.finish_command(exit_code) {
                        if !self.focused_in_an_active_window() {
                            cx.emit(TerminalEvent::CommandFinished { exit_code });
                        }
                        cx.emit(TerminalEvent::CommandCompleted { exit_code });
                    }
                }
                vt::Effect::Reset => {
                    self.end_input();
                    self.pending_command = None;
                    self.command_output_start = None;
                    self.progress = None;
                    changed = true;
                }
                vt::Effect::DesktopNotification { title, body } => {
                    cx.emit(TerminalEvent::Notification { title, body });
                }
                vt::Effect::Progress { state, progress } => {
                    let next = (state != vt::ProgressState::Remove).then_some((state, progress));
                    if self.progress != next {
                        self.progress = next;
                        changed = true;
                    }
                }
                // A path space follows its shell's cwd; a remote path space renames to
                // `host: dir` from the path the remote shell reports.
                vt::Effect::PwdChanged => cx.emit(TerminalEvent::CwdChanged),
                vt::Effect::TitleChanged => {
                    // Local tabs are named after their foreground process; a remote tab has
                    // no local foreground process, so its shell's OSC title names it.
                    if self.remote.is_some() && self.user_title.is_none() {
                        cx.emit(TerminalEvent::TitleChanged);
                    }
                }
                // OSC 52: a program wrote the system clipboard, which is how a command run on
                // a remote host copies its output home. Reading the clipboard back is refused:
                // it would hand a remote program whatever the user last copied.
                vt::Effect::ClipboardWrite { location, contents } => {
                    // A program may ask to replace the clipboard with megabytes of text;
                    // refuse oversized writes rather than stall the window formatting them.
                    const MAX_CLIPBOARD_WRITE: usize = 1024 * 1024;
                    let total = contents
                        .iter()
                        .map(|content| content.data.len())
                        .sum::<usize>();
                    if location == vt::ClipboardLocation::Standard
                        && total <= MAX_CLIPBOARD_WRITE
                        && let Some(text) = clipboard_text(&contents)
                    {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    } else if total > MAX_CLIPBOARD_WRITE {
                        tracing::debug!(total, "terminal: refused a large clipboard write");
                    }
                }
                vt::Effect::ClipboardRead { .. } => {
                    tracing::debug!("terminal: refused a clipboard read");
                }
                other => tracing::debug!(?other, "terminal: unhandled effect"),
            }
        }

        // The shell's command line: anchor it when OSC 133 `B` has been parsed.
        self.watch_input();

        // Once the reader sees EOF the child is reaped and the exit is shown over the
        // grid; the pane stays open so its output can still be read and copied.
        if self.check_exit(cx) {
            changed = true;
        }

        // A find bar keeps its search fed: output that arrived since the last tick is part
        // of what it searches, and a large scrollback is walked a bounded step at a time.
        let session = &self.session;
        let searched = match self.search.as_mut() {
            Some(bar) => bar.advance(session.terminal()),
            None => false,
        };

        // The font size is shared by every pane; re-measure the cells when it changes.
        let font_size = zoom::font_size();
        let zoomed = font_size != self.surface.font_size.as_f32();
        if zoomed {
            self.apply_font_size(px(font_size), cx);
        }
        if searched || zoomed {
            changed = true;
        }

        // The name and privilege state the last read found are put in place here, on the
        // UI thread.
        if self.apply_process_reading(cx) {
            changed = true;
        }
        // The tab follows the foreground program, so `bash` becomes `zsh` when a shell
        // runs inside it and gives way back when it exits. Polled slowly: the name only
        // changes when a program starts, stops, or execs.
        if !self.is_remote() && Instant::now() >= self.next_process_check {
            self.next_process_check = Instant::now() + PROCESS_POLL;
            self.read_process_name(cx);
        }

        let focused = self.focused_in_an_active_window();
        let stats_enabled = stats::enabled();
        let stats = &mut self.stats;
        let outcome =
            self.surface
                .advance(&mut self.session, "terminal", focused, |elapsed, size| {
                    if stats_enabled {
                        stats.rebuild(elapsed, u64::from(size.cols) * u64::from(size.rows));
                    }
                });
        if outcome.background_changed {
            cx.emit(TerminalEvent::BackgroundChanged);
        }
        if outcome.refreshed {
            self.scrollbar = outcome.scrollbar;
        }
        changed |= outcome.changed;

        if changed {
            cx.notify();
        }
        if stats::enabled() {
            let size = self.session.size();
            self.stats.report(size.cols, size.rows);
        }
    }

    /// How long the pane may sleep before it must pump again.
    ///
    /// The reader wakes the pane as soon as output arrives; this only covers the
    /// deadlines the pane owns: buffered output the pump budget left behind, scrolling
    /// and image animations, cursor blink, the synchronized-output hold and the slow
    /// foreground-process poll.
    pub(in crate::terminal_view) fn next_wake(&self) -> Duration {
        if self.surface.tick_wake.is_none() {
            // A stream has no reader wake: keep polling on the frame timer.
            return crate::terminal_view::TICK;
        }
        let now = Instant::now();
        let mut wait = self
            .surface
            .idle_wait(self.session.buffered(), self.focused_in_an_active_window());
        if !self.is_remote() {
            wait = wait.min(self.next_process_check.saturating_duration_since(now));
        }
        if self.search.as_ref().is_some_and(|bar| bar.pending()) {
            wait = wait.min(crate::terminal_view::TICK);
        }
        if self.session.closed() && self.exit_notice.is_none() {
            // EOF can arrive before the child is reapable; retry promptly until the
            // exit status is collected.
            wait = wait.min(Duration::from_millis(50));
        }
        wait
    }

    /// Reap a finished child and show how its session ended.
    ///
    /// Returns whether the notice changed.
    fn check_exit(&mut self, cx: &mut Context<Self>) -> bool {
        if self.exit_notice.is_some() || !self.session.closed() {
            return false;
        }
        let now = Instant::now();
        if now < self.next_exit_check {
            return false;
        }
        self.next_exit_check = now + Duration::from_millis(50);
        let (notice, exit_code, signal) = if self.reverse {
            ("Connection closed".to_owned(), None, None)
        } else {
            let Some(status) = self.session.exit_status() else {
                return false;
            };
            let code = status.code();
            let signal = status.signal();
            let notice = match (code, signal) {
                (Some(0), _) => "Process exited".to_owned(),
                (Some(code), _) => format!("Process exited with code {code}"),
                (None, Some(signal)) => format!("Process terminated by signal {signal}"),
                (None, None) => "Process exited".to_owned(),
            };
            (notice, code, signal)
        };
        self.exit_notice = Some(SharedString::from(notice));
        cx.emit(TerminalEvent::SessionClosed { exit_code, signal });
        true
    }

    /// Ask for the name and privilege state of the process in the terminal's foreground group.
    ///
    /// The group is asked for here, where the answer costs an ioctl, and the name and
    /// `/proc` status are read on the background thread: a file read on the UI thread
    /// stops the window.
    ///
    /// The number the request carries says which reading the pane waits for.
    pub(in crate::terminal_view) fn read_process_name(&mut self, cx: &mut Context<Self>) {
        let Some(pgid) = self.session.foreground_pgid() else {
            return;
        };
        self.process_requests += 1;
        let request = self.process_requests;
        let reading = self.process_reading.clone();
        let wake = self.surface.tick_wake.clone();
        cx.background_executor()
            .spawn(async move {
                let name = term::pty::process_name(pgid);
                let elevated = term::pty::process_elevated(pgid);
                let updated = {
                    let mut reading = lock(&reading);
                    // A reading that answers an older request is dropped: the pane waits
                    // for the newest one.
                    if request > reading.request {
                        reading.request = request;
                        reading.name = name;
                        reading.elevated = elevated;
                        true
                    } else {
                        false
                    }
                };
                // The reading landed after the pane went idle: wake it to apply the name.
                if updated && let Some(wake) = wake {
                    wake.notify();
                }
            })
            .detach();
    }

    /// Put the name and privilege state the last read found in place, and say whether
    /// either changed.
    ///
    /// The reading that answers the request the pane waits for is the one that
    /// counts: a reading that lands after a newer request is dropped, so the pane
    /// never falls back to an older name or privilege state.
    pub(in crate::terminal_view) fn apply_process_reading(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        // The reading that answers the current request.
        let (name, elevated) = {
            let reading = lock(&self.process_reading);
            if reading.request != self.process_requests {
                return false;
            }
            (reading.name.clone(), reading.elevated)
        };
        let mut changed = false;
        if let Some(name) = name
            && self.process_name != name
        {
            self.process_name = name.into();
            // A title the user typed wins, so only an auto title repaints the strip.
            if self.user_title.is_none() {
                cx.emit(TerminalEvent::TitleChanged);
            }
            changed = true;
        }
        if self.elevated != elevated {
            self.elevated = elevated;
            cx.emit(TerminalEvent::PrivilegeChanged);
            changed = true;
        }
        changed
    }
}
