//! The small layout pieces the specimen sections share: a titled specimen row and a
//! compact labeled field.

use gpui_kit::prelude::*;
use gpui_kit::{Div, FontWeight, div, px};

use crate::primitives;
use crate::theme::{self, color};

/// A specimen row: title and description on the left, live controls on the right.
pub(super) fn specimen(
    title: &'static str,
    description: &'static str,
    demo: impl IntoElement,
) -> Div {
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(40.0))
        .py(px(24.0))
        .border_b_1()
        .border_color(color(theme::border()))
        .child(
            div()
                .w(px(170.0))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color(theme::text()))
                        .child(title),
                )
                .child(
                    div()
                        .line_height(px(17.0))
                        .text_size(px(11.5))
                        .text_color(color(theme::muted()))
                        .child(description),
                ),
        )
        .child(div().flex_1().min_w(px(0.0)).child(demo))
}

/// A compact field: a quiet label above its control.
pub(super) fn field(label: &'static str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(primitives::eyebrow(label))
        .child(control)
}
