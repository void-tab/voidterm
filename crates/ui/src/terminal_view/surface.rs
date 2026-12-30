//! The VT-backed surface shared by terminal panes and quickshells.
//!
//! Both views own a [`TerminalSurface`]: the render state, the painted frame and
//! its row cache, Kitty images, the scroll viewport, the cursor blink clock and
//! the selection. Pumping, frame rebuilds, image updates, scroll settling and
//! selection dragging live here once; the views keep only their own session,
//! layout, focus and event semantics.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::base::AutoScroll;
use gpui_kit::*;
use term::{LocalSession, Session, Wake};
use vt::{Dirty, RenderState, Selection, SelectionPoint, Space};

use super::graphics::{ImageCache, ImageFrame, build_images, storage_generation, tick_animations};
use super::metrics::empty_frame;
use super::render::{build_frame, cell_under, foreground};
use super::scroll::Scroll;
use super::{BLINK, Frame, IDLE_WAKE, RowCache, SYNC_HOLD_TIMEOUT, ShapedCache, TICK, background};
use crate::snippets::snippet_for_selection;
use crate::theme;

/// The session operations the shared surface drives.
///
/// Terminal panes wrap a local or stream session in [`term::Session`];
/// quickshells own a [`LocalSession`] directly. Both expose the same terminal,
/// scroll and geometry operations.
pub(super) trait SurfaceSession {
    fn terminal(&self) -> &vt::Terminal;
    fn terminal_mut(&mut self) -> &mut vt::Terminal;
    fn scroll(&mut self, viewport: vt::ScrollViewport) -> Result<(), vt::VtError>;
    fn size(&self) -> vt::Size;
}

impl SurfaceSession for Session {
    fn terminal(&self) -> &vt::Terminal {
        Session::terminal(self)
    }

    fn terminal_mut(&mut self) -> &mut vt::Terminal {
        Session::terminal_mut(self)
    }

    fn scroll(&mut self, viewport: vt::ScrollViewport) -> Result<(), vt::VtError> {
        Session::scroll(self, viewport)
    }

    fn size(&self) -> vt::Size {
        Session::size(self)
    }
}

impl SurfaceSession for LocalSession {
    fn terminal(&self) -> &vt::Terminal {
        LocalSession::terminal(self)
    }

    fn terminal_mut(&mut self) -> &mut vt::Terminal {
        LocalSession::terminal_mut(self)
    }

    fn scroll(&mut self, viewport: vt::ScrollViewport) -> Result<(), vt::VtError> {
        LocalSession::scroll(self, viewport)
    }

    fn size(&self) -> vt::Size {
        LocalSession::size(self)
    }
}

/// What a frame rebuild found in the session.
pub(super) struct Refreshed {
    /// How long the rebuild took, for the terminal profiler.
    pub(super) elapsed: Duration,
    /// Whether the terminal background changed, so the pane and tab follow it.
    pub(super) background_changed: bool,
    /// `(above_bottom, total, viewport)` scrollback geometry for the indicator.
    pub(super) scrollbar: (u32, u32, u32),
}

/// What one animation and repaint pass changed.
pub(super) struct AdvanceOutcome {
    /// Something the view paints changed and it should notify.
    pub(super) changed: bool,
    /// At least one frame rebuild ran.
    pub(super) refreshed: bool,
    /// The terminal background changed in one of those rebuilds.
    pub(super) background_changed: bool,
    /// The latest scrollback geometry from those rebuilds.
    pub(super) scrollbar: (u32, u32, u32),
}

impl AdvanceOutcome {
    fn record(&mut self, refreshed: Refreshed) {
        self.refreshed = true;
        self.background_changed |= refreshed.background_changed;
        self.scrollbar = refreshed.scrollbar;
    }
}

/// The active theme's 16 ANSI colors in the terminal's own color type.
pub(super) fn theme_ansi_palette() -> [vt::Rgb; 16] {
    theme::ansi_palette().map(|hex| vt::Rgb {
        r: ((hex >> 16) & 0xff) as u8,
        g: ((hex >> 8) & 0xff) as u8,
        b: (hex & 0xff) as u8,
    })
}

/// What a live selection drag extends by.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DragMode {
    Cell,
    Word,
    Line,
}

