//! The frame a paint pass walks: rows of styled text, background spans, and
//! block-element sprites, reused across frames by row identity.

use super::*;

/// One frame of the grid, ready to paint.
pub(super) struct Frame {
    pub(super) cell: Size<Pixels>,
    pub(super) font_size: Pixels,
    pub(super) colors: Colors,
    /// The background the pane and tab follow: the terminal's default, or the
    /// background a TUI paints across most of the grid.
    pub(super) background: Rgb,
    pub(super) cursor: Option<Cursor>,
    /// How far the grid is shifted up for sub-row smooth scrolling. Always less than one
    /// cell tall; the viewport's first row is the integer part of the scroll position.
    pub(super) scroll: Pixels,
    /// The screen row the viewport's first painted row belongs to. Selection is stored in
    /// screen space, so the paint pass maps each row through this without a frame rebuild.
    pub(super) first_screen_row: u32,
    pub(super) rows: Vec<RowFrame>,
}

#[derive(Clone)]
pub(super) struct RowFrame {
    /// Identity of this row content, bumped whenever the row is rebuilt so shaped
    /// glyphs survive paints that only move overlays or the cursor.
    pub(super) key: u64,
    /// Row position relative to the viewport; negative for the overscan row above it.
    pub(super) y: i32,
    pub(super) text: SharedString,
    pub(super) runs: Rc<Vec<TextRun>>,
    /// The text-bearing cells of the row, in byte order, for aligning shaped glyphs
    /// to the terminal grid when a fallback font's advance differs from a cell.
    pub(super) cells: Rc<Vec<RowCell>>,
    /// Cells whose background is not the default, as `(column, color)`.
    pub(super) backgrounds: Rc<Vec<(u16, Hsla)>>,
    /// The explicit background covering every cell of this row, with its cell count,
    /// when one color paints the whole row.
    pub(super) background_fill: Option<(Rgb, u16)>,
    /// Block-element cells painted as geometry instead of font glyphs.
    pub(super) sprites: Rc<Vec<RowSprite>>,
    /// Cell-aligned lines the shaped font run cannot express: double/dotted/dashed
    /// underlines and overlines.
    pub(super) decorations: Rc<Vec<RowDecoration>>,
}

/// One horizontal line decoration on a cell span.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RowDecoration {
    pub(super) column: u16,
    pub(super) width: u8,
    pub(super) color: Hsla,
    pub(super) kind: DecorationKind,
}

/// The line style of a [`RowDecoration`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DecorationKind {
    DoubleUnderline,
    DottedUnderline,
    DashedUnderline,
    Overline,
}

/// One text-bearing cell's place in a row's shaped text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RowCell {
    /// Byte offset into the row's text.
    pub(super) start: u32,
    /// Byte length in the row's text.
    pub(super) len: u32,
    /// The grid column where the cell starts.
    pub(super) column: u16,
    /// How many grid columns the cell occupies (2 for a wide character).
    pub(super) width: u8,
}

/// A block-element cell (U+2580–U+259F) painted as cell-aligned quads.
///
/// Ghostty synthesizes these glyphs in its renderer rather than drawing the font's
/// box, so blocks tile edge to edge and shades are solid translucent cells. voidterm
/// records the geometry while building the row and skips shaping the character,
/// which keeps the font's 1.32em block out of a 1.35em cell and the shade glyph's
/// dot dither out of solid geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RowSprite {
    /// Cell column within the row.
    pub(super) column: u16,
    /// Foreground color resolved for the cell (inverse, faint, invisible applied).
    pub(super) color: Hsla,
    /// The block element's inked area.
    pub(super) shape: BlockShape,
}

/// The inked area of one block element.
///
/// Rectangles are fractions of the cell in eighths from its top-left corner, so
/// every edge lands on a half or eighth boundary. A composite quadrant character
/// merges into at most two rectangles; each shade paints the full cell at a share
/// of the foreground (`0x40`/`0x80`/`0xc0`), matching Ghostty's sprite renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BlockShape {
    pub(super) rects: [[u8; 4]; 2],
    pub(super) count: u8,
    pub(super) alpha: u8,
}

/// The rows a frame last painted, by identity.
///
/// A row that changed position but not content keeps its [`vt::RowId`], so the frame
/// reuses the text and style runs built for it instead of walking every cell again.
pub(super) type RowCache = HashMap<vt::RowId, RowFrame>;

/// Shaped lines for the rows of the current frame, keyed by row content and font size.
///
/// Shaping is the expensive part of painting and depends only on the row's text, runs and
/// font size. Selection, search, hover and cursor blink repaint the same rows over and
/// over; the cache keeps them from re-shaping on every paint.
pub(super) type ShapedCache =
    std::rc::Rc<std::cell::RefCell<HashMap<(u64, u32), std::rc::Rc<gpui_kit::ShapedLine>>>>;
