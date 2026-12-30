//! Session state and view wiring: construction, focus, tab and note
//! integration, labels, prompts, and measurements of the live session.

use super::*;

impl Quickshell {
    /// A shell in `cwd`.
    ///
    /// The grid is sized at the first frame, when the quickshell knows how much room
    /// it has; the session starts at a size every shell is happy with.
    pub(crate) fn new_in(shell: &str, cwd: &Path, cx: &mut Context<Self>) -> Self {
        let grid = TerminalSize::new(80, 24, 0, 0);
        let scrollback = crate::terminal_view::scrollback_lines();
        let session =
            LocalSession::spawn_in(shell, Some(cwd), grid, scrollback).unwrap_or_else(|error| {
                tracing::error!(%error, "quickshell: could not start {shell}");
                LocalSession::spawn_in("/bin/sh", Some(cwd), grid, scrollback).expect("a shell")
            });
        let focus = cx.focus_handle();
        let tick_wake = session.wake();
        let mut shell = Self {
            shell: shell.to_owned(),
            cwd: cwd.to_path_buf(),
            session,
            surface: super::super::surface::TerminalSurface::new(
                None,
                px(14.0),
                size(px(0.0), px(0.0)),
                Some(tick_wake),
            ),
            focus,
            focused: false,
            window_active: false,
            window: None,
            last_output: None,
            lines: 0,
            in_tab: false,
            note_scroll: None,
            shown: 0,
            grew: false,
            bounds: None,
            wants_focus: false,
            origin: point(px(0.0), px(0.0)),
            prompt: None,
            pending: String::new(),
            committed: false,
            last_progress: None,
            seen: 0,
            _focus_in: Subscription::new(|| {}),
            _focus_out: Subscription::new(|| {}),
            _activation: None,
        };
        shell.surface.apply_defaults(shell.session.terminal_mut());

        // Pump when the reader wakes the shell or a tick deadline comes due, exactly as
        // the terminal pane does: an idle quickshell costs nothing until its child writes.
        super::super::surface::spawn_pump(
            cx,
            shell.surface.tick_wake.clone(),
            |shell, cx| shell.tick(cx),
            |shell| shell.next_wake(),
        );

        shell
    }

    /// The focus handle the quickshell takes.
    pub(crate) fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    /// The shell lives in a tab: it takes the whole pane and scrolls its history.
    ///
    /// A quickshell in the note is a box in the page: it is as tall as the session
    /// it shows, and everything it shows is on screen. In a tab it is a shell in
    /// a pane: the grid is as tall as the pane, and the wheel moves through the
    /// history behind it.
    pub(crate) fn set_in_tab(&mut self, in_tab: bool, cx: &mut Context<Self>) {
        if self.in_tab == in_tab {
            return;
        }
        self.in_tab = in_tab;
        // The pane paints the row below the viewport, so a scroll that shifts the
        // grid up leaves no band at the pane's foot.
        self.surface.set_overscan(if in_tab { 1 } else { 0 });
        // The shell sits at the live bottom, where the prompt is.
        self.surface.scroll.snap_to_bottom();
        // The shell just opened in a tab: it wants the keyboard, the way a new
        // terminal tab wants it.
        self.wants_focus = in_tab;
        self.refresh();
        cx.notify();
    }

    /// Whether the shell is waiting for the keyboard.
    pub(crate) fn wants_focus(&self) -> bool {
        self.wants_focus
    }

    /// The note's scroll container: the note follows the shell's growth.
    ///
    /// A shell in a tab has none: a tab's pane does not scroll with a note.
    pub(crate) fn set_note_scroll(&mut self, handle: Option<ScrollHandle>) {
        self.note_scroll = handle;
    }

    /// The shell has the keyboard now.
    pub(crate) fn take_focus(&mut self) {
        self.wants_focus = false;
    }

    /// The size the shell's grid has.
    pub(crate) fn size(&self) -> TerminalSize {
        self.session.size()
    }

    /// Whether the quickshell holds the keyboard.
    pub(crate) fn is_focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }

    /// What the quickshell's header says: the shell it runs and where.
    pub(crate) fn label(&self) -> String {
        let shell = Path::new(&self.shell)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.shell.clone());
        let cwd = self
            .cwd
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        match cwd {
            Some(cwd) => format!("{shell} · {cwd}"),
            None => shell,
        }
    }

    /// The prompt the shell shows, learned from the session.
    ///
    /// The prompt is what tells a command line from output: the session's
    /// transcript starts at the first prompt and, when the shell exits, ends
    /// at the last one.
    pub(crate) fn prompt(&self) -> Option<&str> {
        self.prompt.as_deref()
    }

    /// Whether the view shows the newest output.
    ///
    /// A session that grows past the view is followed: the user is looking at
    /// what just happened, not at what happened first.
    pub(crate) fn at_bottom(&self) -> bool {
        let Ok(bar) = self.session.terminal().scrollbar() else {
            return true;
        };
        bar.offset + bar.len >= bar.total
    }

    /// Whether the shell has exited.
    pub(crate) fn shell_exited(&self) -> bool {
        self.session.closed()
    }

    /// The rows the session occupies: the terminal is as tall as it is.
    ///
    /// A terminal that does not grow hides what it ran; one that grows forever
    /// is not a note. The cap keeps the block readable.
    ///
    /// The rows come from the terminal, not from the capture: a shell rewrites
    /// its prompt with carriage returns, so the newlines in the bytes say
    /// nothing about how many lines the session shows.
    pub(crate) fn session_lines(&mut self) -> u16 {
        let content = self.content_rows();
        self.lines = self.lines.max(content).max(MIN_ROWS);
        self.lines
    }

    /// The rows the session's content occupies, scrollback included.
    fn content_rows(&self) -> u16 {
        let Ok(bar) = self.session.terminal().scrollbar() else {
            return 1;
        };
        let cursor = self
            .session
            .terminal()
            .cursor_point()
            .map(|point| point.y as u64)
            .unwrap_or(0);
        let history = bar.total.saturating_sub(bar.len);
        (history + cursor + 1).min(u64::from(MAX_ROWS)) as u16
    }
}
