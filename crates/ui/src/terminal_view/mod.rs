//! The terminal pane: one session, one render state, and the grid painted cell by cell.
//!
//! The pane's state lives here; construction, accessors, events, command capture, and the
//! frame model live in child modules and are re-exported, so `terminal_view::…` paths stay
//! the ones the rest of the window already uses.

mod accessors;
mod commands;
mod construct;
mod events;
mod graphics;
mod input;
mod links;
mod metrics;
mod options;
mod paint;
pub(crate) mod quickshell;
mod render;
mod rows;
mod scroll;
mod search;
mod stats;
mod surface;
#[cfg(test)]
mod tests;
pub(crate) mod zoom;

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use crate::ssh::RemoteHost;
use crate::theme;
use gpui_kit::component::dock::{BasePanel, Panel, PanelEvent};
use gpui_kit::*;
use term::{LocalSession, MarkerKind, Session, StreamSession};
use vt::{Colors, Cursor, Rgb, Selection, SelectionPoint, Size as TerminalSize, Space};

use crate::snippets::TerminalSnippet;

use self::commands::{CommandInput, PendingCommand, cap_output, input_text, next_command_output};
use self::events::{ProcessReading, lock};
use self::metrics::{pane_metrics, shell_name};
use self::options::scrollback_lines;
use self::paint::{
    SCROLLBAR_GRAB, SCROLLBAR_INSET, SCROLLBAR_WIDTH, scrollbar_position, scrollbar_thumb,
    scrollbar_travel,
};
use self::render::rgb;
use self::rows::{
    BlockShape, DecorationKind, Frame, RowCache, RowCell, RowDecoration, RowFrame, RowSprite,
    ShapedCache,
};
use self::search::SearchBar;
use self::stats::Stats;
use self::surface::TerminalSurface;

pub use self::commands::CommandBlock;
pub use self::events::TerminalEvent;
pub(crate) use self::metrics::{
    FALLBACK_FONT, NERD_FAMILY, NERD_FONT, NERD_FONT_BOLD, mono_font_family,
};

/// The key context of a terminal surface.
///
/// It shadows the window root's bindings for keys the terminal encodes itself,
/// notably Tab: the root's focus traversal would otherwise swallow completion.
pub(crate) const KEY_CONTEXT: &str = "Terminal";

/// How often the pane pumps the PTY. Fast enough to feel immediate, cheap enough to idle on.
const TICK: Duration = Duration::from_millis(8);

/// How long an idle pane may sleep when no deadline is due sooner.
const IDLE_WAKE: Duration = Duration::from_secs(1);

/// How many finished command blocks a pane keeps in memory.
const MAX_COMMAND_BLOCKS: usize = 32;

/// The most output bytes one command block keeps.
const MAX_COMMAND_BLOCK_BYTES: usize = 1024 * 1024;

/// Cursor blink half-period.
const BLINK: Duration = Duration::from_millis(500);

/// How long a synchronized-output update (mode 2026) may hold the painted frame.
///
/// A program brackets one screen update with `CSI ? 2026 h` and `CSI ? 2026 l`, and the
/// terminal paints nothing in between, so the update lands whole. A program that dies
/// between the two sequences never ends the hold, so it expires: the pane paints what the
/// terminal holds rather than freezing until the mode is reset.
const SYNC_HOLD_TIMEOUT: Duration = Duration::from_millis(200);

/// How often the pane re-reads the foreground process name when nothing else woke it.
/// A `tcgetpgrp` on the UI thread and one `/proc` read on a background thread: slow
/// enough that an idle pane sleeps on the same one-second deadline as its pump.
const PROCESS_POLL: Duration = Duration::from_secs(1);

/// The grid's background, and the panel around it: one solid color, [`theme::content`].
pub(crate) fn background() -> Rgb {
    rgb(theme::content())
}

/// The card's horizontal padding: the grid sits inside it, and the scrollback indicator
/// lives in it, against the card's right edge.
const PANE_PADDING: f32 = 16.0;

/// The scrollback indicator's thumb under the pointer.
struct ScrollbarDrag {
    /// Where the pointer took hold of the thumb, from its top.
    grab: f32,
}

/// A snapshot of one terminal, as the plugin API returns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSnapshot {
    /// The visible screen text.
    pub text: String,
    /// The cursor's row, zero-based from the top of the viewport.
    pub cursor_row: u32,
    /// The cursor's column, zero-based.
    pub cursor_col: u16,
    /// The viewport height in rows.
    pub rows: u16,
    /// The viewport width in columns.
    pub cols: u16,
    /// The working directory the shell reported.
    pub cwd: Option<String>,
    /// The terminal's title.
    pub title: String,
    /// The transport the session runs over.
    pub wire: String,
}

/// A local shell already spawned, waiting for its terminal view.
///
/// The PTY and child process are made off the UI thread; this is the `Send` half that
/// crosses back to the window, which attaches the VT facade and builds the pane.
pub(crate) struct PreparedLocal {
    session: term::PreparedSession,
    process_name: String,
}

/// The attached local session a [`PreparedLocal`] becomes on the UI thread.
pub(crate) struct AttachedLocal {
    pub(crate) session: LocalSession,
    pub(crate) process_name: String,
}

/// A spawned remote session plus the cell geometry its view will use.
pub(crate) struct RemotePane {
    session: LocalSession,
    font: Font,
    font_size: Pixels,
    cell: Size<Pixels>,
}

