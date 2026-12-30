//! Terminal grid rendering, split by responsibility.
//!
//! [`colors`] holds the palette conversions, [`picking`] maps pointer positions
//! and selections onto cells, [`glyphs`] the Block Elements geometry, [`frame`]
//! builds a frame from the VT render state, [`view`] the pane's `Render` glue,
//! [`tick`] the pump and process polling, [`lifecycle`] the grid's theme, size
//! and refresh plumbing, and [`search`] the find bar over the scrollback.
//!
//! The free functions below are re-exported from their children so siblings
//! keep reaching them through `render::…` after the split.

mod colors;
mod frame;
mod glyphs;
mod lifecycle;
mod picking;
mod search;
mod tick;
mod view;

pub(super) use colors::{color, foreground, rgb};
pub(super) use frame::build_frame;
pub(super) use picking::{cell_under, selection_columns};

// The frame builder reaches the glyph geometry through the private `glyphs`
// module; only the pane's tests call it through `render::block_shape`.
#[cfg(test)]
pub(super) use glyphs::block_shape;
