//! Render state: the screen as rows and cells, ready to paint.
//!
//! A [`RenderState`] is a snapshot of one terminal: call [`update`](RenderState::update)
//! after writing to the terminal, walk the rows it captured, and [`clean`](RenderState::clean)
//! once they are painted. Row and cell data is only valid until the next update, so nothing
//! here hands out a borrow that can outlive the walk.

mod cells;
mod state;
mod style;
mod types;

pub use self::{
    cells::Cells,
    state::RenderState,
    types::{
        Attributes, Colors, Cursor, CursorStyle, Dirty, ImageLayer, ImagePlacement, ImageProtocol,
        KittyPlacementKind, Rgb, RowId, RowInfo, Rows, Underline, Wide,
    },
};
