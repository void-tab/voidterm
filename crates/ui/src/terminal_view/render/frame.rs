//! Frame construction: the VT render state becomes rows of styled text runs,
//! background spans, and block-element sprites, identically-shaped rows reused
//! from the previous frame's cache.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::*;
use vt::{Attributes, Colors, RenderState, Rgb, Rows, Underline};

use super::super::metrics::empty_frame;
use super::super::{
    BlockShape, DecorationKind, Frame, RowCache, RowCell, RowDecoration, RowFrame, RowSprite,
};
use super::colors::color;
use super::glyphs::block_shape;

/// Kitty's Unicode placeholder cell character. Cells carrying it encode a
/// virtual image placement in their colors and diacritics; the terminal draws
/// the image, never the glyph.
const KITTY_PLACEHOLDER: char = '\u{10EEEE}';

/// Source of the keys that identify row content for the shaped-line cache. Every row
/// rebuild gets a fresh key; cached rows keep theirs.
static NEXT_ROW_KEY: AtomicU64 = AtomicU64::new(1);

fn next_row_key() -> u64 {
    NEXT_ROW_KEY.fetch_add(1, Ordering::Relaxed)
}

/// Two colors mixed: `amount` of the second in the first.
fn blend(first: Rgb, second: Rgb, amount: f32) -> Rgb {
    let mix = |a: u8, b: u8| {
        let value = f32::from(a) * (1.0 - amount) + f32::from(b) * amount;
        value.round().clamp(0.0, 255.0) as u8
    };
    Rgb {
        r: mix(first.r, second.r),
        g: mix(first.g, second.g),
        b: mix(first.b, second.b),
    }
}

type RunStyle = (Hsla, bool, bool, bool, Underline, Option<Hsla>);

/// Build the text run for one style span; `len` is in bytes of the row text.
fn run(len: usize, style: Option<RunStyle>, font: &Font) -> TextRun {
    let (color, bold, italic, strikethrough, underline, underline_color) =
        style.unwrap_or((Hsla::default(), false, false, false, Underline::None, None));
    let mut run_font = font.clone();
    if bold {
        run_font.weight = FontWeight::BOLD;
    }
    if italic {
        run_font.style = FontStyle::Italic;
    }
    // GPUI's shaped runs draw single and wavy underlines. Double, dotted, and dashed
    // lines are painted as geometry from the row decorations instead.
    let shaped_underline = matches!(underline, Underline::Single | Underline::Curly);
    TextRun {
        len,
        font: run_font,
        color,
        background_color: None,
        underline: shaped_underline.then(|| UnderlineStyle {
            thickness: px(1.0),
            color: Some(underline_color.unwrap_or(color)),
            wavy: underline == Underline::Curly,
        }),
        strikethrough: strikethrough.then(|| StrikethroughStyle {
            thickness: px(1.0),
            color: Some(color),
        }),
    }
}

