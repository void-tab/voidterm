use std::rc::Rc;

use gpui_kit::*;
use vt::{Colors, CursorStyle as TerminalCursorStyle, ImageLayer, Rgb, Selection};

use super::graphics::ImageFrame;
use super::links;
use super::render::{color, selection_columns};
use super::{DecorationKind, Frame, RowCell, RowDecoration, RowSprite, ShapedCache};
use crate::theme;

/// Selected cells are tinted with the terminal foreground at this alpha: neutral enough to
/// sit on the default `#17191d` background without fighting the syntax colors.
const SELECTION_ALPHA: f32 = 0.22;

/// Search matches wear the theme's accent: every match at this alpha, and the one the find
/// bar has selected at [`CURRENT_MATCH_ALPHA`], so the current hit reads at a glance.
const MATCH_ALPHA: f32 = 0.28;
const CURRENT_MATCH_ALPHA: f32 = 0.6;

/// The width of the scrollback indicator.
pub(super) const SCROLLBAR_WIDTH: f32 = 4.0;

/// The width the indicator grows to while the pointer rests on it: the grabbable strip
/// is thin at rest, and a thicker bar is easier to take hold of.
pub(super) const SCROLLBAR_HOVER_WIDTH: f32 = 8.0;

/// The gap between the indicator and the card's right edge.
pub(super) const SCROLLBAR_INSET: f32 = 2.0;

/// How far left of the indicator a press still takes hold of the thumb. The indicator is
/// thin, so the hit zone is wider than the paint; it stays inside the card's padding, so
/// it never takes a press away from the grid.
pub(super) const SCROLLBAR_GRAB: f32 = 4.0;

/// The shortest the scrollbar thumb gets, so deep scrollback stays grabbable visually.
const SCROLLBAR_MIN_THUMB: f32 = 24.0;

/// Paint one frame into `bounds`. `selection`, `matches`, `current` and `hover` are live
/// view state, so a drag, a search step or a held Ctrl repaints the overlay without
/// rebuilding the rows. `matches` and `current` are in screen space, like `selection`.
/// One frame and the live view state that overlays it.
pub(super) struct FramePaint<'a> {
    pub(super) frame: &'a Frame,
    pub(super) shaped: &'a ShapedCache,
    pub(super) images: &'a [ImageFrame],
    pub(super) focused: bool,
    pub(super) blink_on: bool,
    pub(super) selection: Option<Selection>,
    pub(super) matches: &'a [Selection],
    pub(super) current: Option<Selection>,
    pub(super) hover: Option<links::Span>,
    pub(super) bounds: Bounds<Pixels>,
}

pub(super) fn paint_frame(paint: FramePaint<'_>, window: &mut Window, cx: &mut App) {
    let FramePaint {
        frame,
        shaped,
        images,
        focused,
        blink_on,
        selection,
        matches,
        current,
        hover,
        bounds,
    } = paint;
    fill(window, bounds, color(frame.background));

    let cell = frame.cell;
    let selection_fill = color(frame.colors.foreground).opacity(SELECTION_ALPHA);
    let match_fill = Hsla::from(theme::color(theme::accent())).opacity(MATCH_ALPHA);
    let current_fill = Hsla::from(theme::color(theme::accent())).opacity(CURRENT_MATCH_ALPHA);
    let hover_line = color(frame.colors.foreground);

    // The grid may paint rows outside the pane: the overscan row under a fractional
    // scroll, and the partially visible first row. Clip so none of it bleeds into the
    // pane's padding or its neighbours.
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // The three Kitty layers interleave with the grid: behind the cell
        // backgrounds, between those and the text, and over the text. The
        // cursor stays on top so a program cannot hide it with an image.
        paint_images(frame, images, ImageLayer::BelowBackground, bounds, window);
        paint_row_backgrounds(
            RowBackgrounds {
                frame,
                selection,
                matches,
                current,
                hover,
                bounds,
                cell,
                colors: OverlayColors {
                    selection_fill,
                    match_fill,
                    current_fill,
                    hover_line,
                },
            },
            window,
        );
        paint_images(frame, images, ImageLayer::BelowText, bounds, window);
        paint_row_text(frame, bounds, cell, shaped, window, cx);
        paint_images(frame, images, ImageLayer::AboveText, bounds, window);
        paint_cursor(frame, focused, blink_on, bounds, cell, window);
    });
}

