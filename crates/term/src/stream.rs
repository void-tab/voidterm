//! A terminal wired to a byte stream instead of a PTY.
//!
//! [`StreamSession`] is the socket side of the session abstraction: accepted listener
//! connections hand it a pair of channels ([`net`]'s `ConnectionHandle`) and it drives one
//! [`vt::Terminal`] exactly as [`LocalSession`](crate::LocalSession) does for a child.
//! Output is parsed under the same per-frame budget; input is encoded with the same
//! [`KeyEncoder`] and queued to the peer. The outbox absorbs a writer that is briefly slow
//! instead of dropping keystrokes or blocking the UI thread.

use crossbeam_channel::{Receiver, Sender, TryRecvError, TrySendError};
use vt::{
    Effect, Size, Terminal, TerminalOptions,
    key::{KeyEncoder, KeyEvent},
};

use crate::capture::Capture;
use crate::marker_gate::MarkerGate;
use crate::pump::{Source, encode_key, pump};
use crate::wake::Wake;

/// Bytes of unsent input held before the session treats the peer as dead.
const OUTBOX_LIMIT: usize = 4 * 1024 * 1024;

/// Errors from a stream session.
#[derive(Debug, thiserror::Error)]
pub enum StreamError {
    #[error(transparent)]
    Vt(#[from] vt::VtError),
    #[error("the peer connection is closed")]
    Closed,
    #[error("the peer is not reading its input")]
    NotReading,
}

/// One terminal attached to a connected byte stream.
pub struct StreamSession {
    terminal: Terminal,
    encoder: KeyEncoder,
    from_peer: Receiver<Vec<u8>>,
    to_peer: Sender<Vec<u8>>,
    close: Sender<()>,
    /// Received output not yet parsed; reused across pumps.
    pending: Vec<u8>,
    /// Encoded input the peer has not accepted yet.
    outbox: Vec<u8>,
    key_bytes: Vec<u8>,
    /// Raw bytes received from the peer, for command ranges and markers.
    capture: Capture,
    /// A stream peer is not the local shell integration: no OSC 133 marker it sends is
    /// trusted without a local nonce, so the gate drops all of them.
    marker_gate: MarkerGate,
    /// Scratch for filtered stream output.
    filtered: Vec<u8>,
    /// Where resize requests for a multiplexed peer go, when there is one.
    resize_peer: Option<Sender<Size>>,
    /// The reader's wake handle, when the transport's reader supplies one.
    wake: Option<Wake>,
    closed: bool,
}

impl StreamSession {
    /// Attach a terminal of `size` to an accepted connection.
    ///
    /// `from_peer` carries normalized inbound bytes, `to_peer` receives outbound bytes,
    /// and `close` asks the listener to close the connection.
    pub fn new(
        from_peer: Receiver<Vec<u8>>,
        to_peer: Sender<Vec<u8>>,
        close: Sender<()>,
        size: Size,
        scrollback_lines: usize,
    ) -> Result<Self, StreamError> {
        Self::new_with_wake(from_peer, to_peer, close, size, scrollback_lines, None)
    }

    /// Attach a terminal to a stream whose reader signals `wake` when bytes arrive or
    /// the peer closes, so the UI parks instead of polling on the frame timer.
    pub fn new_with_wake(
        from_peer: Receiver<Vec<u8>>,
        to_peer: Sender<Vec<u8>>,
        close: Sender<()>,
        size: Size,
        scrollback_lines: usize,
        wake: Option<Wake>,
    ) -> Result<Self, StreamError> {
        let terminal = Terminal::new(TerminalOptions {
            size,
            scrollback_lines,
            ..TerminalOptions::default()
        })?;
        let encoder = KeyEncoder::new()?;
        Ok(Self {
            terminal,
            encoder,
            from_peer,
            to_peer,
            close,
            pending: Vec::new(),
            outbox: Vec::new(),
            key_bytes: Vec::new(),
            capture: Capture::new(),
            marker_gate: MarkerGate::default(),
            filtered: Vec::new(),
            resize_peer: None,
            wake,
            closed: false,
        })
    }

