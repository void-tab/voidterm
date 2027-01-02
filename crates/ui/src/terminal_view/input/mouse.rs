//! The pointer: presses, drags and releases, the mouse reports a program asked for, and the
//! cell a pointer position maps to.

use super::super::render::cell_under;
use super::super::*;
use gpui_kit::MouseButton;
use vt::key::Mods;

pub(in crate::terminal_view) fn program_button(
    button: MouseButton,
) -> Option<vt::mouse::MouseButton> {
    match button {
        MouseButton::Left => Some(vt::mouse::MouseButton::Left),
        MouseButton::Right => Some(vt::mouse::MouseButton::Right),
        MouseButton::Middle => Some(vt::mouse::MouseButton::Middle),
        MouseButton::Navigate(_) => None,
    }
}

impl TerminalView {
    pub(in crate::terminal_view) fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus.focus(window, cx);
        // A press on the grid closes the find bar: its field no longer holds the keyboard.
        if self.search.take().is_some() {
            cx.notify();
        }
        // A press on the scrollbar indicator takes hold of its thumb: the history
        // follows the pointer from there.
        if event.button == MouseButton::Left
            && let Some(y) = self.scrollbar_hit(event.position)
        {
            // The thumb takes the pointer over from a selection that was still live.
            self.surface.end_drag();
            self.scrollbar_grab(y, cx);
            return;
        }
        // Ctrl+click opens the link under the pointer, whether the program wrote an OSC 8
        // hyperlink or merely printed a URL, or opens the file a printed path names.
        if event.button == MouseButton::Left && event.modifiers.control {
            let point = self.screen_point(event.position);
            if let Some(link) = links::link_hit_at(self.session.terminal(), point) {
                links::open(&link.target);
                return;
            }
            if let Some(target) = self.path_target(point) {
                cx.emit(TerminalEvent::OpenPath {
                    path: target.path,
                    line: target.line,
                    column: target.column,
                    remote: self.remote.as_ref().map(|host| host.alias().to_owned()),
                });
                return;
            }
        }
        if self.program_wants_mouse(event.modifiers) {
            if let Some(button) = program_button(event.button) {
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
        if event.button == MouseButton::Middle {
            self.paste_primary(cx);
            return;
        }
        if event.button != MouseButton::Left {
            return;
        }

        self.surface.select_at(
            self.session.size(),
            self.session.terminal(),
            self.canvas.origin,
            event.position,
            event.click_count,
            event.modifiers.alt,
        );
        cx.notify();
    }

    pub(in crate::terminal_view) fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        self.pointer = Some(event.position);
        self.control = event.modifiers.control;
        self.refresh_hover_link(cx);
        // The indicator is thin: resting the pointer on it widens it, so it reads as
        // something the pointer can take hold of.
        let hovered = self.scrollbar_hit(event.position).is_some();
        if hovered != self.scrollbar_hover {
            self.scrollbar_hover = hovered;
            cx.notify();
        }
        if self.scrollbar_drag.is_some() {
            // A release outside the pane never reaches `on_mouse_up`, which only fires
            // while its element is hovered. A move with no button held is never part of
            // the drag, so it ends the drag here.
            if event.pressed_button != Some(MouseButton::Left) {
                self.scrollbar_drag = None;
                return;
            }
            self.scrollbar_drag_to(event.position.y.as_f32(), cx);
            return;
        }
        if self.surface.drag.is_some() {
            self.on_window_mouse_move(event, cx);
            return;
        }
        if self.program_wants_mouse(event.modifiers) {
            // Motion carries the button that is actually held (or none), so drags in a
            // button-tracking program keep reporting the button the press named.
            let held = event.pressed_button.and_then(program_button);
            self.send_mouse(
                held,
                vt::mouse::MouseAction::Motion,
                event.position,
                event.modifiers,
                cx,
            );
        }
    }

