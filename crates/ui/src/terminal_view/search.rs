//! The find bar over a terminal's scrollback.
//!
//! The search itself belongs to libghostty-vt ([`vt::Search`]); this holds its state for
//! one pane, advances it a bounded step per pane tick, and keeps what the pane paints: the
//! matches around the viewport and the selected one, both in screen space so they survive
//! a scroll.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::*;
use vt::{Search, SearchStatus, Selection, Space, Terminal};

use crate::theme;

use super::TerminalView;

/// How many search ticks one pane tick may spend. Bounded so a large scrollback is searched
/// without holding up the frame; a tick is the library's own unit of work.
const TICKS_PER_FRAME: usize = 8;

/// An open find bar.
pub(super) struct SearchBar {
    search: Search,
    /// The field the needle is typed in.
    input: Entity<InputState>,
    status: SearchStatus,
    total: usize,
    /// The selected match's index into the library's newest-first list.
    selected: Option<usize>,
    /// The matches on the rows around the viewport, in screen space.
    matches: Vec<Selection>,
    /// The selected match, in screen space.
    current: Option<Selection>,
    _events: Subscription,
}

impl SearchBar {
    pub(super) fn new(search: Search, input: Entity<InputState>, events: Subscription) -> Self {
        Self {
            search,
            input,
            status: SearchStatus::Complete,
            total: 0,
            selected: None,
            matches: Vec::new(),
            current: None,
            _events: events,
        }
    }

    /// The field the needle is typed in.
    pub(super) fn input(&self) -> &Entity<InputState> {
        &self.input
    }

    /// The matches to tint, in screen space.
    pub(super) fn matches(&self) -> &[Selection] {
        &self.matches
    }

    /// The selected match, in screen space.
    pub(super) fn current(&self) -> Option<Selection> {
        self.current
    }

    /// What the bar says about the matches: `3 of 12`, `No results`, or nothing at all
    /// while the needle is empty.
    pub(super) fn counter(&self) -> SharedString {
        if self.search.needle().is_empty() {
            return SharedString::default();
        }
        if self.total == 0 {
            return SharedString::from(if self.status == SearchStatus::Complete {
                "No results"
            } else {
                "Searching…"
            });
        }
        match self.selected {
            Some(index) => SharedString::from(format!("{} of {}", index + 1, self.total)),
            None => SharedString::from(format!("{} matches", self.total)),
        }
    }

    /// Whether the search still has work to do before its results are complete.
    pub(super) fn pending(&self) -> bool {
        self.status != SearchStatus::Complete
    }

    /// Look for `needle` instead.
    pub(super) fn set_needle(&mut self, needle: &str) {
        if let Err(error) = self.search.set_needle(needle) {
            tracing::debug!(%error, "terminal: could not set the search needle");
        }
        self.status = SearchStatus::FeedRequired;
    }

    /// Read the terminal and make one bounded step of progress; whether anything the pane
    /// paints changed.
    pub(super) fn advance(&mut self, terminal: &Terminal) -> bool {
        match self.search.advance(TICKS_PER_FRAME) {
            Ok(status) => self.status = status,
            Err(error) => {
                tracing::debug!(%error, "terminal: search step failed");
                self.status = SearchStatus::Complete;
            }
        }
        self.sync(terminal)
    }

    /// Select the next match, toward older content; whether there was one to select.
    pub(super) fn select_next(&mut self, terminal: &Terminal) -> bool {
        self.select(terminal, Search::select_next)
    }

    /// Select the previous match, toward newer content.
    pub(super) fn select_previous(&mut self, terminal: &Terminal) -> bool {
        self.select(terminal, Search::select_previous)
    }

    fn select(&mut self, terminal: &Terminal, step: fn(&mut Search) -> vt::Result<bool>) -> bool {
        let selected = match step(&mut self.search) {
            Ok(selected) => selected,
            Err(error) => {
                tracing::debug!(%error, "terminal: could not select a match");
                false
            }
        };
        self.sync(terminal);
        selected
    }

    /// Re-read what the library found; whether the pane has to repaint.
    fn sync(&mut self, terminal: &Terminal) -> bool {
        let total = self.search.total_matches().unwrap_or(0);
        let selected = self.search.selected_index().ok().flatten();
        // The library lists matches in viewport space and a page at a time, so a match it
        // lists can sit outside the viewport; one that cannot be converted is not painted.
        let matches: Vec<Selection> = self
            .search
            .viewport_matches(terminal)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|found| terminal.selection_in(found, Space::Screen).ok())
            .collect();
        let current = self.search.selected_match(terminal).ok().flatten();
        let changed = total != self.total
            || selected != self.selected
            || matches != self.matches
            || current != self.current;
        self.total = total;
        self.selected = selected;
        self.matches = matches;
        self.current = current;
        changed
    }
}

/// The find bar, floating over the top-right corner of the pane.
pub(super) fn overlay(bar: &SearchBar, cx: &mut Context<TerminalView>) -> AnyElement {
    let input = bar.input.clone();
    let counter = bar.counter();
    div()
        .id("terminal-search")
        .test_support()
        .absolute()
        .top(px(8.0))
        .right(px(24.0))
        .w(px(320.0))
        .p_2()
        .flex()
        .flex_col()
        .gap_1()
        .rounded(px(theme::RADIUS))
        .border_1()
        .border_color(theme::color(theme::border()))
        .bg(theme::color(theme::surface()))
        .shadow_md()
        // A press inside the bar is not a press on the grid, which would close it.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                view.close_search(window, cx);
                cx.stop_propagation();
            }
        }))
        .child(
            div()
                .h(px(30.0))
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .border_1()
                .border_color(theme::color(theme::border()))
                .rounded(px(theme::RADIUS))
                .child(
                    Input::new(&input)
                        .appearance(false)
                        .bordered(false)
                        .h_full()
                        .w_full()
                        .text_size(px(theme::UI_SIZE)),
                ),
        )
        .child(
            div()
                .px_1()
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(theme::SMALL_SIZE))
                .text_color(theme::color(theme::muted()))
                .child(counter)
                .child("Enter next · Shift+Enter previous · Esc closes"),
        )
        .into_any_element()
}
