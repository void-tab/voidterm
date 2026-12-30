//! The terminal's font size: one number every pane in the process shares.
//!
//! A pane reads it on every tick and re-measures its cells when it changes, so zooming in
//! one pane resizes the grid in all of them without a window-wide broadcast. The value is
//! written to the config file so it survives a restart.
//!
//! The config file is written off the UI thread, and a burst of zoom presses is one
//! write: the size is read once, and the file is written once the pressing settles.

use std::cell::Cell;
use std::io;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use gpui_kit::{App, BackgroundExecutor};

use crate::settings::Settings;

/// The size a terminal opens at when nothing says otherwise.
pub(crate) const DEFAULT_FONT_SIZE: f32 = 14.0;
/// The smallest and largest size a zoom step can reach.
pub(crate) const MIN_FONT_SIZE: f32 = 8.0;
pub(crate) const MAX_FONT_SIZE: f32 = 48.0;
/// One zoom step, in pixels.
const STEP: f32 = 1.0;

/// How long the size waits before it is written to the config file.
///
/// A burst of zoom presses is one write: the file is written once the pressing
/// settles, not once per key.
const SAVE_DELAY: Duration = Duration::from_millis(250);

thread_local! {
    /// The shared size, `None` until the config file has been read once. Every pane lives
    /// on the GPUI thread, so a thread-local is the whole process's terminal size.
    static FONT_SIZE: Cell<Option<f32>> = const { Cell::new(None) };
}

/// The size waiting to be written to the config file.
///
/// The state is shared between the thread that asks for the write and the background
/// thread that does it: a zoom that lands while a write is running is written after it.
struct Pending {
    /// How many sizes were asked for.
    requests: u64,
    /// The size the last request asked for.
    size: f32,
    /// The request that was last written to the config file.
    written: u64,
    /// Whether a writer is waiting to write the size.
    writing: bool,
}

/// The size waiting to be written to the config file.
static PENDING: Mutex<Pending> = Mutex::new(Pending {
    requests: 0,
    size: DEFAULT_FONT_SIZE,
    written: 0,
    writing: false,
});

/// The size panes measure their cells at.
pub(crate) fn font_size() -> f32 {
    FONT_SIZE.with(|size| match size.get() {
        Some(size) => size,
        None => {
            let configured = clamp(Settings::load().terminal_font_size);
            size.set(Some(configured));
            configured
        }
    })
}

/// Set the shared size. The size is not written to the config file: the settings dialog
/// owns that, so a draft the user cancels never reaches the disk.
pub(crate) fn set(size: f32) {
    let size = clamp(size);
    FONT_SIZE.with(|current| current.set(Some(size)));
}

/// Set the shared size and ask for it to be written to the config file.
///
/// This is the path a keyboard zoom takes: the user asked for the size, so it is kept.
/// The write happens on a background thread once the zooming settles: a burst of
/// presses is one write, and the window never waits for the disk.
pub(crate) fn set_and_save(size: f32, cx: &App) {
    set(size);
    // A test must not write the user's config file.
    if cfg!(test) {
        return;
    }
    let executor = cx.background_executor().clone();
    {
        let mut pending = lock();
        pending.requests += 1;
        pending.size = font_size();
        if pending.writing {
            // A writer is already waiting: it writes the newest size.
            return;
        }
        pending.writing = true;
    }
    // The writer is not tied to the pane that asked for the write: the size is
    // written even if the pane closes while the write waits.
    let writer = executor.clone();
    executor
        .spawn(async move { write_loop(writer).await })
        .detach();
}

/// Write the size once the zooming settles, and again if a zoom lands while it is
/// written.
///
/// Only one writer runs at a time, so two writes never race each other for the file.
async fn write_loop(executor: BackgroundExecutor) {
    loop {
        executor.timer(SAVE_DELAY).await;
        let size = {
            let mut pending = lock();
            let size = pending.take_to_write();
            match size {
                Some(size) => size,
                None => {
                    // Nothing new since the last write: the writer is done.
                    pending.writing = false;
                    return;
                }
            }
        };
        if let Err(error) = save(size) {
            tracing::error!(%error, "terminal: could not save the font size");
        }
    }
}

impl Pending {
    /// The size to write, if there is one.
    ///
    /// A burst of zooms is one write: the size that is written is the newest one
    /// asked for, and the requests that came before it are written with it.
    fn take_to_write(&mut self) -> Option<f32> {
        if self.requests == self.written {
            return None;
        }
        self.written = self.requests;
        Some(self.size)
    }
}

/// Write the size to the config file, keeping the rest of the settings.
fn save(size: f32) -> io::Result<()> {
    Settings::save_terminal_font_size(size)
}

/// The pending write, even if the thread that held it panicked.
fn lock() -> MutexGuard<'static, Pending> {
    PENDING.lock().unwrap_or_else(|error| error.into_inner())
}

/// Move the shared size by `steps` zoom steps, and keep it.
pub(super) fn step(steps: f32, cx: &App) {
    set_and_save(font_size() + steps * STEP, cx);
}

/// Back to the size a terminal opens at, and keep it.
pub(super) fn reset(cx: &App) {
    set_and_save(DEFAULT_FONT_SIZE, cx);
}

fn clamp(size: f32) -> f32 {
    if size.is_finite() {
        size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
    } else {
        DEFAULT_FONT_SIZE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_size_is_what_the_panes_measure_at() {
        let before = font_size();
        set(18.0);
        assert_eq!(font_size(), 18.0);
        set(before);
        assert_eq!(font_size(), before);
    }

    #[test]
    fn a_size_outside_the_range_is_clamped_and_a_non_number_falls_back() {
        assert_eq!(clamp(1.0), MIN_FONT_SIZE);
        assert_eq!(clamp(200.0), MAX_FONT_SIZE);
        assert_eq!(clamp(f32::NAN), DEFAULT_FONT_SIZE);
        assert_eq!(clamp(DEFAULT_FONT_SIZE), DEFAULT_FONT_SIZE);
    }

    #[test]
    fn a_burst_of_zooms_is_one_write_of_the_newest_size() {
        let mut pending = Pending {
            requests: 0,
            size: DEFAULT_FONT_SIZE,
            written: 0,
            writing: false,
        };
        // Nothing was asked for: there is nothing to write.
        assert_eq!(pending.take_to_write(), None);
        // Three zooms in a row: one write, of the newest size.
        for size in [15.0, 16.0, 17.0] {
            pending.requests += 1;
            pending.size = size;
        }
        assert_eq!(pending.take_to_write(), Some(17.0));
        // Nothing new since that write: the writer is done.
        assert_eq!(pending.take_to_write(), None);
    }
}