/// Paint every image in `layer`, clipped to the pane.
///
/// A placement reports the whole image's scaled rectangle and the source
/// rectangle to show from it. GPUI clips `bounds` against the image rectangle,
/// so the placement's destination rectangle shows exactly the source part; the
/// pane's content mask clips the rest.
fn paint_images(
    frame: &Frame,
    images: &[ImageFrame],
    layer: ImageLayer,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    for image in images.iter().filter(|image| image.layer == layer) {
        let shift = point(bounds.origin.x, bounds.origin.y - frame.scroll);
        let image_bounds = Bounds::new(
            point(shift.x + image.origin.x, shift.y + image.origin.y),
            image.size,
        );
        let dest = Bounds::new(
            point(shift.x + image.dest.origin.x, shift.y + image.dest.origin.y),
            image.dest.size,
        );
        if let Err(error) = window.paint_image(
            dest,
            image_bounds,
            Corners::default(),
            image.texture.clone(),
            0,
            false,
        ) {
            tracing::debug!(%error, "terminal: image paint failed");
        }
    }
}

/// Fill a quad with no radius or border.
fn fill(window: &mut Window, bounds: Bounds<Pixels>, color: Hsla) {
    window.paint_quad(quad(
        bounds,
        0.0,
        color,
        px(0.0),
        color,
        BorderStyle::default(),
    ));
}

struct OverlayColors {
    selection_fill: Hsla,
    match_fill: Hsla,
    current_fill: Hsla,
    hover_line: Hsla,
}

struct RowBackgrounds<'a> {
    frame: &'a Frame,
    selection: Option<Selection>,
    matches: &'a [Selection],
    current: Option<Selection>,
    hover: Option<links::Span>,
    bounds: Bounds<Pixels>,
    cell: Size<Pixels>,
    colors: OverlayColors,
}

fn paint_row_backgrounds(row_paint: RowBackgrounds<'_>, window: &mut Window) {
    let RowBackgrounds {
        frame,
        selection,
        matches,
        current,
        hover,
        bounds,
        cell,
        colors:
            OverlayColors {
                selection_fill,
                match_fill,
                current_fill,
                hover_line,
            },
    } = row_paint;
    for row in &frame.rows {
        let Some(origin) = row_origin(bounds, cell, row.y, frame.scroll) else {
            continue;
        };

        for &(column, background) in row.backgrounds.iter() {
            fill(
                window,
                Bounds::new(
                    point(origin.x + cell.width * column as f32, origin.y),
                    size(cell.width, cell.height),
                ),
                background,
            );
        }

        // A row's screen row is fixed by the frame, so every overlay is resolved once per
        // row: the search matches under the selection, then the selection over them.
        let screen_row = u32::try_from(i64::from(frame.first_screen_row) + i64::from(row.y)).ok();
        if let Some(screen_row) = screen_row {
            for found in matches {
                if let Some((start, end)) = selection_columns(*found, screen_row) {
                    paint_selection(window, bounds, origin, cell, start, end, match_fill);
                }
            }
            if let Some((start, end)) =
                current.and_then(|current| selection_columns(current, screen_row))
            {
                paint_selection(window, bounds, origin, cell, start, end, current_fill);
            }
        }

        let selected = screen_row
            .zip(selection)
            .and_then(|(screen_row, selection)| selection_columns(selection, screen_row));
        if let Some((start, end)) = selected {
            paint_selection(window, bounds, origin, cell, start, end, selection_fill);
        }

        // A link under a held Ctrl is underlined, the way the editor's terminal says a
        // click will follow it.
        if let (Some(screen_row), Some(hover)) = (screen_row, hover)
            && hover.screen_row == screen_row
        {
            paint_underline(
                window,
                bounds,
                origin,
                cell,
                hover.start,
                hover.end,
                hover_line,
            );
        }
    }
}

