//! The pane's `Render` impl: focus bookkeeping, the element tree, and the
//! prepaint/paint canvases that size, paint, and report the grid.

use std::time::Instant;

use gpui_kit::*;

use super::super::paint::{FramePaint, paint_frame, paint_scrollbar};
use super::super::{KEY_CONTEXT, PANE_PADDING, TerminalView, search, stats, window_id, zoom};
use crate::theme;

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The focus listener activates on a deferred flush, so the pane that grabs focus right
        // after construction would paint unfocused; reconcile against the live handle instead.
        // The focus belongs to the window: a pane shown in two windows is focused in the
        // one that has the keyboard.
        let id = window_id(window);
        let focused = self.focus.is_focused(window);
        if focused != self.focused.get(&id).copied().unwrap_or(false) {
            self.focused.insert(id, focused);
            if focused {
                // The keyboard is here: the grid follows this window's size.
                self.grid_owner = Some(id);
            }
            // The cursor's shape is the window's own: the pane repaints, the grid does not.
            cx.notify();
        }
        self.window_active.insert(id, window.is_window_active());
        // The shared font size can change from any pane's zoom or the settings dialog;
        // notice it when this pane is drawn rather than waiting for a tick.
        let font_size = px(zoom::font_size());
        if font_size != self.surface.font_size {
            self.apply_font_size(font_size, cx);
        }
        let prepaint_view = cx.entity();
        let paint_view = prepaint_view.clone();
        let cell = self.surface.cell;
        let search = self.search.as_ref().map(|bar| search::overlay(bar, cx));
        let ime_marked = self.ime_marked.clone().map(|text| {
            div()
                .absolute()
                .bottom(px(48.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(theme::RADIUS))
                        .border_1()
                        .border_color(theme::color(theme::accent()))
                        .bg(theme::color(theme::surface()))
                        .text_size(px(theme::SMALL_SIZE))
                        .text_color(theme::color(theme::text()))
                        .child(text),
                )
        });
        let progress = self.progress.map(|(state, percent)| {
            let (label, color) = match state {
                vt::ProgressState::Set => (
                    format!("{}%", percent.unwrap_or(0)),
                    theme::color(theme::accent()),
                ),
                vt::ProgressState::Error => ("!".to_owned(), theme::color(theme::error())),
                vt::ProgressState::Indeterminate => ("…".to_owned(), theme::color(theme::accent())),
                vt::ProgressState::Pause => ("Ⅱ".to_owned(), theme::color(theme::muted())),
                _ => ("".to_owned(), theme::color(theme::accent())),
            };
            div()
                .absolute()
                .top(px(12.0))
                .right(px(18.0))
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(theme::RADIUS))
                .border_1()
                .border_color(color)
                .bg(theme::color(theme::surface()))
                .text_size(px(theme::SMALL_SIZE))
                .text_color(color)
                .child(label)
        });
        let exit_notice = self.exit_notice.clone().map(|message| {
            div()
                .absolute()
                .bottom(px(16.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(theme::RADIUS))
                        .border_1()
                        .border_color(theme::color(theme::border()))
                        .bg(theme::color(theme::surface()))
                        .text_size(px(theme::SMALL_SIZE))
                        .text_color(theme::color(theme::muted()))
                        .child(message),
                )
        });
        let background = self.background_color();

        div()
            .id("terminal")
            .key_context(KEY_CONTEXT)
            .size_full()
            // The find bar floats over the grid's top-right corner.
            .relative()
            // The pane's own background fills the padding, so the grid still reads
            // edge-to-edge; the inset matches the split pane header's horizontal padding.
            .px(px(PANE_PADDING))
            .py(px(8.0))
            // The panel rounds its corners, but GPUI clips children to a plain rect: this
            // square background would paint over the bottom arcs. Rounding it to the panel
            // radius keeps every corner an arc.
            .rounded(px(theme::PANEL_RADIUS))
            .bg(background)
            .track_focus(&self.focus)
            .on_key_down(
                cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    this.on_key(event, window, cx)
                }),
            )
            .on_key_up(
                cx.listener(|this, event: &KeyUpEvent, window, cx| {
                    this.on_key_up(event, window, cx)
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.on_mouse_down(event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.on_mouse_down(event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.on_mouse_down(event, window, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| this.on_mouse_up(event, cx)),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, event: &MouseUpEvent, _, cx| this.on_mouse_up(event, cx)),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseUpEvent, _, cx| this.on_mouse_up(event, cx)),
            )
            // `on_mouse_up` fires only over the pane, so a release that lands outside it
            // would otherwise leave the drag live.
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, cx| this.on_mouse_up(event, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Right,
                cx.listener(|this, event: &MouseUpEvent, _, cx| this.on_mouse_up(event, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseUpEvent, _, cx| this.on_mouse_up(event, cx)),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.on_mouse_move(event, cx);
            }))
            .on_mouse_exit(cx.listener(|this, _, _, cx| {
                this.pointer = None;
                if this.scrollbar_hover {
                    this.scrollbar_hover = false;
                    cx.notify();
                }
                this.refresh_hover_link(cx);
            }))
            .on_modifiers_changed(cx.listener(|this, event, _, cx| {
                this.on_modifiers_changed(event, cx);
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                this.on_scroll(event, cx);
            }))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let cols = (bounds.size.width.as_f32() / cell.width.as_f32())
                            .floor()
                            .max(1.0) as u16;
                        let rows = (bounds.size.height.as_f32() / cell.height.as_f32())
                            .floor()
                            .max(1.0) as u16;
                        let layout_animating = crate::layout_motion::animating(window);
                        prepaint_view.update(cx, |view, cx| {
                            view.canvas = bounds;
                            // The grid belongs to the window with the keyboard: two
                            // windows showing the same shell would otherwise resize it
                            // back and forth.
                            if view.grid_owner.is_none() {
                                // The first window to show the grid sizes it.
                                view.grid_owner = Some(id);
                            }
                            if view.grid_owner == Some(id) && !layout_animating {
                                view.fit(cols, rows, cx);
                            }
                        });
                    },
                    move |bounds, (), window, cx| {
                        let paint_started = stats::enabled().then(Instant::now);
                        let id = window_id(window);
                        let (
                            frame,
                            shaped,
                            images,
                            selection,
                            matches,
                            current,
                            focused,
                            blink_on,
                            thumb,
                            edge,
                            bar_hover,
                            hover,
                        ) = {
                            let view = paint_view.read(cx);
                            // The window's activation is part of the focus: an inactive
                            // window draws the steady outline instead of a blinking cursor.
                            let focused = view.focused.get(&id).copied().unwrap_or(false)
                                && view.window_active.get(&id).copied().unwrap_or(false);
                            let (matches, current) = view
                                .search
                                .as_ref()
                                .map(|bar| (bar.matches().to_vec(), bar.current()))
                                .unwrap_or_default();
                            (
                                view.surface.frame.clone(),
                                view.surface.shaped.clone(),
                                view.surface.images.clone(),
                                view.surface.selection,
                                matches,
                                current,
                                focused,
                                view.surface.blink_on,
                                view.scrollbar_thumb(),
                                view.pane_right(),
                                view.scrollbar_hover,
                                view.hover_link,
                            )
                        };
                        paint_frame(
                            FramePaint {
                                frame: &frame,
                                shaped: &shaped,
                                images: &images,
                                focused,
                                blink_on,
                                selection,
                                matches: &matches,
                                current,
                                hover,
                                bounds,
                            },
                            window,
                            cx,
                        );
                        paint_scrollbar(thumb, bounds, edge, bar_hover, window);
                        {
                            let focus = paint_view.read(cx).focus.clone();
                            window.handle_input(
                                &focus,
                                gpui_kit::ElementInputHandler::new(bounds, paint_view.clone()),
                                cx,
                            );
                        }
                        if let Some(started) = paint_started {
                            paint_view.update(cx, |view, _| view.stats.paint(started.elapsed()));
                        }
                        // Selection drags can continue outside the pane: a window-level
                        // listener sees those moves so the selection and edge auto-scroll
                        // follow the pointer everywhere.
                        let drag_view = paint_view.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                drag_view
                                    .update(cx, |view, cx| view.on_window_mouse_move(event, cx));
                            }
                        });
                    },
                )
                .size_full(),
            )
            .children(search)
            .children(ime_marked)
            .children(progress)
            .children(exit_notice)
            .into_any_element()
    }
}
