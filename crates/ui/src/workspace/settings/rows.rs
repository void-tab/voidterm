//! The rows and groups a settings page is built from: the page heading, a titled group of
//! controls, a setting's row with its control, a read-only value, and a quiet footnote.

use super::super::*;

use crate::primitives;

/// The heading at the top of a settings page.
pub(in crate::workspace) fn settings_page_title(
    icon: IconName,
    title: &'static str,
    description: &'static str,
) -> Div {
    primitives::page_header(icon, title, description)
}

/// A titled group of controls inside a settings page.
pub(in crate::workspace) fn settings_group(
    heading: impl IntoElement,
    note: Option<&'static str>,
    body: impl IntoElement,
) -> Div {
    let mut header = primitives::card_header().child(
        div()
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color(theme::text()))
            .child(heading),
    );
    if let Some(note) = note {
        header = header.child(primitives::badge(
            IconName::CircleCheck,
            note,
            theme::accent(),
        ));
    }
    primitives::card()
        .child(header)
        .child(primitives::card_body().child(body))
}

/// A setting's title and description on the left, its control on the right.
pub(super) fn settings_row(
    title: &'static str,
    description: &'static str,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(24.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(12.5))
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
        .child(control)
}

/// A read-only value on the right side of a [`settings_row`].
pub(super) fn settings_value(value: impl Into<SharedString>) -> Div {
    div()
        .max_w(px(340.0))
        .min_w(px(0.0))
        .text_ellipsis()
        .text_size(px(11.5))
        .text_color(color(theme::muted()))
        .child(value.into())
}

/// A quiet footnote under a settings group.
pub(in crate::workspace) fn settings_note(text: impl Into<SharedString>) -> Div {
    div()
        .line_height(px(18.0))
        .text_size(px(11.5))
        .text_color(color(theme::dim()))
        .child(text.into())
}
