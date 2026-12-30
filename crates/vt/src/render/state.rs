#![allow(unsafe_code)]

use std::{
    mem::{MaybeUninit, size_of},
    ptr,
};

use vtsys::{
    GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_BAR as CURSOR_BAR,
    GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_BLOCK as CURSOR_BLOCK,
    GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_BLOCK_HOLLOW as CURSOR_BLOCK_HOLLOW,
    GhosttyCursorStyle_GHOSTTY_CURSOR_STYLE_UNDERLINE as CURSOR_UNDERLINE,
    GhosttyImageLayer_GHOSTTY_IMAGE_LAYER_ABOVE_TEXT as LAYER_ABOVE_TEXT,
    GhosttyImageLayer_GHOSTTY_IMAGE_LAYER_BELOW_BACKGROUND as LAYER_BELOW_BACKGROUND,
    GhosttyImageLayer_GHOSTTY_IMAGE_LAYER_BELOW_TEXT as LAYER_BELOW_TEXT,
    GhosttyImageProtocol_GHOSTTY_IMAGE_PROTOCOL_KITTY as PROTOCOL_KITTY, GhosttyRenderState,
    GhosttyRenderStateColors, GhosttyRenderStateCursor, GhosttyRenderStateData,
    GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_COLORS as DATA_COLORS,
    GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_COLS as DATA_COLS,
    GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_CURSOR as DATA_CURSOR,
    GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_DIRTY as DATA_DIRTY,
    GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_IMAGE_ITERATOR as DATA_IMAGE_ITERATOR,
    GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_IMAGE_PLACEMENTS_GENERATION as DATA_IMAGE_GENERATION,
    GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR as DATA_ROW_ITERATOR,
    GhosttyRenderStateData_GHOSTTY_RENDER_STATE_DATA_ROWS as DATA_ROWS, GhosttyRenderStateDirty,
    GhosttyRenderStateDirty_GHOSTTY_RENDER_STATE_DIRTY_FALSE as DIRTY_FALSE,
    GhosttyRenderStateDirty_GHOSTTY_RENDER_STATE_DIRTY_FULL as DIRTY_FULL,
    GhosttyRenderStateDirty_GHOSTTY_RENDER_STATE_DIRTY_PARTIAL as DIRTY_PARTIAL,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_X as IMAGE_CELL_OFFSET_X,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_Y as IMAGE_CELL_OFFSET_Y,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_GRID_COLS as IMAGE_GRID_COLS,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_GRID_ROWS as IMAGE_GRID_ROWS,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_GENERATION as IMAGE_GENERATION,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_ID as IMAGE_ID,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_KITTY_KIND as IMAGE_KITTY_KIND,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_KITTY_PLACEMENT_ID as IMAGE_KITTY_PLACEMENT_ID,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_LAYER as IMAGE_LAYER,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_HEIGHT as IMAGE_PIXEL_HEIGHT,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_WIDTH as IMAGE_PIXEL_WIDTH,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_PROTOCOL as IMAGE_PROTOCOL,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_HEIGHT as IMAGE_SOURCE_HEIGHT,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_WIDTH as IMAGE_SOURCE_WIDTH,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_X as IMAGE_SOURCE_X,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_Y as IMAGE_SOURCE_Y,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_COL as IMAGE_VIEWPORT_COL,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_ROW as IMAGE_VIEWPORT_ROW,
    GhosttyRenderStateImageData_GHOSTTY_RENDER_STATE_IMAGE_DATA_Z as IMAGE_Z,
    GhosttyRenderStateImageIterator,
    GhosttyRenderStateKittyPlacementKind_GHOSTTY_RENDER_STATE_KITTY_PLACEMENT_KIND_FIXED as KIND_FIXED,
    GhosttyRenderStateKittyPlacementKind_GHOSTTY_RENDER_STATE_KITTY_PLACEMENT_KIND_RELATIVE as KIND_RELATIVE,
    GhosttyRenderStateKittyPlacementKind_GHOSTTY_RENDER_STATE_KITTY_PLACEMENT_KIND_VIRTUAL as KIND_VIRTUAL,
    GhosttyRenderStateOption_GHOSTTY_RENDER_STATE_OPT_OVERSCAN as OPT_OVERSCAN,
    GhosttyRenderStateOverscan, GhosttyRenderStateRowCells, GhosttyRenderStateRowData,
    GhosttyRenderStateRowData_GHOSTTY_RENDER_STATE_ROW_DATA_CELLS as ROW_CELLS,
    GhosttyRenderStateRowData_GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY as ROW_DIRTY,
    GhosttyRenderStateRowData_GHOSTTY_RENDER_STATE_ROW_DATA_ID as ROW_ID,
    GhosttyRenderStateRowData_GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION as ROW_SELECTION,
    GhosttyRenderStateRowData_GHOSTTY_RENDER_STATE_ROW_DATA_VIEWPORT_Y as ROW_VIEWPORT_Y,
    GhosttyRenderStateRowId, GhosttyRenderStateRowIterator, GhosttyRenderStateRowSelection,
};