/// The VT render state and everything derived from it, shared by panes and quickshells.
pub(super) struct TerminalSurface {
    pub(super) render: RenderState,
    pub(super) frame: Rc<Frame>,
    pub(super) images: Rc<Vec<ImageFrame>>,
    pub(super) image_cache: ImageCache,
    pub(super) row_cache: RowCache,
    pub(super) shaped: ShapedCache,
    pub(super) sync_since: Option<Instant>,
    pub(super) images_generation: u64,
    pub(super) graphics_generation: u64,
    pub(super) animation_active: bool,
    pub(super) scroll: Scroll,
    pub(super) blink_on: bool,
    pub(super) next_blink: Instant,
    pub(super) last_cursor: Option<(u16, u16, bool)>,
    /// The selected range, if any.
    pub(super) selection: Option<Selection>,
    /// The mouse-down anchor while a selection drag is live.
    pub(super) drag: Option<SelectionPoint>,
    /// Whether a live drag selects cells, words, or whole lines.
    pub(super) drag_mode: DragMode,
    /// The live drag is a rectangular (block) selection rather than reading-order.
    pub(super) drag_rectangular: bool,
    /// Timer-based scrolling while a selection drag sits near or past the grid's edge.
    pub(super) auto_scroll: AutoScroll,
    /// The reader's wake handle; `None` for a socket stream, which keeps polling.
    pub(super) tick_wake: Option<Wake>,
    /// The measured font, when the surface has been laid out yet.
    pub(super) font: Option<Font>,
    pub(super) font_size: Pixels,
    pub(super) cell: Size<Pixels>,
}

impl TerminalSurface {
    pub(super) fn new(
        font: Option<Font>,
        font_size: Pixels,
        cell: Size<Pixels>,
        tick_wake: Option<Wake>,
    ) -> Self {
        Self {
            render: RenderState::new().expect("render state"),
            frame: Rc::new(empty_frame(cell, font_size)),
            images: Rc::new(Vec::new()),
            image_cache: ImageCache::default(),
            row_cache: RowCache::new(),
            shaped: ShapedCache::default(),
            sync_since: None,
            images_generation: 0,
            graphics_generation: 0,
            animation_active: false,
            scroll: Scroll::new(),
            blink_on: true,
            next_blink: Instant::now() + BLINK,
            last_cursor: None,
            selection: None,
            drag: None,
            drag_mode: DragMode::Cell,
            drag_rectangular: false,
            auto_scroll: AutoScroll::default(),
            tick_wake,
            font,
            font_size,
            cell,
        }
    }

    /// Apply the active palette and cursor style to the terminal.
    pub(super) fn apply_defaults(&self, terminal: &mut vt::Terminal) {
        terminal
            .set_default_colors(foreground(), background(), None)
            .expect("theme colors");
        let options = super::options::options();
        terminal
            .set_default_cursor(options.cursor_style, options.cursor_blink)
            .expect("cursor style");
        terminal
            .set_default_palette(&theme_ansi_palette())
            .expect("palette");
        terminal.set_color_scheme(if theme::is_light() {
            vt::ColorScheme::Light
        } else {
            vt::ColorScheme::Dark
        });
    }

    pub(super) fn set_overscan(&mut self, rows: u16) {
        self.render.set_overscan(0, rows).expect("overscan");
    }

    /// Wake the pump task now, so a deadline the view just started is honored promptly.
    pub(super) fn wake_tick(&self) {
        if let Some(wake) = &self.tick_wake {
            wake.notify();
        }
    }

    /// How long the surface may sleep before it must pump again.
    ///
    /// Covers the deadlines the surface owns: buffered output, synchronized output,
    /// scrolling and image animations, and cursor blink. Views add their own poll
    /// deadlines on top.
    pub(super) fn idle_wait(&self, buffered: bool, focused: bool) -> Duration {
        let now = Instant::now();
        let mut wait = IDLE_WAKE;
        if buffered {
            wait = wait.min(TICK);
        }
        let holding = self
            .sync_since
            .is_some_and(|since| since.elapsed() < SYNC_HOLD_TIMEOUT);
        if holding {
            if let Some(since) = self.sync_since {
                wait = wait.min((since + SYNC_HOLD_TIMEOUT).saturating_duration_since(now));
            }
        } else {
            if self.scroll.animating() || self.animation_active {
                wait = wait.min(TICK);
            }
            if focused
                && self
                    .frame
                    .cursor
                    .is_some_and(|cursor| cursor.blinking && cursor.visible)
            {
                wait = wait.min(self.next_blink.saturating_duration_since(now));
            }
        }
        wait
    }

