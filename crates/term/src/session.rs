//! One [`vt::Terminal`] wired to one [`Pty`]: everything a UI needs to run a local shell.
//!
//! The UI owns a [`LocalSession`] and drives it once per frame:
//!
//! 1. call [`LocalSession::pump`] to move pending PTY output into the terminal; it returns
//!    the effects the UI must handle (bell, title, clipboard denials, ...), having already
//!    answered protocol queries on the PTY;
//! 2. render [`LocalSession::terminal`];
//! 3. forward input through [`LocalSession::key`] and [`LocalSession::paste`], which are
//!    the only paths that write to the child;
//! 4. forward a window resize through [`LocalSession::resize`], which updates the terminal
//!    first and then sends `TIOCSWINSZ` so the kernel delivers `SIGWINCH`.
//!
//! The session stops moving data once [`LocalSession::closed`] is set; the child's status
//! is then available from [`LocalSession::exit_status`].

use std::{io, io::ErrorKind, process::ExitStatus};

use crossbeam_channel::{Receiver, TryRecvError};
use vt::{
    ClipboardContent, ClipboardLocation, Effect, Size, Terminal, TerminalOptions,
    key::{KeyEncoder, KeyEvent},
};

use crate::{
    capture::Capture,
    marker_gate::MarkerGate,
    pty::{Pty, PtyError, PtyEvent},
    pump::{Source, encode_key, pump},
    stream::{StreamError, StreamSession},
    wake::Wake,
};

/// A PTY child started ahead of its terminal facade.
///
/// The child process and its reader thread are created here, off the UI thread; the VT
/// terminal that parses its output is attached later by [`PreparedSession::attach`] on
/// the thread that will drive it. The facade is `!Send`, this half is `Send`.
pub struct PreparedSession {
    pty: Pty,
    size: Size,
    scrollback_lines: usize,
}

impl PreparedSession {
    /// Start `shell` in `cwd` with extra environment variables on a new PTY.
    pub fn spawn_in_env(
        shell: &str,
        cwd: Option<&std::path::Path>,
        env: &[(String, String)],
        size: Size,
        scrollback_lines: usize,
    ) -> Result<Self, PtyError> {
        Ok(Self {
            pty: spawn_pty(shell, cwd, env, size)?,
            size,
            scrollback_lines,
        })
    }

    /// Attach the terminal facade to the already running child.
    pub fn attach(self) -> Result<LocalSession, PtyError> {
        LocalSession::from_pty(self.pty, self.size, self.scrollback_lines)
    }
}

/// Environment variables that let untrusted project/session data execute code during shell
/// startup or dynamic linking. They are never accepted from project or restored-session
/// environments.
pub fn is_unsafe_env_key(key: &str) -> bool {
    matches!(
        key,
        "HOME"
            | "ZDOTDIR"
            | "BASH_ENV"
            | "ENV"
            | "PROMPT_COMMAND"
            | "PS1"
            | "PS2"
            | "PS3"
            | "PS4"
            | "SHELLOPTS"
            | "BASHOPTS"
            | "IFS"
            | "LD_PRELOAD"
            | "LD_LIBRARY_PATH"
            | "LD_AUDIT"
    ) || key.starts_with("BASH_FUNC_")
}

fn spawn_pty(
    shell: &str,
    cwd: Option<&std::path::Path>,
    env: &[(String, String)],
    size: Size,
) -> Result<Pty, PtyError> {
    let mut command = std::process::Command::new(shell);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    for (key, value) in env {
        if is_unsafe_env_key(key) {
            continue;
        }
        command.env(key, value);
    }
    // The integration's own environment (ZDOTDIR, its wrapper) is applied last so project
    // or session overrides can never redirect its startup files.
    let nonce = crate::integration::configure(&mut command, shell);
    Pty::spawn_command_with_nonce(command, size, nonce)
}

/// A terminal and the local PTY child it is attached to.
///
/// `!Send`: the [`vt::Terminal`] belongs to the thread that created it.
pub struct LocalSession {
    pty: Pty,
    terminal: Terminal,
    encoder: KeyEncoder,
    events: Receiver<PtyEvent>,
    key_bytes: Vec<u8>,
    /// Received output not yet parsed; reused across pumps.
    pending: Vec<u8>,
    /// Scratch for filtered output, reused across pumps.
    filtered: Vec<u8>,
    /// Input and protocol replies the writer queue was too full to take yet.
    ///
    /// The child is not reading its input while it is blocked writing output; dropping
    /// a keystroke or a query reply then would leave the program waiting forever for
    /// an answer. Bytes are retried from the next pump, in order.
    outbox: Vec<u8>,
    /// Drops OSC 133 markers from programs that are not the shell.
    marker_gate: MarkerGate,
    /// The program's raw bytes, kept as they were produced.
    capture: Capture,
    closed: bool,
    exit_status: Option<ExitStatus>,
}

