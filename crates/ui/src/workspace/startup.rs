//! What the window costs to open.
//!
//! The clock starts when `voidterm` starts and stops when the first frame is on
//! screen, so a slow start is a number in a log rather than a feeling. With
//! `VOIDTERM_STARTUP_PROBE=1` the app prints the breakdown and quits once the
//! window is up, which turns the start into something a benchmark can time.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant};

thread_local! {
    /// The clock of the window that is opening, when one is being measured.
    ///
    /// The window's phases are marked from wherever they happen, so the clock
    /// lives here rather than being carried through every call.
    static CLOCK: RefCell<Option<Rc<RefCell<Startup>>>> = const { RefCell::new(None) };
}

/// Put the clock where every phase can reach it.
pub(super) fn install(clock: Rc<RefCell<Startup>>) {
    CLOCK.with(|slot| *slot.borrow_mut() = Some(clock));
}

/// Mark a phase of the window that is opening.
pub(super) fn mark(label: &'static str) {
    CLOCK.with(|slot| {
        let clock = slot.borrow().clone();
        if let Some(clock) = clock {
            clock.borrow_mut().mark(label);
        }
    });
}

/// The variable that asks for the probe.
const PROBE: &str = "VOIDTERM_STARTUP_PROBE";

/// Whether the probe was asked for.
pub(super) fn probe_requested() -> bool {
    std::env::var_os(PROBE).is_some_and(|value| !value.is_empty())
}

/// The way the window came up, phase by phase.
pub(super) struct Startup {
    started: Instant,
    marks: Vec<(&'static str, Instant)>,
}

impl Startup {
    /// Start the clock at the moment the process started.
    pub(super) fn new(started: Instant) -> Self {
        Self {
            started,
            marks: Vec::new(),
        }
    }

    /// Note that a phase is done.
    pub(super) fn mark(&mut self, label: &'static str) {
        self.marks.push((label, Instant::now()));
    }

    /// How long the window has been on its way.
    pub(super) fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// The phases, and the time each of them took.
    pub(super) fn breakdown(&self) -> String {
        let mut out = String::new();
        let mut previous = self.started;
        for (label, at) in &self.marks {
            let _ = write!(
                out,
                "{label} {:.1} ms · ",
                at.duration_since(previous).as_secs_f64() * 1000.0
            );
            previous = *at;
        }
        out
    }
}
