use std::collections::HashMap;

use plugin::view::{Field, FormView, InputKind, Node};

/// A form value held between renders. JSON conversion happens only on submit, where the target
/// map's type comes from [`ViewEvent::FormSubmit`]; this keeps `serde_json` out of the UI crate's
/// dependency list.
#[derive(Clone, Debug)]
pub(super) enum FieldValue {
    String(String),
    Bool(bool),
}

/// State the renderer must prepare before an element exists.
#[derive(Default)]
pub(super) struct ViewSpecs {
    pub(super) inputs: HashMap<String, InputSpec>,
    pub(super) textareas: HashMap<String, TextareaSpec>,
    pub(super) logs: HashMap<String, LogSpec>,
    pub(super) values: HashMap<String, FieldValue>,
    pub(super) lists: HashMap<String, Option<String>>,
    pub(super) tabs: HashMap<String, Option<String>>,
    pub(super) sections: HashMap<String, Option<bool>>,
}

pub(super) struct InputSpec {
    pub(super) value: String,
    pub(super) placeholder: String,
    pub(super) masked: bool,
}

pub(super) struct TextareaSpec {
    pub(super) value: String,
    pub(super) placeholder: String,
    pub(super) rows: usize,
}

pub(super) struct LogSpec {
    pub(super) follow: bool,
}

pub(super) fn collect_specs(node: &Node, path: &str, specs: &mut ViewSpecs) {
    match node {
        Node::Column(container) | Node::Row(container) => {
            for (index, child) in container.children.iter().enumerate() {
                collect_specs(child, &format!("{path}.{index}"), specs);
            }
        }
        Node::Grid(grid) => {
            for (index, child) in grid.children.iter().enumerate() {
                collect_specs(child, &format!("{path}.{index}"), specs);
            }
        }
        Node::Section(section) => {
            let key = section.id.clone().unwrap_or_else(|| path.to_owned());
            specs.sections.insert(key, section.open);
            for (index, child) in section.children.iter().enumerate() {
                collect_specs(child, &format!("{path}.{index}"), specs);
            }
        }
        Node::List(list) => {
            specs.lists.insert(list.id.clone(), list.selected.clone());
        }
        Node::Form(form) => collect_form_specs(form, specs),
        Node::Tabs(tabs) => {
            specs.tabs.insert(
                tabs.id.clone(),
                tabs.active
                    .clone()
                    .or_else(|| tabs.tabs.first().map(|tab| tab.id.clone())),
            );
            for (tab_index, tab) in tabs.tabs.iter().enumerate() {
                for (child_index, child) in tab.children.iter().enumerate() {
                    collect_specs(child, &format!("{path}.t{tab_index}.{child_index}"), specs);
                }
            }
        }
        Node::Log(log) => {
            specs
                .logs
                .insert(log.id.clone(), LogSpec { follow: log.follow });
        }
        Node::Empty(empty) => {
            if let Some(action) = &empty.action {
                collect_specs(action, &format!("{path}.action"), specs);
            }
        }
        Node::KeyValue(_)
        | Node::Heading { .. }
        | Node::Text { .. }
        | Node::Markdown { .. }
        | Node::Code { .. }
        | Node::Divider
        | Node::Spacer
        | Node::Table(_)
        | Node::Button(_)
        | Node::Badge(_)
        | Node::Progress(_)
        | Node::Terminal(_) => {}
    }
}

pub(super) fn collect_form_specs(form: &FormView, specs: &mut ViewSpecs) {
    for field in &form.fields {
        match field {
            Field::Input(input) => {
                specs.inputs.insert(
                    input.id.clone(),
                    InputSpec {
                        value: input.value.clone(),
                        placeholder: input.placeholder.clone().unwrap_or_default(),
                        masked: matches!(input.kind, Some(InputKind::Password)),
                    },
                );
                specs
                    .values
                    .insert(input.id.clone(), FieldValue::String(input.value.clone()));
            }
            Field::Textarea(textarea) => {
                specs.textareas.insert(
                    textarea.id.clone(),
                    TextareaSpec {
                        value: textarea.value.clone(),
                        placeholder: textarea.placeholder.clone().unwrap_or_default(),
                        rows: textarea.rows.unwrap_or(3).max(1) as usize,
                    },
                );
                specs.values.insert(
                    textarea.id.clone(),
                    FieldValue::String(textarea.value.clone()),
                );
            }
            Field::Select(select) => {
                specs
                    .values
                    .insert(select.id.clone(), FieldValue::String(select.value.clone()));
            }
            Field::Checkbox(checkbox) => {
                specs
                    .values
                    .insert(checkbox.id.clone(), FieldValue::Bool(checkbox.checked));
            }
        }
    }
}