impl LocalSession {
    /// Spawn `shell` on a new PTY and attach a terminal of `size` to it.
    ///
    /// `scrollback_lines` is the terminal's history cap; the byte cap stays at the
    /// facade's default.
    pub fn spawn(shell: &str, size: Size, scrollback_lines: usize) -> Result<Self, PtyError> {
        Self::spawn_in(shell, None, size, scrollback_lines)
    }

    /// Spawn `shell` in `cwd` on a new PTY and attach a terminal of `size` to it.
    pub fn spawn_in(
        shell: &str,
        cwd: Option<&std::path::Path>,
        size: Size,
        scrollback_lines: usize,
    ) -> Result<Self, PtyError> {
        Self::spawn_in_env(shell, cwd, &[], size, scrollback_lines)
    }

    /// Spawn `shell` in `cwd` with extra environment variables on a new PTY.
    pub fn spawn_in_env(
        shell: &str,
        cwd: Option<&std::path::Path>,
        env: &[(String, String)],
        size: Size,
        scrollback_lines: usize,
    ) -> Result<Self, PtyError> {
        let pty = spawn_pty(shell, cwd, env, size)?;
        Self::from_pty(pty, size, scrollback_lines)
    }

    /// Spawn an already configured command on a new PTY and attach a terminal of `size`.
    ///
    /// Remote sessions use this to run an `ssh` client on a real local PTY, so the remote
    /// side gets a terminal from `sshd` and resize/signal handling stays the kernel's job.
    pub fn spawn_command(
        command: std::process::Command,
        size: Size,
        scrollback_lines: usize,
    ) -> Result<Self, PtyError> {
        let pty = Pty::spawn_command(command, size)?;
        Self::from_pty(pty, size, scrollback_lines)
    }

    /// Spawn an already configured command with the marker nonce its shell integration
    /// carries. Without a nonce no OSC 133 marker is trusted.
    #[cfg(test)]
    pub(crate) fn spawn_command_with_nonce(
        command: std::process::Command,
        size: Size,
        scrollback_lines: usize,
        nonce: Option<String>,
    ) -> Result<Self, PtyError> {
        let pty = Pty::spawn_command_with_nonce(command, size, nonce)?;
        Self::from_pty(pty, size, scrollback_lines)
    }

    fn from_pty(pty: Pty, size: Size, scrollback_lines: usize) -> Result<Self, PtyError> {
        let events = pty.events();
        let terminal = Terminal::new(TerminalOptions {
            size,
            scrollback_lines,
            ..TerminalOptions::default()
        })?;
        let encoder = KeyEncoder::new()?;
        let marker_nonce = pty.marker_nonce().map(str::to_owned);
        Ok(Self {
            pty,
            terminal,
            encoder,
            events,
            key_bytes: Vec::new(),
            pending: Vec::new(),
            filtered: Vec::new(),
            outbox: Vec::new(),
            marker_gate: MarkerGate::new(marker_nonce),
            capture: Capture::new(),
            closed: false,
            exit_status: None,
        })
    }

    /// Move pending PTY output into the terminal and return the effects the UI handles.
    ///
    /// One call parses at most 4 ms of CPU time (or 8 MiB, whichever comes first), so a
    /// flooding child cannot stall a frame; the rest stays queued and the reader parks
    /// when the channel fills. Messages are coalesced into 8 KiB writes, so
    /// a line-per-write program is not slowed down by per-message overhead.
    /// `Effect::WritePty` replies are written straight back to the child; every other
    /// effect is returned, oldest first.
    pub fn pump(&mut self) -> Result<Vec<Effect>, PtyError> {
        self.flush_outbox();
        let (effects, closed) = pump(&mut self.terminal, &mut self.pending, |pending| {
            match self.events.try_recv() {
                Ok(PtyEvent::Data(bytes)) => {
                    // A program may emit OSC 133 for its own bookkeeping; only markers
                    // carrying this session's unguessable shell-integration nonce are
                    // forwarded to the capture and terminal.
                    self.filtered.clear();
                    self.marker_gate.filter(&bytes, &mut self.filtered);
                    self.capture.push(&self.filtered);
                    pending.extend_from_slice(&self.filtered);
                    Source::Data
                }
                Ok(PtyEvent::Closed) => Source::Closed,
                Err(TryRecvError::Empty) => Source::Empty,
                Err(TryRecvError::Disconnected) => Source::Closed,
            }
        });
        if closed {
            self.closed = true;
        }
        let mut effects = effects.into_iter();
        let mut out = Vec::new();
        for effect in effects.by_ref() {
            match effect {
                Effect::WritePty(bytes) => {
                    if let Err(error) = self.queue_write(&bytes) {
                        tracing::debug!(%error, "terminal: reply write failed");
                    }
                }
                other => out.push(other),
            }
        }
        Ok(out)
    }

