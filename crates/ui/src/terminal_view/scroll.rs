//! The scrollback viewport: where the grid sits in the terminal's history.
//!
//! The viewport is shared: the terminal pane and the quickshell in a tab
//! scroll the same way, over the same history, with the same easing.

use super::*;
use std::time::Instant;

use vt::Scrollbar;

/// Rows moved per wheel notch over the scrollback.
pub(super) const WHEEL_LINES: f32 = 3.0;

/// Time constant of an eased wheel notch: the step covers about 63% of its distance in this
/// long, and is fully settled in roughly four times as long.
const SCROLL_TAU: f32 = 0.022;

/// Remaining distance below which an eased scroll snaps to its target, so it stops.
const SCROLL_SNAP: f32 = 0.01;

/// The scrollback viewport, in rows from the oldest history row.
///
/// Ghostty's viewport steps whole rows. [`position`](Self::position) carries the fraction
/// too: the integer part selects the terminal's viewport row and the fraction shifts the
/// painted grid up, so a trackpad tracks the finger and a wheel notch eases instead of
/// jumping a cell at a time. The overscan row below the viewport covers the band the shift
/// opens up at the bottom of the pane.
pub(super) struct Scroll {
    /// Painted top row, fractional.
    pub(super) position: f32,
    /// Where an eased wheel scroll is heading; equal to `position` when idle.
    pub(super) target: f32,
    /// The integer viewport row last programmed into the terminal.
    pub(super) applied: f32,
    /// The last row the viewport can start at, the bottom of the history.
    pub(super) max: f32,
    /// When the last animation step ran.
    pub(super) at: Instant,
    /// Snap to the live bottom before the next paint (typing snapped the viewport).
    pub(super) snap_bottom: bool,
}

impl Scroll {
    /// A viewport with no history behind it yet.
    pub(super) fn new() -> Self {
        Self {
            position: 0.0,
            target: 0.0,
            applied: 0.0,
            max: 0.0,
            at: Instant::now(),
            snap_bottom: false,
        }
    }

    /// The wheel moved `rows` rows: positive is toward the oldest row.
    ///
    /// An exact device tracks the finger: the position moves now, sub-row included, with
    /// no easing. A wheel notch is a step, so it eases toward its target and glides
    /// instead of jumping three rows.
    pub(super) fn wheel(&mut self, rows: f32, precise: bool) {
        let position = if precise {
            self.position - rows
        } else {
            self.target - rows
        };
        let position = position.clamp(0.0, self.max);
        if precise {
            self.position = position;
            self.target = position;
        } else {
            self.target = position;
        }
    }

    /// Whether an eased scroll is still travelling toward its target.
    pub(super) fn animating(&self) -> bool {
        self.target != self.position
    }

    /// Ease the painted position toward the wheel target; returns whether it moved.
    pub(super) fn animate(&mut self) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.at).as_secs_f32().min(0.05);
        self.at = now;
        let delta = self.target - self.position;
        if delta == 0.0 {
            return false;
        }
        self.position = if delta.abs() < SCROLL_SNAP {
            self.target
        } else {
            self.position + delta * (1.0 - (-dt / SCROLL_TAU).exp())
        };
        true
    }

    /// Put the viewport on the integer row the painted position starts at.
    ///
    /// Ghostty moves the viewport on its own too: it follows new output while it sits on
    /// the live bottom, and clamps at either end of the history. Any such move is adopted
    /// into the painted position, so scrolling and the smooth motion never fight each
    /// other. The rows to move the viewport by are returned; `None` means it is already
    /// where the painted position says.
    pub(super) fn settle(&mut self, bar: &Scrollbar) -> Option<isize> {
        let max = bar.total.saturating_sub(bar.len) as f32;
        let moved = bar.offset as f32 - self.applied;
        self.position += moved;
        self.target += moved;
        self.max = max;
        if self.snap_bottom {
            self.position = max;
            self.target = max;
            self.snap_bottom = false;
        }
        self.position = self.position.clamp(0.0, max);
        self.target = self.target.clamp(0.0, max);

        let whole = self.position.floor();
        self.applied = whole;
        (whole != bar.offset as f32).then_some((whole - bar.offset as f32) as isize)
    }

    /// Snap to the live bottom before the next paint (typing snapped the viewport).
    pub(super) fn snap_to_bottom(&mut self) {
        self.snap_bottom = true;
    }
}