    /// Put the terminal's viewport on the integer row the painted position starts at.
    pub(super) fn settle_scroll<S: SurfaceSession>(&mut self, session: &mut S, label: &str) {
        let Ok(bar) = session.terminal().scrollbar() else {
            return;
        };
        let Some(delta) = self.scroll.settle(&bar) else {
            return;
        };
        if let Err(error) = session.scroll(vt::ScrollViewport::Delta(delta)) {
            tracing::debug!(%error, "{}: scroll failed", label);
        }
    }

    /// Rebuild the frame and image placements from the current render state.
    ///
    /// Moves the terminal viewport to the integer part of the painted scroll position
    /// first, so the snapshot is the one the frame paints.
    pub(super) fn refresh<S: SurfaceSession>(
        &mut self,
        session: &mut S,
        label: &str,
    ) -> Option<Refreshed> {
        let font = self.font.clone()?;
        let started = Instant::now();
        self.settle_scroll(session, label);
        // Re-snapshot here, not only in `tick`: a scroll or resize moves the viewport
        // between ticks, and the frame must paint the rows the viewport now shows.
        if let Err(error) = self.render.update(session.terminal()) {
            tracing::error!(%error, "{}: render update failed", label);
        }
        self.rebuild_frame(session, font, started)
    }

    /// Build the frame and images from a render state that was already updated and a
    /// viewport that was already settled.
    fn rebuild_frame<S: SurfaceSession>(
        &mut self,
        session: &mut S,
        font: Font,
        started: Instant,
    ) -> Option<Refreshed> {
        let bar = session.terminal().scrollbar().ok();
        let offset = bar.map_or(0, |bar| bar.offset as u32);
        let total = bar.map_or(0, |bar| bar.total.min(u64::from(u32::MAX)) as u32);
        let viewport = bar.map_or(0, |bar| bar.len.min(u64::from(u32::MAX)) as u32);
        // The indicator wants how far above the live bottom the viewport sits, not the
        // absolute first visible row: zero means "at the prompt", so nothing is drawn.
        let above_bottom = bar.map_or(0, |bar| {
            bar.total
                .saturating_sub(bar.len)
                .saturating_sub(bar.offset)
                .min(u64::from(u32::MAX)) as u32
        });
        // The fraction of a row the painted position sits past the terminal's viewport;
        // pixels the grid shifts up, and the overscan row below fills the band it opens.
        let scroll = self.cell.height * (self.scroll.position - offset as f32).clamp(0.0, 1.0);
        let previous_background = self.frame.background;
        self.frame = Rc::new(build_frame(
            &mut self.render,
            self.cell,
            self.font_size,
            &font,
            offset,
            scroll,
            &mut self.row_cache,
        ));
        self.images = Rc::new(build_images(
            &mut self.render,
            session.terminal_mut(),
            &mut self.image_cache,
            self.cell,
        ));
        self.images_generation = self.render.image_placements_generation().unwrap_or(0);
        self.graphics_generation = storage_generation(session.terminal_mut());
        let _ = self.render.clean();
        self.last_cursor = self
            .render
            .cursor()
            .ok()
            .flatten()
            .map(|cursor| (cursor.x, cursor.y, cursor.visible));
        self.prune_shaped();
        Some(Refreshed {
            elapsed: started.elapsed(),
            background_changed: self.frame.background != previous_background,
            scrollbar: (above_bottom, total, viewport),
        })
    }

    /// Drop shaped lines whose rows are no longer in the frame. The cache is only pruned
    /// once it has grown well past the visible rows, so ordinary output does not pay for a
    /// set build on every rebuild.
    fn prune_shaped(&self) {
        let rows = self.frame.rows.len();
        let mut cache = self.shaped.borrow_mut();
        if cache.len() <= (rows * 4).max(128) {
            return;
        }
        let font = self.frame.font_size.as_f32().to_bits();
        let live: std::collections::HashSet<(u64, u32)> =
            self.frame.rows.iter().map(|row| (row.key, font)).collect();
        cache.retain(|key, _| live.contains(key));
    }

