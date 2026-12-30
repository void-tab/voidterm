//! Terminal-wide options read once from the config file: scrollback depth, default
//! cursor, and copy-on-select. A config change takes effect on the next start.

use std::cell::Cell;

use crate::settings::Settings;

/// The terminal options the config file chooses.
#[derive(Clone, Copy)]
pub(crate) struct TerminalOptions {
    pub(crate) scrollback_lines: usize,
    pub(crate) cursor_style: vt::CursorStyle,
    pub(crate) cursor_blink: bool,
    pub(crate) copy_on_select: bool,
}

thread_local! {
    /// Read once per process: every pane lives on the GPUI thread, and the config is
    /// a startup option rather than a live setting for these fields.
    static OPTIONS: Cell<Option<TerminalOptions>> = const { Cell::new(None) };
}

/// The terminal options in effect.
pub(crate) fn options() -> TerminalOptions {
    OPTIONS.with(|cached| match cached.get() {
        Some(options) => options,
        None => {
            let settings = Settings::load();
            let options = TerminalOptions {
                scrollback_lines: settings.terminal_scrollback_lines as usize,
                cursor_style: settings.terminal_cursor_style.to_vt(),
                cursor_blink: settings.terminal_cursor_blink,
                copy_on_select: settings.terminal_copy_on_select,
            };
            cached.set(Some(options));
            options
        }
    })
}

/// How many lines of scrollback a terminal keeps.
pub(crate) fn scrollback_lines() -> usize {
    options().scrollback_lines
}