use crate::{
    error::{Result, VtError, check},
    handle::Owned,
    terminal::Terminal,
};

use super::*;

/// A terminal's screen as rows and cells.
pub struct RenderState {
    pub(super) state: Owned<GhosttyRenderState>,
    pub(super) rows: Owned<GhosttyRenderStateRowIterator>,
    pub(super) cells: Owned<GhosttyRenderStateRowCells>,
    pub(super) images: Owned<GhosttyRenderStateImageIterator>,
    /// Reused buffers: cell text is copied here so no borrow outlives the walk.
    pub(super) codepoints: Vec<u32>,
    pub(super) utf8: Vec<u8>,
    pub(super) walk: Rows,
}

impl RenderState {
    pub fn new() -> Result<Self> {
        let mut state: GhosttyRenderState = ptr::null_mut();
        // SAFETY: `state` is a valid out-pointer for the handle the constructor writes.
        check(unsafe { vtsys::ghostty_render_state_new(ptr::null(), &mut state) })?;
        // SAFETY: the constructor succeeded, so the handle is live and unowned.
        let state = unsafe { Owned::new(state, vtsys::ghostty_render_state_free) };

        let mut rows: GhosttyRenderStateRowIterator = ptr::null_mut();
        // SAFETY: as above, for the iterator constructor.
        check(unsafe { vtsys::ghostty_render_state_row_iterator_new(ptr::null(), &mut rows) })?;
        // SAFETY: the constructor succeeded, so the handle is live and unowned.
        let rows = unsafe { Owned::new(rows, vtsys::ghostty_render_state_row_iterator_free) };

        let mut cells: GhosttyRenderStateRowCells = ptr::null_mut();
        // SAFETY: as above, for the cells constructor.
        check(unsafe { vtsys::ghostty_render_state_row_cells_new(ptr::null(), &mut cells) })?;
        // SAFETY: the constructor succeeded, so the handle is live and unowned.
        let cells = unsafe { Owned::new(cells, vtsys::ghostty_render_state_row_cells_free) };

        let mut images: GhosttyRenderStateImageIterator = ptr::null_mut();
        // SAFETY: as above, for the image iterator constructor.
        check(unsafe { vtsys::ghostty_render_state_image_iterator_new(ptr::null(), &mut images) })?;
        // SAFETY: the constructor succeeded, so the handle is live and unowned.
        let images = unsafe { Owned::new(images, vtsys::ghostty_render_state_image_iterator_free) };

        Ok(Self {
            state,
            rows,
            cells,
            images,
            codepoints: Vec::new(),
            utf8: Vec::new(),
            walk: Rows::All,
        })
    }

    /// Take a snapshot of `terminal`. Every row and cell borrow ends here.
    pub fn update(&mut self, terminal: &Terminal) -> Result<()> {
        // SAFETY: both handles are live for the lifetime of `self` and `terminal`.
        check(unsafe { vtsys::ghostty_render_state_update(self.state.raw(), terminal.raw()) })
    }

