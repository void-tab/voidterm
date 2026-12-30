//! One plugin's card: identity, state badge, actions, and the capability and tool lists.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Icon;
use gpui_kit::component::label::Label;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Div, FontWeight, SharedString, div, px};

use crate::primitives;
use crate::theme::{self, color};

use plugin::{Capability, PluginId};

use super::rows::{
    ApproveAction, CapabilityRequest, CapabilityRequestCell, PluginRow, ToggleAction,
};

pub(super) fn plugin_card(
    index: usize,
    row: PluginRow,
    on_approve: &ApproveAction,
    on_toggle: &ToggleAction,
) -> impl IntoElement {
    let PluginRow {
        id,
        name,
        version,
        approved,
        enabled,
        capabilities,
        granted,
        tools,
        problem,
        request,
        review: _,
    } = row;

    let controls = plugin_controls(
        &id,
        approved,
        enabled,
        &request,
        &capabilities,
        on_approve,
        on_toggle,
    );
    let identity = plugin_identity(&id, &name, &version);

    let mut card = primitives::card()
        .id(("plugin-card", index))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .p(px(16.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .justify_between()
                .gap(px(16.0))
                .child(identity)
                .child(controls),
        );

    if let Some(problem) = problem {
        card = card.child(
            div()
                .id(format!("plugin-problem-row-{id}"))
                .aria_label(problem.clone())
                .test_support()
                .child(primitives::status_banner(
                    IconName::CircleAlert,
                    problem,
                    theme::error(),
                )),
        );
    }

    // An approved plugin may use what the user granted, which is not always everything
    // it declared: the card says which capabilities it kept and which it gave up.
    let withheld: Vec<Capability> = capabilities
        .iter()
        .copied()
        .filter(|capability| !granted.contains(capability))
        .collect();
    if approved {
        card = card
            .child(section_heading(
                format!("plugin-capabilities-title-{id}"),
                "Capabilities granted",
            ))
            .child(chips(
                format!("plugin-capabilities-empty-{id}"),
                "No capabilities granted.",
                &format!("plugin-capability-{id}-"),
                granted.iter().map(|capability| capability.id()),
                theme::accent(),
            ));
        if !withheld.is_empty() {
            card = card
                .child(section_heading(
                    format!("plugin-capabilities-withheld-title-{id}"),
                    "Capabilities withheld",
                ))
                .child(chips(
                    format!("plugin-capabilities-withheld-empty-{id}"),
                    "No capabilities withheld.",
                    &format!("plugin-withheld-{id}-"),
                    withheld.iter().map(|capability| capability.id()),
                    theme::muted(),
                ));
        }
    } else {
        card = card
            .child(section_heading(
                format!("plugin-capabilities-title-{id}"),
                "Capabilities requested",
            ))
            .child(chips(
                format!("plugin-capabilities-empty-{id}"),
                "No capabilities requested.",
                &format!("plugin-capability-{id}-"),
                capabilities.iter().map(|capability| capability.id()),
                theme::accent(),
            ));
    }

    card.child(section_heading(format!("plugin-tools-title-{id}"), "Tools"))
        .child(chips(
            format!("plugin-tools-empty-{id}"),
            "No tools declared.",
            &format!("plugin-tool-{id}-"),
            tools,
            theme::muted(),
        ))
}

fn plugin_controls(
    id: &PluginId,
    approved: bool,
    enabled: bool,
    request: &CapabilityRequestCell,
    capabilities: &[Capability],
    on_approve: &ApproveAction,
    on_toggle: &ToggleAction,
) -> Div {
    let state_badge = if approved {
        if enabled {
            primitives::badge(IconName::CircleCheck, "Enabled", theme::accent())
        } else {
            primitives::badge(IconName::Circle, "Disabled", theme::muted())
        }
    } else {
        primitives::badge(IconName::CircleAlert, "Not approved", theme::error())
    }
    .id(format!("plugin-state-{id}"));

    let mut controls = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(8.0))
        .child(state_badge);

    if approved {
        let target = !enabled;
        let toggle = on_toggle.clone();
        let toggle_id = id.clone();
        controls = controls.child(
            primitives::tool_button(format!("plugin-toggle-{id}"))
                .label(if enabled { "Disable" } else { "Enable" })
                .secondary()
                .on_click(move |_event, window, cx| {
                    toggle(toggle_id.clone(), target, window, cx);
                }),
        );
    } else {
        // The review asks the window to show the grant; the approval asks it to record
        // every capability the plugin declared.
        let review = on_approve.clone();
        let review_id = id.clone();
        let review_request = request.clone();
        let approve = on_approve.clone();
        let approve_id = id.clone();
        let approve_request = request.clone();
        let declared = capabilities.to_vec();
        controls = controls
            .child(
                primitives::tool_button(format!("plugin-review-{id}"))
                    .label("Review capability grant")
                    .icon(IconName::Shield)
                    .secondary()
                    .on_click(move |_event, window, cx| {
                        *review_request.borrow_mut() = Some(CapabilityRequest::Review);
                        review(review_id.clone(), window, cx);
                    }),
            )
            .child(
                primitives::tool_button(format!("plugin-approve-{id}"))
                    .label("Approve")
                    .icon(IconName::Check)
                    .primary()
                    .on_click(move |_event, window, cx| {
                        *approve_request.borrow_mut() =
                            Some(CapabilityRequest::Approve(declared.clone()));
                        approve(approve_id.clone(), window, cx);
                    }),
            );
    }
    controls
}

