//! The Variables settings page: the project's variables and the values they hold.
//!
//! The page is the user's side of the store: a variable the user made is edited here,
//! and a variable a plugin declared shows up here too, with the plugin's name on it.
//! A variable that offers a list is drawn as that list, so the user picks a value
//! instead of typing one.

use gpui_kit::base::TestSupportExt as _;
use plugin::variables::{VariableDeclaration, VariableKind, VariableValue};

use super::settings::{settings_group, settings_note, settings_page_title};
use super::*;
use crate::primitives;
use crate::variables::Variable;

/// Writes a value into a variable.
pub(super) type VariableSetAction = Rc<dyn Fn(String, VariableValue, &mut Window, &mut App)>;
/// Removes a variable.
pub(super) type VariableRemoveAction = Rc<dyn Fn(String, &mut Window, &mut App)>;
/// Adds a variable of a kind.
pub(super) type VariableAddAction = Rc<dyn Fn(String, VariableKind, &mut Window, &mut App)>;
/// Chooses the kind of the variable that is being added.
pub(super) type VariableKindAction = Rc<dyn Fn(VariableKind, &mut Window, &mut App)>;

/// The callbacks the Variables page uses.
pub(super) struct VariableActions {
    /// Writes a value into a variable.
    pub(super) set: VariableSetAction,
    /// Removes a variable.
    pub(super) remove: VariableRemoveAction,
    /// Adds a variable of a kind.
    pub(super) add: VariableAddAction,
    /// Chooses the kind of the variable that is being added.
    pub(super) kind: VariableKindAction,
}

impl Workspace {
    /// The editors of the variables that take text.
    ///
    /// An editor is made when it is missing and never rebuilt: a value the user is typing
    /// is not lost to a page that is drawn again.
    pub(super) fn sync_variable_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The variables write themselves off the window's thread.
        self.observe_variables(cx);
        let Some(panel) = self.overlays.settings_panel.as_mut() else {
            return;
        };
        for variable in panel.variables.list() {
            if panel.variable_inputs.contains_key(&variable.name) {
                continue;
            }
            if !variable.takes_text() {
                continue;
            }
            let name = variable.name.clone();
            let watched_name = name.clone();
            let value = SharedString::from(variable.value.to_text());
            let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
            let watched = input.clone();
            let subscription = cx.subscribe(&input, move |workspace, _, event: &InputEvent, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let text = watched.read(cx).value().to_string();
                workspace.set_variable_text(&watched_name, &text, cx);
            });
            panel.variable_inputs.insert(name, input);
            panel.variable_inputs_events.push(subscription);
        }
    }

    /// Write the text of an editor into the variable it edits.
    ///
    /// Text that is not of the variable's kind is refused: the value stays what it was.
    fn set_variable_text(&mut self, name: &str, text: &str, cx: &mut Context<Self>) {
        // The variables write themselves off the window's thread.
        self.observe_variables(cx);
        let Some(variable) = self.variables.get(name) else {
            return;
        };
        let value = match variable.kind {
            VariableKind::String => Some(VariableValue::String(text.to_owned())),
            VariableKind::Integer => text.trim().parse::<i64>().ok().map(VariableValue::Integer),
            VariableKind::Float => text.trim().parse::<f64>().ok().map(VariableValue::Float),
            VariableKind::Boolean => None,
        };
        let Some(value) = value else {
            return;
        };
        if let Err(error) = self.variables.set(name, value) {
            tracing::debug!(%error, "variables: the value was refused");
        }
    }

    /// Write a value into one of the project's variables.
    pub(super) fn set_variable_value(&mut self, name: &str, value: VariableValue) {
        if let Err(error) = self.variables.set(name, value) {
            tracing::debug!(%error, "variables: the value was refused");
        }
    }

    /// Remove one of the project's variables.
    pub(super) fn remove_variable(&mut self, name: &str) {
        self.variables.remove(name);
        if let Some(panel) = self.overlays.settings_panel.as_mut() {
            panel.variable_inputs.remove(name);
        }
    }

    /// Let the variables write themselves off the window's thread.
    ///
    /// The write waits for the typing to stop and then runs on the background executor: a
    /// value that takes a moment to write must not freeze the window. The last edit is
    /// written when the app quits, so nothing the user typed is lost.
    fn observe_variables(&mut self, cx: &mut Context<Self>) {
        let executor = cx.background_executor().clone();
        if !self.variables.attach_executor(executor) {
            return;
        }
        // The last edit is written before the app goes away.
        let variables = self.variables.clone();
        let quit = cx.on_app_quit(move |_workspace, cx| {
            let variables = variables.clone();
            let executor = cx.background_executor().clone();
            async move {
                let written = executor.spawn(async move { variables.flush() }).await;
                if let Err(error) = written {
                    tracing::error!(%error, "variables: could not write the file");
                }
            }
        });
        quit.detach();
    }

    /// Add a variable to the project.
    ///
    /// The name the user typed is cleared, so the next variable can be typed right away.
    pub(super) fn add_variable(
        &mut self,
        name: &str,
        kind: VariableKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The variables write themselves off the window's thread.
        self.observe_variables(cx);
        let declaration = VariableDeclaration::new(name, kind);
        let refused = if self.variables.get(name).is_some() {
            Some(SharedString::from(format!(
                "`{name}` is already a variable."
            )))
        } else {
            match self.variables.define(&declaration, None) {
                Ok(_) => None,
                Err(error) => Some(SharedString::from(error.to_string())),
            }
        };
        if let Some(error) = refused {
            if let Some(panel) = self.overlays.settings_panel.as_mut() {
                panel.variable_error = Some(error);
            }
            return;
        }
        if let Some(panel) = self.overlays.settings_panel.as_mut() {
            panel.variable_error = None;
        }
        if let Some(panel) = self.overlays.settings_panel.as_mut()
            && let Some(input) = &panel.new_variable_name
        {
            input.update(cx, |input, cx| {
                input.set_value(SharedString::from(""), window, cx)
            });
        }
        self.sync_variable_inputs(window, cx);
    }
}