    /// Capture `above` and `below` rows outside the viewport in later snapshots.
    ///
    /// A renderer that paints the grid at a fractional row offset, as smooth scrolling does,
    /// needs the rows that are partially visible at the edges. Their [`RowInfo::viewport_y`]
    /// is negative above the viewport and `rows` or more below it. Missing rows (before the
    /// oldest history row, or past the active area) are simply absent from the walk.
    ///
    /// Takes effect on the next [`update`](Self::update) and forces that update to be a full
    /// redraw.
    pub fn set_overscan(&mut self, above: u16, below: u16) -> Result<()> {
        let request = GhosttyRenderStateOverscan { above, below };
        // SAFETY: the handle is live, `OPT_OVERSCAN` documents a `GhosttyRenderStateOverscan`
        // value, and `request` outlives the call.
        check(unsafe {
            vtsys::ghostty_render_state_set(
                self.state.raw(),
                OPT_OVERSCAN,
                ptr::from_ref(&request).cast(),
            )
        })
    }

    /// Clear the dirty flags of this frame's snapshot.
    pub fn clean(&mut self) -> Result<()> {
        // SAFETY: the handle is live.
        check(unsafe { vtsys::ghostty_render_state_clean(self.state.raw()) })
    }

    /// A value that changes whenever the image placements in the snapshot
    /// change, including when scrolling or resizing moves them.
    ///
    /// Compare it with the last value: when they match, the image list did
    /// not change and does not need to be walked again.
    pub fn image_placements_generation(&self) -> Result<u64> {
        self.get::<u64>(DATA_IMAGE_GENERATION, 0)
    }

    /// Bind the image iterator to this snapshot and rewind it.
    ///
    /// Call this after [`update`](Self::update) and walk with
    /// [`next_image`](Self::next_image). The iterator is only valid until the
    /// next update.
    pub fn begin_images(&mut self) -> Result<()> {
        // SAFETY: the state is live, and `DATA_IMAGE_ITERATOR` populates the
        // pre-allocated iterator with the placements found by the update.
        check(unsafe {
            vtsys::ghostty_render_state_get(
                self.state.raw(),
                DATA_IMAGE_ITERATOR,
                ptr::from_mut(self.images.raw_mut()).cast(),
            )
        })
    }

