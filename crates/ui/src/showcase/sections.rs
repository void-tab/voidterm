//! The specimen sheet: its header strip, one section per primitive family, and the
//! window layout that stacks them.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::prelude::*;
use gpui_kit::{
    ClickEvent, Context, Div, FontWeight, MouseButton, MouseDownEvent, Render, Window, div, px,
};

use crate::primitives;
use crate::theme::{self, color};

use super::Showcase;
use super::helpers::{field, specimen};

impl Showcase {
    fn header(&self, cx: &mut Context<Self>) -> Div {
        let swatches = [
            theme::app(),
            theme::content(),
            theme::surface(),
            theme::surface_hover(),
            theme::border(),
            theme::text(),
            theme::muted(),
            theme::accent(),
            theme::busy(),
            theme::error(),
        ];
        let mut strip = div().flex().flex_row().items_center().gap(px(4.0));
        for tint in swatches {
            strip = strip.child(
                div()
                    .size(px(12.0))
                    .rounded(px(3.0))
                    .bg(color(tint))
                    .border_1()
                    .border_color(color(theme::border())),
            );
        }
        let stepper = primitives::segmented_group()
            .child(
                primitives::tool_button("showcase-theme-prev")
                    .icon(IconName::ChevronLeft)
                    .compact()
                    .tooltip("Previous palette")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cycle_theme(-1, cx);
                    })),
            )
            .child(
                div()
                    .w(px(100.0))
                    .flex()
                    .justify_center()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color(theme::text()))
                    .child(self.active_preset.label()),
            )
            .child(
                primitives::tool_button("showcase-theme-next")
                    .icon(IconName::ChevronRight)
                    .compact()
                    .tooltip("Next palette")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.cycle_theme(1, cx);
                    })),
            );

        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(24.0))
            .px(px(32.0))
            .py(px(22.0))
            .border_b_1()
            .border_color(color(theme::border()))
            .child(primitives::page_header(
                IconName::Palette,
                "Primitives",
                "Design system specimen",
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(stepper)
                            .child(
                                primitives::tool_button("showcase-open-dialog")
                                    .icon(IconName::Play)
                                    .label("Preview dialog")
                                    .primary()
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.dialog_open = true;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(strip),
            )
    }

    fn actions_specimen() -> Div {
        let row = || {
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
        };
        specimen(
            "Actions",
            "Button emphasis and state.",
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    row()
                        .child(
                            primitives::tool_button("showcase-btn-quiet-icon")
                                .icon(IconName::Bell)
                                .tooltip("Notifications")
                                .on_click(|_, _, _| {}),
                        )
                        .child(
                            primitives::tool_button("showcase-btn-secondary")
                                .icon(IconName::Copy)
                                .label("Duplicate")
                                .secondary()
                                .on_click(|_, _, _| {}),
                        )
                        .child(
                            primitives::tool_button("showcase-btn-primary")
                                .icon(IconName::Check)
                                .label("Save")
                                .primary()
                                .on_click(|_, _, _| {}),
                        )
                        .child(
                            primitives::tool_button("showcase-btn-danger")
                                .icon(IconName::Trash)
                                .label("Delete")
                                .danger()
                                .on_click(|_, _, _| {}),
                        )
                        .child(
                            primitives::tool_button("showcase-btn-warning")
                                .icon(IconName::CircleAlert)
                                .label("Open anyway")
                                .warning()
                                .on_click(|_, _, _| {}),
                        ),
                )
                .child(
                    row()
                        .child(
                            primitives::tool_button("showcase-btn-selected")
                                .icon(IconName::PanelLeft)
                                .label("Outline")
                                .selected(true)
                                .on_click(|_, _, _| {}),
                        )
                        .child(
                            primitives::tool_button("showcase-btn-selected-icon")
                                .icon(IconName::Search)
                                .selected(true)
                                .on_click(|_, _, _| {}),
                        )
                        .child(
                            primitives::tool_button("showcase-btn-compact")
                                .icon(IconName::Save)
                                .label("Compact")
                                .compact()
                                .secondary()
                                .on_click(|_, _, _| {}),
                        )
                        .child(
                            primitives::tool_button("showcase-btn-disabled")
                                .icon(IconName::Play)
                                .label("Unavailable")
                                .primary()
                                .disabled(true)
                                .on_click(|_, _, _| {}),
                        ),
                ),
        )
    }

    fn fields_specimen(&self, cx: &mut Context<Self>) -> Div {
        let name = primitives::input_frame().w(px(320.0)).child(
            div().flex_1().min_w(px(0.0)).h_full().child(
                Input::new(&self.name_input)
                    .appearance(false)
                    .bordered(false)
                    .h_full()
                    .text_size(px(theme::UI_SIZE)),
            ),
        );
        let search = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(10.0))
            .child(primitives::search_field("", "Search primitives…", false).w(px(260.0)))
            .child(
                primitives::search_field("filter", "Search primitives…", true)
                    .w(px(260.0))
                    .child(primitives::chip("42")),
            );
        let notes = primitives::text_area_frame().w(px(420.0)).child(
            div().flex_1().min_w(px(0.0)).child(
                Textarea::new(&self.notes_input)
                    .appearance(false)
                    .bordered(false)
                    .w_full()
                    .text_size(px(theme::UI_SIZE)),
            ),
        );
        let toggle = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .w(px(320.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(color(theme::text()))
                            .child("Hidden files"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(color(theme::muted()))
                            .child("Show dotfiles in file lists"),
                    ),
            )
            .child(
                primitives::toggle_switch("showcase-toggle", self.hidden_files).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.hidden_files = !this.hidden_files;
                        cx.notify();
                    }),
                ),
            );

        specimen(
            "Fields",
            "Text, search, sliders, and toggles.",
            div()
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(field("Name", name))
                .child(field("Search", search))
                .child(field("Notes", notes))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_end()
                        .gap(px(24.0))
                        .child(field(
                            "Volume",
                            primitives::slider_value(
                                &self.volume_slider,
                                format!("{:.0}%", self.volume),
                                220.0,
                                false,
                            ),
                        ))
                        .child(primitives::slider_field(
                            "Density",
                            &self.density_slider,
                            format!("{:.0}", self.density),
                            false,
                            180.0,
                        )),
                )
                .child(toggle),
        )
    }

    fn lists_specimen(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rows = [
            (
                IconName::Terminal,
                "Local shell",
                "running",
                theme::accent(),
            ),
            (IconName::NotebookPen, "notes.md", "saved", theme::muted()),
            (IconName::Server, "Build pipeline", "failed", theme::error()),
        ];
        let mut list = div().flex().flex_col().gap(px(2.0));
        for (index, (icon, title, state, tint)) in rows.into_iter().enumerate() {
            let selected = self.selected_row == index;
            list = list.child(
                primitives::list_row(("showcase-row", index), selected, window, cx)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.selected_row = index;
                        cx.notify();
                    }))
                    .child(
                        Icon::new(icon)
                            .size(px(14.0))
                            .text_color(color(theme::muted())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_ellipsis()
                            .text_size(px(12.5))
                            .text_color(color(theme::text()))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(color(theme::muted()))
                            .child(state),
                    )
                    .child(div().size(px(6.0)).rounded_full().bg(color(tint))),
            );
        }
        specimen(
            "Lists",
            "Selectable rows inside a card.",
            primitives::card()
                .child(
                    primitives::card_header()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(color(theme::text()))
                                .child("Recent sessions"),
                        )
                        .child(div().flex_1())
                        .child(primitives::chip("3")),
                )
                .child(primitives::card_body().p(px(6.0)).child(list)),
        )
    }

    fn chrome_specimen() -> Div {
        let chrome = div()
            .w_full()
            .rounded(px(theme::RADIUS + 2.0))
            .border_1()
            .border_color(color(theme::border()))
            .bg(color(theme::surface()))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                primitives::toolbar()
                    .px(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                Icon::new(IconName::Server)
                                    .size(px(14.0))
                                    .text_color(color(theme::muted())),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(color(theme::text()))
                                    .child("Listeners"),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        primitives::toolbar_group()
                            .child(
                                primitives::tool_button("showcase-bar-panel")
                                    .icon(IconName::PanelLeft)
                                    .selected(true)
                                    .on_click(|_, _, _| {}),
                            )
                            .child(
                                primitives::tool_button("showcase-bar-refresh")
                                    .icon(IconName::RefreshCw)
                                    .on_click(|_, _, _| {}),
                            )
                            .child(
                                primitives::tool_button("showcase-bar-search")
                                    .icon(IconName::Search)
                                    .on_click(|_, _, _| {}),
                            ),
                    ),
            )
            .child(
                primitives::sub_toolbar()
                    .px(px(12.0))
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(color(theme::muted()))
                            .child("3 sessions · 2 attached"),
                    )
                    .child(primitives::readout("00:12.4"))
                    .child(div().flex_1())
                    .child(primitives::key_hint(&["I", "O"], "clip")),
            )
            .child(
                primitives::footer_bar()
                    .px(px(12.0))
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(color(theme::muted()))
                            .child("Status bar"),
                    )
                    .child(div().flex_1())
                    .child(primitives::key_hint(&["Ctrl+0"], "fit")),
            );
        specimen("Chrome", "Toolbars, groups, and footer strips.", chrome)
    }

    fn labels_specimen() -> Div {
        specimen(
            "Labels",
            "Chips, badges, keys, and readouts.",
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(primitives::eyebrow("Label"))
                .child(primitives::chip("neutral"))
                .child(primitives::badge(
                    IconName::Check,
                    "Enabled",
                    theme::accent(),
                ))
                .child(primitives::badge(
                    IconName::CircleAlert,
                    "Busy",
                    theme::busy(),
                ))
                .child(primitives::badge(IconName::X, "Failed", theme::error()))
                .child(primitives::tone_badge("muted", theme::muted()))
                .child(primitives::kbd("Ctrl+K"))
                .child(primitives::key_hint(&["Shift", "Enter"], "newline"))
                .child(primitives::readout("42%")),
        )
    }

    fn feedback_specimen() -> Div {
        specimen(
            "Feedback",
            "Banners and empty states.",
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(primitives::status_banner(
                    IconName::LoaderCircle,
                    "Syncing workspace settings…",
                    theme::busy(),
                ))
                .child(primitives::status_banner(
                    IconName::CircleAlert,
                    "Could not save the last change.",
                    theme::error(),
                ))
                .child(
                    div()
                        .h(px(170.0))
                        .w_full()
                        .flex()
                        .rounded(px(theme::RADIUS + 2.0))
                        .border_1()
                        .border_color(color(theme::border()))
                        .bg(color(theme::surface()))
                        .child(primitives::empty_state(
                            IconName::Inbox,
                            "Nothing selected",
                            "Choose a row to see its details here.",
                            theme::muted(),
                        )),
                ),
        )
    }
}

