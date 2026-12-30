//! The page shell: the scrolling approval page, the embeddable content, and the empty state.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Div, div, px};

use crate::primitives;
use crate::theme::{self, color};

use super::card::plugin_card;
use super::rows::{ApproveAction, PluginRow, ToggleAction};

/// The plugin approval page: one card per installed plugin, plus an empty state.
///
/// `on_approve` runs when the user reviews or grants the capability set; `on_toggle` runs with
/// the requested new enabled state.
pub fn plugin_settings_page(
    rows: Vec<PluginRow>,
    on_approve: ApproveAction,
    on_toggle: ToggleAction,
) -> AnyElement {
    let parts = plugin_settings_parts(rows, on_approve, on_toggle);
    let mut page = div()
        .id("plugin-settings-page")
        .size_full()
        .min_h_0()
        // The review floats over the page, so the page holds the position it floats in.
        .relative()
        .bg(color(theme::content()))
        .child(
            div()
                .id("plugin-settings-scroll")
                .size_full()
                .min_h_0()
                .overflow_y_scroll()
                .scrollbar_width(px(8.0))
                .p(px(20.0))
                .child(parts.body),
        );
    if let Some(review) = parts.review {
        page = page.child(review);
    }
    page.into_any_element()
}

/// The plugin cards and empty state, without the page's own scroll or padding.
///
/// The settings dialog supplies the scroll and page chrome; this keeps the content
/// composable beside the other settings pages.
pub(crate) fn plugin_settings_content(
    rows: Vec<PluginRow>,
    on_approve: ApproveAction,
    on_toggle: ToggleAction,
) -> AnyElement {
    let PluginSettingsParts { body, .. } = plugin_settings_parts(rows, on_approve, on_toggle);
    div()
        .id("plugin-settings-content")
        .w_full()
        .child(body)
        .into_any_element()
}

struct PluginSettingsParts {
    body: Div,
    review: Option<AnyElement>,
}

fn plugin_settings_parts(
    rows: Vec<PluginRow>,
    on_approve: ApproveAction,
    on_toggle: ToggleAction,
) -> PluginSettingsParts {
    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(work_in_progress_note());
    let mut review = None;

    if rows.is_empty() {
        body = body.child(empty_state());
    } else {
        for (index, row) in rows.into_iter().enumerate() {
            if let Some(open) = row.review.clone() {
                review = Some(open.into_any_element());
            }
            body = body.child(plugin_card(index, row, &on_approve, &on_toggle));
        }
    }
    PluginSettingsParts { body, review }
}

/// A notice that the plugin system is still evolving.
fn work_in_progress_note() -> Div {
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(8.0))
        .px(px(12.0))
        .py(px(9.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(color(theme::busy()).opacity(0.4))
        .bg(color(theme::surface()))
        .child(
            Icon::new(IconName::CircleAlert)
                .size(px(14.0))
                .text_color(color(theme::busy())),
        )
        .child(
            div()
                .line_height(px(18.0))
                .text_size(px(11.5))
                .text_color(color(theme::text()))
                .child(
                    "The plugin system is a work in progress. Its API, permissions, and UI may \
                     change in future releases.",
                ),
        )
}

fn empty_state() -> impl IntoElement {
    primitives::empty_state(
        IconName::Puzzle,
        "No plugins installed",
        "Installed plugins appear here for capability review and enablement.",
        theme::muted(),
    )
    .id("plugin-settings-empty")
}