    /// Advance to the next image placement and read it.
    ///
    /// Placements from a protocol this facade does not know, and placements in
    /// a layer it does not know, are skipped. Returns `None` at the end of the
    /// walk.
    ///
    /// The placements come in no particular order: sort them by
    /// [`layer`](ImagePlacement::layer) and then [`z`](ImagePlacement::z)
    /// before drawing.
    pub fn next_image(&mut self) -> Result<Option<ImagePlacement>> {
        loop {
            // SAFETY: the iterator is live and bound to this snapshot.
            if !unsafe { vtsys::ghostty_render_state_image_iterator_next(self.images.raw()) } {
                return Ok(None);
            }

            let protocol = self.image_get::<u32>(IMAGE_PROTOCOL, 0)?;
            if protocol != PROTOCOL_KITTY {
                continue;
            }

            let mut image_id = 0_u32;
            let mut generation = 0_u64;
            let mut layer = 0_u32;
            let mut z = 0_i32;
            let mut viewport_col = 0_i32;
            let mut viewport_row = 0_i32;
            let mut grid_cols = 0_u32;
            let mut grid_rows = 0_u32;
            let mut cell_offset_x = 0_u32;
            let mut cell_offset_y = 0_u32;
            let mut pixel_width = 0_u32;
            let mut pixel_height = 0_u32;
            let mut source_x = 0_u32;
            let mut source_y = 0_u32;
            let mut source_width = 0_u32;
            let mut source_height = 0_u32;
            let mut placement_id = 0_u32;
            let mut kind = 0_u32;

            let keys = [
                IMAGE_ID,
                IMAGE_GENERATION,
                IMAGE_LAYER,
                IMAGE_Z,
                IMAGE_VIEWPORT_COL,
                IMAGE_VIEWPORT_ROW,
                IMAGE_GRID_COLS,
                IMAGE_GRID_ROWS,
                IMAGE_CELL_OFFSET_X,
                IMAGE_CELL_OFFSET_Y,
                IMAGE_PIXEL_WIDTH,
                IMAGE_PIXEL_HEIGHT,
                IMAGE_SOURCE_X,
                IMAGE_SOURCE_Y,
                IMAGE_SOURCE_WIDTH,
                IMAGE_SOURCE_HEIGHT,
                IMAGE_KITTY_PLACEMENT_ID,
                IMAGE_KITTY_KIND,
            ];
            let mut values = [
                ptr::from_mut(&mut image_id).cast::<std::os::raw::c_void>(),
                ptr::from_mut(&mut generation).cast(),
                ptr::from_mut(&mut layer).cast(),
                ptr::from_mut(&mut z).cast(),
                ptr::from_mut(&mut viewport_col).cast(),
                ptr::from_mut(&mut viewport_row).cast(),
                ptr::from_mut(&mut grid_cols).cast(),
                ptr::from_mut(&mut grid_rows).cast(),
                ptr::from_mut(&mut cell_offset_x).cast(),
                ptr::from_mut(&mut cell_offset_y).cast(),
                ptr::from_mut(&mut pixel_width).cast(),
                ptr::from_mut(&mut pixel_height).cast(),
                ptr::from_mut(&mut source_x).cast(),
                ptr::from_mut(&mut source_y).cast(),
                ptr::from_mut(&mut source_width).cast(),
                ptr::from_mut(&mut source_height).cast(),
                ptr::from_mut(&mut placement_id).cast(),
                ptr::from_mut(&mut kind).cast(),
            ];
            // SAFETY: the iterator is positioned on a placement, every key has
            // a matching output pointer of the documented type, and both arrays
            // outlive the call.
            check(unsafe {
                vtsys::ghostty_render_state_image_get_multi(
                    self.images.raw(),
                    keys.len(),
                    keys.as_ptr(),
                    values.as_mut_ptr(),
                    ptr::null_mut(),
                )
            })?;

            let Some(layer) = image_layer(layer) else {
                continue;
            };
            let kind = match kind {
                KIND_VIRTUAL => KittyPlacementKind::Virtual,
                KIND_RELATIVE => KittyPlacementKind::Relative,
                KIND_FIXED => KittyPlacementKind::Fixed,
                _ => continue,
            };

            return Ok(Some(ImagePlacement {
                protocol: ImageProtocol::Kitty,
                image_id,
                image_generation: generation,
                layer,
                z,
                viewport_col,
                viewport_row,
                grid_cols,
                grid_rows,
                cell_offset_x,
                cell_offset_y,
                pixel_width,
                pixel_height,
                source_x,
                source_y,
                source_width,
                source_height,
                kitty_placement_id: placement_id,
                kitty_kind: kind,
            }));
        }
    }

    /// How much changed since the last clean.
    pub fn dirty(&mut self) -> Result<Dirty> {
        let raw = self.get::<GhosttyRenderStateDirty>(DATA_DIRTY, DIRTY_FALSE)?;
        Ok(match raw {
            DIRTY_FALSE => Dirty::Clean,
            DIRTY_PARTIAL => Dirty::Partial,
            DIRTY_FULL => Dirty::Full,
            other => return Err(VtError::Unsupported(other as i32)),
        })
    }

    /// Columns in the snapshot.
    pub fn cols(&mut self) -> Result<u16> {
        self.get::<u16>(DATA_COLS, 0)
    }

    /// Viewport rows in the snapshot.
    pub fn viewport_rows(&mut self) -> Result<u16> {
        self.get::<u16>(DATA_ROWS, 0)
    }

