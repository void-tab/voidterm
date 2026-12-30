//! The find bar over the pane's scrollback: opening and closing it, feeding it
//! the field's text, and stepping through matches.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;

use super::super::TerminalView;
use super::super::search::SearchBar;

impl TerminalView {
    /// Whether the find bar is open over this pane.
    pub fn is_searching(&self) -> bool {
        self.search.is_some()
    }

    /// Open the find bar over this pane's scrollback.
    pub(crate) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_some() {
            return;
        }
        let search = match vt::Search::new(self.session.terminal()) {
            Ok(search) => search,
            Err(error) => {
                tracing::error!(%error, "terminal: could not open a search");
                return;
            }
        };
        let input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::from("Find")));
        let events =
            cx.subscribe_in(
                &input,
                window,
                |view, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => view.search_needle_changed(cx),
                    InputEvent::PressEnter { shift, .. } => view.search_step(*shift, window, cx),
                    _ => {}
                },
            );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.search = Some(SearchBar::new(search, input, events));
        cx.notify();
    }

    /// Close the find bar and give the keyboard back to the grid.
    pub(crate) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    /// The find bar's field changed: search for what it holds.
    pub(in crate::terminal_view) fn search_needle_changed(&mut self, cx: &mut Context<Self>) {
        let Some(bar) = self.search.as_mut() else {
            return;
        };
        let needle = bar.input().read(cx).value().to_string();
        bar.set_needle(&needle);
        self.surface.wake_tick();
        cx.notify();
    }

    /// Enter in the find bar: move to the next match, or the previous one with Shift.
    ///
    /// The library scrolls the viewport to the match it selected; [`Self::refresh`] adopts
    /// that move into the painted position.
    pub(in crate::terminal_view) fn search_step(
        &mut self,
        previous: bool,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = &self.session;
        let Some(bar) = self.search.as_mut() else {
            return;
        };
        if previous {
            bar.select_previous(session.terminal());
        } else {
            bar.select_next(session.terminal());
        }
        self.refresh(cx);
        cx.notify();
    }
}