    /// The reader's wake handle, when the transport gave the session one.
    pub fn wake(&self) -> Option<Wake> {
        self.wake.clone()
    }

    /// Whether output is still waiting to be parsed after the last pump.
    pub fn buffered(&self) -> bool {
        !self.pending.is_empty() || !self.from_peer.is_empty()
    }

    /// Move pending peer output into the terminal and return the UI effects.
    pub fn pump(&mut self) -> Result<Vec<Effect>, StreamError> {
        let (effects, closed) = pump(&mut self.terminal, &mut self.pending, |pending| match self
            .from_peer
            .try_recv()
        {
            Ok(bytes) => {
                self.filtered.clear();
                self.marker_gate.filter(&bytes, &mut self.filtered);
                self.capture.push(&self.filtered);
                pending.extend_from_slice(&self.filtered);
                Source::Data
            }
            Err(TryRecvError::Empty) => Source::Empty,
            Err(TryRecvError::Disconnected) => Source::Closed,
        });
        if closed {
            self.closed = true;
        }
        let mut out = Vec::new();
        for effect in effects {
            match effect {
                Effect::WritePty(bytes) => self.queue(&bytes)?,
                other => out.push(other),
            }
        }
        self.flush();
        Ok(out)
    }

    /// Encode one key event and queue it to the peer.
    pub fn key(&mut self, event: &KeyEvent) -> Result<(), StreamError> {
        encode_key(
            &mut self.encoder,
            &self.terminal,
            &mut self.key_bytes,
            event,
        )?;
        if !self.key_bytes.is_empty() {
            let bytes = std::mem::take(&mut self.key_bytes);
            self.queue(&bytes)?;
            self.flush();
        }
        Ok(())
    }

    /// Encode `text` for pasting and queue it to the peer.
    pub fn paste(&mut self, text: &str) -> Result<(), StreamError> {
        let bytes = self.terminal.encode_paste(text)?;
        self.queue(&bytes)?;
        self.flush();
        Ok(())
    }

    /// Paste clipboard representations, using a Kitty paste event when the
    /// program enabled mode 5522 and bracketed text otherwise.
    ///
    /// Returns whether anything was queued.
    pub fn paste_clipboard(
        &mut self,
        contents: &[vt::ClipboardContent],
        allow_unsafe: bool,
    ) -> Result<bool, StreamError> {
        let Some(bytes) = self.terminal.clipboard_paste(
            contents,
            vt::ClipboardLocation::Standard,
            allow_unsafe,
        )?
        else {
            return Ok(false);
        };
        self.queue(&bytes)?;
        self.flush();
        Ok(true)
    }

    /// Write raw bytes to the peer, bypassing key and paste encoding.
    pub fn write_raw(&mut self, bytes: &[u8]) -> Result<(), StreamError> {
        self.queue(bytes)?;
        self.flush();
        Ok(())
    }

    /// Resize the terminal grid and forward the size to a multiplexed peer, when one
    /// supplied a resize channel.
    pub fn resize(&mut self, size: Size) -> Result<(), StreamError> {
        self.terminal.resize(size)?;
        if let Some(peer) = &self.resize_peer {
            let _ = peer.try_send(size);
        }
        Ok(())
    }

    /// Ask a multiplexed peer (the SSH agent) to resize its real PTY with this view.
    pub fn forward_resize_to(&mut self, peer: Sender<Size>) {
        self.resize_peer = Some(peer);
    }

    /// The raw stream window, for command ranges and markers.
    pub fn capture(&self) -> &Capture {
        &self.capture
    }

    /// The absolute stream offset already parsed into the terminal.
    pub fn parsed(&self) -> u64 {
        self.capture.total() - self.pending.len() as u64
    }

    /// The terminal to render.
    pub fn terminal(&self) -> &Terminal {
        &self.terminal
    }

