//! Block Elements geometry: the inked rectangles a U+2580–U+259F codepoint
//! paints, in eighths of its cell, so the terminal draws the shape itself
//! instead of the font's glyph.

use super::super::BlockShape;

/// The inked area of a Block Elements codepoint, in eighths of its cell.
pub(in crate::terminal_view) fn block_shape(ch: char) -> Option<BlockShape> {
    Some(match ch {
        '\u{2580}' => rect(0, 0, 8, 4, 0xff),          // ▀ upper half
        '\u{2581}' => rect(0, 7, 8, 8, 0xff),          // ▁ lower one eighth
        '\u{2582}' => rect(0, 6, 8, 8, 0xff),          // ▂ lower one quarter
        '\u{2583}' => rect(0, 5, 8, 8, 0xff),          // ▃ lower three eighths
        '\u{2584}' => rect(0, 4, 8, 8, 0xff),          // ▄ lower half
        '\u{2585}' => rect(0, 3, 8, 8, 0xff),          // ▅ lower five eighths
        '\u{2586}' => rect(0, 2, 8, 8, 0xff),          // ▆ lower three quarters
        '\u{2587}' => rect(0, 1, 8, 8, 0xff),          // ▇ lower seven eighths
        '\u{2588}' => rect(0, 0, 8, 8, 0xff),          // █ full block
        '\u{2589}' => rect(0, 0, 7, 8, 0xff),          // ▉ left seven eighths
        '\u{258a}' => rect(0, 0, 6, 8, 0xff),          // ▊ left three quarters
        '\u{258b}' => rect(0, 0, 5, 8, 0xff),          // ▋ left five eighths
        '\u{258c}' => rect(0, 0, 4, 8, 0xff),          // ▌ left half
        '\u{258d}' => rect(0, 0, 3, 8, 0xff),          // ▍ left three eighths
        '\u{258e}' => rect(0, 0, 2, 8, 0xff),          // ▎ left one quarter
        '\u{258f}' => rect(0, 0, 1, 8, 0xff),          // ▏ left one eighth
        '\u{2590}' => rect(4, 0, 8, 8, 0xff),          // ▐ right half
        '\u{2591}' => rect(0, 0, 8, 8, 0x40),          // ░ light shade
        '\u{2592}' => rect(0, 0, 8, 8, 0x80),          // ▒ medium shade
        '\u{2593}' => rect(0, 0, 8, 8, 0xc0),          // ▓ dark shade
        '\u{2594}' => rect(0, 0, 8, 1, 0xff),          // ▔ upper one eighth
        '\u{2595}' => rect(7, 0, 8, 8, 0xff),          // ▕ right one eighth
        '\u{2596}' => rect(0, 4, 4, 8, 0xff),          // ▖ lower-left quadrant
        '\u{2597}' => rect(4, 4, 8, 8, 0xff),          // ▗ lower-right quadrant
        '\u{2598}' => rect(0, 0, 4, 4, 0xff),          // ▘ upper-left quadrant
        '\u{2599}' => two([0, 0, 4, 8], [4, 4, 8, 8]), // ▙ left half + lower right
        '\u{259a}' => two([0, 0, 4, 4], [4, 4, 8, 8]), // ▚ upper left + lower right
        '\u{259b}' => two([0, 0, 8, 4], [0, 4, 4, 8]), // ▛ top half + lower left
        '\u{259c}' => two([0, 0, 8, 4], [4, 4, 8, 8]), // ▜ top half + lower right
        '\u{259d}' => rect(4, 0, 8, 4, 0xff),          // ▝ upper-right quadrant
        '\u{259e}' => two([4, 0, 8, 4], [0, 4, 4, 8]), // ▞ upper right + lower left
        '\u{259f}' => two([4, 0, 8, 4], [0, 4, 8, 8]), // ▟ upper right + bottom half
        _ => return None,
    })
}

const fn rect(x0: u8, y0: u8, x1: u8, y1: u8, alpha: u8) -> BlockShape {
    BlockShape {
        rects: [[x0, y0, x1, y1], [0; 4]],
        count: 1,
        alpha,
    }
}

const fn two(first: [u8; 4], second: [u8; 4]) -> BlockShape {
    BlockShape {
        rects: [first, second],
        count: 2,
        alpha: 0xff,
    }
}
