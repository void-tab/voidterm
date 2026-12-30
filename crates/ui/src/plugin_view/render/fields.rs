//! Form and input field renderers.

use gpui_kit::component::Disableable as _;

use super::*;

impl PluginView {
    pub(super) fn render_form(
        &self,
        form: &FormView,
        path: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut children = Vec::new();
        for (index, field) in form.fields.iter().enumerate() {
            children.push(self.render_field(field, &format!("{path}.{index}"), cx));
        }

        if let Some(submit) = &form.submit {
            let weak = cx.weak_entity();
            let fields = form.fields.clone();
            let form_id = form.id.clone();
            children.push(
                div()
                    .flex()
                    .flex_row()
                    .child(
                        plugin_button(
                            self.element_id(path, "submit", &form.id),
                            Some(ButtonVariant::Primary),
                            false,
                        )
                        .label(submit.clone())
                        .on_click(move |_, window, cx| {
                            let form_id = form_id.clone();
                            let fields = fields.clone();
                            emit(weak.clone(), window, cx, move |this, cx| {
                                let values = this.collect_form_values(&fields, cx);
                                Some(ViewEvent::FormSubmit {
                                    pane: this.prefix.clone(),
                                    form: form_id.clone(),
                                    values,
                                })
                            });
                        }),
                    )
                    .into_any_element(),
            );
        }

        div()
            .id(self.element_id(path, "form", &form.id))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .children(children)
            .into_any_element()
    }

    fn render_field(&self, field: &Field, path: &str, cx: &mut Context<Self>) -> AnyElement {
        match field {
            Field::Input(input) => self.render_input(input, path),
            Field::Textarea(textarea) => self.render_textarea(textarea, path),
            Field::Select(select) => self.render_select(select, path, cx),
            Field::Checkbox(checkbox) => self.render_checkbox_field(checkbox, path, cx),
        }
    }

    fn field_shell(&self, id: &str, path: &str, label: Option<&String>) -> Stateful<Div> {
        let mut shell = div()
            .id(self.element_id(path, "field", id))
            .flex()
            .flex_col()
            .gap(px(5.0));
        if let Some(label) = label {
            shell = shell.child(
                div()
                    .id(self.element_id(path, "field-label", id))
                    .child(primitives::eyebrow(label.to_uppercase())),
            );
        }
        shell
    }

    fn render_input(&self, field: &InputField, path: &str) -> AnyElement {
        let shell = self.field_shell(&field.id, path, field.label.as_ref());
        let control: AnyElement = match self.inputs.get(&field.id) {
            Some(entity) => primitives::input_frame()
                .w_full()
                .when(field.disabled, |frame| frame.opacity(0.55))
                .child(
                    div().flex_1().min_w_0().h_full().child(
                        Input::new(entity)
                            .id(self.element_id(path, "input", &field.id))
                            .appearance(false)
                            .bordered(false)
                            .h_full()
                            .text_size(px(theme::UI_SIZE))
                            .disabled(field.disabled),
                    ),
                )
                .into_any_element(),
            None => Label::new(field.value.clone())
                .id(self.element_id(path, "field-value", &field.id))
                .text_size(px(theme::UI_SIZE))
                .text_color(color(theme::text()))
                .into_any_element(),
        };
        shell.child(control).into_any_element()
    }

    fn render_textarea(&self, field: &TextareaField, path: &str) -> AnyElement {
        let shell = self.field_shell(&field.id, path, field.label.as_ref());
        let control: AnyElement = match self.textareas.get(&field.id) {
            Some(entity) => primitives::text_area_frame()
                .w_full()
                .when(field.disabled, |frame| frame.opacity(0.55))
                .child(
                    div().flex_1().min_w_0().child(
                        Textarea::new(entity)
                            .appearance(false)
                            .bordered(false)
                            .w_full()
                            .text_size(px(theme::UI_SIZE))
                            .disabled(field.disabled),
                    ),
                )
                .into_any_element(),
            None => Label::new(field.value.clone())
                .id(self.element_id(path, "field-value", &field.id))
                .text_size(px(theme::UI_SIZE))
                .text_color(color(theme::text()))
                .into_any_element(),
        };
        shell.child(control).into_any_element()
    }

    fn render_select(&self, field: &SelectField, path: &str, cx: &mut Context<Self>) -> AnyElement {
        let shell = self.field_shell(&field.id, path, field.label.as_ref());
        let current = self.string_value(&field.id, &field.value);
        let current_label = field
            .options
            .iter()
            .find(|option| option.value == current)
            .map(|option| option.label.clone())
            .unwrap_or_else(|| current.clone());

        let weak = cx.weak_entity();
        let field_id = field.id.clone();
        let options = field.options.clone();
        let fallback = field.value.clone();
        let mut button = plugin_button(
            self.element_id(path, "select", &field.id),
            Some(ButtonVariant::Secondary),
            false,
        )
        .label(current_label)
        .trailing(
            Icon::new(IconName::ChevronDown)
                .size(px(12.0))
                .text_color(color(theme::muted())),
        )
        .disabled(field.disabled);
        if !field.disabled {
            button = button.on_click(move |_, window, cx| {
                let field_id = field_id.clone();
                emit(weak.clone(), window, cx, |this, _| {
                    let current = this.string_value(&field_id, &fallback);
                    let current_index =
                        options.iter().position(|option| option.value == current)?;
                    let next = options.get((current_index + 1) % options.len())?;
                    this.values
                        .insert(field_id.clone(), FieldValue::String(next.value.clone()));
                    Some(ViewEvent::Select {
                        pane: this.prefix.clone(),
                        element: field_id.clone(),
                        value: next.value.clone(),
                    })
                });
            });
        }

        shell
            .child(div().flex().flex_row().child(button))
            .into_any_element()
    }

    fn render_checkbox_field(
        &self,
        field: &CheckboxField,
        path: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shell = self.field_shell(&field.id, path, None);
        let checked = self.bool_value(&field.id, field.checked);
        let mut checkbox = Checkbox::new(self.element_id(path, "checkbox", &field.id))
            .checked(checked)
            .label(field.label.clone())
            .disabled(field.disabled);
        if !field.disabled {
            let weak = cx.weak_entity();
            let field_id = field.id.clone();
            checkbox = checkbox.on_change(move |next, window, cx| {
                let next = *next;
                let field_id = field_id.clone();
                emit(weak.clone(), window, cx, move |this, _| {
                    this.values.insert(field_id.clone(), FieldValue::Bool(next));
                    Some(ViewEvent::Checkbox {
                        pane: this.prefix.clone(),
                        element: field_id.clone(),
                        checked: next,
                    })
                });
            });
        }
        shell.child(checkbox).into_any_element()
    }
}