    /// Rebuild only the image placements, keeping the shaped rows.
    ///
    /// Animation moves pixels without damaging cells, so the grid does not need another
    /// walk; only the placements and their textures change. Returns whether anything the
    /// paint pass reads changed.
    pub(super) fn rebuild_images<S: SurfaceSession>(&mut self, session: &mut S) -> bool {
        let images = build_images(
            &mut self.render,
            session.terminal_mut(),
            &mut self.image_cache,
            self.cell,
        );
        self.images_generation = self.render.image_placements_generation().unwrap_or(0);
        self.graphics_generation = storage_generation(session.terminal_mut());
        if *self.images == images {
            return false;
        }
        self.images = Rc::new(images);
        true
    }

    /// Advance scroll, Kitty animation and cursor blink; rebuild the frame when needed.
    ///
    /// `focused` is whether the surface has the keyboard in an active window. The
    /// callback receives each rebuild's duration and grid size, so callers can feed
    /// per-pane statistics.
    pub(super) fn advance<S: SurfaceSession>(
        &mut self,
        session: &mut S,
        label: &str,
        focused: bool,
        mut on_rebuilt: impl FnMut(Duration, vt::Size),
    ) -> AdvanceOutcome {
        let mut outcome = AdvanceOutcome {
            changed: false,
            refreshed: false,
            background_changed: false,
            scrollbar: (0, 0, 0),
        };
        // A program brackets one screen update with synchronized output (mode 2026) and
        // expects the terminal to paint nothing in between. Hold the last completed frame
        // until the update ends, as Ghostty does, so a TUI's redraw lands whole instead of
        // showing the screen half-written. The hold expires so a program that dies between
        // the begin and end sequences cannot freeze the view.
        let synchronized = session
            .terminal()
            .mode(vt::Mode::SYNCHRONIZED_OUTPUT)
            .unwrap_or(false);
        let holding = if synchronized {
            let since = *self.sync_since.get_or_insert_with(Instant::now);
            since.elapsed() < SYNC_HOLD_TIMEOUT
        } else {
            self.sync_since = None;
            false
        };
        self.animation_active = false;
        if holding {
            return outcome;
        }

        // Smooth scrolling: ease the painted position toward the wheel target. A precise
        // trackpad already set both to the finger's position, so this is a no-op there.
        let scrolled = self.scroll.animate();
        // Animations are advanced before the snapshot: the tick invalidates image handles,
        // and the frame has to see the new pixels.
        let animated = tick_animations(session.terminal_mut());
        self.animation_active = animated;
        // Settle the viewport before snapshotting so a pending smooth scroll or a
        // fractional row is reflected in the one render-state update this tick makes.
        let started = Instant::now();
        self.settle_scroll(session, label);
        if let Err(error) = self.render.update(session.terminal()) {
            tracing::error!(%error, "{}: render update failed", label);
        }
        let cursor = self
            .render
            .cursor()
            .ok()
            .flatten()
            .map(|cursor| (cursor.x, cursor.y, cursor.visible));
        let damaged = matches!(self.render.dirty(), Ok(Dirty::Partial | Dirty::Full));
        let placements = self.render.image_placements_generation().unwrap_or(0);
        let storage = storage_generation(session.terminal_mut());
        let images_changed =
            placements != self.images_generation || storage != self.graphics_generation;
        if damaged || cursor != self.last_cursor || scrolled || images_changed {
            if let Some(font) = self.font.clone()
                && let Some(refreshed) = self.rebuild_frame(session, font, started)
            {
                let size = session.size();
                on_rebuilt(refreshed.elapsed, size);
                outcome.record(refreshed);
            }
            outcome.changed = true;
        } else if animated && self.rebuild_images(session) {
            outcome.changed = true;
        }

        // Cursor blink: repaint on the half-period while the program asks for it. The
        // cursor is painted from the frame plus `blink_on`, so toggling the phase only
        // needs a paint, not another render-state snapshot and grid rebuild.
        if focused
            && self
                .frame
                .cursor
                .is_some_and(|cursor| cursor.blinking && cursor.visible)
            && Instant::now() >= self.next_blink
        {
            self.blink_on = !self.blink_on;
            self.next_blink = Instant::now() + BLINK;
            outcome.changed = true;
        }
        outcome
    }

    /// The rows to move back through the history for a wheel event; `None` when the
    /// event asks for no movement.
    pub(super) fn wheel(&mut self, delta: ScrollDelta) -> bool {
        // Rows to move back through the history: positive is toward the oldest row, which
        // is what a wheel notch or a finger moving up asks for.
        let rows = match delta {
            ScrollDelta::Lines(lines) => lines.y * super::scroll::WHEEL_LINES,
            ScrollDelta::Pixels(pixels) => pixels.y.as_f32() / self.cell.height.as_f32(),
        };
        if rows == 0.0 || !rows.is_finite() {
            return false;
        }
        self.scroll.wheel(rows, delta.precise());
        true
    }

