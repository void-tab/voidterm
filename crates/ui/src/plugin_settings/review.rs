//! The capability review: the dialog in which the user switches off what a plugin may not use.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::label::Label;
use gpui_kit::prelude::*;
use gpui_kit::{App, FocusHandle, KeyDownEvent, MouseButton, Window, div, px};

use crate::primitives;
use crate::theme::{self, color};

use plugin::{Capability, PluginId};

/// Record the grant a user approved for a plugin.
pub type GrantAction = Rc<dyn Fn(Vec<Capability>, &mut Window, &mut App)>;
/// Close the review of a plugin's capability grant.
pub type CancelAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// The width of the review card.
const REVIEW_WIDTH: f32 = 480.0;

/// The review of one plugin's capability grant.
///
/// The user turns the capabilities off one at a time, and the approval records exactly
/// what is left switched on. The review is an entity of its own so that a switch the
/// user flips repaints the review without the page around it.
pub struct CapabilityReview {
    /// The plugin the review is about.
    plugin: PluginId,
    /// The plugin's name.
    name: String,
    /// The capabilities the plugin declared, in the canonical order.
    declared: Vec<Capability>,
    /// The capabilities the user left switched on.
    granted: Vec<Capability>,
    /// The window's answer to the approval.
    on_grant: GrantAction,
    /// The window's answer to the cancellation.
    on_cancel: CancelAction,
    /// The keyboard the review holds while it is up.
    focus: FocusHandle,
    /// Whether the review has taken the keyboard yet.
    focused: bool,
}

impl CapabilityReview {
    /// The review of the capabilities `plugin` declared.
    ///
    /// Every capability starts switched on: the user turns off what the plugin should
    /// not have.
    pub fn new(
        cx: &mut Context<Self>,
        plugin: PluginId,
        name: String,
        declared: Vec<Capability>,
        on_grant: GrantAction,
        on_cancel: CancelAction,
    ) -> Self {
        Self {
            plugin,
            name,
            granted: declared.clone(),
            declared,
            on_grant,
            on_cancel,
            focus: cx.focus_handle(),
            focused: false,
        }
    }

    /// Switch one capability on or off.
    fn set(&mut self, capability: Capability, granted: bool) {
        if granted {
            if !self.granted.contains(&capability) {
                self.granted.push(capability);
                self.granted.sort();
            }
        } else {
            self.granted.retain(|granted| *granted != capability);
        }
    }
}

impl Render for CapabilityReview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The review takes the keyboard as it opens, so the user answers it without the
        // pointer.
        if !self.focused {
            self.focused = true;
            self.focus.focus(window, cx);
        }

        let plugin = self.plugin.clone();
        let weak = cx.weak_entity();
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(6.0))
            .rounded(px(8.0))
            .bg(color(theme::content()))
            .border_1()
            .border_color(color(theme::border()));
        for capability in &self.declared {
            let capability = *capability;
            let id = capability.id();
            let description = capability.description();
            let toggle = weak.clone();
            list = list.child(
                div()
                    .id(format!("plugin-review-capability-{plugin}-{id}"))
                    .aria_label(description.to_owned())
                    .test_support()
                    .px(px(6.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        Checkbox::new(format!("plugin-review-check-{plugin}-{id}"))
                            .checked(self.granted.contains(&capability))
                            .label(id)
                            .on_change(move |checked, _window, cx| {
                                let checked = *checked;
                                let _ = toggle.update(cx, |review, cx| {
                                    review.set(capability, checked);
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        Label::new(description)
                            .id(format!("plugin-review-description-{plugin}-{id}"))
                            .pl(px(22.0))
                            .text_size(px(11.5))
                            .text_color(color(theme::muted())),
                    ),
            );
        }

        let heading = primitives::dialog_header(
            IconName::Shield,
            "Review capability grant",
            Some(format!("requested by {}", self.name)),
        );
        let body = div()
            .line_height(px(19.0))
            .text_size(px(12.5))
            .text_color(color(theme::muted()))
            .child(
                "The plugin may use only the capabilities you keep switched on. The rest are refused.",
            );

        // A plugin that declares no capabilities has nothing to switch off and is
        // approved with an empty grant. One with capabilities that the user all
        // switched off still cannot be approved for nothing.
        let unfillable = self.granted.is_empty() && !self.declared.is_empty();
        let warning = unfillable.then(|| {
            div()
                .id(format!("plugin-review-warning-{plugin}"))
                .child(primitives::status_banner(
                    IconName::CircleAlert,
                    "Nothing is granted: a plugin with no capabilities is not approved.",
                    theme::error(),
                ))
        });

        let cancel = self.on_cancel.clone();
        let on_grant = self.on_grant.clone();
        let granted = self.granted.clone();
        let empty = unfillable;
        let actions = primitives::dialog_actions()
            .child(
                primitives::tool_button(format!("plugin-review-cancel-{plugin}"))
                    .label("Cancel")
                    .secondary()
                    .on_click(move |_event, window, cx| cancel(window, cx)),
            )
            .child(
                primitives::tool_button(format!("plugin-review-approve-{plugin}"))
                    .label("Approve")
                    .primary()
                    .disabled(empty)
                    .on_click(move |_event, window, cx| {
                        on_grant(granted.clone(), window, cx);
                    }),
            );

        let cancel_key = self.on_cancel.clone();
        let card = primitives::dialog_card(REVIEW_WIDTH)
            .track_focus(&self.focus)
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cancel_key(window, cx);
                }
            })
            .child(heading)
            .child(body)
            .child(list)
            .children(warning)
            .child(actions);

        let backdrop = self.on_cancel.clone();
        let card = primitives::enter_rise("plugin-review-card", card, primitives::ENTER_TRAVEL);
        let dialog = primitives::dialog_backdrop()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                backdrop(window, cx);
            })
            .child(card);
        primitives::enter_backdrop("plugin-review-backdrop", dialog)
    }
}