    /// The terminal, for a call that mutates its C state directly.
    pub fn terminal_mut(&mut self) -> &mut Terminal {
        &mut self.terminal
    }

    /// A process name only exists for a local PTY.
    pub fn foreground_name(&self) -> Option<String> {
        None
    }

    /// Move the viewport over the scrollback.
    pub fn scroll(&mut self, viewport: vt::ScrollViewport) -> Result<(), vt::VtError> {
        self.terminal.scroll_viewport(viewport)
    }

    /// The geometry the terminal currently has.
    pub fn size(&self) -> Size {
        self.terminal.size()
    }

    /// Whether the peer closed the connection.
    pub fn closed(&self) -> bool {
        self.closed
    }

    /// A stream has no child process to reap.
    pub fn exit_status(&mut self) -> Option<std::process::ExitStatus> {
        None
    }

    /// Ask the listener to close the connection.
    pub fn kill(&mut self) {
        let _ = self.close.try_send(());
    }

    fn queue(&mut self, bytes: &[u8]) -> Result<(), StreamError> {
        if self.closed {
            return Err(StreamError::Closed);
        }
        if self.outbox.len() + bytes.len() > OUTBOX_LIMIT {
            return Err(StreamError::NotReading);
        }
        self.outbox.extend_from_slice(bytes);
        Ok(())
    }

    /// Hand the outbox to the writer. A full channel keeps it for the next pump.
    fn flush(&mut self) {
        if self.outbox.is_empty() || self.closed {
            return;
        }
        let bytes = std::mem::take(&mut self.outbox);
        match self.to_peer.try_send(bytes) {
            Ok(()) => {}
            Err(TrySendError::Full(bytes)) => self.outbox = bytes,
            Err(TrySendError::Disconnected(_)) => self.closed = true,
        }
    }
}

impl Drop for StreamSession {
    fn drop(&mut self) {
        let _ = self.close.try_send(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::bounded;

    /// The session, the channel the peer reads from, the channel it writes to,
    /// and the close channel.
    type SessionParts = (
        StreamSession,
        Sender<Vec<u8>>,
        Receiver<Vec<u8>>,
        Sender<()>,
        Receiver<()>,
    );

    fn session() -> SessionParts {
        let (from_tx, from_rx) = bounded(8);
        let (to_tx, to_rx) = bounded(8);
        let (close_tx, close_rx) = bounded(1);
        let session = StreamSession::new(
            from_rx,
            to_tx,
            close_tx.clone(),
            Size::new(80, 24, 8, 16),
            100,
        )
        .expect("stream session");
        (session, from_tx, to_rx, close_tx, close_rx)
    }

    fn screen(session: &StreamSession) -> String {
        String::from_utf8(
            session
                .terminal()
                .format(vt::Format::Plain)
                .expect("format"),
        )
        .expect("utf8")
    }

    #[test]
    fn renders_peer_output() {
        let (mut session, from_tx, _to_rx, _close_tx, _close_rx) = session();
        from_tx.send(b"hello\r\n".to_vec()).expect("send");
        session.pump().expect("pump");
        assert!(screen(&session).contains("hello"));
    }

    #[test]
    fn input_reaches_the_peer() {
        let (mut session, _from_tx, to_rx, _close_tx, _close_rx) = session();
        session.write_raw(b"id\n").expect("write");
        assert_eq!(to_rx.try_recv().expect("bytes"), b"id\n");
    }

    #[test]
    fn peer_disconnect_closes_the_session() {
        let (mut session, from_tx, _to_rx, _close_tx, _close_rx) = session();
        drop(from_tx);
        session.pump().expect("pump");
        assert!(session.closed());
    }

    #[test]
    fn closing_the_session_asks_the_listener() {
        let (mut session, _from_tx, _to_rx, _close_tx, close_rx) = session();
        session.kill();
        assert!(close_rx.try_recv().is_ok());
    }
}
