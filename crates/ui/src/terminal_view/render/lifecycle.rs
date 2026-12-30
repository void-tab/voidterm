//! The grid's own lifecycle: theme colors, font size and zoom, frame refreshes,
//! and fitting the grid to the space the pane gives it.

use gpui_kit::*;

use super::super::metrics::cell_metrics;
use super::super::surface::theme_ansi_palette;
use super::super::{TerminalEvent, TerminalSize, TerminalView, background, stats, zoom};
use super::colors::{color, foreground};
use crate::theme;

impl TerminalView {
    /// The background the pane and its tab follow.
    ///
    /// The theme's content color until a program changes its background, with OSC 11 or
    /// by painting the whole grid, as a full-screen TUI does.
    pub(crate) fn background_color(&self) -> Hsla {
        color(self.surface.frame.background)
    }

    /// Reapply the active palette to the session's default colors and repaint the grid.
    pub(crate) fn apply_theme(&mut self, cx: &mut Context<Self>) {
        let terminal = self.session.terminal_mut();
        if let Err(error) = terminal.set_default_colors(foreground(), background(), None) {
            tracing::error!(%error, "terminal: could not apply theme colors");
        }
        if let Err(error) = terminal.set_default_palette(&theme_ansi_palette()) {
            tracing::error!(%error, "terminal: could not apply the ANSI palette");
        }
        terminal.set_color_scheme(if theme::is_light() {
            vt::ColorScheme::Light
        } else {
            vt::ColorScheme::Dark
        });
        self.refresh(cx);
    }

    /// Re-measure the cells for a new font size. The grid is refitted by the next frame.
    pub(in crate::terminal_view) fn apply_font_size(
        &mut self,
        font_size: Pixels,
        cx: &mut Context<Self>,
    ) {
        self.surface.font_size = font_size;
        if let Some(font) = &self.surface.font {
            self.surface.cell = cell_metrics(font, font_size, cx);
        }
        self.refresh(cx);
        cx.notify();
    }

    /// Make the terminal's text larger (`steps` steps) or smaller, and keep the size.
    pub fn zoom(&mut self, steps: f32, cx: &mut Context<Self>) {
        zoom::step(steps, cx);
        cx.notify();
    }

    /// Back to the size the terminal opened at.
    pub fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        zoom::reset(cx);
        cx.notify();
    }

    /// Rebuild the frame from the current render state.
    ///
    /// Moves the terminal viewport to the integer part of the painted scroll position first,
    /// so the snapshot is the one the frame paints.
    pub(in crate::terminal_view) fn refresh(&mut self, cx: &mut Context<Self>) {
        let stats_enabled = stats::enabled();
        let stats = &mut self.stats;
        let refreshed = self.surface.refresh(&mut self.session, "terminal");
        if let Some(refreshed) = refreshed {
            if refreshed.background_changed {
                cx.emit(TerminalEvent::BackgroundChanged);
            }
            self.scrollbar = refreshed.scrollbar;
            if stats_enabled {
                let size = self.session.size();
                stats.rebuild(
                    refreshed.elapsed,
                    u64::from(size.cols) * u64::from(size.rows),
                );
            }
        }
    }

    /// Fit the grid to the pane; a no-op when the cell count did not change.
    pub(in crate::terminal_view) fn fit(&mut self, cols: u16, rows: u16, cx: &mut Context<Self>) {
        if !self.surface.needs_resize(&self.session, cols, rows) {
            return;
        }
        let cell_width = self.surface.cell.width.as_f32() as u32;
        let cell_height = self.surface.cell.height.as_f32() as u32;
        let size = TerminalSize::new(cols, rows, cell_width, cell_height);
        match self.session.resize(size) {
            Ok(()) => self.refresh(cx),
            Err(error) => tracing::error!(%error, "terminal: resize failed"),
        }
        cx.notify();
    }
}
