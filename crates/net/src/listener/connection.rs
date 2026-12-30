use std::{
    io::{ErrorKind, Read, Write},
    net::{Shutdown, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, SendTimeoutError, Sender, select};

use super::*;
use crate::wire::Normalizer;

pub(super) struct ConnectionControl {
    pub(super) id: ConnectionId,
    pub(super) shutdown: AtomicBool,
    pub(super) closed: AtomicBool,
    reason: Mutex<Option<String>>,
    pub(super) close_tx: Sender<()>,
    last_activity: Mutex<Instant>,
}

impl ConnectionControl {
    pub(super) fn new(id: ConnectionId, close_tx: Sender<()>) -> Self {
        Self {
            id,
            shutdown: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            reason: Mutex::new(None),
            close_tx,
            last_activity: Mutex::new(Instant::now()),
        }
    }

    pub(super) fn request_close(&self, reason: impl Into<String>) {
        {
            let mut slot = self
                .reason
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if slot.is_none() {
                *slot = Some(reason.into());
            }
        }
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = self.close_tx.try_send(());
    }

    fn is_shutdown(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }

    fn note_activity(&self) {
        let mut last = self
            .last_activity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *last = Instant::now();
    }

    fn idle_for(&self) -> Duration {
        self.last_activity
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .elapsed()
    }

    fn reason(&self) -> Option<String> {
        self.reason
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }
}

pub(super) fn reader_loop(
    inner: Arc<Inner>,
    control: Arc<ConnectionControl>,
    mut stream: TcpStream,
    mut normalizer: Normalizer,
    from_peer: Sender<Vec<u8>>,
    close_rx: Receiver<()>,
    idle_timeout: Option<Duration>,
) {
    let mut buffer = [0u8; READ_BUFFER];

    loop {
        if control.is_shutdown() {
            break;
        }
        if close_rx.try_recv().is_ok() {
            control.request_close("closed");
            break;
        }
        if idle_expired(&control, idle_timeout) {
            control.request_close("idle timeout");
            break;
        }

        match stream.read(&mut buffer) {
            Ok(0) => {
                control.request_close("peer closed");
                break;
            }
            Ok(read) => {
                control.note_activity();
                let mut out = Vec::with_capacity(read + 8);
                normalizer.push(&buffer[..read], &mut out);
                if !out.is_empty() && !deliver(&from_peer, out, &control) {
                    break;
                }
            }
            Err(err) if is_retryable(&err) => {}
            Err(err) => {
                control.request_close(format!("read error: {err}"));
                break;
            }
        }
    }

    finish(&inner, &control, &stream, "connection closed");
}

pub(super) fn writer_loop(
    inner: Arc<Inner>,
    control: Arc<ConnectionControl>,
    mut stream: TcpStream,
    to_peer: Receiver<Vec<u8>>,
    close_rx: Receiver<()>,
    idle_timeout: Option<Duration>,
) {
    loop {
        if control.is_shutdown() {
            break;
        }
        if idle_expired(&control, idle_timeout) {
            control.request_close("idle timeout");
            break;
        }

        select! {
            recv(close_rx) -> _ => {
                control.request_close("closed");
                break;
            }
            recv(to_peer) -> message => {
                match message {
                    Ok(bytes) => {
                        if !write_message(&mut stream, &bytes, &control, idle_timeout) {
                            break;
                        }
                    }
                    Err(_) => {
                        control.request_close("consumer dropped");
                        break;
                    }
                }
            }
            default(IO_POLL) => {}
        }
    }

    finish(&inner, &control, &stream, "connection closed");
}

fn idle_expired(control: &ConnectionControl, idle_timeout: Option<Duration>) -> bool {
    idle_timeout.is_some_and(|timeout| control.idle_for() >= timeout)
}

fn is_retryable(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
    )
}

/// Hand one normalized chunk to the consumer, waiting out a full channel so a slow UI
/// applies backpressure instead of losing bytes. A close request abandons the chunk.
fn deliver(from_peer: &Sender<Vec<u8>>, mut bytes: Vec<u8>, control: &ConnectionControl) -> bool {
    loop {
        if control.is_shutdown() {
            return false;
        }
        match from_peer.send_timeout(bytes, IO_POLL) {
            Ok(()) => return true,
            Err(SendTimeoutError::Timeout(returned)) => bytes = returned,
            Err(SendTimeoutError::Disconnected(_)) => {
                control.request_close("consumer dropped");
                return false;
            }
        }
    }
}

/// Write one outbound message completely, retrying short writes and timeouts.
fn write_message(
    stream: &mut TcpStream,
    bytes: &[u8],
    control: &ConnectionControl,
    idle_timeout: Option<Duration>,
) -> bool {
    let mut offset = 0;
    while offset < bytes.len() {
        if control.is_shutdown() {
            return false;
        }
        if idle_expired(control, idle_timeout) {
            control.request_close("idle timeout");
            return false;
        }

        match stream.write(&bytes[offset..]) {
            Ok(0) => {
                control.request_close("write failed: no progress");
                return false;
            }
            Ok(written) => {
                offset += written;
                control.note_activity();
            }
            Err(err) if is_retryable(&err) => {}
            Err(err) => {
                control.request_close(format!("write error: {err}"));
                return false;
            }
        }
    }
    true
}

fn finish(inner: &Inner, control: &ConnectionControl, stream: &TcpStream, fallback: &str) {
    control.shutdown.store(true, Ordering::SeqCst);
    let _ = stream.shutdown(Shutdown::Both);
    let _ = control.close_tx.try_send(());

    if control.closed.swap(true, Ordering::SeqCst) {
        return;
    }

    let reason = control.reason().unwrap_or_else(|| fallback.to_string());
    inner.remove_connection(control.id);
    inner.emit(NetEvent::Closed {
        connection: control.id,
        reason,
    });
}
