//! The screen as an SVG figure.
//!
//! A report wants the screen a program left behind as an image, and the project already
//! takes SVG as a note image (`crates/ui/src/images.rs`). The figure is a text emitter:
//! one `<text>` per row, one `<tspan>` run per stretch of cells that share a colour, and
//! one `<rect>` per stretch of cells that carry their own background. No image crate is
//! needed, and the SVG carries the text of the screen, so the assets directory stays
//! searchable with `rg`.
//!
//! The output is deterministic: the same grid and the same style always give the same
//! bytes, so exporting the same capture twice writes the same file.

use std::fmt::Write as _;

use crate::{Cell, Grid, Rgb, Underline};

/// The share of a row's height that is left below the baseline, so the descenders of the
/// glyphs stay inside their row instead of reaching into the next one.
const DESCENDER: f32 = 0.2;

/// How a figure is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct FigureStyle {
    /// The font family for the cells.
    pub font_family: String,
    /// The font size in pixels.
    pub font_size: f32,
    /// The colour of a cell that sets no foreground of its own.
    pub default_fg: Rgb,
    /// The colour of a cell that sets no background of its own.
    pub default_bg: Rgb,
    /// The width of one cell in pixels.
    pub cell_width: f32,
    /// The height of one cell in pixels.
    pub cell_height: f32,
}

impl Default for FigureStyle {
    /// A monospace figure on a dark ground: the colours a terminal shows by default.
    fn default() -> Self {
        Self {
            font_family: "monospace".to_string(),
            font_size: 14.0,
            default_fg: Rgb {
                r: 0xd8,
                g: 0xd8,
                b: 0xd8,
            },
            default_bg: Rgb {
                r: 0x1a,
                g: 0x1a,
                b: 0x1a,
            },
            cell_width: 8.0,
            cell_height: 16.0,
        }
    }
}

/// The grid as an SVG document.
///
/// The document is self-contained: the root carries the size and the font, the ground is
/// one `<rect>`, the coloured backgrounds are `<rect>`s behind the text, and every row is
/// one `<text>` whose runs are `<tspan>`s.
pub fn svg(grid: &Grid, style: &FigureStyle) -> String {
    let cols = grid.cols as usize;
    let rows = grid.rows as usize;
    // A grid that lost cells is drawn as far as it goes, rather than reaching past the
    // cells it has.
    let rows = grid
        .cells
        .len()
        .checked_div(cols)
        .map_or(0, |cells| rows.min(cells));
    let width = grid.cols as f32 * style.cell_width;
    let height = grid.rows as f32 * style.cell_height;

    let mut out = String::new();
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"0 0 {width} {height}\" font-family=\"{family}\" font-size=\"{size}\">",
        width = number(width),
        height = number(height),
        family = escape(&style.font_family),
        size = number(style.font_size),
    );
    let _ = writeln!(
        out,
        "  <rect x=\"0\" y=\"0\" width=\"{width}\" height=\"{height}\" fill=\"{ground}\"/>",
        width = number(width),
        height = number(height),
        ground = hex(style.default_bg),
    );

    for row in 0..rows {
        row_backgrounds(&mut out, grid, style, row, cols);
        row_text(&mut out, grid, style, row, cols);
    }

    out.push_str("</svg>");
    out
}

/// The `<rect>`s of one row: one per stretch of cells that share a background.
fn row_backgrounds(out: &mut String, grid: &Grid, style: &FigureStyle, row: usize, cols: usize) {
    let base = row * cols;
    let mut col = 0;
    while col < cols {
        let background = grid.cells[base + col].bg;
        let mut end = col + 1;
        while end < cols && grid.cells[base + end].bg == background {
            end += 1;
        }
        if let Some(color) = background {
            let _ = writeln!(
                out,
                "  <rect x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" fill=\"{fill}\"/>",
                x = number(col as f32 * style.cell_width),
                y = number(row as f32 * style.cell_height),
                w = number((end - col) as f32 * style.cell_width),
                h = number(style.cell_height),
                fill = hex(color),
            );
        }
        col = end;
    }
}

/// The `<text>` of one row: one `<tspan>` run per stretch of cells that look alike.
fn row_text(out: &mut String, grid: &Grid, style: &FigureStyle, row: usize, cols: usize) {
    let base = row * cols;
    let baseline = (row as f32 + 1.0) * style.cell_height - style.cell_height * DESCENDER;

    // The row is written on one line: `xml:space="preserve"` keeps the spaces of the
    // cells, and a newline inside the element would become a glyph of its own.
    let _ = write!(
        out,
        "  <text x=\"0\" y=\"{y}\" xml:space=\"preserve\">",
        y = number(baseline),
    );

    let mut col = 0;
    while col < cols {
        let cell = grid.cells[base + col];
        let mut end = col + 1;
        while end < cols && same_look(cell, grid.cells[base + end]) {
            end += 1;
        }

        let fill = hex(cell.fg.unwrap_or(style.default_fg));
        let _ = write!(out, "<tspan fill=\"{fill}\"");
        if cell.attributes.bold {
            out.push_str(" font-weight=\"bold\"");
        }
        if cell.attributes.italic {
            out.push_str(" font-style=\"italic\"");
        }
        if cell.attributes.underline != Underline::None {
            out.push_str(" text-decoration=\"underline\"");
        }
        out.push('>');
        for other in &grid.cells[base + col..base + end] {
            escape_into(out, printable(other.ch));
        }
        out.push_str("</tspan>");

        col = end;
    }

    out.push_str("</text>\n");
}

/// Whether two cells are drawn the same way, and so share one run of text.
fn same_look(left: Cell, right: Cell) -> bool {
    left.fg == right.fg
        && left.attributes.bold == right.attributes.bold
        && left.attributes.italic == right.attributes.italic
        && left.attributes.underline == right.attributes.underline
}

/// The character a cell shows, with the characters XML cannot carry turned into spaces.
///
/// A control character has no glyph and would make the document ill-formed, so it becomes
/// the space of the cell it sits in; the columns of the row stay where they were.
fn printable(ch: char) -> char {
    if ch.is_control() || ch == '\u{FFFE}' || ch == '\u{FFFF}' {
        ' '
    } else {
        ch
    }
}

/// The text of a cell, escaped for XML.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        escape_into(&mut out, ch);
    }
    out
}

/// One character, escaped for XML.
fn escape_into(out: &mut String, ch: char) {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&#39;"),
        _ => out.push(ch),
    }
}

/// A colour as the `#rrggbb` the SVG attributes take.
fn hex(color: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

/// A length in pixels, with no trailing noise, so the same style gives the same file.
fn number(value: f32) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let mut text = format!("{value:.3}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}
