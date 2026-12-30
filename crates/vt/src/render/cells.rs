#![allow(unsafe_code)]

use std::ptr;

use vtsys::{
    GhosttyBuffer, GhosttyCell, GhosttyCellData_GHOSTTY_CELL_DATA_WIDE as CELL_WIDE,
    GhosttyCellWide, GhosttyCellWide_GHOSTTY_CELL_WIDE_NARROW as WIDE_NARROW,
    GhosttyCellWide_GHOSTTY_CELL_WIDE_SPACER_HEAD as WIDE_SPACER_HEAD,
    GhosttyCellWide_GHOSTTY_CELL_WIDE_SPACER_TAIL as WIDE_SPACER_TAIL,
    GhosttyCellWide_GHOSTTY_CELL_WIDE_WIDE as WIDE_WIDE, GhosttyCodepointBuffer, GhosttyColorRgb,
    GhosttyRenderStateRowCellsData,
    GhosttyRenderStateRowCellsData_GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR as CELL_BG,
    GhosttyRenderStateRowCellsData_GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR as CELL_FG,
    GhosttyRenderStateRowCellsData_GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF as CELL_GRAPHEMES,
    GhosttyRenderStateRowCellsData_GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_UTF8 as CELL_UTF8,
    GhosttyRenderStateRowCellsData_GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW as CELL_RAW,
    GhosttyRenderStateRowCellsData_GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE as CELL_STYLE,
    GhosttyResult, GhosttyResult_GHOSTTY_OUT_OF_SPACE as OUT_OF_SPACE, GhosttyStyle,
};

use crate::error::{Result, VtError, check};

use super::style::{attributes_from, cell_get, no_color};
use super::*;

/// The cells of one row, positioned on one cell at a time.
pub struct Cells<'a> {
    pub(super) state: &'a mut RenderState,
}

