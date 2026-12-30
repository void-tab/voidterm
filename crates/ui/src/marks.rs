//! The marks that identify a row.
//!
//! A space, a remote space, and a plugin's own row all carry a small shape in the row's
//! color: a filled circle, a filled squircle, a rounded triangle, or the rounded pentagon
//! that marks a remote. The host draws them, so a plugin row and a space row read as the
//! same thing.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, div, px, svg};

use crate::theme::color;

/// The shape a row's mark takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarkShape {
    /// A filled circle.
    Circle,
    /// A dashed circle: a path space that lives in terminal mode while a project is open.
    DashedCircle,
    /// A filled squircle.
    Square,
    /// A rounded triangle.
    Triangle,
    /// The rounded pentagon that marks a remote.
    Pentagon,
}

/// The rounded pentagon that marks a remote space. `svg()` paints it as an alpha mask in
/// the element's text color, so the swatch tint survives scaling.
const PENTAGON: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="3.9 3.6 16.2 15.8"><path d="M9.98 4.47Q12 3 14.02 4.47L18.54 7.75Q20.56 9.22 19.79 11.6L18.06 16.9Q17.29 19.28 16.29 19.28L9.29 19.28Q6.71 19.28 5.94 16.9L4.21 11.6Q3.44 9.22 5.46 7.75Z"/></svg>"#;

/// The rounded triangle that marks a listener. The apex is at the top, the base sits on
/// the row's baseline, and every corner is rounded.
const TRIANGLE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="4.4 3 16.2 16"><path d="M11.2 4Q12 3 12.8 4L19.6 17.6Q20.6 19 18.8 19L5.2 19Q3.4 19 4.4 17.6Z"/></svg>"#;

/// The dashed ring that marks a path space living in terminal mode while a project is open.
const DASHED_CIRCLE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><circle cx="12" cy="12" r="8" fill="none" stroke="#000" stroke-width="2.4" stroke-dasharray="4 3" stroke-linecap="round"/></svg>"##;

/// A filled mark for a row: circle, squircle, rounded triangle, or rounded pentagon.
pub(crate) fn row_mark(shape: MarkShape, tint: u32, size: f32) -> AnyElement {
    match shape {
        MarkShape::Circle => div()
            .size(px(size))
            .flex_shrink_0()
            .rounded_full()
            .bg(color(tint))
            .into_any_element(),
        MarkShape::DashedCircle => div()
            .size(px(size))
            .flex_shrink_0()
            .child(
                svg()
                    .data(DASHED_CIRCLE)
                    .size_full()
                    .text_color(color(tint)),
            )
            .into_any_element(),
        MarkShape::Square => div()
            .size(px(size))
            .flex_shrink_0()
            .rounded(px(4.0))
            .bg(color(tint))
            .into_any_element(),
        MarkShape::Triangle => div()
            .size(px(size))
            .flex_shrink_0()
            .child(svg().data(TRIANGLE).size_full().text_color(color(tint)))
            .into_any_element(),
        MarkShape::Pentagon => div()
            .size(px(size))
            .flex_shrink_0()
            .child(svg().data(PENTAGON).size_full().text_color(color(tint)))
            .into_any_element(),
    }
}
