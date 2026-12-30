//! The host renderer for a plugin's declarative view tree.
//!
//! Plugins never draw here. They describe `plugin::view::Node`s; this module maps each node to
//! the window's theme, type scale, and GPUI Kit controls. Every view is validated first, so a
//! malformed tree becomes a compact error state instead of a panic or an unbounded render.

mod components;
mod render;
mod specs;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, App, Context, Entity, FocusHandle, IntoElement, Render, ScrollHandle, SharedString,
    Subscription, Window, div, px,
};
use plugin::view::{Field, Node, ViewEvent, validate_view};

use crate::theme::{self, color};

use self::specs::{FieldValue, ViewSpecs, collect_specs};

type EventHandler = Rc<dyn Fn(ViewEvent, &mut Window, &mut App)>;

/// Finds the terminal a `terminal` node names.
///
/// The window owns the terminals: a plugin names one by its session id, and the resolver
/// hands over the element that draws it. `None` when the window has no such terminal.
///
/// The resolver runs while the pane is painted, so it must not borrow the entity that
/// owns the pane: that entity may be the one drawing it.
type TerminalResolver = Rc<dyn Fn(&str, &App) -> Option<AnyElement>>;

/// The host-side view for one plugin pane.
///
/// `prefix` is the caller's pane/tree identity. Every element id and every emitted event uses it,
/// so several instantiations of the same plugin view never collide.
pub struct PluginView {
    prefix: String,
    node: Node,
    error: Option<String>,
    focus: FocusHandle,
    on_event: EventHandler,
    /// Finds the terminal a `terminal` node names; `None` when the view cannot embed one.
    on_terminal: Option<TerminalResolver>,
    inputs: HashMap<String, Entity<InputState>>,
    textareas: HashMap<String, Entity<TextareaState>>,
    subscriptions: HashMap<String, Subscription>,
    logs: HashMap<String, ScrollHandle>,
    values: HashMap<String, FieldValue>,
    lists: HashMap<String, Option<String>>,
    tabs: HashMap<String, Option<String>>,
    sections: HashMap<String, bool>,
    /// Whether the view is drawn inside the sidebar rather than the content panel.
    ///
    /// A sidebar view takes its own height and drops the panel's padding, radius, and
    /// background: the sidebar is already a panel.
    embedded: bool,
}

impl PluginView {
    /// Build a view for `node`. `prefix` namespaces every element id and event for the pane.
    ///
    /// `on_terminal` finds the terminal a `terminal` node names; a view without one draws
    /// the missing-terminal panel instead of a terminal.
    ///
    /// Input and textarea entities are created here (and in [`Self::set_node`]), never while
    /// rendering.
    pub fn new(
        prefix: String,
        node: Node,
        on_event: EventHandler,
        on_terminal: Option<TerminalResolver>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let error = validate_view(&node).err().map(|error| error.to_string());
        let mut view = Self {
            prefix,
            node,
            error,
            focus: cx.focus_handle(),
            on_event,
            on_terminal,
            inputs: HashMap::new(),
            textareas: HashMap::new(),
            subscriptions: HashMap::new(),
            logs: HashMap::new(),
            values: HashMap::new(),
            lists: HashMap::new(),
            tabs: HashMap::new(),
            sections: HashMap::new(),
            embedded: false,
        };
        if view.error.is_none() {
            view.sync(window, cx);
        }
        view
    }

    /// Draws the view inside the sidebar instead of the content panel.
    pub fn embedded(mut self) -> Self {
        self.embedded = true;
        self
    }

    /// Replace the rendered tree, reusing every control entity whose id still exists.
    pub fn set_node(&mut self, node: Node, window: &mut Window, cx: &mut Context<Self>) {
        self.error = validate_view(&node).err().map(|error| error.to_string());
        self.node = node;
        if self.error.is_none() {
            self.sync(window, cx);
        }
        cx.notify();
    }