    /// The viewport cell under a window-space pointer position.
    pub(super) fn cell_under(
        &self,
        size: vt::Size,
        origin: Point<Pixels>,
        position: Point<Pixels>,
    ) -> (u16, u16) {
        cell_under(
            position,
            origin,
            self.cell,
            size.cols,
            size.rows,
            self.frame.scroll,
        )
    }

    /// The screen-space selection point under a window-space pointer position.
    ///
    /// Screen space is scroll-invariant: scrolling the viewport does not change what the
    /// selection covers.
    pub(super) fn screen_point(
        &self,
        size: vt::Size,
        terminal: &vt::Terminal,
        origin: Point<Pixels>,
        position: Point<Pixels>,
    ) -> SelectionPoint {
        let (x, y) = self.cell_under(size, origin, position);
        let offset = terminal
            .scrollbar()
            .map(|bar| bar.offset as u32)
            .unwrap_or(0);
        SelectionPoint::new(x, offset + u32::from(y), Space::Screen)
    }

    /// Apply a click at `position` to the selection: clear on a single click, select a
    /// word on a double click, and select a line on a triple click.
    pub(super) fn select_at(
        &mut self,
        size: vt::Size,
        terminal: &vt::Terminal,
        origin: Point<Pixels>,
        position: Point<Pixels>,
        click_count: usize,
        rectangular: bool,
    ) {
        let point = self.screen_point(size, terminal, origin, position);
        match click_count {
            1 => {
                // A plain click clears the selection; only moving the pointer creates one.
                self.selection = None;
                self.drag = Some(point);
                self.drag_mode = DragMode::Cell;
                self.drag_rectangular = rectangular;
                self.auto_scroll.stop();
                self.auto_scroll.last_drag_position = Some(position);
            }
            2 => {
                self.selection = terminal.select_word(point).ok().flatten();
                self.drag = Some(point);
                self.drag_mode = DragMode::Word;
                self.drag_rectangular = false;
                self.auto_scroll.stop();
                self.auto_scroll.last_drag_position = Some(position);
            }
            _ => {
                self.selection = terminal.select_line(point).ok().flatten();
                self.drag = Some(point);
                self.drag_mode = DragMode::Line;
                self.drag_rectangular = false;
                self.auto_scroll.stop();
                self.auto_scroll.last_drag_position = Some(position);
            }
        }
    }

    /// End a live drag and stop any auto-scroll it started.
    pub(super) fn end_drag(&mut self) {
        self.drag = None;
        self.drag_mode = DragMode::Cell;
        self.drag_rectangular = false;
        self.auto_scroll.stop();
    }

