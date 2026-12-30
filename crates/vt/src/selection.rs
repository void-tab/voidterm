//! Selection: the text a user highlighted, across the screen and its scrollback.
//!
//! A [`Selection`] is two points in one coordinate space plus whether it is rectangular.
//! Points in [`Space::Screen`] keep their meaning when the viewport scrolls, which is what a
//! drag wants: the text under the pointer does not change because output arrived.

// FFI seam: every `unsafe` block below carries a SAFETY comment.
#![allow(unsafe_code)]

use std::mem::size_of;

use vtsys::{
    GhosttyGridRef, GhosttyPoint, GhosttyPointCoordinate, GhosttyPointTag,
    GhosttyPointTag_GHOSTTY_POINT_TAG_ACTIVE as TAG_ACTIVE,
    GhosttyPointTag_GHOSTTY_POINT_TAG_HISTORY as TAG_HISTORY,
    GhosttyPointTag_GHOSTTY_POINT_TAG_SCREEN as TAG_SCREEN,
    GhosttyPointTag_GHOSTTY_POINT_TAG_VIEWPORT as TAG_VIEWPORT, GhosttyPointValue, GhosttyResult,
    GhosttyResult_GHOSTTY_NO_VALUE as NO_VALUE, GhosttySelection, GhosttySelectionAdjust,
    GhosttySelectionAdjust_GHOSTTY_SELECTION_ADJUST_BEGINNING_OF_LINE as ADJUST_LINE_START,
    GhosttySelectionAdjust_GHOSTTY_SELECTION_ADJUST_DOWN as ADJUST_DOWN,
    GhosttySelectionAdjust_GHOSTTY_SELECTION_ADJUST_END as ADJUST_END,
    GhosttySelectionAdjust_GHOSTTY_SELECTION_ADJUST_END_OF_LINE as ADJUST_LINE_END,
    GhosttySelectionAdjust_GHOSTTY_SELECTION_ADJUST_HOME as ADJUST_HOME,
    GhosttySelectionAdjust_GHOSTTY_SELECTION_ADJUST_LEFT as ADJUST_LEFT,
    GhosttySelectionAdjust_GHOSTTY_SELECTION_ADJUST_PAGE_DOWN as ADJUST_PAGE_DOWN,
    GhosttySelectionAdjust_GHOSTTY_SELECTION_ADJUST_PAGE_UP as ADJUST_PAGE_UP,
    GhosttySelectionAdjust_GHOSTTY_SELECTION_ADJUST_RIGHT as ADJUST_RIGHT,
    GhosttySelectionAdjust_GHOSTTY_SELECTION_ADJUST_UP as ADJUST_UP,
    GhosttyTerminalSelectLineOptions, GhosttyTerminalSelectWordOptions,
};

use crate::{
    error::{Result, VtError, check},
    terminal::Terminal,
};

/// The raw two-reference selection, built fresh so it never outlives the terminal state.
#[repr(transparent)]
#[derive(Clone, Copy)]
pub(crate) struct RawSelection(pub(crate) GhosttySelection);

impl Default for RawSelection {
    fn default() -> Self {
        Self(GhosttySelection {
            start: GhosttyGridRef {
                node: std::ptr::null_mut(),
                x: 0,
                y: 0,
            },
            end: GhosttyGridRef {
                node: std::ptr::null_mut(),
                x: 0,
                y: 0,
            },
            rectangle: false,
        })
    }
}

/// The coordinate space a selection point lives in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    /// The area the cursor can move in, at the terminal's full height.
    Active,
    /// The visible viewport; rows move when the user scrolls.
    Viewport,
    /// The whole screen: scrollback through the last written row of the active area.
    Screen,
    /// Scrollback only, ending just above the active area.
    History,
}

impl Space {
    fn as_raw(self) -> GhosttyPointTag {
        match self {
            Self::Active => TAG_ACTIVE,
            Self::Viewport => TAG_VIEWPORT,
            Self::Screen => TAG_SCREEN,
            Self::History => TAG_HISTORY,
        }
    }
}

/// A point in one of the terminal's coordinate spaces; both coordinates are zero-based.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectionPoint {
    pub x: u16,
    pub y: u32,
    pub space: Space,
}

impl SelectionPoint {
    pub const fn new(x: u16, y: u32, space: Space) -> Self {
        Self { x, y, space }
    }

    fn as_raw(self) -> GhosttyPoint {
        GhosttyPoint {
            tag: self.space.as_raw(),
            value: GhosttyPointValue {
                coordinate: GhosttyPointCoordinate {
                    x: self.x,
                    y: self.y,
                },
            },
        }
    }
}

