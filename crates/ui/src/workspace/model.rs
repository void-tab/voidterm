//! The window's pane, tab, and space model.
//!
//! `pane` holds a pane's content and the direction focus moves in, and `pane_node` the split
//! tree that arranges panes. `tab` and `document` hold a tab and the note editor it can show,
//! and `plugin` what a plugin's threads deliver to the UI thread. `space` holds what a space
//! is, and the identity a window and the session file name it by.

use super::*;

mod document;
mod pane;
mod pane_node;
mod plugin;
mod space;
mod tab;

pub(in crate::workspace) use self::document::Document;
pub(in crate::workspace) use self::pane::Pane;
pub use self::pane::PaneDirection;
pub(in crate::workspace) use self::pane_node::PaneNode;
pub(crate) use self::plugin::{PluginAsync, PluginDialog};
// `RemoteLink` and `next_space_id` are named only inside the space model; the model keeps
// them on its path anyway.
#[allow(unused_imports)]
pub(in crate::workspace) use self::space::{
    RemoteLink, SpaceEntry, SpaceId, SpaceKind, next_space_id,
};
pub(in crate::workspace) use self::tab::{ClosedTab, Tab};
