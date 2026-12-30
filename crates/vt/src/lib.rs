//! Safe facade over the pinned libghostty-vt (`vtsys`).
//!
//! One [`Terminal`] owns the VT state a program writes into. It is `!Send`: libghostty-vt
//! objects belong to the thread that created them, and every call takes `&self`
//! or `&mut self` on that thread.
//!
//! - [`Terminal::write`] feeds bytes in; it never fails and may be called with a sequence
//!   split across calls.
//! - Effects a program raises while its bytes are parsed are queued and drained with
//!   [`Terminal::take_effects`]; nothing is written back to the terminal from a callback.
//! - [`Terminal::format`] renders the screen as [`Format::Plain`], [`Format::Vt`], or
//!   [`Format::Html`].
//! - [`capture::replay`] feeds bytes through a fresh terminal and hands back the screen
//!   as cells, as plain text, and as HTML.
//! - [`figure::svg`] draws that screen as an SVG figure, for a report that wants the
//!   image of a capture.
//!
//! Raw handles never leave this crate: every public type owns one or borrows one.

mod effects;
mod error;
mod formatter;
mod graphics;
mod handle;
mod mode;
mod render;
mod search;
mod selection;
mod terminal;

pub mod capture;
pub mod figure;
pub mod focus;
pub mod key;
pub mod mouse;
pub mod paste;

use std::ffi::CStr;

pub use capture::{Cell, Grid, Replay, replay};
pub use effects::{
    ClipboardContent, ClipboardLocation, ColorScheme, Effect, ProgressState, PromptKind,
};
pub use error::{Result, VtError};
pub use figure::{FigureStyle, svg};
pub use formatter::{Extras, Format, Formatter};
pub use graphics::{Graphics, Image, ImageFormat};
pub use mode::Mode;
pub use render::{
    Attributes, Colors, Cursor, CursorStyle, Dirty, ImageLayer, ImagePlacement, ImageProtocol,
    KittyPlacementKind, RenderState, Rgb, RowId, RowInfo, Rows, Underline, Wide,
};
pub use search::{Search, SearchStatus};
pub use selection::{Selection, SelectionAdjust, SelectionPoint, Space};
pub use terminal::{ScrollViewport, Scrollbar, Size, Terminal, TerminalOptions};

/// Version of the linked libghostty-vt, such as `1.0.2`.
pub fn version() -> &'static str {
    // SAFETY: `ghostty_version` returns a NUL-terminated string owned by the library
    // that is never NULL and stays valid for as long as the library is loaded.
    #[allow(unsafe_code)]
    let text = unsafe { CStr::from_ptr(vtsys::ghostty_version()) };
    text.to_str().unwrap_or("unknown")
}

#[cfg(test)]
mod tests {
    #[test]
    fn linked_version_matches_pin() {
        assert_eq!(super::version(), vtsys::PINNED_VERSION);
    }
}