/// Paint the shaped text of every visible row.
fn paint_row_text(
    frame: &Frame,
    bounds: Bounds<Pixels>,
    cell: Size<Pixels>,
    shaped: &ShapedCache,
    window: &mut Window,
    cx: &mut App,
) {
    let mut glyphs: Vec<(usize, Pixels)> = Vec::new();
    let mut misplaced: Vec<usize> = Vec::new();
    let font_bits = frame.font_size.as_f32().to_bits();
    for row in &frame.rows {
        let Some(origin) = row_origin(bounds, cell, row.y, frame.scroll) else {
            continue;
        };
        // Block elements paint before the row's text: their cells hold spaces in
        // the shaped line, so only decorations such as underlines draw over them.
        for sprite in row.sprites.iter() {
            paint_sprite(window, origin, cell, sprite);
        }
        for decoration in row.decorations.iter() {
            paint_decoration(window, bounds, origin, cell, decoration);
        }
        if row.text.is_empty() {
            continue;
        }
        let key = (row.key, font_bits);
        let cached = shaped.borrow().get(&key).cloned();
        let line = match cached {
            Some(line) => line,
            None => {
                let line = Rc::new(window.text_system().shape_line(
                    row.text.clone(),
                    frame.font_size,
                    row.runs.as_slice(),
                    None,
                ));
                shaped.borrow_mut().insert(key, line.clone());
                line
            }
        };
        misplaced_cells(&line, &row.cells, cell.width, &mut glyphs, &mut misplaced);
        if misplaced.is_empty() {
            if let Err(error) = line.paint(origin, cell.height, TextAlign::Left, None, window, cx) {
                tracing::debug!(%error, "terminal: text paint failed");
            }
        } else {
            // A fallback glyph whose advance differs from the grid would push the
            // rest of the row sideways. Repaint around those cells at their exact
            // columns instead.
            paint_row_segments(row, &misplaced, origin, cell, frame.font_size, window, cx);
        }
    }
}

/// Find the cells whose shaped advance does not match the grid columns they occupy.
///
/// Also catches slow drift across the whole row: a fallback monospace face whose
/// cell is a fraction of a pixel wider can leave every cell individually close but
/// shift the right edge by whole pixels over a full row.
fn misplaced_cells(
    line: &ShapedLine,
    cells: &[RowCell],
    cell_width: Pixels,
    glyphs: &mut Vec<(usize, Pixels)>,
    misplaced: &mut Vec<usize>,
) {
    const TOLERANCE: Pixels = px(0.25);
    glyphs.clear();
    misplaced.clear();
    for run in &line.runs {
        for glyph in run.glyphs.iter() {
            glyphs.push((glyph.index, glyph.position.x));
        }
    }
    if !glyphs.is_sorted_by_key(|glyph| glyph.0) {
        glyphs.sort_by_key(|glyph| glyph.0);
    }
    let mut glyph_index = 0;
    for (index, row_cell) in cells.iter().enumerate() {
        let start = row_cell.start as usize;
        let end = start + row_cell.len as usize;
        while glyph_index < glyphs.len() && glyphs[glyph_index].0 < start {
            glyph_index += 1;
        }
        if glyph_index >= glyphs.len() || glyphs[glyph_index].0 >= end {
            continue;
        }
        let start_x = glyphs[glyph_index].1;
        let mut next = glyph_index + 1;
        while next < glyphs.len() && glyphs[next].0 < end {
            next += 1;
        }
        let end_x = if next < glyphs.len() {
            glyphs[next].1
        } else {
            line.width()
        };
        let expected = cell_width * f32::from(row_cell.width);
        if (end_x - start_x - expected).abs() > TOLERANCE {
            misplaced.push(index);
        }
        glyph_index = next;
    }
    if misplaced.is_empty()
        && let Some(last) = cells.last()
    {
        let expected = cell_width * f32::from(last.column.saturating_add(u16::from(last.width)));
        if (line.width() - expected).abs() > TOLERANCE {
            misplaced.extend(0..cells.len());
        }
    }
}