    /// Try to hand queued input and replies to the child.
    fn flush_outbox(&mut self) {
        if self.outbox.is_empty() {
            return;
        }
        match self.pty.write(&self.outbox) {
            Ok(()) => self.outbox.clear(),
            Err(error) if error_is_would_block(&error) => {}
            Err(error) => {
                tracing::debug!(%error, "terminal: outbox flush failed");
                self.outbox.clear();
            }
        }
    }

    /// Write bytes now, or queue them for the next pump when the writer is full.
    ///
    /// A full writer queue means the child is not reading its input yet, which happens
    /// while it is blocked writing output. Keeping the bytes preserves keystrokes and
    /// protocol replies across that backpressure; the queue is bounded so a program
    /// that never reads cannot grow memory without limit.
    fn queue_write(&mut self, bytes: &[u8]) -> Result<(), PtyError> {
        const OUTBOX_LIMIT: usize = 4 * 1024 * 1024;
        if bytes.is_empty() {
            return Ok(());
        }
        self.flush_outbox();
        if self.outbox.is_empty() {
            match self.pty.write(bytes) {
                Ok(()) => return Ok(()),
                Err(error) if error_is_would_block(&error) => {}
                Err(error) => return Err(error),
            }
        }
        if self.outbox.len() + bytes.len() > OUTBOX_LIMIT {
            return Err(PtyError::Io(io::Error::new(
                ErrorKind::WouldBlock,
                "the program is not reading input",
            )));
        }
        self.outbox.extend_from_slice(bytes);
        Ok(())
    }

    /// Encode one key event and write it to the child.
    ///
    /// This is the single input choke point for keys: the encoder is refreshed from the
    /// terminal first, so DECCKM, the Kitty keyboard protocol, modifyOtherKeys and
    /// consumed modifiers are current.
    pub fn key(&mut self, event: &KeyEvent) -> Result<(), PtyError> {
        encode_key(
            &mut self.encoder,
            &self.terminal,
            &mut self.key_bytes,
            event,
        )?;
        if !self.key_bytes.is_empty() {
            let bytes = std::mem::take(&mut self.key_bytes);
            let result = self.queue_write(&bytes);
            self.key_bytes = bytes;
            result?;
        }
        Ok(())
    }

    /// Encode `text` for pasting (bracketed paste included) and write it to the child.
    pub fn paste(&mut self, text: &str) -> Result<(), PtyError> {
        let bytes = self.terminal.encode_paste(text)?;
        self.queue_write(&bytes)
    }

    /// Paste clipboard representations, using a Kitty paste event when the
    /// program enabled mode 5522 and bracketed text otherwise.
    ///
    /// Returns whether anything was written.
    pub fn paste_clipboard(
        &mut self,
        contents: &[ClipboardContent],
        allow_unsafe: bool,
    ) -> Result<bool, PtyError> {
        let Some(bytes) =
            self.terminal
                .clipboard_paste(contents, ClipboardLocation::Standard, allow_unsafe)?
        else {
            return Ok(false);
        };
        self.queue_write(&bytes)?;
        Ok(true)
    }

    /// Write raw bytes to the child, bypassing key and paste encoding.
    ///
    /// Recipes and RPC automation send their command lines through here; the caller is
    /// responsible for the actor label.
    pub fn write_raw(&mut self, bytes: &[u8]) -> Result<(), PtyError> {
        self.queue_write(bytes)
    }

    /// Resize the terminal grid, then the PTY (which makes the kernel send `SIGWINCH`).
    pub fn resize(&mut self, size: Size) -> Result<(), PtyError> {
        self.terminal.resize(size)?;
        self.pty.resize(size)
    }

