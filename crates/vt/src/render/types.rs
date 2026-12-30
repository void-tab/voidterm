use vtsys::GhosttyColorRgb;

/// SGR underline styles, from the style flags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// How a cell relates to the wide character it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wide {
    /// An ordinary single-column cell.
    Narrow,
    /// The leading cell of a double-width character.
    Wide,
    /// The trailing half of a double-width character; do not draw it.
    SpacerTail,
    /// The leading half of a character that begins to the left of the screen.
    SpacerHead,
}

/// How a cell is decorated, in the terms a renderer needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attributes {
    pub bold: bool,
    pub italic: bool,
    pub faint: bool,
    pub blink: bool,
    pub inverse: bool,
    pub invisible: bool,
    pub strikethrough: bool,
    pub overline: bool,
    pub underline: Underline,
    /// An explicit underline color (SGR 58), when the cell sets one.
    pub underline_color: Option<Rgb>,
}

/// An RGB color, 8 bits per channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl From<GhosttyColorRgb> for Rgb {
    fn from(color: GhosttyColorRgb) -> Self {
        Self {
            r: color.r,
            g: color.g,
            b: color.b,
        }
    }
}

/// The colors a frame paints with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colors {
    pub background: Rgb,
    pub foreground: Rgb,
    /// The cursor color, when the terminal state sets one; otherwise the foreground.
    pub cursor: Option<Rgb>,
    pub palette: [Rgb; 256],
}

/// Where the cursor is and how it looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    /// Zero-based column.
    pub x: u16,
    /// Zero-based row of the viewport.
    pub y: u16,
    /// The cursor sits on the trailing half of a wide character.
    pub wide_tail: bool,
    pub visible: bool,
    pub blinking: bool,
    /// The program is reading a password; nothing may be echoed to the screen.
    pub password_input: bool,
    pub style: CursorStyle,
}

/// The shape a cursor is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorStyle {
    Bar,
    Block,
    Underline,
    BlockHollow,
}

/// Which rows a walk visits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rows {
    /// Every captured row, dirty or not.
    All,
    /// Only rows that changed since the last clean.
    Dirty,
}

/// A row's identity across render-state updates.
///
/// Two ids are the same when both words are equal; the value is otherwise opaque. A row
/// that moves in the viewport (smooth scrolling, a scroll region, new output) keeps its
/// id, so a renderer can reuse the work it did for that row. An id is never reused for
/// different content, and a zero id is never valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RowId(pub(crate) [u64; 2]);

/// Facts about the row the walk is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowInfo {
    /// The row this snapshot holds, for reuse across updates.
    pub id: RowId,
    /// Row position relative to the viewport: `0..rows` is visible.
    pub viewport_y: i32,
    pub dirty: bool,
    /// The cells the terminal's own selection covers on this row, inclusive.
    pub selection: Option<(u16, u16)>,
}

/// How much of the screen changed since the last [`RenderState::clean`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dirty {
    Clean,
    Partial,
    Full,
}

/// The layer an image is drawn in, in paint order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ImageLayer {
    /// Behind the cell backgrounds.
    BelowBackground,
    /// Over the cell backgrounds, under the text.
    BelowText,
    /// Over the text.
    AboveText,
}

/// The protocol that placed an image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageProtocol {
    Kitty,
}

/// The kind of a Kitty graphics placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KittyPlacementKind {
    /// One run of placeholder cells for a virtual placement.
    Virtual,
    /// A placement positioned relative to another placement.
    Relative,
    /// A placement at a cell, which scrolls with the text.
    Fixed,
}

/// One image placement the renderer has to draw.
///
/// The render state resolves every kind of Kitty placement to a viewport cell
/// and a pixel size, so a renderer draws fixed, relative, and virtual
/// placements the same way. Positions and sizes use the cell geometry the
/// terminal was last resized with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImagePlacement {
    pub protocol: ImageProtocol,
    /// Kitty image ID; look the pixels up in the graphics storage.
    pub image_id: u32,
    /// Changes whenever the image's pixels change, animation frames included.
    pub image_generation: u64,
    pub layer: ImageLayer,
    /// Lower z-indexes draw first within a layer.
    pub z: i32,
    /// Column of the top-left cell, relative to the viewport. Negative when the
    /// placement starts left of the viewport.
    pub viewport_col: i32,
    /// Row of the top-left cell, relative to the viewport. Negative above it.
    pub viewport_row: i32,
    /// Columns of cells the placement covers.
    pub grid_cols: u32,
    /// Rows of cells the placement covers.
    pub grid_rows: u32,
    /// Offset from the left edge of the top-left cell, in pixels.
    pub cell_offset_x: u32,
    /// Offset from the top edge of the top-left cell, in pixels.
    pub cell_offset_y: u32,
    /// Width to draw the image at, in pixels.
    pub pixel_width: u32,
    /// Height to draw the image at, in pixels.
    pub pixel_height: u32,
    /// Left edge of the part of the image to draw, in image pixels.
    pub source_x: u32,
    /// Top edge of the part of the image to draw, in image pixels.
    pub source_y: u32,
    /// Width of the part of the image to draw, in image pixels. Scale it to
    /// [`pixel_width`](Self::pixel_width).
    pub source_width: u32,
    /// Height of the part of the image to draw, in image pixels. Scale it to
    /// [`pixel_height`](Self::pixel_height).
    pub source_height: u32,
    /// Kitty placement ID, or 0 when the program gave none.
    pub kitty_placement_id: u32,
    pub kitty_kind: KittyPlacementKind,
}