    pub fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    fn element_id(&self, path: &str, kind: &str, id: &str) -> SharedString {
        SharedString::from(format!(
            "plugin-view/{}/{}/{}/{}",
            self.prefix, path, kind, id
        ))
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut specs = ViewSpecs::default();
        collect_specs(&self.node, "root", &mut specs);

        for (id, spec) in &specs.inputs {
            if let Some(entity) = self.inputs.get(id).cloned() {
                entity.update(cx, |state, cx| {
                    if state.value() != spec.value.as_str() {
                        state.set_value(spec.value.clone(), window, cx);
                    }
                    state.set_placeholder(spec.placeholder.clone(), window, cx);
                    state.set_masked(spec.masked, window, cx);
                });
                if !self.subscriptions.contains_key(id) {
                    self.subscribe_input(id, &entity, window, cx);
                }
            } else {
                let value = spec.value.clone();
                let placeholder = spec.placeholder.clone();
                let masked = spec.masked;
                let entity = cx.new(|cx| {
                    InputState::new(window, cx)
                        .default_value(value)
                        .placeholder(placeholder)
                        .masked(masked)
                });
                self.inputs.insert(id.clone(), entity.clone());
                self.subscribe_input(id, &entity, window, cx);
            }
        }
        self.inputs.retain(|id, _| specs.inputs.contains_key(id));

        for (id, spec) in &specs.textareas {
            if let Some(entity) = self.textareas.get(id).cloned() {
                entity.update(cx, |state, cx| {
                    if state.value() != spec.value.as_str() {
                        state.set_value(spec.value.clone(), window, cx);
                    }
                    state.set_placeholder(spec.placeholder.clone(), window, cx);
                    state.set_rows(spec.rows, cx);
                });
                if !self.subscriptions.contains_key(id) {
                    self.subscribe_textarea(id, &entity, window, cx);
                }
            } else {
                let value = spec.value.clone();
                let placeholder = spec.placeholder.clone();
                let rows = spec.rows;
                let entity = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .default_value(value)
                        .placeholder(placeholder)
                        .rows(rows)
                });
                self.textareas.insert(id.clone(), entity.clone());
                self.subscribe_textarea(id, &entity, window, cx);
            }
        }
        self.textareas
            .retain(|id, _| specs.textareas.contains_key(id));

        self.subscriptions
            .retain(|id, _| specs.inputs.contains_key(id) || specs.textareas.contains_key(id));

        for (id, spec) in &specs.logs {
            let handle = self.logs.entry(id.clone()).or_default();
            if spec.follow {
                handle.scroll_to_bottom();
            }
        }
        self.logs.retain(|id, _| specs.logs.contains_key(id));

        self.values = specs.values;

        reconcile_selection(&mut self.lists, &specs.lists);
        reconcile_selection(&mut self.tabs, &specs.tabs);

        for (id, open) in &specs.sections {
            self.sections
                .entry(id.clone())
                .or_insert_with(|| open.unwrap_or(true));
        }
        self.sections
            .retain(|id, _| specs.sections.contains_key(id));
    }

    fn subscribe_input(
        &mut self,
        id: &str,
        entity: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let element = id.to_owned();
        let subscription = cx.subscribe_in(
            entity,
            window,
            move |this, entity, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let value = entity.read(cx).value().to_string();
                let element = element.clone();
                this.values
                    .insert(element.clone(), FieldValue::String(value.clone()));
                let event = ViewEvent::Input {
                    pane: this.prefix.clone(),
                    element,
                    value,
                };
                (this.on_event)(event, window, cx);
                cx.notify();
            },
        );
        self.subscriptions.insert(id.to_owned(), subscription);
    }

    fn subscribe_textarea(
        &mut self,
        id: &str,
        entity: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let element = id.to_owned();
        let subscription = cx.subscribe_in(
            entity,
            window,
            move |this, entity, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let value = entity.read(cx).value().to_string();
                let element = element.clone();
                this.values
                    .insert(element.clone(), FieldValue::String(value.clone()));
                let event = ViewEvent::Input {
                    pane: this.prefix.clone(),
                    element,
                    value,
                };
                (this.on_event)(event, window, cx);
                cx.notify();
            },
        );
        self.subscriptions.insert(id.to_owned(), subscription);
    }

    fn string_value(&self, id: &str, fallback: &str) -> String {
        match self.values.get(id) {
            Some(FieldValue::String(value)) => value.clone(),
            Some(FieldValue::Bool(_)) | None => fallback.to_owned(),
        }
    }

    fn bool_value(&self, id: &str, fallback: bool) -> bool {
        match self.values.get(id) {
            Some(FieldValue::Bool(value)) => *value,
            Some(FieldValue::String(_)) | None => fallback,
        }
    }

    fn collect_form_values<T>(&self, fields: &[Field], cx: &App) -> BTreeMap<String, T>
    where
        T: From<String> + From<bool>,
    {
        let mut values = BTreeMap::new();
        for field in fields {
            match field {
                Field::Input(input) => {
                    let value = self
                        .inputs
                        .get(&input.id)
                        .map(|entity| entity.read(cx).value().to_string())
                        .unwrap_or_else(|| self.string_value(&input.id, &input.value));
                    values.insert(input.id.clone(), T::from(value));
                }
                Field::Textarea(textarea) => {
                    let value = self
                        .textareas
                        .get(&textarea.id)
                        .map(|entity| entity.read(cx).value().to_string())
                        .unwrap_or_else(|| self.string_value(&textarea.id, &textarea.value));
                    values.insert(textarea.id.clone(), T::from(value));
                }
                Field::Select(select) => {
                    values.insert(
                        select.id.clone(),
                        T::from(self.string_value(&select.id, &select.value)),
                    );
                }
                Field::Checkbox(checkbox) => {
                    values.insert(
                        checkbox.id.clone(),
                        T::from(self.bool_value(&checkbox.id, checkbox.checked)),
                    );
                }
            }
        }
        values
    }
}

/// Replace one selection map with the specs' choices, dropping entries the tree no longer has.
fn reconcile_selection(
    state: &mut HashMap<String, Option<String>>,
    specs: &HashMap<String, Option<String>>,
) {
    for (id, selected) in specs {
        match selected {
            Some(selected) => {
                state.insert(id.clone(), Some(selected.clone()));
            }
            None => {
                state.remove(id);
            }
        }
    }
    state.retain(|id, _| specs.contains_key(id));
}

impl Render for PluginView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mono = crate::terminal_view::mono_font_family(cx);
        let body = match &self.error {
            Some(error) => self.render_error(error),
            None => self.render_node(&self.node, "root", window, cx, &mono),
        };
        let root = div()
            .id(self.element_id("root", "view", ""))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .text_size(px(theme::UI_SIZE))
            .text_color(color(theme::text()))
            .track_focus(&self.focus)
            .child(body);
        if self.embedded {
            // The sidebar is the panel: the view takes its own height inside it.
            root.w_full().px(px(10.0)).pb(px(8.0)).into_any_element()
        } else {
            root.size_full()
                .p(px(16.0))
                .rounded(px(theme::PANEL_RADIUS))
                .bg(color(theme::content()))
                .into_any_element()
        }
    }
}
