//! Modal dialog chrome: the dimmed backdrop, raised card, heading, and action row.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::*;
use gpui_kit::{Div, FontWeight, MouseButton, SharedString, div, px, relative};

use crate::theme::{self, color};

use super::*;

/// The full-window dimmed backdrop behind a modal.
pub(crate) fn dialog_backdrop() -> Div {
    div()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(theme::overlay())
        // The backdrop covers the window: nothing under it may light up as if the
        // pointer were still on it while the dialog is up.
        .occlude()
}

/// The raised card of a modal dialog, swallowing clicks that land on it.
pub(crate) fn dialog_card(width: f32) -> Div {
    div()
        .w(px(width))
        .max_w(relative(0.94))
        .rounded(px(RADIUS + 4.0))
        .bg(color(theme::surface()))
        .border_1()
        .border_color(color(theme::border()))
        .shadow_md()
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(14.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// A dialog's heading: plain accent icon, title, and an optional meta line.
pub(crate) fn dialog_header(
    icon: IconName,
    title: impl Into<SharedString>,
    meta: Option<impl Into<SharedString>>,
) -> Div {
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.0))
        .child(
            div().pt(px(2.0)).child(
                Icon::new(icon)
                    .size(px(16.0))
                    .text_color(color(theme::accent())),
            ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .min_w(px(0.0))
                .child(
                    div()
                        .text_size(px(15.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(theme::text()))
                        .child(title.into()),
                )
                .when_some(meta.map(Into::into), |this, meta| {
                    this.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(color(theme::muted()))
                            .child(meta),
                    )
                }),
        )
}

/// The right-aligned action row at the bottom of a dialog.
pub(crate) fn dialog_actions() -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .gap(px(8.0))
}
