//! What a pane reports to its window, and the foreground process reading it applies.

use super::*;

/// What a terminal pane reports to the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    /// A command finished while the pane was not the one the user was looking at.
    CommandFinished { exit_code: Option<i32> },
    /// A command finished, whether or not the pane was focused: output rules see every one.
    CommandCompleted { exit_code: Option<i32> },
    /// The program rang the terminal bell.
    Bell,
    /// The shell started running a command, and reported the line it ran.
    CommandStarted { text: String },
    /// The pane gained keyboard focus, so the user can see its output.
    Focused,
    /// The process name the tab is titled after changed; the strip and pane header
    /// repaint with the new name.
    TitleChanged,
    /// The foreground process gained or lost elevated privileges; the tab tint follows it.
    PrivilegeChanged,
    /// The terminal's background changed (OSC 11 set or reset); the pane and tab
    /// follow the new background.
    BackgroundChanged,
    /// The shell reported a new working directory (OSC 7); a path space with this one
    /// terminal follows it.
    CwdChanged,
    /// The user Ctrl-clicked a path in the output: the window opens the file it names.
    OpenPath {
        path: PathBuf,
        line: Option<u32>,
        column: Option<u32>,
        /// The SSH host the path lives on, for a remote terminal.
        remote: Option<String>,
    },
    /// A paste that could run commands (multi-line text without bracketed paste):
    /// the window asks the user before it reaches the program.
    PasteRequest { contents: Vec<vt::ClipboardContent> },
    /// The program asked the desktop to show a notification (OSC 9 / OSC 777).
    Notification { title: String, body: String },
    /// The shell or reverse connection closed. `exit_code` is `None` when the
    /// session had no exit status (a connection) or the status was a signal.
    SessionClosed {
        exit_code: Option<i32>,
        signal: Option<i32>,
    },
}

/// The name a background read found.
///
/// The name comes from a file in `/proc`, and reading a file stops the window: the
/// read happens on the background thread, and the tick that follows puts the name in
/// place, on the UI thread.
#[derive(Default)]
pub(super) struct ProcessReading {
    /// The request the name answers.
    pub(super) request: u64,
    /// The name that was read.
    pub(super) name: Option<String>,
    /// Whether the foreground process runs with elevated privileges.
    pub(super) elevated: bool,
}

/// The reading, even if the thread that held it panicked.
pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}
