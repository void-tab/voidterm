//! Motion and state sampling shared by the visual primitives: timing tokens, easing curves,
//! entry animations, colour interpolation, and hover/property progress helpers.

use std::time::Duration;

use gpui_kit::{
    Animation, AnimationElement, AnimationExt, App, ElementId, IntoElement, Rgba, SharedString,
    Styled, Window, px,
};

use crate::theme;

/// How long a transient surface takes to settle into place.
pub(crate) const ENTER_DURATION: Duration = Duration::from_millis(130);
/// How far a surface slides while it enters, in logical pixels.
pub(crate) const ENTER_TRAVEL: f32 = 8.0;
/// How long a hover or selection change fades.
pub(crate) const STATE_DURATION: Duration = Duration::from_millis(100);

/// Fast-attack, crisp-settle curve for fades and color changes: ease-out quart.
pub(crate) fn snap_easing(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(4)
}

/// Ease-out with a small overshoot; `back` tunes how far past the target it travels.
fn ease_out_back(t: f32, back: f32) -> f32 {
    let u = t.clamp(0.0, 1.0) - 1.0;
    1.0 + (back + 1.0) * u * u * u + back * u * u
}

/// Spatial snap: ease-out with a barely visible ~7% overshoot for short slides.
pub(crate) fn snap_overshoot(t: f32) -> f32 {
    ease_out_back(t, 1.4)
}

/// Layout snap: ease-out with ~1.5% overshoot, for wide panels where more reads as a bounce.
pub(crate) fn panel_overshoot(t: f32) -> f32 {
    ease_out_back(t, 0.65)
}

/// The fade-and-slide timeline an overlay enters with.
pub(crate) fn enter_animation() -> Animation {
    Animation::new(ENTER_DURATION).with_easing(snap_easing)
}

/// Fade a modal backdrop's dimmed fill in behind its card.
pub(crate) fn enter_backdrop<E>(id: impl Into<ElementId>, element: E) -> AnimationElement<E>
where
    E: Styled + IntoElement + 'static,
{
    element.with_animation(id, enter_animation(), |element, delta| {
        element.bg(theme::overlay().opacity(delta))
    })
}

/// Fade a surface in while it slides `travel` pixels into place.
pub(crate) fn enter_rise<E>(
    id: impl Into<ElementId>,
    element: E,
    travel: f32,
) -> AnimationElement<E>
where
    E: Styled + IntoElement + 'static,
{
    let animation = Animation::new(ENTER_DURATION).with_easing(snap_overshoot);
    element.with_animation(id, animation, move |element, delta| {
        element
            .relative()
            .top(px(travel * (1.0 - delta)))
            .opacity(delta.clamp(0.0, 1.0))
    })
}

/// Mix two colours in straight RGBA channels.
pub(crate) fn mix(from: Rgba, to: Rgba, amount: f32) -> Rgba {
    let amount = amount.clamp(0.0, 1.0);
    Rgba {
        r: from.r + (to.r - from.r) * amount,
        g: from.g + (to.g - from.g) * amount,
        b: from.b + (to.b - from.b) * amount,
        a: from.a + (to.a - from.a) * amount,
    }
}

/// State key for a value owned by one primitive element.
fn state_id(id: &ElementId, name: &'static str) -> ElementId {
    ElementId::NamedChild(
        std::sync::Arc::new(id.clone()),
        SharedString::new_static(name),
    )
}

/// Sample an element's hover progress (0..1) and return the `on_hover` handler that feeds it.
pub(crate) fn hover_progress(
    id: &ElementId,
    window: &mut Window,
    cx: &mut App,
) -> (f32, impl Fn(&bool, &mut Window, &mut App) + 'static) {
    let hover = window.use_keyed_state(state_id(id, "hover"), cx, |_, _| false);
    let target = if *hover.read(cx) { 1.0 } else { 0.0 };
    let progress = gpui_kit::base::transition(
        state_id(id, "hover-progress"),
        target,
        gpui_kit::base::Transition::new(STATE_DURATION).ease(snap_easing),
        window,
        cx,
    );
    let handler = move |hovered: &bool, _window: &mut Window, cx: &mut App| {
        let hovered = *hovered;
        hover.update(cx, |state, cx| {
            if *state != hovered {
                *state = hovered;
                cx.notify();
            }
        });
    };
    (progress, handler)
}

/// Sample a boolean property's transition progress (0..1).
pub(crate) fn prop_progress(
    id: &ElementId,
    name: &'static str,
    active: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    gpui_kit::base::transition(
        state_id(id, name),
        if active { 1.0 } else { 0.0 },
        gpui_kit::base::Transition::new(STATE_DURATION).ease(snap_easing),
        window,
        cx,
    )
}