    /// Update auto-scroll for a live drag at `position` inside `bounds`.
    ///
    /// Positive deltas point toward the bottom of the viewport; the tick callback
    /// runs every frame while the pointer stays in the edge zone.
    pub(super) fn auto_scroll_for<T: 'static>(
        &mut self,
        position: Point<Pixels>,
        bounds: Bounds<Pixels>,
        cx: &mut Context<T>,
        tick: fn(&mut T, Pixels, &mut Context<T>),
    ) {
        self.auto_scroll.last_drag_position = Some(position);
        let delta = AutoScroll::compute_delta(position.y, bounds);
        self.auto_scroll
            .set(delta, cx, move |delta, view, cx| tick(view, delta, cx));
    }

    /// Scroll the viewport by `delta` for a drag: positive moves toward the live
    /// bottom, negative toward older rows. Returns whether the position moved.
    pub(super) fn scroll_drag(&mut self, delta: Pixels) -> bool {
        let rows = delta.as_f32() / self.cell.height.max(px(1.0)).as_f32();
        if !rows.is_finite() || rows == 0.0 {
            return false;
        }
        let next = (self.scroll.position + rows).clamp(0.0, self.scroll.max);
        if next == self.scroll.position {
            return false;
        }
        self.scroll.position = next;
        self.scroll.target = next;
        true
    }

    /// Extend the live selection drag to `position`; returns whether the selection changed.
    pub(super) fn drag_to(
        &mut self,
        size: vt::Size,
        terminal: &vt::Terminal,
        origin: Point<Pixels>,
        position: Point<Pixels>,
    ) -> bool {
        let Some(anchor) = self.drag else {
            return false;
        };
        let head = self.screen_point(size, terminal, origin, position);
        let selection = match self.drag_mode {
            DragMode::Cell => (head != anchor).then(|| {
                let mut selection = self
                    .selection
                    .unwrap_or_else(|| Selection::new(anchor, head));
                selection.start = anchor;
                selection.end = head;
                selection.rectangular = self.drag_rectangular;
                selection
            }),
            DragMode::Word | DragMode::Line => {
                let word = self.drag_mode == DragMode::Word;
                let base = if word {
                    terminal.select_word(anchor).ok().flatten()
                } else {
                    terminal.select_line(anchor).ok().flatten()
                };
                let head_sel = if word {
                    terminal.select_word(head).ok().flatten()
                } else {
                    terminal.select_line(head).ok().flatten()
                };
                match (base, head_sel) {
                    (Some(base), Some(head_sel)) => {
                        let before = (head.y, head.x) < (anchor.y, anchor.x);
                        Some(if before {
                            Selection::new(head_sel.start, base.end)
                        } else {
                            Selection::new(base.start, head_sel.end)
                        })
                    }
                    _ => None,
                }
            }
        };
        if self.selection != selection {
            self.selection = selection;
            true
        } else {
            false
        }
    }

    /// Copy the current selection to the clipboard, with its colour capture as metadata.
    pub(super) fn copy_selection(&self, terminal: &vt::Terminal, cx: &mut App) {
        let Some(selection) = self.selection else {
            return;
        };
        let Some(snippet) = snippet_for_selection(terminal, selection) else {
            // Nothing to capture: the plain text is what the clipboard gets.
            if let Ok(text) = terminal.selection_text(selection)
                && !text.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            return;
        };
        let item = match markdown_editor::encode_capture(&snippet.ansi) {
            Some(metadata) => ClipboardItem::new_string_with_metadata(snippet.plain, metadata),
            None => ClipboardItem::new_string(snippet.plain),
        };
        cx.write_to_clipboard(item);
    }

    /// The selected text, if anything is selected.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn selected_text(&self, terminal: &vt::Terminal) -> Option<String> {
        let selection = self.selection?;
        terminal
            .selection_text(selection)
            .ok()
            .filter(|text| !text.is_empty())
    }

    /// Whether the grid or its cell pixels changed, so the session needs resizing.
    pub(super) fn needs_resize<S: SurfaceSession>(
        &self,
        session: &S,
        cols: u16,
        rows: u16,
    ) -> bool {
        let current = session.size();
        let cell_width = self.cell.width.as_f32() as u32;
        let cell_height = self.cell.height.as_f32() as u32;
        // The cell pixels matter as much as the grid: Kitty placements size
        // themselves from them, and a zoom changes them without changing the
        // cell count.
        current.cols != cols
            || current.rows != rows
            || current.cell_width != cell_width
            || current.cell_height != cell_height
    }
}

/// Pump the session when the reader wakes it or a tick deadline comes due.
///
/// The timer is only for deadlines the view owns (blink, process poll, animation):
/// an idle shell costs nothing until its child writes.
pub(super) fn spawn_pump<T: 'static>(
    cx: &mut Context<T>,
    wake: Option<Wake>,
    pump: fn(&mut T, &mut Context<T>),
    next_wake: fn(&T) -> Duration,
) {
    let test_scheduler = cx.background_executor().is_test();
    let weak = cx.weak_entity();
    cx.spawn(async move |_, cx| {
        let mut delay = TICK;
        loop {
            // The deterministic test scheduler flags a waker raised from a reader thread
            // as nondeterminism, so tests keep the fixed tick.
            match &wake {
                Some(wake) if !test_scheduler => {
                    let woken = Box::pin(wake.wait());
                    let timer = Box::pin(cx.background_executor().timer(delay));
                    let _ = futures::future::select(woken, timer).await;
                }
                _ => cx.background_executor().timer(delay).await,
            }
            delay = match weak.update(cx, |view, cx| {
                pump(view, cx);
                if test_scheduler {
                    TICK
                } else {
                    next_wake(view)
                }
            }) {
                Ok(delay) => delay,
                Err(_) => break,
            };
        }
    })
    .detach();
}
