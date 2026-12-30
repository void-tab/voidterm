//! Renderers for buttons, tabs, badges, progress, logs, terminals, key/value
//! lists, and empty states.

use super::*;

impl PluginView {
    pub(super) fn render_button(
        &self,
        button: &ButtonNode,
        path: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let weak = cx.weak_entity();
        let element = button.id.clone();
        let mut control = plugin_button(
            self.element_id(path, "button", &button.id),
            button.variant,
            false,
        )
        .label(button.label.clone())
        .disabled(button.disabled);
        if let Some(icon) = &button.icon
            && let Some(icon) = icon_for(icon, 14.0, button_icon_tint(button.variant))
        {
            control = control.leading(icon);
        }
        if !button.disabled {
            control = control.on_click(emit_click(weak, move |this| ViewEvent::Button {
                pane: this.prefix.clone(),
                element: element.clone(),
            }));
        }
        div().flex().flex_row().child(control).into_any_element()
    }

    pub(super) fn render_tabs(
        &self,
        tabs: &TabsView,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        mono: &SharedString,
    ) -> AnyElement {
        let active = self
            .tabs
            .get(&tabs.id)
            .cloned()
            .flatten()
            .or_else(|| tabs.tabs.first().map(|tab| tab.id.clone()));

        let mut strip = Vec::new();
        for (index, tab) in tabs.tabs.iter().enumerate() {
            let is_active = active.as_deref() == Some(tab.id.as_str());
            let control = primitives::tool_button(self.element_id(
                &format!("{path}.t{index}"),
                "tab",
                &tab.id,
            ))
            .label(tab.label.clone())
            .compact()
            .selected(is_active);
            let weak = cx.weak_entity();
            let tabs_id = tabs.id.clone();
            let tab_id = tab.id.clone();
            strip.push(
                control
                    .on_click(move |_, window, cx| {
                        let tabs_id = tabs_id.clone();
                        let tab_id = tab_id.clone();
                        emit(weak.clone(), window, cx, move |this, _| {
                            this.tabs.insert(tabs_id.clone(), Some(tab_id.clone()));
                            Some(ViewEvent::TabSelect {
                                pane: this.prefix.clone(),
                                element: tabs_id.clone(),
                                tab: tab_id.clone(),
                            })
                        });
                    })
                    .into_any_element(),
            );
        }

        let body: Vec<AnyElement> = tabs
            .tabs
            .iter()
            .enumerate()
            .find(|(_, tab)| Some(tab.id.as_str()) == active.as_deref())
            .map(|(tab_index, tab)| {
                tab.children
                    .iter()
                    .enumerate()
                    .map(|(index, child)| {
                        self.render_node(
                            child,
                            &format!("{path}.t{tab_index}.{index}"),
                            window,
                            cx,
                            mono,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();

        div()
            .id(self.element_id(path, "tabs", &tabs.id))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(4.0))
                    .pb(px(6.0))
                    .border_b_1()
                    .border_color(color(theme::border()))
                    .children(strip),
            )
            .children(body)
            .into_any_element()
    }

    pub(super) fn badge(&self, text: &str, tone: Option<Tone>, path: &str) -> AnyElement {
        primitives::tone_badge(text.to_owned(), tone_color(tone))
            .id(self.element_id(path, "badge", ""))
            .into_any_element()
    }

    pub(super) fn render_progress(&self, progress: &ProgressNode, path: &str) -> AnyElement {
        let max = progress.max.unwrap_or(1.0);
        let ratio = if max > 0.0 {
            (progress.value / max).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut children = Vec::new();
        let percent = format!("{:.0}%", ratio * 100.0);
        let percent_text = div()
            .text_size(px(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color(theme::muted()))
            .child(percent.clone());
        let header = if let Some(label) = &progress.label {
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    Label::new(label.clone())
                        .id(self.element_id(path, "progress-label", ""))
                        .text_size(px(11.5))
                        .text_color(color(theme::muted())),
                )
                .child(percent_text)
        } else {
            div().w_full().flex().justify_end().child(percent_text)
        };
        children.push(header.into_any_element());
        children.push(
            div()
                .h(px(6.0))
                .w_full()
                .rounded_full()
                .bg(color(theme::surface_hover()))
                .border_1()
                .border_color(color(theme::border()))
                .child(
                    div()
                        .h_full()
                        .w(relative(ratio))
                        .rounded_full()
                        .bg(color(theme::accent())),
                )
                .into_any_element(),
        );
        div()
            .id(self.element_id(path, "progress", ""))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .children(children)
            .into_any_element()
    }

    pub(super) fn render_log(&self, log: &LogNode, path: &str, mono: &SharedString) -> AnyElement {
        let handle = self
            .logs
            .get(&log.id)
            .cloned()
            .unwrap_or_else(ScrollHandle::new);
        div()
            .id(self.element_id(path, "log", &log.id))
            .w_full()
            .min_h(px(72.0))
            .max_h(px(260.0))
            .overflow_y_scroll()
            .track_scroll(&handle)
            .rounded(px(theme::RADIUS + 2.0))
            .border_1()
            .border_color(color(theme::border()))
            .bg(color(theme::doc_code_bg()))
            .p(px(12.0))
            .font_family(mono.clone())
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(color(theme::doc_text()))
            .child(text_element(&log.lines.join("\n")))
            .into_any_element()
    }

    pub(super) fn render_terminal(
        &self,
        terminal: &TerminalNode,
        path: &str,
        cx: &App,
    ) -> AnyElement {
        if let Some(resolve) = &self.on_terminal
            && let Some(element) = resolve(&terminal.terminal, cx)
        {
            return div()
                .id(self.element_id(path, "terminal", ""))
                .w_full()
                .min_h(px(80.0))
                .flex_1()
                .child(element)
                // Observing the element tells an embedded terminal apart from the
                // panel that names a missing one.
                .test_support()
                .into_any_element();
        }

        // The session the plugin named is not one of the window's terminals: say which
        // one is missing instead of drawing a box that looks like a terminal.
        div()
            .id(self.element_id(path, "terminal-missing", ""))
            .w_full()
            .min_h(px(96.0))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .p(px(16.0))
            .rounded(px(theme::RADIUS + 2.0))
            .border_1()
            .border_color(color(theme::border()))
            .bg(color(theme::surface()))
            .child(
                Icon::new(IconName::CircleAlert)
                    .size(px(18.0))
                    .text_color(color(theme::error())),
            )
            .child(
                Label::new(format!("Terminal `{}` is not open", terminal.terminal))
                    .id(self.element_id(path, "terminal-title", ""))
                    .text_size(px(theme::UI_SIZE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color(theme::error())),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(color(theme::muted()))
                    .child("Open the session, or point the view at another one."),
            )
            // The panel is observed under its own name, so the pane says which of the
            // two it drew.
            .test_support()
            .into_any_element()
    }

    pub(super) fn render_key_value(
        &self,
        key_value: &KeyValueNode,
        path: &str,
        mono: &SharedString,
    ) -> AnyElement {
        let total = key_value.items.len();
        let rows: Vec<AnyElement> = key_value
            .items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let mut value = Label::new(item.value.clone())
                    .id(self.element_id(&format!("{path}.{index}"), "value", ""))
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(12.5))
                    .text_color(color(theme::text()));
                if item.mono {
                    value = value.font_family(mono.clone());
                }
                let row = div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(12.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .child(
                        Label::new(item.key.clone())
                            .id(self.element_id(&format!("{path}.{index}"), "key", ""))
                            .w(px(160.0))
                            .flex_shrink_0()
                            .text_size(px(12.0))
                            .text_color(color(theme::muted())),
                    )
                    .child(value);
                if index + 1 < total {
                    row.border_b_1()
                        .border_color(color(theme::border()))
                        .into_any_element()
                } else {
                    row.into_any_element()
                }
            })
            .collect();
        div()
            .id(self.element_id(path, "key-value", ""))
            .w_full()
            .flex()
            .flex_col()
            .rounded(px(theme::RADIUS + 2.0))
            .border_1()
            .border_color(color(theme::border()))
            .bg(color(theme::surface()))
            .overflow_hidden()
            .children(rows)
            .into_any_element()
    }

    pub(super) fn render_empty(
        &self,
        empty: &EmptyNode,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        mono: &SharedString,
    ) -> AnyElement {
        let description = empty.description.clone().unwrap_or_default();
        let mut state = primitives::empty_state(
            IconName::Inbox,
            empty.title.clone(),
            description,
            theme::muted(),
        );
        if let Some(action) = &empty.action {
            state =
                state.child(self.render_node(action, &format!("{path}.action"), window, cx, mono));
        } else if let Some(action_label) = &empty.action_label {
            state = state.child(
                Label::new(action_label.clone())
                    .id(self.element_id(path, "empty-action-label", ""))
                    .text_size(px(11.5))
                    .text_color(color(theme::muted())),
            );
        }
        div()
            .id(self.element_id(path, "empty", ""))
            .w_full()
            .child(state)
            .into_any_element()
    }
}