pub(in crate::terminal_view) fn build_frame(
    render: &mut RenderState,
    cell: Size<Pixels>,
    font_size: Pixels,
    font: &Font,
    first_screen_row: u32,
    scroll: Pixels,
    cache: &mut RowCache,
) -> Frame {
    let mut frame = empty_frame(cell, font_size);
    frame.colors = render.colors().unwrap_or(frame.colors);
    frame.background = frame.colors.background;
    frame.scroll = scroll;
    frame.first_screen_row = first_screen_row;
    frame.cursor = render.cursor().ok().flatten();

    let colors = frame.colors;
    let cols = render.cols().unwrap_or(0);
    let viewport_rows = render.viewport_rows().unwrap_or(0);
    if render.begin_rows(Rows::All).is_err() {
        return frame;
    }

    // The rows this snapshot paints, by identity. Entries the walk does not see (a row
    // scrolled out of the captured range) are dropped with the old map.
    let mut next = HashMap::with_capacity(usize::from(viewport_rows) + 2);
    let mut cell_text = String::new();
    let mut visible_rows = 0_usize;
    let mut full_fill: Option<Rgb> = None;
    let mut all_colored = true;
    while let Ok(Some(info)) = render.next_row() {
        // With overscan the walk includes rows outside the viewport: above it as negative
        // y, below it past the last visible row. Both are painted, clipped to the pane.
        let viewport_y = info.viewport_y;

        // A row that kept its identity and is not dirty paints exactly what it did last
        // time, wherever it moved to. This is what keeps a TUI's cursor-only frames and
        // a scrolled viewport from walking every cell again.
        let row = if !info.dirty
            && let Some(mut row) = cache.get(&info.id).cloned()
        {
            row.y = viewport_y;
            row
        } else {
            let Some(mut row) = build_row(render, &colors, font, &mut cell_text) else {
                continue;
            };
            row.y = viewport_y;
            row
        };

        if viewport_y >= 0 && viewport_y < i32::from(viewport_rows) {
            visible_rows += 1;
            match row.background_fill {
                Some((fill, count)) if count == cols => match full_fill {
                    None => full_fill = Some(fill),
                    Some(candidate) if candidate == fill => {}
                    Some(_) => all_colored = false,
                },
                _ => all_colored = false,
            }
        }
        next.insert(info.id, row.clone());
        frame.rows.push(row);
    }
    *cache = next;

    // A full-screen TUI paints its own background on every cell rather than using OSC 11.
    // Follow the color only when every visible row is completely painted with it; a
    // highlighted box, a sidebar, or any other partial coloring stays part of the grid.
    if all_colored
        && let Some(candidate) = full_fill
        && cols > 0
        && visible_rows == usize::from(viewport_rows)
    {
        frame.background = candidate;
    }

    frame
}