/// The Variables page.
///
/// `variables` are the project's variables, `inputs` the editors of the ones that take
/// text, and `name_input` the field the name of a new variable is typed into.
pub(super) fn variables_page(
    variables: &[Variable],
    inputs: &HashMap<String, Entity<InputState>>,
    name_input: Option<Entity<InputState>>,
    new_kind: VariableKind,
    error: Option<SharedString>,
    actions: &VariableActions,
) -> Div {
    let mut groups = div().flex().flex_col().gap(px(14.0));
    // Every control carries its own id, so the counter walks the page.
    let mut ids = 0usize;

    if variables.is_empty() {
        groups = groups.child(settings_group(
            "Variables",
            None,
            div()
                .text_size(px(11.5))
                .text_color(color(theme::dim()))
                .child("No variables yet. Add one below, or let a plugin declare one."),
        ));
    } else {
        let mut rows = div().flex().flex_col();
        for (index, variable) in variables.iter().enumerate() {
            if index > 0 {
                rows = rows.child(div().h(px(1.0)).bg(color(theme::border())));
            }
            rows = rows.child(variable_row(index, variable, inputs, actions, &mut ids));
        }
        groups = groups.child(settings_group("Variables", None, rows));
    }

    groups = groups.child(add_variable_group(name_input, new_kind, error, actions));

    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(settings_page_title(
            IconName::Variable,
            "Variables",
            "The values this project keeps. Plugins read and write them.",
        ))
        .child(groups)
        .child(settings_note(
            "Values are saved as you type. A variable a plugin declared keeps its name, \
             its type, and the list of values it offers.",
        ))
}

/// One variable: its name, what it is, and the control that edits it.
fn variable_row(
    index: usize,
    variable: &Variable,
    inputs: &HashMap<String, Entity<InputState>>,
    actions: &VariableActions,
    ids: &mut usize,
) -> AnyElement {
    let control = variable_control(variable, inputs, actions, ids);

    let mut title = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color(theme::text()))
                .child(variable.title().to_owned()),
        )
        .child(kind_badge(variable.kind));
    if let Some(owner) = &variable.owner {
        title = title.child(primitives::badge(
            IconName::Puzzle,
            owner.clone(),
            theme::accent(),
        ));
    }

    let mut description = title;
    if let Some(note) = variable.note() {
        description = description.child(
            div()
                .line_height(px(17.0))
                .text_size(px(11.5))
                .text_color(color(theme::muted()))
                .child(note.to_owned()),
        );
    } else if variable.title() != variable.name {
        description = description.child(
            div()
                .font_family(crate::terminal_view::NERD_FAMILY)
                .text_size(px(11.5))
                .text_color(color(theme::muted()))
                .child(variable.name.clone()),
        );
    }

    let remove = remove_button(&variable.name, actions, ids);

    div()
        .id(("variable-row", index))
        .flex()
        .flex_row()
        .items_start()
        .justify_between()
        .gap(px(24.0))
        .py(px(10.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(description),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(control)
                .child(remove),
        )
        .test_support()
        .into_any_element()
}

/// The control that edits a variable: a field, a switch, or a list of values.
fn variable_control(
    variable: &Variable,
    inputs: &HashMap<String, Entity<InputState>>,
    actions: &VariableActions,
    ids: &mut usize,
) -> AnyElement {
    if !variable.options.is_empty() {
        return option_chips(variable, actions, ids);
    }
    match variable.kind {
        VariableKind::Boolean => boolean_switch(variable, actions, ids),
        _ => match inputs.get(&variable.name) {
            Some(input) => text_field(input),
            None => div()
                .text_size(px(11.0))
                .text_color(color(theme::dim()))
                .child("…")
                .into_any_element(),
        },
    }
}