    /// A handle the PTY reader signals when output arrives or the child closes.
    pub fn wake(&self) -> Wake {
        self.pty.wake()
    }

    /// Whether output is still waiting to be parsed after the last pump.
    ///
    /// True when a pump stopped at its time or byte budget, or when bytes arrived
    /// since: the UI pumps again without waiting for the reader.
    pub fn buffered(&self) -> bool {
        !self.pending.is_empty() || !self.events.is_empty() || !self.outbox.is_empty()
    }

    /// The terminal to render.
    pub fn terminal(&self) -> &Terminal {
        &self.terminal
    }

    /// The terminal, for a call that mutates its C state directly (graphics
    /// animation) rather than through the session's own methods.
    pub fn terminal_mut(&mut self) -> &mut Terminal {
        &mut self.terminal
    }

    /// The raw bytes the program produced, and the command ranges inside them.
    pub fn capture(&self) -> &Capture {
        &self.capture
    }

    /// The absolute stream offset already parsed into the terminal.
    ///
    /// The capture sees bytes before the terminal parses them, so a marker's byte
    /// offset is only an anchor once this position has reached it.
    pub fn parsed(&self) -> u64 {
        self.capture.total() - self.pending.len() as u64
    }

    /// The name of the process currently in the terminal's foreground group.
    pub fn foreground_name(&self) -> Option<String> {
        self.pty.foreground_name()
    }

    /// The group of processes the terminal hands input to.
    pub fn foreground_pgid(&self) -> Option<u32> {
        self.pty.foreground_pgid()
    }

    /// Move the viewport over the scrollback.
    pub fn scroll(&mut self, viewport: vt::ScrollViewport) -> Result<(), vt::VtError> {
        self.terminal.scroll_viewport(viewport)
    }

    /// The geometry the terminal and the child currently have.
    pub fn size(&self) -> Size {
        self.terminal.size()
    }

    /// Whether the child closed the terminal (EOF or hangup).
    pub fn closed(&self) -> bool {
        self.closed
    }

    /// The child's exit status once it has exited, polled on each call.
    pub fn exit_status(&mut self) -> Option<ExitStatus> {
        if self.exit_status.is_none() {
            self.exit_status = self.pty.child();
        }
        self.exit_status
    }

    /// Whether a foreground job other than the shell owns the terminal.
    pub fn has_running_job(&self) -> bool {
        matches!(self.pty.foreground_pgid(), Some(pgid) if pgid > 1 && pgid != self.pty.shell_pgid())
    }

    /// `SIGKILL` the child.
    pub fn kill(&mut self) {
        self.pty.kill();
    }
}

/// One terminal session: a local PTY child or an accepted socket stream.
///
/// The view layer drives either kind through this enum, so a reverse shell and a local
/// shell share rendering, selection, keybindings, and scrolling.
pub enum Session {
    Local(LocalSession),
    Stream(StreamSession),
}

/// Whether a PTY write failed only because the writer queue has no room right now.
fn error_is_would_block(error: &PtyError) -> bool {
    matches!(error, PtyError::Io(io) if io.kind() == ErrorKind::WouldBlock)
}

