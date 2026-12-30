//! A quickshell: a shell the user runs something in, quickly.
//!
//! A quickshell is not a transcript and not a pane: it is a live shell, in the
//! project's path, that takes the user's input. It is the small cousin of the
//! terminal pane — the same session and the same grid painting, a few rows
//! tall and without the pane's chrome.
//!
//! A quickshell always settles: when the user leaves it (Escape) or when the
//! shell exits, its session — the prompt, the commands and their output —
//! becomes a code block in the note. Nothing is left running.
//!
//! The quickshell also owns the capture window: it knows when the user
//! pressed Enter, so it can say where a command's output starts, and it closes
//! the window when the shell reports the command finished or when the output
//! goes quiet.
//!
//! A quickshell in a note grows with its output, and the note follows it: the
//! note scrolls by what the shell grew, so the newest output stays in view.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use term::LocalSession;
use vt::Size as TerminalSize;

mod command;
mod input;
mod render;
mod session;
#[cfg(test)]
mod tests;

/// Cursor blink half-period.
const BLINK: Duration = Duration::from_millis(500);

/// The most rows the quickshell grows to: past this the block is a wall.
const MAX_ROWS: u16 = 40;

/// The fewest rows the quickshell shows: a prompt and a line of output.
const MIN_ROWS: u16 = 3;

/// The cell height before the terminal has measured its font.
const DEFAULT_CELL_HEIGHT: f32 = 16.0;

/// How often the note's block is told the output grew.
///
/// The block's text is written to the note, so it is written at most this
/// often: a command that prints a thousand lines does not rewrite the note a
/// thousand times.
const PROGRESS: Duration = Duration::from_millis(250);

/// How long the output must be quiet before the command counts as finished.
///
/// Without a shell integration the shell never says the command is done, so the
/// quiet of the output is the only end there is.
const QUIET: Duration = Duration::from_millis(1200);

/// What the quickshell reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuickshellEvent {
    /// A command's output grew; its bytes are `start..end` of the capture.
    ///
    /// The quickshell reports this while the command runs, so the note's block
    /// fills as the output arrives.
    Progress {
        /// Where the command's output starts in the capture.
        start: u64,
        /// Where it ends.
        end: u64,
    },
    /// The quickshell is done: its transcript is the block's text.
    ///
    /// The user leaves it (Escape), or the shell exits.
    Settle,
    /// A command's output ended; its bytes are `start..end` of the capture.
    Output {
        /// Where the command's output starts in the capture.
        start: u64,
        /// Where it ends.
        end: u64,
        /// The exit code the shell reported, when it reported one.
        exit_code: Option<i32>,
    },
}

/// A small terminal for the note.
pub(crate) struct Quickshell {
    /// The shell the quickshell runs.
    shell: String,
    /// The path the quickshell runs in.
    cwd: PathBuf,
    session: LocalSession,
    /// The render state, frame, images, scroll, blink clock, and selection.
    surface: super::surface::TerminalSurface,
    focus: FocusHandle,
    /// Whether the quickshell holds keyboard focus in the active window.
    focused: bool,
    /// Whether the window showing the quickshell is active.
    window_active: bool,
    /// Where the running command's output starts in the capture.
    window: Option<u64>,
    /// When the program last produced output.
    last_output: Option<Instant>,
    /// The rows the terminal shows: it never shrinks.
    lines: u16,
    /// The shell lives in a tab: it takes the whole pane and scrolls its history.
    ///
    /// A quickshell in the note is a box in the page: it is as tall as the
    /// session it shows. In a tab it is a shell in a pane.
    in_tab: bool,
    /// The note's scroll container: the note follows the shell's growth.
    ///
    /// `None` when the shell lives in a tab: a tab's pane does not scroll
    /// with the note.
    note_scroll: Option<ScrollHandle>,
    /// The rows the last layout gave the shell: the shell grew when the
    /// session needs more.
    shown: u16,
    /// The shell grew since the last layout: the note follows it.
    grew: bool,
    /// The shell's bounds in the window, from the last layout.
    bounds: Option<Bounds<Pixels>>,
    /// The shell has not taken the keyboard yet.
    wants_focus: bool,
    /// Where the terminal's grid starts in the window.
    origin: Point<Pixels>,
    /// The prompt the shell shows, learned from the session.
    prompt: Option<String>,
    /// The text typed since the last Enter.
    pending: String,
    /// The transcript has been handed to the host; the terminal is done.
    committed: bool,
    /// When the note was last told the output grew.
    last_progress: Option<Instant>,
    /// The capture's size when the quickshell last looked.
    seen: u64,
    _focus_in: Subscription,
    _focus_out: Subscription,
    _activation: Option<Subscription>,
}

impl EventEmitter<QuickshellEvent> for Quickshell {}