/// A text field for a variable.
fn text_field(input: &Entity<InputState>) -> AnyElement {
    primitives::input_frame()
        .w(px(220.0))
        .child(
            div().flex_1().min_w_0().h_full().child(
                Input::new(input)
                    .appearance(false)
                    .bordered(false)
                    .h_full()
                    .text_size(px(theme::UI_SIZE)),
            ),
        )
        .into_any_element()
}

/// The values a variable offers, as a row of chips.
fn option_chips(variable: &Variable, actions: &VariableActions, ids: &mut usize) -> AnyElement {
    let chosen = variable.value.to_text();
    let mut chips = div().flex().flex_row().flex_wrap().gap(px(6.0));
    for option in variable.options.iter() {
        let selected = *option == chosen;
        let name = variable.name.clone();
        let value = option.clone();
        let set = Rc::clone(&actions.set);
        *ids += 1;
        let id = *ids;
        chips = chips.child(
            primitives::tool_button(("variable-option", id))
                .label(option.clone())
                .compact()
                .selected(selected)
                .on_click(move |_, window, cx| {
                    // The chosen value is cleared by choosing it again.
                    let value = if selected {
                        VariableValue::String(String::new())
                    } else {
                        VariableValue::String(value.clone())
                    };
                    set(name.clone(), value, window, cx);
                }),
        );
    }
    chips.into_any_element()
}

/// A yes-or-no variable, as a switch.
fn boolean_switch(variable: &Variable, actions: &VariableActions, ids: &mut usize) -> AnyElement {
    let checked = matches!(variable.value, VariableValue::Boolean(true));
    let name = variable.name.clone();
    let set = Rc::clone(&actions.set);
    *ids += 1;
    let id = *ids;
    primitives::toggle_switch(("variable-switch", id), checked)
        .on_click(move |_, window, cx| {
            set(name.clone(), VariableValue::Boolean(!checked), window, cx);
        })
        .into_any_element()
}

/// The button that removes a variable.
fn remove_button(name: &str, actions: &VariableActions, ids: &mut usize) -> AnyElement {
    let name = name.to_owned();
    let remove = Rc::clone(&actions.remove);
    *ids += 1;
    let id = *ids;
    primitives::tool_button(("variable-remove", id))
        .icon(IconName::Trash)
        .compact()
        .tooltip("Remove variable")
        .on_click(move |_, window, cx| {
            remove(name.clone(), window, cx);
        })
        .into_any_element()
}

/// The name of the kind, as a badge.
fn kind_badge(kind: VariableKind) -> Div {
    primitives::tone_badge(kind.as_str(), theme::muted())
}

/// The group that adds a variable.
fn add_variable_group(
    name_input: Option<Entity<InputState>>,
    new_kind: VariableKind,
    error: Option<SharedString>,
    actions: &VariableActions,
) -> Div {
    let mut kinds = primitives::segmented_group();
    for (index, kind) in VariableKind::ALL.into_iter().enumerate() {
        let selected = kind == new_kind;
        let set = Rc::clone(&actions.kind);
        kinds = kinds.child(
            primitives::tool_button(("variable-kind", index))
                .label(kind.as_str())
                .compact()
                .selected(selected)
                .on_click(move |_, window, cx| {
                    set(kind, window, cx);
                }),
        );
    }

    let field = match &name_input {
        Some(input) => primitives::input_frame().w(px(220.0)).child(
            div().flex_1().min_w_0().h_full().child(
                Input::new(input)
                    .appearance(false)
                    .bordered(false)
                    .h_full()
                    .text_size(px(theme::UI_SIZE)),
            ),
        ),
        None => div()
            .text_size(px(11.0))
            .text_color(color(theme::dim()))
            .child("…"),
    };

    let add = Rc::clone(&actions.add);
    let button = primitives::tool_button("variable-add")
        .label("Add")
        .primary()
        .on_click(move |_, window, cx| {
            let name = name_input
                .as_ref()
                .map(|input| input.read(cx).value().to_string())
                .unwrap_or_default();
            let name = name.trim().to_owned();
            if name.is_empty() {
                return;
            }
            add(name, new_kind, window, cx);
        });

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .line_height(px(17.0))
                .text_size(px(11.5))
                .text_color(color(theme::muted()))
                .child("A name, and the type of value it holds. Plugins may declare their own."),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(field)
                .child(kinds)
                .child(button),
        );
    if let Some(error) = error {
        body = body.child(
            div()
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
                        .text_size(px(11.5))
                        .text_color(color(theme::error()))
                        .child(error),
                ),
        );
    }

    settings_group("Add a variable", None, body)
}