/// Build one row's text, runs, and backgrounds from the render state's current row.
fn build_row(
    render: &mut RenderState,
    colors: &Colors,
    font: &Font,
    cell_text: &mut String,
) -> Option<RowFrame> {
    let mut row = RowFrame {
        key: next_row_key(),
        y: 0,
        text: SharedString::default(),
        runs: Rc::new(Vec::new()),
        cells: Rc::new(Vec::new()),
        backgrounds: Rc::new(Vec::new()),
        background_fill: None,
        sprites: Rc::new(Vec::new()),
        decorations: Rc::new(Vec::new()),
    };
    let mut text = String::new();
    let mut runs: Vec<TextRun> = Vec::new();
    let mut cells_meta: Vec<RowCell> = Vec::new();
    let mut backgrounds: Vec<(u16, Hsla)> = Vec::new();
    let mut fill: Option<Rgb> = None;
    let mut mixed_fill = false;
    let mut sprites: Vec<RowSprite> = Vec::new();
    let mut decorations: Vec<RowDecoration> = Vec::new();
    let mut run_start = 0_usize;
    let mut run_style: Option<RunStyle> = None;

    let mut cells = render.cells().ok()?;
    let mut column = 0_u16;
    while let Ok(true) = cells.next() {
        let wide = cells.wide().unwrap_or(vt::Wide::Narrow);
        cell_text.clear();
        if cells.text(cell_text).is_err() {
            continue;
        }
        let attrs = cells.attributes().unwrap_or(Attributes::default());
        let fg = cells.foreground().ok().flatten();
        let bg = cells.background().ok().flatten();

        // Reverse video swaps the two colors. A cell that sets neither keeps
        // the terminal's defaults, so the swap falls back to them too.
        let (fg, bg) = match attrs.inverse {
            true => (
                bg.unwrap_or(colors.background),
                fg.unwrap_or(colors.foreground),
            ),
            false => (
                fg.unwrap_or(colors.foreground),
                bg.unwrap_or(colors.background),
            ),
        };

        // Faint is the foreground at half strength against the cell's own
        // background, the way xterm and Ghostty draw it.
        let fg = match attrs.faint {
            true => blend(fg, bg, 0.5),
            false => fg,
        };

        // Invisible text is drawn in the cell's own background: it holds its
        // place in the grid and shows nothing.
        let fg = match attrs.invisible {
            true => bg,
            false => fg,
        };

        if bg != colors.background {
            backgrounds.push((column, color(bg)));
            match fill {
                None => fill = Some(bg),
                Some(candidate) if candidate == bg => {}
                Some(_) => mixed_fill = true,
            }
        }

        let placeholder = cell_text.starts_with(KITTY_PLACEHOLDER);
        // A block element is drawn as geometry, never the font's glyph. A space
        // holds its column so the rest of the row stays on the grid.
        let sprite_shape = if wide == vt::Wide::Narrow {
            block_shape_of(cell_text)
        } else {
            None
        };
        let piece = if wide == vt::Wide::SpacerTail || wide == vt::Wide::SpacerHead {
            ""
        } else if cell_text.is_empty() || placeholder || sprite_shape.is_some() {
            // A blank cell still occupies its column, so keep a space there
            // without shaping the glyph. A placeholder's colors encode the image
            // and placement IDs, not text styling.
            " "
        } else {
            cell_text.as_str()
        };

        if let Some(shape) = sprite_shape {
            sprites.push(RowSprite {
                column,
                color: color(fg),
                shape,
            });
        }

        if !piece.is_empty() {
            let start = text.len();
            let underline_color = attrs.underline_color.map(color);
            let width = u8::from(wide == vt::Wide::Wide) + 1;
            if !placeholder {
                let decoration_color = underline_color.unwrap_or_else(|| color(fg));
                match attrs.underline {
                    Underline::Double => push_decoration(
                        &mut decorations,
                        column,
                        width,
                        decoration_color,
                        DecorationKind::DoubleUnderline,
                    ),
                    Underline::Dotted => push_decoration(
                        &mut decorations,
                        column,
                        width,
                        decoration_color,
                        DecorationKind::DottedUnderline,
                    ),
                    Underline::Dashed => push_decoration(
                        &mut decorations,
                        column,
                        width,
                        decoration_color,
                        DecorationKind::DashedUnderline,
                    ),
                    _ => {}
                }
                if attrs.overline {
                    push_decoration(
                        &mut decorations,
                        column,
                        width,
                        color(fg),
                        DecorationKind::Overline,
                    );
                }
            }
            let style = if placeholder {
                (
                    color(colors.foreground),
                    false,
                    false,
                    false,
                    Underline::None,
                    None,
                )
            } else {
                (
                    color(fg),
                    attrs.bold,
                    attrs.italic,
                    attrs.strikethrough,
                    attrs.underline,
                    underline_color,
                )
            };
            if run_style != Some(style) && text.len() > run_start {
                runs.push(run(text.len() - run_start, run_style, font));
            }
            if run_style != Some(style) {
                run_start = text.len();
                run_style = Some(style);
            }
            text.push_str(piece);
            cells_meta.push(RowCell {
                start: start as u32,
                len: piece.len() as u32,
                column,
                width: if wide == vt::Wide::Wide { 2 } else { 1 },
            });
        }
        column = column.saturating_add(1);
    }
    if text.len() > run_start {
        runs.push(run(text.len() - run_start, run_style, font));
    }

    row.text = text.into();
    row.runs = Rc::new(runs);
    row.cells = Rc::new(cells_meta);
    row.background_fill = fill
        .filter(|_| !mixed_fill && backgrounds.len() == usize::from(column))
        .map(|candidate| (candidate, column));
    row.backgrounds = Rc::new(backgrounds);
    row.sprites = Rc::new(sprites);
    row.decorations = Rc::new(decorations);
    Some(row)
}

/// Add a decoration, merging it into the previous span when they touch and match.
fn push_decoration(
    decorations: &mut Vec<RowDecoration>,
    column: u16,
    width: u8,
    color: Hsla,
    kind: DecorationKind,
) {
    if let Some(last) = decorations.last_mut()
        && last.kind == kind
        && last.color == color
        && last.column.saturating_add(u16::from(last.width)) == column
        && last.width.checked_add(width).is_some()
    {
        last.width = last.width.saturating_add(width);
        return;
    }
    decorations.push(RowDecoration {
        column,
        width,
        color,
        kind,
    });
}

/// The block element for a one-character cell, if the character is in Block
/// Elements (U+2580–U+259F).
fn block_shape_of(text: &str) -> Option<BlockShape> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) => block_shape(ch),
        _ => None,
    }
}