/// A prepared remote-agent session plus the cell geometry its view will use.
pub(crate) struct AgentPane {
    session: StreamSession,
    font: Font,
    font_size: Pixels,
    cell: Size<Pixels>,
}

/// A prepared connection session plus the cell geometry its view will use.
pub(crate) struct StreamPane {
    session: StreamSession,
    font: Font,
    font_size: Pixels,
    cell: Size<Pixels>,
}

/// A terminal pane: a local shell plus everything needed to draw and drive it.
pub struct TerminalView {
    /// The identity plugins address this terminal by.
    session_id: String,
    session: Session,
    /// Set for a tab running an SSH client: the tab is titled after the host, and the
    /// remote cwd never drives a local path space.
    remote: Option<RemoteHost>,
    /// Set for an accepted socket connection: no local cwd, no process polling.
    reverse: bool,
    /// The directory the shell started in, for a relative path in the output when the
    /// shell reports no cwd.
    spawn_cwd: Option<PathBuf>,
    /// The render state, frame, images, scroll, blink clock, and selection.
    surface: TerminalSurface,
    focus: FocusHandle,
    /// The window whose size the grid follows.
    ///
    /// The grid is the shell's: it has one size. Two windows showing the same shell would
    /// otherwise resize it back and forth, and the shell would never settle. The owner is
    /// the window with the keyboard; when it loses the keyboard the grid stays as it is,
    /// until another window takes it.
    grid_owner: Option<WindowId>,
    /// Where the grid sits in the window; mouse events arrive in window coordinates.
    canvas: Bounds<Pixels>,
    /// The shell's command-line input, while it is reading one (OSC 133 `B`..`C`).
    input: Option<CommandInput>,
    /// The stream offset of the last input-start marker anchored.
    input_marker: u64,
    /// The broadcast group this pane belongs to, when its window has one.
    broadcast: crate::broadcast::BroadcastHandle,
    /// The command that is running, between `C` and `D`.
    pending_command: Option<PendingCommand>,
    /// The commands that finished, oldest first; bounded so a long session cannot grow.
    command_blocks: VecDeque<CommandBlock>,
    /// The capture offset just past the markers already turned into command blocks.
    command_marker_cursor: u64,
    /// Where the running command's output started in the capture, when `C` was seen.
    command_output_start: Option<u64>,
    /// Scrollback geometry for the indicator: rows scrolled back from the live bottom,
    /// total rows, and visible rows.
    scrollbar: (u32, u32, u32),
    /// The indicator's thumb under the pointer, while the pointer holds it.
    scrollbar_drag: Option<ScrollbarDrag>,
    /// Whether the pointer rests on the scrollback indicator, which widens it.
    scrollbar_hover: bool,
    /// The pointer's last position in the window, where a held Ctrl looks for a link.
    pointer: Option<Point<Pixels>>,
    /// Whether Ctrl is held, as the window's modifier events report it.
    control: bool,
    /// The link under the pointer while Ctrl is held: it is underlined until the
    /// modifier or the pointer moves away.
    hover_link: Option<links::Span>,
    /// Fractional wheel notches not yet handed to a mouse-tracking program.
    wheel: f32,
    /// Fractional Ctrl+wheel movement not yet turned into a zoom step.
    zoom_wheel: f32,
    /// The find bar over this pane's scrollback, when it is open.
    search: Option<SearchBar>,
    /// The notice shown over the grid once the shell or connection closed.
    exit_notice: Option<SharedString>,
    /// The program's current OSC 9;4 progress: state and percentage when known.
    progress: Option<(vt::ProgressState, Option<u8>)>,
    /// The text an input method is composing, shown until the platform commits it.
    ime_marked: Option<String>,
    /// When [`Self::check_exit`] next polls for the child's exit status after EOF.
    next_exit_check: Instant,
    /// The process currently in the terminal's foreground group (`bash`, `zsh`, `vim`),
    /// kept current from the kernel, as VS Code names a terminal tab after its process.
    /// The shell's OSC title does not change it.
    process_name: SharedString,
    /// Whether the foreground process currently runs with elevated privileges.
    elevated: bool,
    /// When [`PROCESS_POLL`] next re-reads the foreground process name.
    next_process_check: Instant,
    /// How many times the foreground process name was asked for: a name that lands
    /// after a newer request is dropped.
    process_requests: u64,
    /// The name the background read found, and the request it answers.
    process_reading: Arc<Mutex<ProcessReading>>,
    /// The name the user gave this terminal; it wins over the process name.
    user_title: Option<SharedString>,
    /// Whether this pane holds keyboard focus, per window.
    ///
    /// The same shell can be shown in two windows, and only the window with the keyboard has
    /// the focus: an unfocused pane draws a steady hollow cursor.
    focused: HashMap<WindowId, bool>,
    /// Whether the window is active, per window. A command that finishes while the user is
    /// in another application is unfocused even though the pane's focus handle still holds
    /// focus.
    window_active: HashMap<WindowId, bool>,
    /// What the pane's frames cost, for the profiler.
    stats: Stats,
    _focus_in: Subscription,
    _focus_out: Subscription,
    _activation: Subscription,
}

impl BasePanel for TerminalView {
    fn panel_name(&self) -> &'static str {
        "terminal"
    }
}

impl Panel for TerminalView {
    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.tab_title()
    }
}

impl EventEmitter<PanelEvent> for TerminalView {}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The window's identity: a pane shown in two windows keeps a state for each.
fn window_id(window: &Window) -> WindowId {
    window.window_handle().window_id()
}