/// Paint a row in segments anchored to exact grid columns, isolating each cell
/// whose glyph advance does not fit the grid.
fn paint_row_segments(
    row: &super::RowFrame,
    misplaced: &[usize],
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    font_size: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let mut misplaced = misplaced.iter().peekable();
    let mut segment: Option<(usize, usize, Pixels)> = None;
    for (index, row_cell) in row.cells.iter().enumerate() {
        let x = origin.x + cell.width * f32::from(row_cell.column);
        let start = row_cell.start as usize;
        let end = start + row_cell.len as usize;
        let isolated = misplaced
            .peek()
            .is_some_and(|&&candidate| candidate == index);
        if isolated {
            misplaced.next();
        }
        if isolated {
            if let Some((segment_start, segment_end, segment_x)) = segment.take() {
                paint_text_range(
                    row,
                    segment_start..segment_end,
                    point(segment_x, origin.y),
                    cell.height,
                    font_size,
                    window,
                    cx,
                );
            }
            paint_text_range(
                row,
                start..end,
                point(x, origin.y),
                cell.height,
                font_size,
                window,
                cx,
            );
        } else {
            match &mut segment {
                Some((_, segment_end, _)) => *segment_end = end,
                None => segment = Some((start, end, x)),
            }
        }
    }
    if let Some((segment_start, segment_end, segment_x)) = segment {
        paint_text_range(
            row,
            segment_start..segment_end,
            point(segment_x, origin.y),
            cell.height,
            font_size,
            window,
            cx,
        );
    }
}

/// Shape and paint a byte range of a row at an exact grid column.
fn paint_text_range(
    row: &super::RowFrame,
    range: std::ops::Range<usize>,
    origin: Point<Pixels>,
    line_height: Pixels,
    font_size: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let text = row.text.as_str()[range.clone()].to_owned();
    if text.is_empty() {
        return;
    }
    let runs = slice_runs(&row.runs, range.start, range.end);
    let line = window
        .text_system()
        .shape_line(text.into(), font_size, &runs, None);
    if let Err(error) = line.paint(origin, line_height, TextAlign::Left, None, window, cx) {
        tracing::debug!(%error, "terminal: text paint failed");
    }
}

/// The style runs covering a byte range of a row's text.
fn slice_runs(runs: &[TextRun], start: usize, end: usize) -> Vec<TextRun> {
    let mut sliced = Vec::new();
    let mut offset = 0;
    for run in runs {
        let run_end = offset + run.len;
        let from = start.max(offset);
        let to = end.min(run_end);
        if from < to {
            let mut part = run.clone();
            part.len = to - from;
            sliced.push(part);
        }
        offset = run_end;
        if offset >= end {
            break;
        }
    }
    sliced
}

/// Paint one block-element sprite as cell-aligned quads.
fn paint_sprite(
    window: &mut Window,
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    sprite: &RowSprite,
) {
    let x = origin.x + cell.width * sprite.column as f32;
    let color = sprite.color.opacity(f32::from(sprite.shape.alpha) / 255.0);
    for &[x0, y0, x1, y1] in &sprite.shape.rects[..usize::from(sprite.shape.count)] {
        let bounds = Bounds::new(
            point(
                x + eighths(x0, cell.width),
                origin.y + eighths(y0, cell.height),
            ),
            size(eighths(x1 - x0, cell.width), eighths(y1 - y0, cell.height)),
        );
        fill(window, bounds, color);
    }
}

/// A fraction of the cell measured in eighths.
fn eighths(parts: u8, total: Pixels) -> Pixels {
    total * (f32::from(parts) / 8.0)
}

/// Where a row is painted, or `None` when it is wholly outside the pane.
fn row_origin(
    bounds: Bounds<Pixels>,
    cell: Size<Pixels>,
    y: i32,
    scroll: Pixels,
) -> Option<Point<Pixels>> {
    let top = bounds.origin.y + cell.height * y as f32 - scroll;
    // A row wholly outside the pane (the overscan row while scrolling is
    // settled) costs no shaping.
    (top + cell.height > bounds.origin.y && top < bounds.origin.y + bounds.size.height)
        .then(|| point(bounds.origin.x, top))
}

fn paint_selection(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    start: u16,
    end: u16,
    selection_fill: Hsla,
) {
    let last = ((bounds.size.width / cell.width).floor() as u16).saturating_sub(1);
    let end = end.min(last);
    if end >= start {
        fill(
            window,
            Bounds::new(
                point(origin.x + cell.width * start as f32, origin.y),
                size(cell.width * (end - start + 1) as f32, cell.height),
            ),
            selection_fill,
        );
    }
}