/// Errors from either session kind.
#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error(transparent)]
    Pty(#[from] PtyError),
    #[error(transparent)]
    Stream(#[from] StreamError),
    #[error(transparent)]
    Vt(#[from] vt::VtError),
}

impl Session {
    /// Wrap a local PTY session.
    pub fn local(session: LocalSession) -> Self {
        Self::Local(session)
    }

    /// Wrap an accepted connection.
    pub fn stream(session: StreamSession) -> Self {
        Self::Stream(session)
    }

    /// Move pending output into the terminal and return the UI effects.
    pub fn pump(&mut self) -> Result<Vec<Effect>, SessionError> {
        match self {
            Self::Local(session) => Ok(session.pump()?),
            Self::Stream(session) => Ok(session.pump()?),
        }
    }

    /// The wake handle the session's reader signals, when it has one.
    ///
    /// A local PTY wakes the UI as soon as output arrives; a multiplexed agent stream
    /// carries a wake supplied by its reader. A plain socket stream has none, so the
    /// caller keeps polling on its timer.
    pub fn wake(&self) -> Option<Wake> {
        match self {
            Self::Local(session) => Some(session.wake()),
            Self::Stream(session) => session.wake(),
        }
    }

    /// Whether output is still waiting to be parsed after the last pump.
    pub fn buffered(&self) -> bool {
        match self {
            Self::Local(session) => session.buffered(),
            Self::Stream(session) => session.buffered(),
        }
    }

    /// The raw stream window, for either session kind.
    pub fn capture(&self) -> Option<&Capture> {
        match self {
            Self::Local(session) => Some(session.capture()),
            Self::Stream(session) => Some(session.capture()),
        }
    }

    /// The absolute stream offset already parsed into the terminal.
    pub fn parsed(&self) -> Option<u64> {
        match self {
            Self::Local(session) => Some(session.parsed()),
            Self::Stream(session) => Some(session.parsed()),
        }
    }

    /// Encode one key event and send it to the child or peer.
    pub fn key(&mut self, event: &KeyEvent) -> Result<(), SessionError> {
        match self {
            Self::Local(session) => Ok(session.key(event)?),
            Self::Stream(session) => Ok(session.key(event)?),
        }
    }

    /// Encode text for pasting and send it.
    pub fn paste(&mut self, text: &str) -> Result<(), SessionError> {
        match self {
            Self::Local(session) => Ok(session.paste(text)?),
            Self::Stream(session) => Ok(session.paste(text)?),
        }
    }

    /// Paste clipboard representations and report whether anything was sent.
    pub fn paste_clipboard(
        &mut self,
        contents: &[ClipboardContent],
        allow_unsafe: bool,
    ) -> Result<bool, SessionError> {
        match self {
            Self::Local(session) => Ok(session.paste_clipboard(contents, allow_unsafe)?),
            Self::Stream(session) => Ok(session.paste_clipboard(contents, allow_unsafe)?),
        }
    }

    /// Write raw bytes, bypassing key and paste encoding.
    pub fn write_raw(&mut self, bytes: &[u8]) -> Result<(), SessionError> {
        match self {
            Self::Local(session) => Ok(session.write_raw(bytes)?),
            Self::Stream(session) => Ok(session.write_raw(bytes)?),
        }
    }

    /// Resize the terminal grid.
    pub fn resize(&mut self, size: Size) -> Result<(), SessionError> {
        match self {
            Self::Local(session) => Ok(session.resize(size)?),
            Self::Stream(session) => Ok(session.resize(size)?),
        }
    }

    /// The terminal to render.
    pub fn terminal(&self) -> &Terminal {
        match self {
            Self::Local(session) => session.terminal(),
            Self::Stream(session) => session.terminal(),
        }
    }

    /// The terminal, for a call that mutates its C state directly.
    pub fn terminal_mut(&mut self) -> &mut Terminal {
        match self {
            Self::Local(session) => session.terminal_mut(),
            Self::Stream(session) => session.terminal_mut(),
        }
    }

    /// The foreground process name, for a local session only.
    pub fn foreground_name(&self) -> Option<String> {
        match self {
            Self::Local(session) => session.foreground_name(),
            Self::Stream(session) => session.foreground_name(),
        }
    }

    /// Whether a foreground job other than the shell owns the terminal.
    pub fn has_running_job(&self) -> bool {
        match self {
            Self::Local(session) => session.has_running_job(),
            Self::Stream(_) => false,
        }
    }

    /// The foreground process group, for a local session only.
    ///
    /// A stream has no local process to ask about.
    pub fn foreground_pgid(&self) -> Option<u32> {
        match self {
            Self::Local(session) => session.foreground_pgid(),
            Self::Stream(_) => None,
        }
    }

    /// Move the viewport over the scrollback.
    pub fn scroll(&mut self, viewport: vt::ScrollViewport) -> Result<(), vt::VtError> {
        match self {
            Self::Local(session) => session.scroll(viewport),
            Self::Stream(session) => session.scroll(viewport),
        }
    }

    /// The geometry the terminal currently has.
    pub fn size(&self) -> Size {
        match self {
            Self::Local(session) => session.size(),
            Self::Stream(session) => session.size(),
        }
    }

    /// Whether the child or peer closed the session.
    pub fn closed(&self) -> bool {
        match self {
            Self::Local(session) => session.closed(),
            Self::Stream(session) => session.closed(),
        }
    }

    /// The child's exit status, for a local session only.
    pub fn exit_status(&mut self) -> Option<ExitStatus> {
        match self {
            Self::Local(session) => session.exit_status(),
            Self::Stream(session) => session.exit_status(),
        }
    }

    /// Kill the child or ask the listener to close the connection.
    pub fn kill(&mut self) {
        match self {
            Self::Local(session) => session.kill(),
            Self::Stream(session) => session.kill(),
        }
    }
}