impl Cells<'_> {
    /// Advance to the next cell.
    pub fn next(&mut self) -> Result<bool> {
        // SAFETY: the cells container is live and bound to the current row.
        Ok(unsafe { vtsys::ghostty_render_state_row_cells_next(self.state.cells.raw()) })
    }

    /// Position on column `x`.
    pub fn select(&mut self, x: u16) -> Result<()> {
        // SAFETY: the cells container is live and bound to the current row.
        check(unsafe { vtsys::ghostty_render_state_row_cells_select(self.state.cells.raw(), x) })
    }

    /// Copy the current cell's text into `out`; empty when the cell has none.
    ///
    /// Copying keeps the borrow inside the call: cell data dies with the next update.
    pub fn text(&mut self, out: &mut String) -> Result<()> {
        out.clear();
        let state = &mut *self.state;
        let capacity = state.utf8.capacity();
        let mut buffer = GhosttyBuffer {
            ptr: state.utf8.as_mut_ptr(),
            cap: capacity,
            len: 0,
        };
        let result = cell_get(
            state.cells.raw(),
            CELL_UTF8,
            ptr::from_mut(&mut buffer).cast(),
        );
        // Nothing was written on `OUT_OF_SPACE`; `buffer.len` is the size the cell needs.
        let len = grow_retry(&mut state.utf8, buffer.len, result, |ptr, cap| {
            let mut retry = GhosttyBuffer { ptr, cap, len: 0 };
            let result = cell_get(
                state.cells.raw(),
                CELL_UTF8,
                ptr::from_mut(&mut retry).cast(),
            );
            (result, retry.len)
        })?;
        // SAFETY: the library wrote `len` bytes into the buffer's capacity.
        unsafe { state.utf8.set_len(len) };
        // A cell's text is always valid UTF-8; invalid bytes would be a library bug, and a
        // lossy copy is better than panicking inside a frame.
        out.push_str(&String::from_utf8_lossy(&state.utf8));
        Ok(())
    }

    /// How the current cell relates to a wide character.
    pub fn wide(&mut self) -> Result<Wide> {
        let mut cell: GhosttyCell = 0;
        check(cell_get(
            self.state.cells.raw(),
            CELL_RAW,
            ptr::from_mut(&mut cell).cast(),
        ))?;
        let mut wide: GhosttyCellWide = 0;
        // SAFETY: `cell` is a raw cell value from this row and `wide` is a writable value
        // of the type the key documents.
        check(unsafe {
            vtsys::ghostty_cell_get(cell, CELL_WIDE, ptr::from_mut(&mut wide).cast())
        })?;
        Ok(match wide {
            WIDE_NARROW => Wide::Narrow,
            WIDE_WIDE => Wide::Wide,
            WIDE_SPACER_TAIL => Wide::SpacerTail,
            WIDE_SPACER_HEAD => Wide::SpacerHead,
            other => return Err(VtError::Unsupported(other as i32)),
        })
    }

    /// The display width of the current cell in columns: 0 for a combining mark, 2 for a
    /// wide character, 1 otherwise.
    pub fn width(&mut self) -> Result<u8> {
        let state = &mut *self.state;
        let capacity = state.codepoints.capacity();
        let mut buffer = GhosttyCodepointBuffer {
            ptr: state.codepoints.as_mut_ptr(),
            cap: capacity,
            len: 0,
        };
        let result = cell_get(
            state.cells.raw(),
            CELL_GRAPHEMES,
            ptr::from_mut(&mut buffer).cast(),
        );
        let len = grow_retry(&mut state.codepoints, buffer.len, result, |ptr, cap| {
            let mut retry = GhosttyCodepointBuffer { ptr, cap, len: 0 };
            let result = cell_get(
                state.cells.raw(),
                CELL_GRAPHEMES,
                ptr::from_mut(&mut retry).cast(),
            );
            (result, retry.len)
        })?;
        // SAFETY: the library wrote `len` codepoints into the buffer's capacity.
        unsafe { state.codepoints.set_len(len) };
        if len == 0 {
            return Ok(0);
        }
        let mut width = 1_u8;
        // SAFETY: the buffer holds `len` codepoints the library just wrote.
        unsafe {
            vtsys::ghostty_unicode_grapheme_width(
                state.codepoints.as_ptr(),
                state.codepoints.len(),
                &mut width,
            )
        };
        Ok(width)
    }

    /// How the current cell is decorated.
    pub fn attributes(&mut self) -> Result<Attributes> {
        let style = self.style()?;
        let mut attributes = attributes_from(style);
        const COLOR_NONE: u8 = vtsys::GhosttyStyleColorTag_GHOSTTY_STYLE_COLOR_NONE as u8;
        const COLOR_RGB: u8 = vtsys::GhosttyStyleColorTag_GHOSTTY_STYLE_COLOR_RGB as u8;
        const COLOR_PALETTE: u8 = vtsys::GhosttyStyleColorTag_GHOSTTY_STYLE_COLOR_PALETTE as u8;
        attributes.underline_color = match style.underline_color.tag {
            COLOR_NONE => None,
            COLOR_RGB => {
                // SAFETY: the tag says the rgb union member is live.
                Some(Rgb::from(unsafe { style.underline_color.value.rgb }))
            }
            COLOR_PALETTE => {
                // SAFETY: the tag says the palette index union member is live.
                let index = usize::from(unsafe { style.underline_color.value.palette });
                self.state
                    .colors()
                    .ok()
                    .and_then(|colors| colors.palette.get(index).copied())
            }
            _ => None,
        };
        Ok(attributes)
    }

    /// The current cell's foreground, when it sets one.
    pub fn foreground(&mut self) -> Result<Option<Rgb>> {
        optional_color(self.color(CELL_FG))
    }

    /// The current cell's background, when it sets one.
    pub fn background(&mut self) -> Result<Option<Rgb>> {
        optional_color(self.color(CELL_BG))
    }

    fn style(&mut self) -> Result<GhosttyStyle> {
        let mut style = GhosttyStyle {
            fg_color: no_color(),
            bg_color: no_color(),
            underline_color: no_color(),
            flags: 0,
            reserved: 0,
        };
        check(cell_get(
            self.state.cells.raw(),
            CELL_STYLE,
            ptr::from_mut(&mut style).cast(),
        ))?;
        Ok(style)
    }

    fn color(&mut self, data: GhosttyRenderStateRowCellsData) -> Result<Rgb> {
        let mut color = GhosttyColorRgb { r: 0, g: 0, b: 0 };
        check(cell_get(
            self.state.cells.raw(),
            data,
            ptr::from_mut(&mut color).cast(),
        ))?;
        Ok(Rgb::from(color))
    }
}

/// Treat the library's "no color set" result as `None`.
fn optional_color(result: Result<Rgb>) -> Result<Option<Rgb>> {
    match result {
        Ok(color) => Ok(Some(color)),
        Err(VtError::NoValue) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Retry an out-of-space buffer read after growing `buffer` to the requested size.
fn grow_retry<T: Clone + Default>(
    buffer: &mut Vec<T>,
    needed: usize,
    result: GhosttyResult,
    retry: impl FnOnce(*mut T, usize) -> (GhosttyResult, usize),
) -> Result<usize> {
    if result == OUT_OF_SPACE {
        buffer.resize(needed, T::default());
        let (result, len) = retry(buffer.as_mut_ptr(), buffer.capacity());
        check(result)?;
        Ok(len)
    } else {
        check(result)?;
        Ok(needed)
    }
}