/// Two points a user selected, in the order they were made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub start: SelectionPoint,
    pub end: SelectionPoint,
    /// Select the rectangle between the points instead of the reading-order range.
    pub rectangular: bool,
}

impl Selection {
    pub const fn new(start: SelectionPoint, end: SelectionPoint) -> Self {
        Self {
            start,
            end,
            rectangular: false,
        }
    }
}

/// How a keyboard selection moves its logical end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionAdjust {
    /// The previous non-empty cell, wrapping upward.
    Left,
    /// The next non-empty cell, wrapping downward.
    Right,
    /// One row up at the current column.
    Up,
    /// The next non-blank row down at the current column.
    Down,
    /// The first cell of the screen.
    Home,
    /// The last cell of the last non-blank row.
    End,
    /// One page up.
    PageUp,
    /// One page down.
    PageDown,
    /// The left edge of the current line.
    BeginningOfLine,
    /// The right edge of the current line.
    EndOfLine,
}

impl SelectionAdjust {
    fn as_raw(self) -> GhosttySelectionAdjust {
        match self {
            Self::Left => ADJUST_LEFT,
            Self::Right => ADJUST_RIGHT,
            Self::Up => ADJUST_UP,
            Self::Down => ADJUST_DOWN,
            Self::Home => ADJUST_HOME,
            Self::End => ADJUST_END,
            Self::PageUp => ADJUST_PAGE_UP,
            Self::PageDown => ADJUST_PAGE_DOWN,
            Self::BeginningOfLine => ADJUST_LINE_START,
            Self::EndOfLine => ADJUST_LINE_END,
        }
    }
}

/// Resolve a point into a grid reference, which is only valid until the terminal changes.
fn grid_ref(terminal: &Terminal, point: SelectionPoint) -> Result<GhosttyGridRef> {
    let mut out = GhosttyGridRef {
        node: std::ptr::null_mut(),
        x: 0,
        y: 0,
    };
    // SAFETY: the terminal handle is live, `point` names a coordinate in one of its spaces,
    // and `out` is a writable grid reference.
    check(unsafe { vtsys::ghostty_terminal_grid_ref(terminal.raw(), point.as_raw(), &mut out) })?;
    Ok(out)
}

/// Convert a grid reference back into a point in `space`.
fn point_from_ref(
    terminal: &Terminal,
    reference: &GhosttyGridRef,
    space: Space,
) -> Result<SelectionPoint> {
    let mut coordinate = GhosttyPointCoordinate { x: 0, y: 0 };
    // SAFETY: `reference` came from this terminal and is still valid, and `coordinate` is a
    // writable value of the type the call writes.
    check(unsafe {
        vtsys::ghostty_terminal_point_from_grid_ref(
            terminal.raw(),
            reference,
            space.as_raw(),
            &mut coordinate,
        )
    })?;
    Ok(SelectionPoint {
        x: coordinate.x,
        y: coordinate.y,
        space,
    })
}

/// The raw two-reference selection, built fresh so it never outlives the terminal state.
pub(crate) fn raw_selection(terminal: &Terminal, selection: Selection) -> Result<RawSelection> {
    Ok(RawSelection(GhosttySelection {
        start: grid_ref(terminal, selection.start)?,
        end: grid_ref(terminal, selection.end)?,
        rectangle: selection.rectangular,
    }))
}

/// Turn a selection the library produced into points in `space`.
pub(crate) fn from_raw_selection(
    terminal: &Terminal,
    raw: RawSelection,
    space: Space,
) -> Result<Selection> {
    let raw = raw.0;
    Ok(Selection {
        start: point_from_ref(terminal, &raw.start, space)?,
        end: point_from_ref(terminal, &raw.end, space)?,
        rectangular: raw.rectangle,
    })
}

/// Treat the library's "nothing selectable" result as `None`.
fn optional_raw_selection(
    result: GhosttyResult,
    raw: RawSelection,
) -> Result<Option<RawSelection>> {
    match result {
        NO_VALUE => Ok(None),
        result => {
            check(result)?;
            Ok(Some(raw))
        }
    }
}

impl Terminal {
    /// The same point expressed in another coordinate space.
    pub fn point_in(&self, point: SelectionPoint, space: Space) -> Result<SelectionPoint> {
        if point.space == space {
            return Ok(point);
        }
        point_from_ref(self, &grid_ref(self, point)?, space)
    }

    /// The same selection expressed in another coordinate space.
    ///
    /// Both ends move together, so a selection stays the same piece of text.
    pub fn selection_in(&self, selection: Selection, space: Space) -> Result<Selection> {
        Ok(Selection {
            start: self.point_in(selection.start, space)?,
            end: self.point_in(selection.end, space)?,
            rectangular: selection.rectangular,
        })
    }

