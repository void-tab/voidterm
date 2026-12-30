//! Interactive controls: buttons, toggles, and selectable rows.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Icon;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, IntoElement, RenderOnce, Rgba, Role,
    SharedString, Window, div, px,
};

use crate::theme::{self, color};

use super::*;

/// A button click handler: the element owns it and calls it with the event context.
type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A selectable list row: quiet at rest, raised on hover, surface when selected.
pub(crate) fn list_row(
    id: impl Into<ElementId>,
    selected: bool,
    window: &mut Window,
    cx: &mut App,
) -> gpui_kit::Stateful<Div> {
    let id: ElementId = id.into();
    let selected = prop_progress(&id, "selected", selected, window, cx);
    let (hover, on_hover) = hover_progress(&id, window, cx);
    let fill = color(theme::surface_hover()).opacity(selected.max(hover));
    div()
        .id(id)
        .w_full()
        .h(px(32.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(10.0))
        .rounded(px(RADIUS - 1.0))
        .cursor_pointer()
        .bg(fill)
        .on_hover(on_hover)
}

/// A compact on/off switch, with a knob that slides between its states.
#[derive(IntoElement)]
pub(crate) struct ToggleSwitch {
    id: ElementId,
    checked: bool,
    on_click: Option<ClickHandler>,
}

/// A compact on/off switch. The caller adds its click handler.
pub(crate) fn toggle_switch(id: impl Into<ElementId>, checked: bool) -> ToggleSwitch {
    ToggleSwitch {
        id: id.into(),
        checked,
        on_click: None,
    }
}

impl ToggleSwitch {
    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for ToggleSwitch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ToggleSwitch {
            id,
            checked,
            on_click,
        } = self;
        let checked = prop_progress(&id, "checked", checked, window, cx);
        let mut el = div()
            .id(id)
            .w(px(28.0))
            .h(px(16.0))
            .py(px(2.0))
            .pl(px(2.0 + 12.0 * checked))
            .pr(px(2.0))
            .rounded(px(3.0))
            .flex()
            .flex_row()
            .items_center()
            .flex_shrink_0()
            .cursor_pointer()
            .bg(mix(color(theme::app()), color(theme::accent()), checked))
            .border_1()
            .border_color(mix(color(theme::border()), color(theme::accent()), checked))
            .child(
                div()
                    .size(px(10.0))
                    .rounded(px(2.0))
                    .flex_shrink_0()
                    .bg(mix(
                        color(theme::muted()),
                        color(theme::on_accent()),
                        checked,
                    )),
            );
        if let Some(handler) = on_click {
            el = el.on_click(move |event, window, cx| handler(event, window, cx));
        }
        el
    }
}

/// The emphasis of a [`tool_button`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ButtonKind {
    Quiet,
    Secondary,
    Primary,
    Danger,
    Warning,
}

/// A crafted toolbar/dialog button: optional icon and label, selected/disabled states, and a
/// tooltip.
#[derive(IntoElement)]
pub(crate) struct ActionButton {
    id: ElementId,
    icon: Option<IconName>,
    leading: Option<AnyElement>,
    trailing: Option<AnyElement>,
    label: Option<SharedString>,
    tooltip: Option<SharedString>,
    kind: ButtonKind,
    selected: bool,
    disabled: bool,
    compact: bool,
    floating: bool,
    on_click: Option<ClickHandler>,
}

/// A quiet toolbar/tool button. Chain `.icon`, `.leading`, `.label`, `.tooltip`, `.selected`,
/// `.disabled`, `.compact`, `.floating`, `.secondary`, `.primary`, `.danger`, `.warning`, and
/// `.on_click`.
pub(crate) fn tool_button(id: impl Into<ElementId>) -> ActionButton {
    ActionButton {
        id: id.into(),
        icon: None,
        leading: None,
        trailing: None,
        label: None,
        tooltip: None,
        kind: ButtonKind::Quiet,
        selected: false,
        disabled: false,
        compact: false,
        floating: false,
        on_click: None,
    }
}

impl ActionButton {
    pub(crate) fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// A pre-built leading element, for plugin icons that are not in the catalog.
    pub(crate) fn leading(mut self, leading: impl IntoElement) -> Self {
        self.leading = Some(leading.into_any_element());
        self
    }

    /// A trailing element, such as a dropdown caret.
    pub(crate) fn trailing(mut self, trailing: impl IntoElement) -> Self {
        self.trailing = Some(trailing.into_any_element());
        self
    }

    pub(crate) fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub(crate) fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub(crate) fn secondary(mut self) -> Self {
        self.kind = ButtonKind::Secondary;
        self
    }

    pub(crate) fn primary(mut self) -> Self {
        self.kind = ButtonKind::Primary;
        self
    }

    pub(crate) fn danger(mut self) -> Self {
        self.kind = ButtonKind::Danger;
        self
    }

    pub(crate) fn warning(mut self) -> Self {
        self.kind = ButtonKind::Warning;
        self
    }

    pub(crate) fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// Draw the button on its own raised surface, for controls floating over content.
    pub(crate) fn floating(mut self) -> Self {
        self.floating = true;
        self
    }