    /// The colors to paint with.
    pub fn colors(&mut self) -> Result<Colors> {
        let raw = self.get_sized::<GhosttyRenderStateColors>(DATA_COLORS)?;
        let mut palette = [Rgb::default(); 256];
        for (slot, rgb) in palette.iter_mut().zip(raw.palette) {
            *slot = Rgb::from(rgb);
        }
        Ok(Colors {
            background: Rgb::from(raw.background),
            foreground: Rgb::from(raw.foreground),
            cursor: raw.cursor_has_value.then(|| Rgb::from(raw.cursor)),
            palette,
        })
    }

    /// The cursor, or `None` when it is outside the viewport.
    pub fn cursor(&mut self) -> Result<Option<Cursor>> {
        let raw = self.get_sized::<GhosttyRenderStateCursor>(DATA_CURSOR)?;
        if !raw.viewport_has_value {
            return Ok(None);
        }
        Ok(Some(Cursor {
            x: raw.viewport_x,
            y: raw.viewport_y,
            wide_tail: raw.wide_tail,
            visible: raw.visible,
            blinking: raw.blinking,
            password_input: raw.password_input,
            style: match raw.visual_style {
                CURSOR_BAR => CursorStyle::Bar,
                CURSOR_BLOCK => CursorStyle::Block,
                CURSOR_UNDERLINE => CursorStyle::Underline,
                CURSOR_BLOCK_HOLLOW => CursorStyle::BlockHollow,
                other => return Err(VtError::Unsupported(other as i32)),
            },
        }))
    }

    /// Bind the row iterator to this snapshot and rewind it.
    pub fn begin_rows(&mut self, which: Rows) -> Result<()> {
        self.walk = which;
        // SAFETY: the iterator handle is live, and the state populates it with the rows of
        // this snapshot; the snapshot is not updated until the walk finishes.
        check(unsafe {
            vtsys::ghostty_render_state_get(
                self.state.raw(),
                DATA_ROW_ITERATOR,
                ptr::from_mut(self.rows.raw_mut()).cast(),
            )
        })
    }

    /// Advance to the next row and describe it.
    ///
    /// Returns `None` at the end of the walk.
    pub fn next_row(&mut self) -> Result<Option<RowInfo>> {
        let mut dirty_y = 0_u16;
        // SAFETY: the iterator is live and bound to the snapshot by `begin_rows`.
        let advanced = unsafe {
            match self.walk {
                Rows::All => vtsys::ghostty_render_state_row_iterator_next(self.rows.raw()),
                Rows::Dirty => vtsys::ghostty_render_state_row_iterator_next_dirty(
                    self.rows.raw(),
                    &mut dirty_y,
                ),
            }
        };
        if !advanced {
            return Ok(None);
        }

        let viewport_y = self.row_get::<i32>(ROW_VIEWPORT_Y, 0)?;
        let dirty = self.row_get::<bool>(ROW_DIRTY, true)?;
        let id = RowId(
            self.row_get::<GhosttyRenderStateRowId>(
                ROW_ID,
                GhosttyRenderStateRowId { bits: [0; 2] },
            )?
            .bits,
        );
        let selection = match self.row_get_sized::<GhosttyRenderStateRowSelection>(ROW_SELECTION) {
            Ok(selection) => Some((selection.start_x, selection.end_x)),
            Err(VtError::NoValue) => None,
            Err(error) => return Err(error),
        };
        Ok(Some(RowInfo {
            id,
            viewport_y,
            dirty,
            selection,
        }))
    }