    /// Move a selection's logical end, as Shift+arrow does.
    pub fn selection_adjust(
        &self,
        selection: Selection,
        adjustment: SelectionAdjust,
    ) -> Result<Selection> {
        let mut raw = raw_selection(self, selection)?;
        // SAFETY: both references came from this terminal moments ago and no call has
        // changed the terminal since, so they still name live cells.
        check(unsafe {
            vtsys::ghostty_terminal_selection_adjust(self.raw(), &mut raw.0, adjustment.as_raw())
        })?;
        from_raw_selection(self, raw, selection.start.space)
    }

    /// The text a selection covers, with soft-wrapped lines joined the way a clipboard gets
    /// them.
    pub fn selection_text(&self, selection: Selection) -> Result<String> {
        let mut formatter = self.formatter()?;
        formatter.set_selection(selection)?;
        formatter.set_unwrap(true)?;
        formatter.set_trim(true)?;
        String::from_utf8(formatter.to_bytes()?).map_err(|_| VtError::InvalidUtf8)
    }

    /// The whole word at `point`, or `None` when there is nothing selectable there.
    pub fn select_word(&self, point: SelectionPoint) -> Result<Option<Selection>> {
        let options = GhosttyTerminalSelectWordOptions {
            size: size_of::<GhosttyTerminalSelectWordOptions>(),
            ref_: grid_ref(self, point)?,
            boundary_codepoints: std::ptr::null(),
            boundary_codepoints_len: 0,
        };
        let mut out = RawSelection::default();
        // SAFETY: the terminal is live, `options` is sized and complete, and `out` is a
        // writable selection.
        let result =
            unsafe { vtsys::ghostty_terminal_select_word(self.raw(), &options, &mut out.0) };
        match optional_raw_selection(result, out)? {
            Some(out) => Ok(Some(from_raw_selection(self, out, point.space)?)),
            None => Ok(None),
        }
    }

    /// The whole line at `point`, or `None` when there is nothing selectable there.
    pub fn select_line(&self, point: SelectionPoint) -> Result<Option<Selection>> {
        let options = GhosttyTerminalSelectLineOptions {
            size: size_of::<GhosttyTerminalSelectLineOptions>(),
            ref_: grid_ref(self, point)?,
            whitespace: std::ptr::null(),
            whitespace_len: 0,
            semantic_prompt_boundary: false,
        };
        let mut out = RawSelection::default();
        // SAFETY: the terminal is live, `options` is sized and complete, and `out` is a
        // writable selection.
        let result =
            unsafe { vtsys::ghostty_terminal_select_line(self.raw(), &options, &mut out.0) };
        match optional_raw_selection(result, out)? {
            Some(out) => Ok(Some(from_raw_selection(self, out, point.space)?)),
            None => Ok(None),
        }
    }

    /// The OSC 8 hyperlink the cell at `point` carries, or `None` when it carries none.
    pub fn hyperlink_at(&self, point: SelectionPoint) -> Result<Option<String>> {
        let reference = grid_ref(self, point)?;
        let mut len = 0_usize;
        // SAFETY: `reference` came from this terminal moments ago and nothing has changed it
        // since; a NULL buffer with a zero length is the documented size query.
        let result = unsafe {
            vtsys::ghostty_grid_ref_hyperlink_uri(&reference, std::ptr::null_mut(), 0, &mut len)
        };
        match result {
            // A cell with no hyperlink answers success with nothing written.
            vtsys::GhosttyResult_GHOSTTY_SUCCESS => return Ok(None),
            vtsys::GhosttyResult_GHOSTTY_OUT_OF_SPACE => {}
            result => {
                check(result)?;
                return Ok(None);
            }
        }
        let mut uri = vec![0_u8; len];
        let mut written = 0_usize;
        // SAFETY: `uri` holds `len` bytes, the size the query asked for.
        check(unsafe {
            vtsys::ghostty_grid_ref_hyperlink_uri(&reference, uri.as_mut_ptr(), len, &mut written)
        })?;
        uri.truncate(written);
        String::from_utf8(uri)
            .map(Some)
            .map_err(|_| VtError::InvalidUtf8)
    }

    /// Everything the screen holds, scrollback included.
    pub fn select_all(&self) -> Result<Option<Selection>> {
        let mut out = RawSelection::default();
        // SAFETY: the terminal is live and `out` is a writable selection.
        let result = unsafe { vtsys::ghostty_terminal_select_all(self.raw(), &mut out.0) };
        match optional_raw_selection(result, out)? {
            Some(out) => Ok(Some(from_raw_selection(self, out, Space::Screen)?)),
            None => Ok(None),
        }
    }
}