    pub(crate) fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

/// The colours that make up one button in a given state.
#[derive(Clone, Copy)]
struct ButtonPalette {
    bg: Rgba,
    ink: Rgba,
    hover_bg: Rgba,
    border: Option<Rgba>,
}

fn button_palette(
    kind: ButtonKind,
    selected: bool,
    disabled: bool,
    floating: bool,
    has_label: bool,
) -> ButtonPalette {
    if disabled {
        let tinted = !matches!(kind, ButtonKind::Quiet) || floating;
        let bg = match kind {
            ButtonKind::Quiet if selected => color(theme::surface_hover()),
            ButtonKind::Quiet if floating => color(theme::surface()),
            ButtonKind::Quiet => CLEAR,
            _ => color(theme::surface()),
        };
        return ButtonPalette {
            bg,
            ink: color(theme::dim()),
            hover_bg: color(theme::surface()),
            border: tinted.then(|| color(theme::border())),
        };
    }
    let accent = color(theme::accent());
    let error = color(theme::error());
    let warning = color(theme::busy());
    match kind {
        ButtonKind::Primary => ButtonPalette {
            bg: accent,
            ink: color(theme::on_accent()),
            hover_bg: accent.opacity(0.88),
            border: None,
        },
        ButtonKind::Secondary => ButtonPalette {
            bg: color(theme::surface()),
            ink: color(theme::text()),
            hover_bg: color(theme::surface_hover()),
            border: Some(color(theme::border())),
        },
        ButtonKind::Danger => ButtonPalette {
            bg: CLEAR,
            ink: error,
            hover_bg: error.opacity(0.10),
            border: Some(error.opacity(0.35)),
        },
        ButtonKind::Warning => ButtonPalette {
            bg: CLEAR,
            ink: warning,
            hover_bg: warning.opacity(0.10),
            border: Some(warning.opacity(0.35)),
        },
        ButtonKind::Quiet if selected => ButtonPalette {
            bg: color(theme::surface_hover()),
            ink: accent,
            hover_bg: color(theme::surface_hover()),
            border: floating.then(|| color(theme::border())),
        },
        ButtonKind::Quiet => ButtonPalette {
            bg: if floating {
                color(theme::surface())
            } else {
                CLEAR
            },
            ink: if has_label {
                color(theme::text())
            } else {
                color(theme::muted())
            },
            hover_bg: color(theme::surface_hover()),
            border: floating.then(|| color(theme::border())),
        },
    }
}

impl RenderOnce for ActionButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ActionButton {
            id,
            icon,
            leading,
            trailing,
            label,
            tooltip,
            kind,
            selected,
            disabled,
            compact,
            floating,
            on_click,
        } = self;
        let height = if compact {
            COMPACT_HEIGHT
        } else {
            CONTROL_HEIGHT
        };
        let icon_size = if compact { 12.0 } else { 13.0 };
        let icon_only = label.is_none();
        let clickable = on_click.is_some() && !disabled;
        let selected_t = prop_progress(&id, "selected", selected, window, cx);
        let (hover_t, hover_handler) = hover_progress(&id, window, cx);
        let plain = button_palette(kind, false, disabled, floating, !icon_only);
        let chosen = button_palette(kind, true, disabled, floating, !icon_only);
        let rest_bg = mix(plain.bg, chosen.bg, selected_t);
        let hover_bg = mix(plain.hover_bg, chosen.hover_bg, selected_t);
        let bg = mix(rest_bg, hover_bg, hover_t);
        let ink = mix(plain.ink, chosen.ink, selected_t);
        let border = match (plain.border, chosen.border) {
            (Some(a), Some(b)) => Some(mix(a, b, selected_t)),
            (Some(a), None) => Some(mix(a, CLEAR, selected_t)),
            (None, Some(b)) => Some(mix(CLEAR, b, selected_t)),
            (None, None) => None,
        };
        let mut el = div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(if compact { 4.0 } else { 5.0 }))
            .h(px(height))
            .when(icon_only, |el| el.w(px(height)))
            .when(!icon_only, |el| el.px(px(if compact { 6.0 } else { 9.0 })))
            .flex_shrink_0()
            .rounded(px(if compact { 3.0 } else { RADIUS }))
            .text_size(px(if compact { 11.5 } else { 12.0 }))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ink)
            .bg(bg)
            .when(clickable, |el| el.cursor_pointer())
            .when(floating, |el| el.shadow_md())
            .test_support();
        if clickable {
            el = el.on_hover(hover_handler);
        }
        if let Some(border) = border {
            el = el.border_1().border_color(border);
        }
        if let Some(leading) = leading {
            el = el.child(leading);
        } else if let Some(icon) = icon {
            el = el.child(Icon::new(icon).size(px(icon_size)).text_color(ink));
        }
        if let Some(label) = label.clone() {
            el = el.child(div().min_w_0().text_ellipsis().child(label));
        }
        if let Some(trailing) = trailing {
            el = el.child(trailing);
        }
        if let Some(handler) = on_click
            && !disabled
        {
            el = el.on_click(move |event, window, cx| handler(event, window, cx));
        }
        let accessible = label.or_else(|| tooltip.clone());
        el = el.role(Role::Button);
        if let Some(accessible) = accessible {
            el = el.aria_label(accessible);
        }
        if let Some(tooltip) = tooltip {
            el = el.tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx));
        }
        el
    }
}
