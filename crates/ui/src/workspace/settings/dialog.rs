//! The dialog's frame: the section sidebar, the footer with its error or hint, and the modal
//! that holds a page and closes on Escape or a backdrop click.

use super::super::*;

use crate::primitives;

use gpui_kit::Stateful;

/// The settings section list.
pub(super) fn settings_nav(
    section: SettingsSection,
    select: &SectionCallback,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let mut nav = div().flex().flex_col().gap(px(3.0));
    for (index, item) in SettingsSection::ALL.into_iter().enumerate() {
        let pick = Rc::clone(select);
        let selected = item == section;
        nav = nav.child(
            primitives::list_row(("settings-nav", index), selected, window, cx)
                .on_click(move |_, window, cx| pick(item, window, cx))
                .child(
                    Icon::new(item.icon())
                        .size(px(15.0))
                        .text_color(color(if selected {
                            theme::accent()
                        } else {
                            theme::muted()
                        })),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color(if selected {
                            theme::text()
                        } else {
                            theme::muted()
                        }))
                        .child(item.label()),
                ),
        );
    }
    nav
}

/// The dialog footer: an error or hint on the left, Cancel and Save on the right. Save stays
/// visible and disables until the draft differs from what is written.
pub(super) fn settings_footer(
    error: &Option<SharedString>,
    dirty: bool,
    cancel: WindowCallback,
    save: WindowCallback,
) -> Div {
    let footer_note = match error {
        Some(error) => div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                Icon::new(IconName::CircleAlert)
                    .size(px(13.0))
                    .text_color(color(theme::error())),
            )
            .child(
                div()
                    .min_w(px(0.0))
                    .line_height(px(17.0))
                    .text_size(px(11.5))
                    .text_color(color(theme::error()))
                    .child(error.clone()),
            ),
        None => div()
            .text_size(px(11.5))
            .text_color(color(theme::muted()))
            .child("Save writes the config file."),
    };
    primitives::footer_bar()
        .px(px(20.0))
        .py(px(10.0))
        .gap(px(12.0))
        .child(div().flex_1().min_w_0().child(footer_note))
        .child(
            primitives::tool_button("settings-cancel")
                .label("Cancel")
                .secondary()
                .on_click(move |_, window, cx| cancel(window, cx)),
        )
        .child(
            primitives::tool_button("settings-save")
                .label("Save")
                .primary()
                .disabled(!dirty)
                .on_click(move |_, window, cx| save(window, cx)),
        )
}

/// The modal shell: sidebar, page body, footer, and the backdrop that cancels on click.
pub(super) fn settings_dialog(
    nav: Div,
    body: Stateful<Div>,
    footer: Option<Div>,
    close: &WindowCallback,
    version: &'static str,
) -> AnyElement {
    let sidebar = div()
        .w(px(208.0))
        .h_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .p(px(14.0))
        .gap(px(14.0))
        .bg(color(theme::app()))
        .border_r_1()
        .border_color(color(theme::border()))
        .child(primitives::dialog_header(
            IconName::Settings,
            "Settings",
            Some("Window preferences"),
        ))
        .child(nav)
        .child(div().flex_1())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(4.0))
                .text_size(px(theme::SMALL_SIZE))
                .child(crate::brand::wordmark(
                    "voidterm",
                    None,
                    theme::muted(),
                    theme::dim(),
                ))
                .child(div().text_color(color(theme::dim())).child(version)),
        );

    let escape = Rc::clone(close);
    let backdrop = Rc::clone(close);
    let dialog = div()
        .relative()
        .w(px(880.0))
        .max_w(relative(0.94))
        .h(px(620.0))
        .max_h(relative(0.92))
        .rounded(px(theme::PANEL_RADIUS))
        .bg(color(theme::content()))
        .border_1()
        .border_color(color(theme::border()))
        .shadow_md()
        .overflow_hidden()
        .flex()
        .flex_row()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" {
                escape(window, cx);
            }
        })
        .child(sidebar)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(body)
                .children(footer),
        );

    let dialog = primitives::enter_rise("settings-card", dialog, primitives::ENTER_TRAVEL);
    let overlay = primitives::dialog_backdrop()
        // Scroll events reach every hitbox under the cursor, not just the topmost one;
        // without this, the wheel over the dialog also scrolls the terminal behind it.
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            backdrop(window, cx);
        })
        .child(dialog);
    primitives::enter_backdrop("settings-backdrop", overlay).into_any_element()
}