impl TerminalView {
    /// The card's right edge, where the scrollback indicator sits.
    pub(super) fn pane_right(&self) -> Pixels {
        self.canvas.origin.x + self.canvas.size.width + px(PANE_PADDING)
    }

    /// The scrollback indicator's thumb: its place in the track and its height.
    ///
    /// While the pointer holds the thumb, the indicator stays visible: the scrollback it
    /// shows is the one under the pointer, even at the live bottom.
    pub(super) fn scrollbar_thumb(&self) -> Option<(Pixels, Pixels)> {
        let track = self.canvas.size.height;
        let (offset, total, viewport) = self.scrollbar;
        if self.scrollbar_drag.is_some() {
            let (thumb, travel) = scrollbar_travel(total, viewport, track)?;
            // `travel` is only there when the history is longer than the viewport.
            let span = (total - viewport) as f32;
            let top = travel * (self.surface.scroll.position / span).clamp(0.0, 1.0);
            return Some((px(top), px(thumb)));
        }
        scrollbar_thumb(offset, total, viewport, track)
    }

    /// The pointer's row in the track, when the pointer is over the indicator.
    ///
    /// The indicator is thin, so the hit zone reaches a few pixels to its left, inside the
    /// card's padding: a press there takes hold of the thumb instead of the grid.
    pub(super) fn scrollbar_hit(&self, position: Point<Pixels>) -> Option<f32> {
        if self.canvas.size.width <= px(0.0) {
            return None;
        }
        let right = self.pane_right().as_f32();
        let left = right - SCROLLBAR_INSET - SCROLLBAR_WIDTH - SCROLLBAR_GRAB;
        let x = position.x.as_f32();
        if x < left || x > right {
            return None;
        }
        Some(position.y.as_f32())
    }

    /// Take hold of the scrollback indicator's thumb under the pointer.
    ///
    /// A press on the thumb grabs it where it is; a press on the track jumps the thumb to
    /// the pointer, the way every scrollbar does.
    pub(super) fn scrollbar_grab(&mut self, y: f32, cx: &mut Context<Self>) {
        let track = self.canvas.size.height;
        let (offset, total, viewport) = self.scrollbar;
        let Some((thumb, _)) = scrollbar_travel(total, viewport, track) else {
            return;
        };
        let Some((thumb_top, _)) = scrollbar_thumb(offset, total, viewport, track) else {
            // The indicator is not showing: there is nothing to take hold of.
            return;
        };
        let top = thumb_top.as_f32();
        let height = thumb;
        let grab = if y >= top && y <= top + height {
            y - top
        } else {
            height / 2.0
        };
        self.scrollbar_drag = Some(ScrollbarDrag { grab });
        self.scrollbar_drag_to(y, cx);
    }

    /// Move the thumb to the pointer's row and take the history there.
    pub(super) fn scrollbar_drag_to(&mut self, y: f32, cx: &mut Context<Self>) {
        let track = self.canvas.size.height;
        let (_, total, viewport) = self.scrollbar;
        let Some(drag) = self.scrollbar_drag.as_ref() else {
            return;
        };
        let position = scrollbar_position(y - drag.grab, total, viewport, track);
        // The thumb follows the pointer: no easing, the way a drag follows a finger.
        self.surface.scroll.position = position;
        self.surface.scroll.target = position;
        self.refresh(cx);
        cx.notify();
    }

