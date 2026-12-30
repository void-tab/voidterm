//! Layout helpers and structural chrome: metric tokens, toolbars, cards, page headers,
//! labels, and empty or status states.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::*;
use gpui_kit::{Div, FontWeight, Rgba, SharedString, div, px};

use crate::theme::{self, color};

/// Height of a pane's top action bar.
pub(crate) const TOOLBAR_HEIGHT: f32 = 38.0;
/// Height (and icon-only width) of a normal control.
pub(crate) const CONTROL_HEIGHT: f32 = 26.0;
/// Height of a compact control, for dense rows and list actions.
pub(crate) const COMPACT_HEIGHT: f32 = 22.0;
/// Corner radius shared by controls, fields, and chips.
pub(crate) const RADIUS: f32 = 4.0;
/// Height of a text/search field.
pub(crate) const FIELD_HEIGHT: f32 = 36.0;
/// Height of a form input.
pub(crate) const INPUT_HEIGHT: f32 = 32.0;

/// A fully transparent fill for interpolating from no background.
pub(crate) const CLEAR: Rgba = Rgba {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.0,
};

/// A pane's top action bar: hairline bottom rule, evenly spaced clusters.
pub(crate) fn toolbar() -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_h(px(TOOLBAR_HEIGHT))
        .px(px(12.0))
        .py(px(6.0))
        .flex_shrink_0()
        .bg(color(theme::content()))
        .border_b_1()
        .border_color(color(theme::border()))
}

/// A secondary row under a toolbar, on the raised surface.
pub(crate) fn sub_toolbar() -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .min_h(px(TOOLBAR_HEIGHT))
        .px(px(12.0))
        .py(px(6.0))
        .flex_shrink_0()
        .bg(color(theme::surface()))
        .border_b_1()
        .border_color(color(theme::border()))
}

/// A rounded well that groups related controls in a toolbar.
pub(crate) fn toolbar_group() -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(RADIUS))
        .bg(color(theme::surface()))
        .border_1()
        .border_color(color(theme::border()))
        .flex_shrink_0()
}

/// A slim bar anchored to the bottom of a pane.
pub(crate) fn footer_bar() -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .min_h(px(28.0))
        .px(px(12.0))
        .py(px(5.0))
        .flex_shrink_0()
        .bg(color(theme::content()))
        .border_t_1()
        .border_color(color(theme::border()))
}

/// A raised card with a bordered header and body, for settings groups and plugin sections.
pub(crate) fn card() -> Div {
    div()
        .w_full()
        .rounded(px(RADIUS + 2.0))
        .border_1()
        .border_color(color(theme::border()))
        .bg(color(theme::surface()))
        .overflow_hidden()
}

/// The header strip of a [`card`].
pub(crate) fn card_header() -> Div {
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(16.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(color(theme::border()))
}

/// The padded body of a [`card`].
pub(crate) fn card_body() -> Div {
    div().w_full().p(px(16.0))
}

/// A page heading: plain accent icon, title, and a one-line description.
pub(crate) fn page_header(
    icon: IconName,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .min_w(px(0.0))
        .flex_shrink_0()
        .child(
            Icon::new(icon)
                .size(px(17.0))
                .text_color(color(theme::accent())),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(1.0))
                .min_w(px(0.0))
                .child(
                    div()
                        .text_size(px(19.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(theme::text()))
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(color(theme::muted()))
                        .child(subtitle.into()),
                ),
        )
}

/// A rounded well for a segmented control, on a raised surface.
pub(crate) fn segmented_group() -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .p(px(2.0))
        .rounded(px(RADIUS))
        .bg(color(theme::app()))
        .border_1()
        .border_color(color(theme::border()))
        .flex_shrink_0()
}

/// A quiet label over a section of chrome.
pub(crate) fn eyebrow(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(theme::muted()))
        .child(text.into())
}

/// A small neutral label for secondary metadata.
pub(crate) fn chip(text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(18.0))
        .px(px(6.0))
        .rounded(px(RADIUS - 1.0))
        .flex_shrink_0()
        .bg(color(theme::surface_hover()))
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(theme::muted()))
        .child(text.into())
}

/// An inline status label: a tinted dot followed by text, without a pill container.
pub(crate) fn tone_badge(text: impl Into<SharedString>, tint: u32) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .h(px(18.0))
        .flex_shrink_0()
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(theme::text()))
        .child(div().size(px(5.0)).rounded_full().bg(color(tint)))
        .child(text.into())
}

/// An inline status label: a tinted icon followed by text, without a pill container.
pub(crate) fn badge(icon: IconName, text: impl Into<SharedString>, tint: u32) -> Div {
    let ink = color(tint);
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .h(px(18.0))
        .flex_shrink_0()
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(theme::text()))
        .child(Icon::new(icon).size(px(12.0)).text_color(ink))
        .child(text.into())
}

/// A keycap for a shortcut hint.
pub(crate) fn kbd(key: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(18.0))
        .min_w(px(18.0))
        .px(px(5.0))
        .rounded(px(3.0))
        .flex_shrink_0()
        .bg(color(theme::app()))
        .border_1()
        .border_color(color(theme::border()))
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(theme::muted()))
        .child(key.into())
}

/// A shortcut hint: one or more keycaps followed by what they do.
pub(crate) fn key_hint(keys: &[&str], label: impl Into<SharedString>) -> Div {
    let mut hint = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0();
    for key in keys {
        hint = hint.child(kbd((*key).to_owned()));
    }
    hint.child(
        div()
            .pl(px(2.0))
            .text_size(px(11.0))
            .text_color(color(theme::muted()))
            .child(label.into()),
    )
}

/// A numeric readout centered in a control-sized cell: zoom, time, and counts.
pub(crate) fn readout(text: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(CONTROL_HEIGHT))
        .min_w(px(44.0))
        .px(px(4.0))
        .flex_shrink_0()
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(theme::muted()))
        .child(text.into())
}

/// A centered state for loading, failure, and empty panes. The caller can append an
/// action with `.child(...)` because the returned element is a column.
pub(crate) fn empty_state(
    icon: IconName,
    title: impl Into<SharedString>,
    message: impl Into<SharedString>,
    tint: u32,
) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .px(px(24.0))
        .py(px(24.0))
        .child(Icon::new(icon).size(px(20.0)).text_color(color(tint)))
        .child(
            div()
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(theme::text()))
                .child(title.into()),
        )
        .child(
            div()
                .max_w(px(380.0))
                .text_center()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(color(theme::muted()))
                .child(message.into()),
        )
}

/// A quiet message row: a tinted status icon and text, with no decorative rule.
pub(crate) fn status_banner(icon: IconName, message: impl Into<SharedString>, tint: u32) -> Div {
    let ink = color(tint);
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(9.0))
        .min_h(px(30.0))
        .px(px(2.0))
        .py(px(6.0))
        .flex_shrink_0()
        .child(Icon::new(icon).size(px(14.0)).text_color(ink))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(12.0))
                .line_height(px(17.0))
                .text_color(color(theme::text()))
                .child(message.into()),
        )
}