fn plugin_identity(id: &PluginId, name: &str, version: &str) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.0))
        .child(
            div().pt(px(2.0)).child(
                Icon::new(IconName::Puzzle)
                    .size(px(16.0))
                    .text_color(color(theme::accent())),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .flex_wrap()
                        .gap(px(8.0))
                        .id(format!("plugin-name-row-{id}"))
                        .aria_label(name.to_owned())
                        .test_support()
                        .child(
                            Label::new(name.to_owned())
                                .id(format!("plugin-name-{id}"))
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(color(theme::text())),
                        )
                        .child(
                            Label::new(format!("v{version}"))
                                .id(format!("plugin-version-{id}"))
                                .text_size(px(theme::SMALL_SIZE))
                                .text_color(color(theme::muted())),
                        ),
                )
                .child(
                    div()
                        .id(format!("plugin-id-row-{id}"))
                        .aria_label(id.to_string())
                        .test_support()
                        .child(
                            Label::new(id.to_string())
                                .id(format!("plugin-id-{id}"))
                                .text_size(px(theme::SMALL_SIZE))
                                .text_color(color(theme::dim())),
                        ),
                ),
        )
}

/// A wrapped row of badges, or the empty-state label when nothing was declared.
fn chips<T: ToString>(
    empty_id: String,
    empty_text: &'static str,
    chip_prefix: &str,
    items: impl IntoIterator<Item = T>,
    tint: u32,
) -> AnyElement {
    let mut row = div().flex().flex_row().flex_wrap().gap(px(6.0));
    let mut any = false;
    for item in items {
        any = true;
        let item = item.to_string();
        row = row
            .child(primitives::tone_badge(item.clone(), tint).id(format!("{chip_prefix}{item}")));
    }
    if !any {
        return Label::new(empty_text)
            .id(empty_id)
            .text_size(px(11.5))
            .text_color(color(theme::muted()))
            .into_any_element();
    }
    row.into_any_element()
}

fn section_heading(
    id: impl Into<gpui_kit::ElementId>,
    text: impl Into<SharedString>,
) -> gpui_kit::Stateful<Div> {
    let text: SharedString = text.into();
    div().id(id).child(primitives::eyebrow(text.to_uppercase()))
}