    pub(super) fn on_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        // The row a link was underlined on moves with the grid: the pointer's link is
        // found again on the next move.
        self.hover_link = None;
        // Ctrl+wheel zooms the terminal's text, as in every terminal that can.
        if event.modifiers.control {
            let steps = match event.delta {
                ScrollDelta::Lines(lines) => lines.y,
                // A precise device reports pixels; a step is about forty of them.
                ScrollDelta::Pixels(pixels) => pixels.y.as_f32() / 40.0,
            };
            if !steps.is_finite() {
                return;
            }
            self.zoom_wheel += steps;
            let whole = self.zoom_wheel.trunc();
            if whole != 0.0 {
                self.zoom_wheel -= whole;
                zoom::step(whole, cx);
            }
            return;
        }
        // Rows to move back through the history: positive is toward the oldest row, which
        // is what a wheel notch or a finger moving up asks for.
        let rows = match event.delta {
            ScrollDelta::Lines(lines) => lines.y * WHEEL_LINES,
            ScrollDelta::Pixels(pixels) => pixels.y.as_f32() / self.surface.cell.height.as_f32(),
        };
        if rows == 0.0 || !rows.is_finite() {
            return;
        }

        if self.program_wants_mouse(event.modifiers) {
            // Mode 1007: in the alternate screen, the wheel becomes cursor keys so
            // pagers and editors scroll instead of receiving wheel reports.
            if self.alternate_scroll_enabled() {
                self.send_alternate_scroll(rows, event.delta.precise(), cx);
                return;
            }
            let button = if rows > 0.0 {
                vt::mouse::MouseButton::Four
            } else {
                vt::mouse::MouseButton::Five
            };
            // A wheel notch is one event, as before. A precise device reports fractions of
            // a row, so its rows are carried and one event goes out per whole row.
            if !event.delta.precise() {
                self.wheel = 0.0;
                self.send_mouse(
                    Some(button),
                    vt::mouse::MouseAction::Press,
                    event.position,
                    event.modifiers,
                    cx,
                );
                return;
            }
            if self.wheel.signum() != rows.signum() {
                self.wheel = 0.0;
            }
            self.wheel += rows;
            while self.wheel.abs() >= 1.0 {
                self.wheel -= self.wheel.signum();
                self.send_mouse(
                    Some(button),
                    vt::mouse::MouseAction::Press,
                    event.position,
                    event.modifiers,
                    cx,
                );
            }
            return;
        }

        // An exact device tracks the finger: move now, sub-row included, with no easing.
        // A wheel notch is a step, so it eases toward its target and glides instead of
        // jumping three rows.
        self.surface.scroll.wheel(rows, event.delta.precise());
        self.surface.wake_tick();
        self.refresh(cx);
        cx.notify();
    }

    /// Whether the program enabled alternate scroll (mode 1007) while on an alternate
    /// screen.
    fn alternate_scroll_enabled(&self) -> bool {
        let terminal = self.session.terminal();
        let alternate = terminal
            .mode(vt::Mode::MOUSE_ALTERNATE_SCROLL)
            .unwrap_or(false);
        alternate
            && (terminal.mode(vt::Mode::ALT_SCREEN).unwrap_or(false)
                || terminal.mode(vt::Mode::ALT_SCREEN_LEGACY).unwrap_or(false)
                || terminal
                    .mode(vt::Mode::ALT_SCREEN_SAVE_CURSOR_CLEAR_ENTER)
                    .unwrap_or(false))
    }

    /// Send cursor-up/down keys for a wheel scroll in alternate-scroll mode.
    fn send_alternate_scroll(&mut self, rows: f32, precise: bool, cx: &mut Context<Self>) {
        let mut steps = if precise {
            if self.wheel.signum() != rows.signum() {
                self.wheel = 0.0;
            }
            self.wheel += rows;
            let whole = self.wheel.trunc();
            self.wheel -= whole;
            whole
        } else {
            self.wheel = 0.0;
            rows.signum()
        };
        let app_cursor = self
            .session
            .terminal()
            .mode(vt::Mode::CURSOR_KEYS)
            .unwrap_or(false);
        let (up, down): (&[u8], &[u8]) = if app_cursor {
            (b"\x1bOA", b"\x1bOB")
        } else {
            (b"\x1b[A", b"\x1b[B")
        };
        while steps.abs() >= 1.0 {
            let direction = steps.signum();
            steps -= direction;
            let sequence = if direction > 0.0 { up } else { down };
            if let Err(error) = self.session.write_raw(sequence) {
                tracing::debug!(%error, "terminal: alternate scroll write failed");
                break;
            }
        }
        self.tick(cx);
    }
}
