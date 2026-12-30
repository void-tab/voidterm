//! The Look page: the appearance mode, the palette cards for the dark and light rows, the
//! chrome's opacity and blur, and the terminal's text size.

use super::super::*;

use super::actions::SettingsActions;
use super::rows::{settings_group, settings_note, settings_page_title, settings_row};

use crate::primitives;

use gpui_kit::base::TestSupportExt as _;

/// The terminal's text size, as the settings page shows it.
pub(super) struct TerminalSize {
    /// The slider the size is dragged on.
    pub(super) slider: Entity<SliderState>,
    /// The size in pixels, mirrored so the label repaints while dragging.
    pub(super) value: f32,
}

/// The Look page: appearance, palette cards, and chrome.
pub(super) fn look_page(
    theme: &ThemeSettings,
    dark_mode: bool,
    custom_colors: bool,
    opacity: &Entity<SliderState>,
    opacity_percent: f32,
    font_size: &TerminalSize,
    actions: &SettingsActions,
) -> Div {
    let set_appearance = &actions.set_appearance;
    let pick_preset = &actions.pick_preset;
    let toggle_blur = &actions.toggle_blur;
    let mut appearance_control = primitives::segmented_group();
    for (index, mode) in Appearance::ALL.into_iter().enumerate() {
        let set = Rc::clone(set_appearance);
        let selected = theme.appearance == mode;
        appearance_control = appearance_control.child(
            primitives::tool_button(("appearance", index))
                .label(mode.label())
                .compact()
                .selected(selected)
                .on_click(move |_, window, cx| set(mode, window, cx)),
        );
    }

    let mut dark_cards = div().flex().flex_row().flex_wrap().gap(px(10.0));
    let mut card_index = 0;
    for preset in ThemePreset::ALL
        .into_iter()
        .filter(|preset| !preset.is_light())
    {
        dark_cards = dark_cards.child(theme_card(
            card_index,
            preset,
            true,
            preset == theme.dark,
            Rc::clone(pick_preset),
        ));
        card_index += 1;
    }
    let mut light_cards = div().flex().flex_row().flex_wrap().gap(px(10.0));
    for preset in ThemePreset::ALL
        .into_iter()
        .filter(|preset| preset.is_light())
    {
        light_cards = light_cards.child(theme_card(
            card_index,
            preset,
            false,
            preset == theme.light,
            Rc::clone(pick_preset),
        ));
        card_index += 1;
    }

    let blur = theme.blur;
    let toggle = Rc::clone(toggle_blur);
    let blur_switch = primitives::toggle_switch("settings-blur", blur)
        .on_click(move |_, window, cx| toggle(window, cx));

    let opacity_control =
        primitives::slider_value(opacity, format!("{opacity_percent:.0}%"), 210.0, false);

    let font_size_control = primitives::slider_value(
        &font_size.slider,
        format!("{:.0}px", font_size.value),
        210.0,
        false,
    )
    .id("settings-font-size")
    .test_support();

    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(settings_page_title(
            IconName::Palette,
            "Theme",
            "Colors for the chrome, the document, and the terminal.",
        ))
        .child(settings_group(
            "Appearance",
            None,
            settings_row(
                "Mode",
                "Light or dark, or as your system is now.",
                appearance_control,
            ),
        ))
        .child(settings_group(
            "Dark",
            dark_mode.then_some("In use"),
            dark_cards,
        ))
        .child(settings_group(
            "Light",
            (!dark_mode).then_some("In use"),
            light_cards,
        ))
        .child(settings_group(
            "Chrome",
            None,
            div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(settings_row(
                    "Opacity",
                    "How much of the desktop shows through the sidebar and tab strip.",
                    opacity_control,
                ))
                .child(div().h(px(1.0)).bg(color(theme::border())))
                .child(settings_row(
                    "Blur behind chrome",
                    "Wayland compositors only; other platforms get plain transparency.",
                    blur_switch,
                )),
        ))
        .child(settings_group(
            "Terminal",
            None,
            settings_row(
                "Text size",
                "The size of the terminal's text, in every pane. Ctrl+= and Ctrl+- zoom too.",
                font_size_control,
            ),
        ))
        .when(custom_colors, |this| {
            this.child(settings_note(
                "Custom colors from config.yaml are applied on top of the chosen palettes.",
            ))
        })
}

/// One palette card: a miniature of the chrome, its space swatches, and the accent.
fn theme_card(
    index: usize,
    preset: ThemePreset,
    is_dark: bool,
    selected: bool,
    pick: PresetCallback,
) -> impl IntoElement {
    let preview = Theme::preset(preset);
    let mut dots = div().flex().flex_row().gap(px(3.0));
    for swatch in &preview.swatches[..5] {
        dots = dots.child(div().size(px(6.0)).rounded_full().bg(color(*swatch)));
    }
    div()
        .id(("theme-card", index))
        .w(px(132.0))
        .p(px(4.0))
        .rounded(px(theme::RADIUS + 2.0))
        .border_1()
        .border_color(color(if selected {
            theme::accent()
        } else {
            theme::border()
        }))
        .bg(color(theme::content()))
        .cursor_pointer()
        .hover(|style| style.border_color(color(theme::accent()).opacity(0.6)))
        .on_click(move |_, window, cx| pick(is_dark, preset, window, cx))
        .child(
            div()
                .w_full()
                .h(px(56.0))
                .rounded(px(theme::RADIUS))
                .border_1()
                .border_color(color(preview.border))
                .bg(color(preview.app))
                .p(px(8.0))
                .flex()
                .flex_col()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(3.0))
                        .child(
                            div()
                                .h(px(3.0))
                                .w(px(24.0))
                                .rounded_full()
                                .bg(color(preview.surface_hover)),
                        )
                        .child(
                            div()
                                .h(px(3.0))
                                .w(px(10.0))
                                .rounded_full()
                                .bg(color(preview.surface)),
                        ),
                )
                .child(dots)
                .child(
                    div()
                        .h(px(3.0))
                        .w(px(28.0))
                        .rounded_full()
                        .bg(color(preview.accent)),
                ),
        )
        .child(
            div()
                .pt(px(6.0))
                .px(px(4.0))
                .pb(px(2.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color(if selected {
                    theme::text()
                } else {
                    theme::muted()
                }))
                .child(preset.label())
                .when(selected, |this| {
                    this.child(
                        Icon::new(IconName::Check)
                            .size(px(11.0))
                            .text_color(color(theme::accent())),
                    )
                }),
        )
}
