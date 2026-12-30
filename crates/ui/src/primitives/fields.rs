//! Form and search fields: input frames, the search field shell, and slider rows.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::slider::{Slider, SliderState};
use gpui_kit::prelude::*;
use gpui_kit::{Div, Entity, SharedString, div, px};

use crate::theme::{self, color};

use super::*;

/// A form input frame matching the chrome: the caller nests a borderless input inside.
pub(crate) fn input_frame() -> Div {
    div()
        .h(px(INPUT_HEIGHT))
        .px(px(9.0))
        .rounded(px(RADIUS))
        .bg(color(theme::app()))
        .border_1()
        .border_color(color(theme::border()))
        .flex()
        .flex_row()
        .items_center()
}

/// A multi-line form input frame matching the chrome.
pub(crate) fn text_area_frame() -> Div {
    div()
        .p(px(8.0))
        .rounded(px(RADIUS))
        .bg(color(theme::app()))
        .border_1()
        .border_color(color(theme::border()))
        .flex()
        .flex_row()
        .min_h(px(68.0))
}

/// The visual shell of a search field: icon, value or placeholder, and room for a trailing
/// pill. The caller adds the id and click/focus behavior; `focused` draws the accent edge.
pub(crate) fn search_field(value: &str, placeholder: &str, focused: bool) -> Div {
    let border = if focused {
        color(theme::accent()).opacity(0.7)
    } else {
        color(theme::border())
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .h(px(FIELD_HEIGHT))
        .px(px(10.0))
        .rounded(px(RADIUS))
        .bg(color(theme::app()))
        .border_1()
        .border_color(border)
        .child(
            Icon::new(IconName::Search)
                .size(px(14.0))
                .text_color(color(theme::muted())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_ellipsis()
                .text_size(px(13.0))
                .text_color(color(if value.is_empty() {
                    theme::muted()
                } else {
                    theme::text()
                }))
                .child(SharedString::from(if value.is_empty() {
                    placeholder.to_owned()
                } else {
                    value.to_owned()
                })),
        )
}

/// A labeled slider with its numeric readout, sized for an adjustment row.
pub(crate) fn slider_field(
    label: &'static str,
    state: &Entity<SliderState>,
    value: impl Into<SharedString>,
    disabled: bool,
    width: f32,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .flex_shrink_0()
        .child(
            div()
                .w(px(66.0))
                .text_size(px(11.5))
                .text_color(color(theme::muted()))
                .child(label),
        )
        .child(
            div()
                .w(px(width))
                .child(Slider::new(state).w_full().disabled(disabled)),
        )
        .child(
            div()
                .w(px(40.0))
                .flex()
                .justify_end()
                .text_size(px(11.5))
                .text_color(color(theme::dim()))
                .child(value.into()),
        )
}

/// A slider with its numeric value, without a label, for a settings row.
pub(crate) fn slider_value(
    state: &Entity<SliderState>,
    value: impl Into<SharedString>,
    width: f32,
    disabled: bool,
) -> Div {
    div()
        .w(px(width))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .flex_shrink_0()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Slider::new(state).w_full().disabled(disabled)),
        )
        .child(
            div()
                .w(px(38.0))
                .flex()
                .justify_end()
                .text_size(px(11.5))
                .text_color(color(theme::muted()))
                .child(value.into()),
        )
}