/// Paint one cell-aligned horizontal decoration: overline, double/dotted/dashed
/// underline. Clipped to the pane's visible columns.
fn paint_decoration(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    decoration: &RowDecoration,
) {
    let last = ((bounds.size.width / cell.width).floor() as u16).saturating_sub(1);
    let start = decoration.column.min(last);
    let end = decoration
        .column
        .saturating_add(u16::from(decoration.width))
        .saturating_sub(1)
        .min(last);
    if end < start || decoration.column > last {
        return;
    }
    let x = origin.x + cell.width * start as f32;
    let width = cell.width * (end - start + 1) as f32;
    match decoration.kind {
        DecorationKind::Overline => {
            fill(
                window,
                Bounds::new(point(x, origin.y + px(1.0)), size(width, px(1.0))),
                decoration.color,
            );
        }
        DecorationKind::DoubleUnderline => {
            for offset in [px(2.0), px(4.0)] {
                fill(
                    window,
                    Bounds::new(
                        point(x, origin.y + cell.height - offset),
                        size(width, px(1.0)),
                    ),
                    decoration.color,
                );
            }
        }
        DecorationKind::DottedUnderline => {
            let mut cursor = x;
            let right = x + width;
            while cursor < right {
                let dot = (right - cursor).min(px(1.0));
                fill(
                    window,
                    Bounds::new(
                        point(cursor, origin.y + cell.height - px(2.0)),
                        size(dot, px(1.0)),
                    ),
                    decoration.color,
                );
                cursor += px(3.0);
            }
        }
        DecorationKind::DashedUnderline => {
            let dash = (width / 2.0).max(px(2.0));
            let gap = dash.min(px(3.0));
            let mut cursor = x;
            // An odd number of cells still ends in a dash: draw through the right edge.
            while cursor <= x + width {
                let end = (cursor + dash).min(x + width);
                if end > cursor {
                    fill(
                        window,
                        Bounds::new(
                            point(cursor, origin.y + cell.height - px(2.0)),
                            size(end - cursor, px(1.0)),
                        ),
                        decoration.color,
                    );
                }
                cursor += dash + gap;
            }
        }
    }
}

/// Draw a link's underline across `start..end`, clipped to the pane's columns.
fn paint_underline(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    origin: Point<Pixels>,
    cell: Size<Pixels>,
    start: u16,
    end: u16,
    color: Hsla,
) {
    let last = ((bounds.size.width / cell.width).floor() as u16).saturating_sub(1);
    let end = end.min(last.saturating_add(1));
    if end > start {
        fill(
            window,
            Bounds::new(
                point(
                    origin.x + cell.width * start as f32,
                    origin.y + cell.height - px(2.0),
                ),
                size(cell.width * (end - start) as f32, px(1.0)),
            ),
            color,
        );
    }
}

/// Whether the cursor is drawn.
///
/// Without focus the cursor is always drawn, as a steady outline: the blink phase is
/// meaningless there. The focus is the window's own: a pane shown in two windows draws
/// its cursor as the window that has the keyboard asks for.
pub(super) fn shows_cursor(cursor: Option<&vt::Cursor>, focused: bool, blink_on: bool) -> bool {
    cursor.is_some_and(|cursor| {
        cursor.visible
            && if focused {
                blink_on || !cursor.blinking
            } else {
                true
            }
    })
}

fn paint_cursor(
    frame: &Frame,
    focused: bool,
    blink_on: bool,
    bounds: Bounds<Pixels>,
    cell: Size<Pixels>,
    window: &mut Window,
) {
    if let Some(cursor) = frame.cursor
        && shows_cursor(Some(&cursor), focused, blink_on)
    {
        let cursor_origin = point(
            bounds.origin.x + cell.width * cursor.x as f32,
            bounds.origin.y + cell.height * cursor.y as f32 - frame.scroll,
        );
        let cursor_color = color(cursor_color(&frame.colors));
        if !focused {
            // An unfocused pane outlines the cursor cell: steady, and the glyph under it
            // stays readable.
            window.paint_quad(quad(
                Bounds::new(cursor_origin, size(cell.width, cell.height)),
                0.0,
                Hsla::transparent_black(),
                px(1.0),
                cursor_color,
                BorderStyle::default(),
            ));
        } else {
            // A bar and an underline are solid; a block is a translucent wash so the
            // glyph underneath stays readable.
            let (bounds, fill_color) = match cursor.style {
                TerminalCursorStyle::Bar => (
                    Bounds::new(cursor_origin, size(px(2.0), cell.height)),
                    cursor_color,
                ),
                TerminalCursorStyle::Underline => (
                    Bounds::new(cursor_origin, size(cell.width, px(2.0))),
                    cursor_color,
                ),
                TerminalCursorStyle::Block => (
                    Bounds::new(cursor_origin, size(cell.width, cell.height)),
                    cursor_color.opacity(0.55),
                ),
                TerminalCursorStyle::BlockHollow => {
                    window.paint_quad(quad(
                        Bounds::new(cursor_origin, size(cell.width, cell.height)),
                        0.0,
                        Hsla::transparent_black(),
                        px(1.0),
                        cursor_color,
                        BorderStyle::default(),
                    ));
                    return;
                }
            };
            fill(window, bounds, fill_color);
        }
    }
}

