//! Terminal colors: the theme's default foreground, packed RGB conversion, and
//! the GPUI color the rest of the pane paints with.

use gpui_kit::*;
use vt::Rgb;

use crate::theme;

/// The default text color for cells without an explicit foreground.
pub(in crate::terminal_view) fn foreground() -> Rgb {
    rgb(theme::terminal_fg())
}

pub(in crate::terminal_view) fn rgb(hex: u32) -> Rgb {
    Rgb {
        r: (hex >> 16) as u8,
        g: (hex >> 8) as u8,
        b: hex as u8,
    }
}

pub(in crate::terminal_view) fn color(rgb: Rgb) -> Hsla {
    Rgba {
        r: rgb.r as f32 / 255.0,
        g: rgb.g as f32 / 255.0,
        b: rgb.b as f32 / 255.0,
        a: 1.0,
    }
    .into()
}
