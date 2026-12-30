//! The per-frame pump budget shared by local PTY and stream sessions.
//!
//! Both sessions move whatever output is buffered into their terminal in bounded batches,
//! checking the clock between batches so a flooding child or peer cannot stall the UI thread.

use std::time::{Duration, Instant};

use vt::Effect;
use vt::Terminal;
use vt::key::{KeyEncoder, KeyEvent};

/// Bytes fed to the terminal per pump batch.
pub(crate) const PUMP_BATCH: usize = 8 * 1024;

/// Thread CPU time one pump may spend parsing output.
///
/// Measuring the thread's own CPU time rather than wall-clock time matters when the
/// machine is saturated: a wall-clock budget expires while the thread is preempted,
/// so a starved UI thread would parse almost nothing per scheduling turn and the
/// child would stall on a full PTY. CPU time only advances while this thread runs.
pub(crate) const PUMP_TIME: Duration = Duration::from_millis(4);

/// Bytes one pump may parse before yielding.
pub(crate) const PUMP_BYTES: usize = 8 * 1024 * 1024;

/// The thread's CPU time since an arbitrary origin, when the platform provides it.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)] // `clock_gettime` has no safe wrapper for CLOCK_THREAD_CPUTIME_ID
fn cpu_time() -> Option<Duration> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid out-pointer for `clock_gettime`.
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) } != 0 {
        return None;
    }
    Some(Duration::new(
        u64::try_from(ts.tv_sec).ok()?,
        u32::try_from(ts.tv_nsec).ok()?,
    ))
}

#[cfg(not(target_os = "linux"))]
fn cpu_time() -> Option<Duration> {
    None
}

/// When one pump's parsing budget runs out.
enum PumpDeadline {
    Cpu(Duration),
    Wall(Instant),
}

impl PumpDeadline {
    fn start(limit: Duration) -> Self {
        match cpu_time() {
            Some(now) => Self::Cpu(now.saturating_add(limit)),
            None => Self::Wall(Instant::now() + limit),
        }
    }

    fn expired(&self) -> bool {
        match self {
            Self::Cpu(deadline) => cpu_time().is_none_or(|now| now >= *deadline),
            Self::Wall(deadline) => Instant::now() >= *deadline,
        }
    }
}

/// What the session's input source had when the pump asked for more.
pub(crate) enum Source {
    /// Data was appended to the pending buffer.
    Data,
    /// Nothing is waiting right now.
    Empty,
    /// The child exited or the peer disconnected.
    Closed,
}

/// Parse pending output under the shared per-frame time and byte budget.
///
/// `pull` receives the pending buffer and moves one message into it (and into the
/// session's capture) when one is available. Returns the terminal's effects and whether the
/// source closed.
pub(crate) fn pump(
    terminal: &mut Terminal,
    pending: &mut Vec<u8>,
    mut pull: impl FnMut(&mut Vec<u8>) -> Source,
) -> (Vec<Effect>, bool) {
    let deadline = PumpDeadline::start(PUMP_TIME);
    let mut budget = PUMP_BYTES;
    let mut out_of_time = false;
    // Offset of the first byte not yet fed to the terminal. Bytes before it are drained
    // once the loop ends, so receive and parse share one buffer.
    let mut parsed = 0usize;
    let mut closed = false;
    while budget > 0 && !out_of_time {
        // Parse what is buffered in bounded batches, checking the clock between them:
        // the overshoot past the deadline is bounded by one batch, and the byte budget caps
        // each batch as well.
        while budget > 0 && pending.len() - parsed >= PUMP_BATCH {
            let take = PUMP_BATCH.min(budget);
            terminal.write(&pending[parsed..parsed + take]);
            parsed += take;
            budget -= take;
            if deadline.expired() {
                out_of_time = true;
                break;
            }
        }
        if budget == 0 || out_of_time {
            break;
        }
        match pull(pending) {
            Source::Data => {}
            Source::Empty => break,
            Source::Closed => {
                closed = true;
                break;
            }
        }
    }
    if parsed > 0 {
        pending.drain(..parsed);
    }
    // A trailing partial batch is parsed now because it may end a query the program is
    // waiting on. After the deadline only one bounded batch goes out; the rest stays
    // buffered for the next pump instead of stalling this frame.
    if !pending.is_empty() {
        let take = pending.len().min(PUMP_BATCH).min(budget);
        if take > 0 {
            terminal.write(&pending[..take]);
            pending.drain(..take);
        }
    }
    (terminal.take_effects(), closed)
}

/// Encode one key event into `scratch` using the terminal's current keyboard modes.
pub(crate) fn encode_key(
    encoder: &mut KeyEncoder,
    terminal: &Terminal,
    scratch: &mut Vec<u8>,
    event: &KeyEvent,
) -> Result<(), vt::VtError> {
    encoder.set_from_terminal(terminal)?;
    scratch.clear();
    encoder.encode(event, scratch)?;
    Ok(())
}
