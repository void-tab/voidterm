//! The product's wordmark: `voidterm`, then the mode mark the chrome shows muted.

use gpui_kit::prelude::*;
use gpui_kit::{Div, SharedString, div, px};

use crate::theme::color;

/// The product's wordmark: the name, then `mark` after a word space.
///
/// The caller sets the face, size, and weight; the name takes `name_ink` and the mark
/// `mark_ink`. A long name ellipsizes instead of pushing the mark out of the row.
pub(crate) fn wordmark(
    name: impl Into<SharedString>,
    mark: Option<&'static str>,
    name_ink: u32,
    mark_ink: u32,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .child(
            div()
                .min_w_0()
                .text_ellipsis()
                .text_color(color(name_ink))
                .child(name.into()),
        )
        .children(mark.map(|mark| {
            div()
                .flex_shrink_0()
                .pl(px(4.0))
                .text_color(color(mark_ink))
                .child(mark)
        }))
}