    /// The cells of the current row.
    pub fn cells(&mut self) -> Result<Cells<'_>> {
        // SAFETY: the iterator is positioned on a row, and the state populates the cells
        // container for it; both stay valid until the next update.
        check(unsafe {
            vtsys::ghostty_render_state_row_get(
                self.rows.raw(),
                ROW_CELLS,
                ptr::from_mut(self.cells.raw_mut()).cast(),
            )
        })?;
        Ok(Cells { state: self })
    }

    fn get<T>(&self, data: GhosttyRenderStateData, initial: T) -> Result<T> {
        let mut out = std::mem::MaybeUninit::new(initial);
        // SAFETY: the handle is live, `data` names a value of type `T`, and `out` is a
        // writable `T`; `initial` keeps it a valid value until the library overwrites it.
        check(unsafe {
            vtsys::ghostty_render_state_get(self.state.raw(), data, out.as_mut_ptr().cast())
        })?;
        // SAFETY: the call succeeded, so the library wrote a valid `T`.
        Ok(unsafe { out.assume_init() })
    }

    fn get_sized<T: Sized>(&mut self, data: GhosttyRenderStateData) -> Result<T> {
        let mut out = std::mem::MaybeUninit::<T>::uninit();
        // SAFETY: the handle is live and `data` names a sized struct of type `T`; the
        // caller passes a struct whose first field is its own size, which the library reads.
        // The whole struct is zeroed first so every field it holds is a valid value, not
        // just the one the library is guaranteed to write.
        unsafe { ptr::write_bytes(out.as_mut_ptr().cast::<u8>(), 0, size_of::<T>()) };
        let size = size_of::<T>();
        // SAFETY: `T`'s first field is `size` for every sized struct in this API.
        unsafe { *(out.as_mut_ptr().cast::<usize>()) = size };
        check(unsafe {
            vtsys::ghostty_render_state_get(self.state.raw(), data, out.as_mut_ptr().cast())
        })?;
        // SAFETY: the call succeeded, so the library filled a valid `T`.
        Ok(unsafe { out.assume_init() })
    }

    fn image_get<T>(&self, data: vtsys::GhosttyRenderStateImageData, initial: T) -> Result<T> {
        let mut out = MaybeUninit::new(initial);
        // SAFETY: the iterator is positioned on a placement, `data` names a
        // value of type `T`, and `out` is a writable `T`.
        check(unsafe {
            vtsys::ghostty_render_state_image_get(self.images.raw(), data, out.as_mut_ptr().cast())
        })?;
        // SAFETY: the call succeeded, so the library wrote a valid `T`.
        Ok(unsafe { out.assume_init() })
    }

    fn row_get<T>(&self, data: GhosttyRenderStateRowData, initial: T) -> Result<T> {
        let mut out = std::mem::MaybeUninit::new(initial);
        // SAFETY: the iterator is positioned on a row, `data` names a value of type `T`,
        // and `out` is a writable `T`.
        check(unsafe {
            vtsys::ghostty_render_state_row_get(self.rows.raw(), data, out.as_mut_ptr().cast())
        })?;
        // SAFETY: the call succeeded, so the library wrote a valid `T`.
        Ok(unsafe { out.assume_init() })
    }

    fn row_get_sized<T>(&self, data: GhosttyRenderStateRowData) -> Result<T> {
        let mut out = std::mem::MaybeUninit::<T>::uninit();
        // SAFETY: as in `get_sized`, for a row data key: the whole struct is zeroed, so
        // every field is a valid value before the library writes into it.
        unsafe { ptr::write_bytes(out.as_mut_ptr().cast::<u8>(), 0, size_of::<T>()) };
        // SAFETY: `T`'s first field is `size` for every sized struct in this API.
        unsafe { *(out.as_mut_ptr().cast::<usize>()) = size_of::<T>() };
        check(unsafe {
            vtsys::ghostty_render_state_row_get(self.rows.raw(), data, out.as_mut_ptr().cast())
        })?;
        // SAFETY: the call succeeded, so the library filled a valid `T`.
        Ok(unsafe { out.assume_init() })
    }
}

/// Map a raw layer value, or `None` for a layer newer than this facade.
fn image_layer(raw: u32) -> Option<ImageLayer> {
    match raw {
        LAYER_BELOW_BACKGROUND => Some(ImageLayer::BelowBackground),
        LAYER_BELOW_TEXT => Some(ImageLayer::BelowText),
        LAYER_ABOVE_TEXT => Some(ImageLayer::AboveText),
        _ => None,
    }
}
