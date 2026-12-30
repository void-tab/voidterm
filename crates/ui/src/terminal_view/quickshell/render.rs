//! Rendering and layout: frame refresh, window focus, grid sizing, note
//! follow, and the GPUI painter.

use super::*;

impl Quickshell {
    /// Apply the window's activation and the pane's keyboard focus.
    ///
    /// An inactive window draws a steady outline: the cursor belongs to the window
    /// that has the keyboard.
    fn set_window_active(&mut self, active: bool, keyboard_focused: bool) -> bool {
        let mut changed = false;
        if active != self.window_active {
            self.window_active = active;
            if active {
                self.surface.blink_on = true;
                self.surface.next_blink = Instant::now() + BLINK;
            }
            self.surface.wake_tick();
            changed = true;
        }
        let focused = keyboard_focused && self.window_active;
        if focused != self.focused {
            self.focused = focused;
            self.refresh();
            changed = true;
        }
        changed
    }

    /// The text the terminal paints, row by row.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn frame_text(&self) -> String {
        self.surface
            .frame
            .rows
            .iter()
            .map(|row| row.text.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Rebuild the frame from the current render state.
    pub(super) fn refresh(&mut self) {
        self.surface.refresh(&mut self.session, "quickshell");
    }

    /// Keep the shell in view: the note follows the shell's growth.
    ///
    /// The shell grows downwards, so the note scrolls by what the shell grew:
    /// the newest output stays where the user was looking. A shell the user
    /// scrolled away from is left where it is.
    fn follow(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        let previous = self.bounds.replace(bounds);
        if !self.grew {
            return;
        }
        self.grew = false;
        if self.in_tab {
            return;
        }
        let Some(handle) = self.note_scroll.clone() else {
            return;
        };
        let view = handle.bounds();
        // The shell was in view when it grew: the note follows it. A shell the
        // user scrolled away from is left alone.
        if let Some(previous) = previous
            && (previous.bottom() <= view.top() || previous.top() >= view.bottom())
        {
            return;
        }
        // The shell's foot is below the note's foot: the note scrolls down by
        // what is out of sight.
        let overflow = bounds.bottom() - view.bottom();
        if overflow <= px(0.0) {
            return;
        }
        let mut offset = handle.offset();
        offset.y -= overflow;
        handle.set_offset(offset);
        window.refresh();
    }

    /// Fit the grid to the space the quickshell is drawn in.
    fn fit(&mut self, cols: u16, rows: u16, cx: &mut Context<Self>) {
        if !self.surface.needs_resize(&self.session, cols, rows) {
            return;
        }
        let cell_width = self.surface.cell.width.as_f32() as u32;
        let cell_height = self.surface.cell.height.as_f32() as u32;
        let size = TerminalSize::new(cols, rows, cell_width, cell_height);
        match self.session.resize(size) {
            Ok(()) => {
                // A quickshell in the note grows with its output, so the newest
                // output is what it shows. A shell in a tab keeps the user's
                // place: the pane it sits in decides how tall it is.
                if !self.in_tab
                    && let Err(error) = self.session.scroll(vt::ScrollViewport::Bottom)
                {
                    tracing::debug!(%error, "quickshell: could not scroll to the end");
                }
                self.refresh();
            }
            Err(error) => tracing::error!(%error, "quickshell: resize failed"),
        }
        cx.notify();
    }
}

impl Render for Quickshell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.surface.font.is_none() {
            let (font, font_size, cell, _) = super::super::metrics::pane_metrics(cx);
            self.surface.font = Some(font);
            self.surface.font_size = font_size;
            self.surface.cell = cell;
            self.refresh();
        }
        if self._activation.is_none() {
            self._activation = Some(cx.observe_window_activation(window, |shell, window, cx| {
                let active = window.is_window_active();
                let focused = shell.focus.is_focused(window);
                if shell.set_window_active(active, focused) {
                    cx.notify();
                }
            }));
        }
        let active = window.is_window_active();
        let focused = self.focus.is_focused(window);
        self.set_window_active(active, focused);
        let prepaint_view = cx.entity();
        let paint_view = prepaint_view.clone();
        let cell = self.surface.cell;
        let in_tab = self.in_tab;
        // The cell height before the terminal has measured its font.
        let cell_height = if cell.height.as_f32() > 0.0 {
            cell.height
        } else {
            px(DEFAULT_CELL_HEIGHT)
        };
        // In the note the terminal is as tall as the session: it grows with its
        // output. In a tab it is as tall as the pane it sits in.
        let rows = if in_tab {
            0
        } else {
            self.session_lines().min(MAX_ROWS)
        };
        // The shell grew: the note follows it, so the newest output stays in
        // view.
        if rows > self.shown {
            self.shown = rows;
            self.grew = true;
        }
        let height = px(rows as f32 * cell_height.as_f32());
        div()
            .id("quickshell-surface")
            .key_context(super::super::KEY_CONTEXT)
            .w_full()
            // A shell in a tab is a terminal pane: the grid takes the whole
            // pane, and the panel's own background fills the padding.
            .when(in_tab, |this| {
                this.size_full()
                    .px(px(16.0))
                    .py(px(8.0))
                    .rounded(px(crate::theme::PANEL_RADIUS))
                    .bg(crate::theme::color(crate::theme::content()))
            })
            .when(!in_tab, |this| this.h(height))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|tty, event: &KeyDownEvent, _, cx| tty.on_key(event, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|tty, event: &MouseDownEvent, window, cx| {
                    tty.on_mouse_down(event, window, cx);
                }),
            )
            .on_mouse_move(cx.listener(|tty, event: &MouseMoveEvent, _, cx| {
                tty.on_mouse_move(event, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|tty, event: &MouseUpEvent, _, cx| tty.on_mouse_up(event, cx)),
            )
            // `on_mouse_up` fires only over the shell, so a release that lands
            // outside it would otherwise leave the drag live.
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|tty, event: &MouseUpEvent, _, cx| tty.on_mouse_up(event, cx)),
            )
            .on_scroll(cx.listener(|tty, event: &ScrollEvent, _, cx| {
                tty.on_scroll(event, cx);
            }))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let cols = (bounds.size.width.as_f32() / cell.width.as_f32())
                            .floor()
                            .max(1.0) as u16;
                        // The pane's height is the grid's height; the note's is
                        // the height of the session it shows.
                        let rows = if in_tab {
                            (bounds.size.height.as_f32() / cell_height.as_f32())
                                .floor()
                                .max(1.0) as u16
                        } else {
                            rows
                        };
                        prepaint_view.update(cx, |tty, cx| {
                            tty.origin = bounds.origin;
                            tty.fit(cols, rows, cx);
                            // The note scrolls with the shell's growth.
                            tty.follow(bounds, window);
                        });
                    },
                    move |bounds, (), window, cx| {
                        let (frame, shaped, images, selection, focused, blink_on) = {
                            let view = paint_view.read(cx);
                            (
                                view.surface.frame.clone(),
                                view.surface.shaped.clone(),
                                view.surface.images.clone(),
                                view.surface.selection,
                                view.focused,
                                view.surface.blink_on,
                            )
                        };
                        super::super::paint::paint_frame(
                            super::super::paint::FramePaint {
                                frame: &frame,
                                shaped: &shaped,
                                images: &images,
                                focused,
                                blink_on,
                                selection,
                                matches: &[],
                                current: None,
                                hover: None,
                                bounds,
                            },
                            window,
                            cx,
                        );
                        let drag_view = paint_view.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                drag_view
                                    .update(cx, |shell, cx| shell.on_window_mouse_move(event, cx));
                            }
                        });
                    },
                )
                .size_full(),
            )
    }
}
