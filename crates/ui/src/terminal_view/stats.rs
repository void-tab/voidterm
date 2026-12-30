//! What a pane costs per frame.
//!
//! The pane is the app's hot path: the pump parses what the child wrote, and the
//! rebuild turns the grid into the frame the window paints. These numbers say which
//! of the two a slow moment came from. `VOIDTERM_STATS=1` turns them on.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// The variable that asks for the numbers.
const STATS: &str = "VOIDTERM_STATS";

/// How often the pane reports what it cost.
const REPORT: Duration = Duration::from_secs(2);

/// Whether the pane should report what it costs.
static ENABLED: LazyLock<bool> = LazyLock::new(|| std::env::var_os(STATS).is_some());

/// Whether the pane should report what it costs.
pub(super) fn enabled() -> bool {
    *ENABLED
}

/// The cost of a pane's frames since the last report.
#[derive(Debug)]
pub(super) struct Stats {
    pumps: u64,
    pump_total: Duration,
    pump_max: Duration,
    rebuilds: u64,
    rebuild_total: Duration,
    rebuild_max: Duration,
    paints: u64,
    paint_total: Duration,
    paint_max: Duration,
    cells: u64,
    since: Instant,
}

impl Stats {
    /// A pane that has cost nothing yet.
    pub(super) fn new() -> Self {
        Self {
            pumps: 0,
            pump_total: Duration::ZERO,
            pump_max: Duration::ZERO,
            rebuilds: 0,
            rebuild_total: Duration::ZERO,
            rebuild_max: Duration::ZERO,
            paints: 0,
            paint_total: Duration::ZERO,
            paint_max: Duration::ZERO,
            cells: 0,
            since: Instant::now(),
        }
    }

    /// What one pump of the PTY cost.
    pub(super) fn pump(&mut self, took: Duration) {
        self.pumps += 1;
        self.pump_total += took;
        self.pump_max = self.pump_max.max(took);
    }

    /// What one rebuild of the frame cost, and how many cells it walked.
    pub(super) fn rebuild(&mut self, took: Duration, cells: u64) {
        self.rebuilds += 1;
        self.rebuild_total += took;
        self.rebuild_max = self.rebuild_max.max(took);
        self.cells += cells;
    }

    /// What one paint of the grid cost.
    pub(super) fn paint(&mut self, took: Duration) {
        self.paints += 1;
        self.paint_total += took;
        self.paint_max = self.paint_max.max(took);
    }

    /// Report what the frames cost, once the window is up.
    pub(super) fn report(&mut self, cols: u16, rows: u16) {
        if self.since.elapsed() < REPORT {
            return;
        }
        let pumps = self.pumps.max(1) as f64;
        let rebuilds = self.rebuilds.max(1) as f64;
        let paints = self.paints.max(1) as f64;
        tracing::info!(
            pumps = self.pumps,
            pump_avg_ms = millis(self.pump_total) / pumps,
            pump_max_ms = millis(self.pump_max),
            rebuilds = self.rebuilds,
            rebuild_avg_ms = millis(self.rebuild_total) / rebuilds,
            rebuild_max_ms = millis(self.rebuild_max),
            paints = self.paints,
            paint_avg_ms = millis(self.paint_total) / paints,
            paint_max_ms = millis(self.paint_max),
            cells = self.cells,
            grid = format!("{cols}x{rows}"),
            "terminal: pane cost"
        );
        *self = Self::new();
    }
}

/// A duration in milliseconds, rounded to a thousandth.
fn millis(duration: Duration) -> f64 {
    (duration.as_secs_f64() * 1000.0 * 1000.0).round() / 1000.0
}