    pub(in crate::terminal_view) fn on_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        cx: &mut Context<Self>,
    ) {
        if self.scrollbar_drag.take().is_some() {
            return;
        }
        if self.surface.drag.is_some() {
            self.surface.end_drag();
            self.publish_primary_selection(cx);
            if super::super::options::options().copy_on_select && self.surface.selection.is_some() {
                self.copy_selection(cx);
            }
            return;
        }
        if self.program_wants_mouse(event.modifiers)
            && let Some(button) = program_button(event.button)
        {
            self.send_mouse(
                Some(button),
                vt::mouse::MouseAction::Release,
                event.position,
                event.modifiers,
                cx,
            );
        }
    }

    /// Extend a live selection drag to `position`, including while the pointer is
    /// outside the pane, and start or update edge auto-scroll.
    pub(in crate::terminal_view) fn on_window_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.surface.drag.is_none() {
            return;
        }
        // A release outside the pane never reaches `on_mouse_up`, which only fires
        // while its element is hovered. A move with no button held ends the drag.
        if event.pressed_button != Some(MouseButton::Left) {
            self.surface.end_drag();
            return;
        }
        self.drag_selection_to(event.position, cx);
    }

    /// Move the live selection's head to `position` and update edge auto-scroll.
    pub(in crate::terminal_view) fn drag_selection_to(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let changed = self.surface.drag_to(
            self.session.size(),
            self.session.terminal(),
            self.canvas.origin,
            position,
        );
        self.surface
            .auto_scroll_for(position, self.canvas, cx, Self::auto_scroll_tick);
        if changed {
            cx.notify();
        }
    }

    /// One auto-scroll frame: move the viewport toward the pointer and extend the
    /// selection to the rows that scrolled into view.
    pub(in crate::terminal_view) fn auto_scroll_tick(
        &mut self,
        delta: Pixels,
        cx: &mut Context<Self>,
    ) {
        if self.surface.drag.is_none() || !self.surface.scroll_drag(delta) {
            return;
        }
        self.refresh(cx);
        if let Some(position) = self.surface.auto_scroll.last_drag_position {
            let _ = self.surface.drag_to(
                self.session.size(),
                self.session.terminal(),
                self.canvas.origin,
                position,
            );
        }
        cx.notify();
    }

    /// Whether the program owns mouse input (Shift overrides, as in every terminal).
    pub(in crate::terminal_view) fn program_wants_mouse(&self, modifiers: Modifiers) -> bool {
        !modifiers.shift && self.session.terminal().mouse_tracking().unwrap_or(false)
    }

    /// The viewport cell under a pointer position.
    pub(in crate::terminal_view) fn viewport_cell(&self, position: Point<Pixels>) -> (u16, u16) {
        let size = self.session.size();
        cell_under(
            position,
            self.canvas.origin,
            self.surface.cell,
            size.cols,
            size.rows,
            self.surface.frame.scroll,
        )
    }

    /// The screen-space selection point under a pointer position.
    ///
    /// Screen space is scroll-invariant: scrolling the viewport does not change what the
    /// selection covers.
    pub(in crate::terminal_view) fn screen_point(&self, position: Point<Pixels>) -> SelectionPoint {
        let (x, y) = self.viewport_cell(position);
        let offset = self
            .session
            .terminal()
            .scrollbar()
            .map(|bar| bar.offset as u32)
            .unwrap_or(0);
        SelectionPoint::new(x, offset + u32::from(y), Space::Screen)
    }

    pub(in crate::terminal_view) fn send_mouse(
        &mut self,
        button: Option<vt::mouse::MouseButton>,
        action: vt::mouse::MouseAction,
        position: Point<Pixels>,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let mut encoder = match vt::mouse::MouseEncoder::new() {
            Ok(encoder) => encoder,
            Err(error) => {
                tracing::error!(%error, "terminal: mouse encoder");
                return;
            }
        };
        if let Err(error) = encoder.set_from_terminal(self.session.terminal()) {
            tracing::debug!(%error, "terminal: mouse sync");
        }
        if let Err(error) =
            encoder.set_geometry(vt::mouse::MouseGeometry::from_size(self.session.size()))
        {
            tracing::debug!(%error, "terminal: mouse geometry");
        }

        let mut event = match vt::mouse::MouseEvent::new() {
            Ok(event) => event,
            Err(error) => {
                tracing::error!(%error, "terminal: mouse event");
                return;
            }
        };
        let _ = event.set_action(action);
        // A motion event carries the held button, or no button at all. A release has no
        // button pressed from that point on; a press and a drag do.
        let held = button.is_some() && action != vt::mouse::MouseAction::Release;
        let _ = encoder.set_any_button_pressed(held);
        let _ = encoder.set_track_last_cell(true);
        match button {
            Some(button) => {
                let _ = event.set_button(button);
            }
            None => {
                let _ = event.clear_button();
            }
        }
        let mut mods = Mods::NONE;
        if modifiers.shift {
            mods |= Mods::SHIFT;
        }
        if modifiers.control {
            mods |= Mods::CTRL;
        }
        if modifiers.alt {
            mods |= Mods::ALT;
        }
        let _ = event.set_mods(mods);
        // The encoder takes surface pixels from the pane's top-left, not window pixels.
        let local = position - self.canvas.origin;
        let _ = event.set_position(local.x.as_f32(), local.y.as_f32());

        let mut bytes = Vec::new();
        if let Err(error) = encoder.encode(&event, &mut bytes) {
            tracing::debug!(%error, "terminal: mouse encode");
            return;
        }
        if !bytes.is_empty()
            && let Err(error) = self.session.write_raw(&bytes)
        {
            tracing::error!(%error, "terminal: mouse write");
        }
        self.tick(cx);
    }
}
