#![allow(unsafe_code)]

use vtsys::{
    GhosttyRenderStateRowCells, GhosttyRenderStateRowCellsData, GhosttyResult, GhosttyStyle,
    GhosttyStyleColor, GhosttyStyleFlags,
};

use super::*;

pub(super) fn cell_get(
    cells: GhosttyRenderStateRowCells,
    data: GhosttyRenderStateRowCellsData,
    out: *mut std::ffi::c_void,
) -> GhosttyResult {
    // SAFETY: the caller passes a live cells container, a data key whose documented value
    // type matches `out`, and a writable pointer.
    unsafe { vtsys::ghostty_render_state_row_cells_get(cells, data, out) }
}

pub(super) fn no_color() -> GhosttyStyleColor {
    GhosttyStyleColor {
        tag: 0,
        // SAFETY: the value is only read when `tag` says which union member is live; a
        // zeroed union is the "no color" case.
        value: unsafe { std::mem::zeroed() },
    }
}

pub(super) fn attributes_from(style: GhosttyStyle) -> Attributes {
    let flags: GhosttyStyleFlags = style.flags;
    let underline = match (flags >> vtsys::GHOSTTY_STYLE_UNDERLINE_SHIFT) & 0x7 {
        0 => Underline::None,
        1 => Underline::Single,
        2 => Underline::Double,
        3 => Underline::Curly,
        4 => Underline::Dotted,
        5 => Underline::Dashed,
        _ => Underline::None,
    };
    Attributes {
        bold: flags & (1 << 0) != 0,
        italic: flags & (1 << 1) != 0,
        faint: flags & (1 << 2) != 0,
        blink: flags & (1 << 3) != 0,
        inverse: flags & (1 << 4) != 0,
        invisible: flags & (1 << 5) != 0,
        strikethrough: flags & (1 << 6) != 0,
        overline: flags & (1 << 7) != 0,
        underline,
        underline_color: None,
    }
}
