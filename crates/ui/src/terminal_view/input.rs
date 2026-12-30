//! Input for a terminal pane: the keys the program is sent, the pointer and selection the
//! pane handles itself, the clipboard, and the state the pane watches while the user types.
//!
//! Each concern has its own module; the items the rest of the pane calls are re-exported
//! here, so `input::` paths stay the ones the pane already uses.

mod clipboard;
mod command;
mod focus;
mod ime;
mod keys;
mod mouse;
mod paths;
mod selection;

pub(super) use clipboard::clipboard_text;
#[cfg(test)]
pub(super) use clipboard::escaped_path_list;
pub(super) use keys::key_event;

// The pane's tests read the clipboard's representations through this module.
#[cfg(test)]
pub(super) use clipboard::{clipboard_contents, clipboard_paste_text};