impl Render for Showcase {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = if self.name.is_empty() {
            "—"
        } else {
            self.name.as_str()
        };
        let mut root = div()
            .id("showcase-root")
            .relative()
            .size_full()
            .bg(color(theme::app()))
            .p(px(10.0))
            .text_color(color(theme::text()))
            .child(
                div()
                    .size_full()
                    .rounded(px(theme::PANEL_RADIUS))
                    .border_1()
                    .border_color(color(theme::border()))
                    .bg(color(theme::content()))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(self.header(cx))
                    .child(
                        div()
                            .id("showcase-scroll")
                            .flex_1()
                            .min_h(px(0.0))
                            .w_full()
                            .overflow_y_scroll()
                            .scrollbar_width(px(8.0))
                            .flex()
                            .flex_row()
                            .justify_center()
                            .items_start()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(960.0))
                                    .flex()
                                    .flex_col()
                                    .px(px(32.0))
                                    .pb(px(8.0))
                                    .child(Self::actions_specimen())
                                    .child(self.fields_specimen(cx))
                                    .child(self.lists_specimen(window, cx))
                                    .child(Self::chrome_specimen())
                                    .child(Self::labels_specimen())
                                    .child(Self::feedback_specimen()),
                            ),
                    )
                    .child(
                        primitives::footer_bar()
                            .px(px(20.0))
                            .gap(px(10.0))
                            .justify_between()
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .text_ellipsis()
                                    .text_size(px(11.5))
                                    .text_color(color(theme::muted()))
                                    .child(format!(
                                        "Name: {name}  ·  Volume: {:.0}%  ·  Density: {:.0}  ·  Hidden files: {}",
                                        self.volume,
                                        self.density,
                                        if self.hidden_files { "on" } else { "off" }
                                    )),
                            )
                            .child(primitives::chip("local")),
                    ),
            );

        if self.dialog_open {
            let modal = primitives::dialog_card(430.0)
                .child(primitives::dialog_header(
                    IconName::Info,
                    "Apply changes?",
                    Some("Dialog preview"),
                ))
                .child(
                    div()
                        .line_height(px(19.0))
                        .text_size(px(12.5))
                        .text_color(color(theme::muted()))
                        .child(
                            "Preview dialogs compose the same card, header, text, and action buttons used across the window.",
                        ),
                )
                .child(
                    primitives::dialog_actions()
                        .child(
                            primitives::tool_button("showcase-dialog-cancel")
                                .label("Cancel")
                                .secondary()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.dialog_open = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            primitives::tool_button("showcase-dialog-confirm")
                                .label("Apply")
                                .primary()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.dialog_open = false;
                                    cx.notify();
                                })),
                        ),
                );
            root = root.child(
                primitives::dialog_backdrop()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            this.dialog_open = false;
                            cx.notify();
                        }),
                    )
                    .child(modal),
            );
        }

        root
    }
}