/// The scrollback indicator's thumb: its height in a track of `track_height`, and the
/// distance it travels.
///
/// `None` when there is no scrollback to indicate: the viewport covers the whole history,
/// or the track has no height.
pub(super) fn scrollbar_travel(
    total: u32,
    viewport: u32,
    track_height: Pixels,
) -> Option<(f32, f32)> {
    let track = track_height.as_f32();
    if viewport == 0 || total <= viewport || track <= 0.0 {
        return None;
    }
    let thumb = (track * viewport as f32 / total as f32)
        .max(SCROLLBAR_MIN_THUMB)
        .min(track);
    Some((thumb, track - thumb))
}

/// The scrollback row a thumb at `top` stands for: rows from the oldest row.
///
/// The thumb travels the whole track between the oldest row and the live bottom, so its
/// place in the track is the scroll position in rows.
pub(super) fn scrollbar_position(top: f32, total: u32, viewport: u32, track_height: Pixels) -> f32 {
    let Some((_, travel)) = scrollbar_travel(total, viewport, track_height) else {
        return 0.0;
    };
    let span = (total - viewport) as f32;
    if travel <= 0.0 {
        // The thumb fills the track: it carries no place of its own, so the history
        // stays at the live bottom.
        return span;
    }
    span * (top / travel).clamp(0.0, 1.0)
}

/// The scrollbar thumb's `(top, height)` within `track_height`, or `None` when the
/// viewport sits at the live bottom (nothing to show).
///
/// `offset` is how many rows the viewport is scrolled back from the bottom. The thumb's
/// height is proportional to the visible share of the scrollback, and its travel covers the
/// rest of the track, so the top of the track is the oldest row and the bottom is the prompt.
pub(super) fn scrollbar_thumb(
    offset: u32,
    total: u32,
    viewport: u32,
    track_height: Pixels,
) -> Option<(Pixels, Pixels)> {
    if offset == 0 {
        return None;
    }
    let (thumb, travel) = scrollbar_travel(total, viewport, track_height)?;
    let span = total - viewport;
    let progress = (offset.min(span) as f32 / span as f32).clamp(0.0, 1.0);
    // Scrolling back walks the thumb up the track: the oldest row is the top.
    let top = travel * (1.0 - progress);
    Some((px(top), px(thumb)))
}

/// Paint the scrollback indicator at the right edge of the card.
///
/// `thumb` is the thumb's place and height within the track, or `None` when the scrollback
/// has nothing to show. The indicator sits in the card's padding, against its right edge:
/// the grid keeps the space it had, and the indicator no longer floats away from the
/// block it belongs to.
pub(super) fn paint_scrollbar(
    thumb: Option<(Pixels, Pixels)>,
    bounds: Bounds<Pixels>,
    pane_right: Pixels,
    hovered: bool,
    window: &mut Window,
) {
    let Some((top, height)) = thumb else {
        return;
    };
    let width = px(if hovered {
        SCROLLBAR_HOVER_WIDTH
    } else {
        SCROLLBAR_WIDTH
    });
    let x = pane_right - px(SCROLLBAR_INSET) - width;
    let track_height = bounds.size.height;

    fill(
        window,
        Bounds::new(point(x, bounds.origin.y), size(width, track_height)),
        Hsla::from(theme::color(theme::dim())).opacity(0.5),
    );
    fill(
        window,
        Bounds::new(point(x, bounds.origin.y + top), size(width, height)),
        Hsla::from(theme::color(theme::muted())),
    );
}

fn cursor_color(colors: &Colors) -> Rgb {
    colors.cursor.unwrap_or(colors.foreground)
}
