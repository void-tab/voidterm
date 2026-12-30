//! Renderers for plugin view nodes.
//!
//! Dispatches each [`Node`] variant to its renderer, with the concrete
//! renderers grouped into child modules by responsibility.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::Icon;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::label::Label;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Div, FontWeight, IntoElement, ScrollHandle, SharedString, Stateful,
    Window, div, px, relative, rems,
};
use plugin::view::{
    ButtonNode, ButtonVariant, CheckboxField, Container, EmptyNode, Field, FormView, Grid,
    InputField, KeyValueNode, ListItem, ListView, LogNode, Node, ProgressNode, Section,
    SelectField, TableView, TabsView, TerminalNode, TextareaField, Tone, ViewEvent,
};

use crate::primitives;
use crate::theme::{self, color};

use super::PluginView;
use super::components::{
    align_cell, align_items, button_icon_tint, emit, emit_click, icon_for, justify_content,
    plugin_button, table_cell, table_cell_width, text_element, tone_color,
};
use super::specs::FieldValue;
use crate::marks::MarkShape;

mod fields;
mod layout;
mod lists;
mod nodes;

impl PluginView {
    pub(super) fn render_node(
        &self,
        node: &Node,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
        mono: &SharedString,
    ) -> AnyElement {
        match node {
            Node::Column(container) => {
                self.render_container(container, path, false, window, cx, mono)
            }
            Node::Row(container) => self.render_container(container, path, true, window, cx, mono),
            Node::Grid(grid) => self.render_grid(grid, path, window, cx, mono),
            Node::Heading { text, level } => {
                let size = match *level {
                    1 => 20.0,
                    2 => 16.0,
                    3 => 14.0,
                    _ => theme::UI_SIZE,
                };
                let weight = if *level <= 2 {
                    FontWeight::BOLD
                } else {
                    FontWeight::SEMIBOLD
                };
                div()
                    .id(self.element_id(path, "heading", ""))
                    .w_full()
                    .aria_label(text.clone())
                    .text_size(px(size))
                    .font_weight(weight)
                    .text_color(color(theme::text()))
                    .child(text.clone())
                    .test_support()
                    .into_any_element()
            }
            Node::Text {
                text,
                tone,
                mono: is_mono,
            } => {
                let mut label = Label::new(text.clone())
                    .id(self.element_id(path, "text", ""))
                    .w_full()
                    .text_size(px(theme::UI_SIZE))
                    .text_color(color(tone_color(*tone)));
                if *is_mono {
                    label = label.font_family(mono.clone());
                }
                label.into_any_element()
            }
            Node::Markdown { text } => {
                let block = div()
                    .id(self.element_id(path, "markdown", ""))
                    .w_full()
                    .flex()
                    .flex_col()
                    .text_size(px(theme::DOC_SIZE))
                    .line_height(rems(theme::DOC_LINE_HEIGHT))
                    .text_color(color(theme::doc_text()))
                    .child(text_element(text));
                block.into_any_element()
            }
            Node::Code { text, language } => {
                let mut children = Vec::new();
                if let Some(language) = language {
                    children.push(primitives::eyebrow(language.to_uppercase()).into_any_element());
                }
                children.push(text_element(text));
                div()
                    .id(self.element_id(path, "code", ""))
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(12.0))
                    .rounded(px(theme::RADIUS + 2.0))
                    .border_1()
                    .border_color(color(theme::border()))
                    .bg(color(theme::doc_code_bg()))
                    .font_family(mono.clone())
                    .text_size(px(12.0))
                    .line_height(px(19.0))
                    .text_color(color(theme::doc_text()))
                    .children(children)
                    .into_any_element()
            }
            Node::Divider => div()
                .id(self.element_id(path, "divider", ""))
                .w_full()
                .h(px(1.0))
                .flex_shrink_0()
                .bg(color(theme::border()))
                .into_any_element(),
            Node::Spacer => div()
                .id(self.element_id(path, "spacer", ""))
                .flex_1()
                .min_w(px(8.0))
                .min_h(px(8.0))
                .into_any_element(),
            Node::Section(section) => self.render_section(section, path, window, cx, mono),
            Node::List(list) => self.render_list(list, path, cx),
            Node::Table(table) => self.render_table(table, path, cx),
            Node::Form(form) => self.render_form(form, path, cx),
            Node::Button(button) => self.render_button(button, path, cx),
            Node::Tabs(tabs) => self.render_tabs(tabs, path, window, cx, mono),
            Node::Badge(badge) => self.badge(&badge.text, badge.tone, path),
            Node::Progress(progress) => self.render_progress(progress, path),
            Node::Log(log) => self.render_log(log, path, mono),
            Node::Terminal(terminal) => self.render_terminal(terminal, path, cx),
            Node::KeyValue(key_value) => self.render_key_value(key_value, path, mono),
            Node::Empty(empty) => self.render_empty(empty, path, window, cx, mono),
        }
    }

    pub(super) fn render_error(&self, error: &str) -> AnyElement {
        primitives::empty_state(
            IconName::CircleAlert,
            "Plugin view rejected",
            error.to_owned(),
            theme::error(),
        )
        .id(self.element_id("error", "state", ""))
        .into_any_element()
    }
}
