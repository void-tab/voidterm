use gpui_kit::component::Icon;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Div, ElementId, IntoElement, SharedString, WeakEntity, Window, div, px,
};
use plugin::view::{Align, ButtonVariant, Justify, Tone, ViewEvent};

use crate::primitives;
use crate::theme::{self, color};

use super::PluginView;

pub(super) fn tone_color(tone: Option<Tone>) -> u32 {
    tone.map_or_else(theme::muted, theme::tone)
}

/// The crafted host button for a plugin-declared variant.
pub(super) fn plugin_button(
    id: impl Into<ElementId>,
    variant: Option<ButtonVariant>,
    compact: bool,
) -> primitives::ActionButton {
    let button = primitives::tool_button(id);
    let button = if compact { button.compact() } else { button };
    match variant {
        Some(ButtonVariant::Primary) => button.primary(),
        Some(ButtonVariant::Danger) => button.danger(),
        Some(ButtonVariant::Ghost) => button,
        Some(ButtonVariant::Secondary) | None => button.secondary(),
    }
}

/// The ink a plugin icon takes inside a button of `variant`.
pub(super) fn button_icon_tint(variant: Option<ButtonVariant>) -> u32 {
    match variant {
        Some(ButtonVariant::Primary) => theme::on_accent(),
        Some(ButtonVariant::Danger) => theme::error(),
        Some(ButtonVariant::Ghost) | Some(ButtonVariant::Secondary) | None => theme::text(),
    }
}

pub(super) fn align_items(el: Div, align: Align) -> Div {
    match align {
        Align::Start => el.items_start(),
        Align::Center => el.items_center(),
        Align::End => el.items_end(),
        Align::Stretch => el.items_stretch(),
    }
}

pub(super) fn justify_content(el: Div, justify: Justify) -> Div {
    match justify {
        Justify::Start => el.justify_start(),
        Justify::Center => el.justify_center(),
        Justify::End => el.justify_end(),
        Justify::Between => el.justify_between(),
        Justify::Around => el.justify_around(),
    }
}

pub(super) fn table_cell() -> Div {
    div().px(px(8.0)).py(px(6.0)).flex().items_center()
}

pub(super) fn table_cell_width(el: Div, width: Option<u16>) -> Div {
    match width {
        Some(width) => el.w(px(width as f32)).flex_shrink_0(),
        None => el.flex_1(),
    }
}

pub(super) fn align_cell(el: Div, align: Option<Align>) -> Div {
    match align {
        Some(Align::Center) => el.justify_center(),
        Some(Align::End) => el.justify_end(),
        _ => el.justify_start(),
    }
}

pub(super) fn text_element(text: &str) -> AnyElement {
    div()
        .w_full()
        .child(SharedString::from(text))
        .into_any_element()
}

pub(super) fn icon_for(name: &str, size: f32, tint: u32) -> Option<Icon> {
    let slug = icon_slug(name)?;
    Some(
        Icon::default()
            .path(format!("icons/{slug}.svg"))
            .size(px(size))
            .text_color(color(tint)),
    )
}

/// Plugin icon names are plain strings. Convert the host's PascalCase names to the asset
/// bundle's kebab-case paths and reject anything that could escape `icons/`.
fn icon_slug(name: &str) -> Option<String> {
    let mut slug = String::new();
    let mut last_was_dash = true;
    for (index, character) in name.chars().enumerate() {
        match character {
            '_' | ' ' => {
                if !last_was_dash {
                    slug.push('-');
                    last_was_dash = true;
                }
            }
            '-' => {
                if !last_was_dash {
                    slug.push('-');
                    last_was_dash = true;
                }
            }
            character if character.is_ascii_uppercase() => {
                if index > 0 && !last_was_dash {
                    slug.push('-');
                }
                slug.push(character.to_ascii_lowercase());
                last_was_dash = false;
            }
            character if character.is_ascii_lowercase() || character.is_ascii_digit() => {
                slug.push(character);
                last_was_dash = false;
            }
            _ => return None,
        }
    }
    let slug = slug.trim_matches('-');
    if slug.is_empty() {
        None
    } else {
        Some(slug.to_owned())
    }
}

/// Apply `update` to the view and forward the event it returns, then repaint. One place for
/// the mutate → emit → notify contract every control follows.
pub(super) fn emit(
    weak: WeakEntity<PluginView>,
    window: &mut Window,
    cx: &mut App,
    update: impl FnOnce(&mut PluginView, &mut App) -> Option<ViewEvent>,
) {
    let _ = weak.update(cx, |this, cx| {
        if let Some(event) = update(this, cx) {
            (this.on_event)(event, window, cx);
        }
        cx.notify();
    });
}

pub(super) fn emit_click(
    weak: WeakEntity<PluginView>,
    event: impl Fn(&PluginView) -> ViewEvent + 'static,
) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static {
    move |_, window, cx| emit(weak.clone(), window, cx, |this, _| Some(event(this)))
}
