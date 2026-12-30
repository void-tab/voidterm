//! The declarative, host-rendered plugin UI.
//!
//! Plugins describe a view tree; the host owns layout, theme, focus, scrolling, and accessibility.
//! No HTML, CSS, scripts, or raw GPUI. Views are validated before rendering so an untrusted plugin
//! cannot exhaust memory or panic the renderer.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A flex container.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Container {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justify: Option<Justify>,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub scroll: bool,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grid {
    pub columns: u8,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Section {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub title: String,
    pub children: Vec<Node>,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub collapsible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListView {
    pub id: String,
    pub items: Vec<ListItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListItem {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Tone>,
    /// The mark the host draws before the row, like the space rows in the sidebar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<RowMark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<RowAction>,
}

/// The mark a row carries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RowMark {
    /// The shape the host draws.
    pub shape: MarkShape,
    /// The slug the host hashes into a swatch color, the way a space's name picks its
    /// color. Two rows with the same slug share a color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swatch: Option<String>,
}

/// The shapes a row's mark takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkShape {
    /// A filled circle.
    Circle,
    /// A filled squircle.
    Square,
    /// A rounded triangle.
    Triangle,
    /// The rounded pentagon that marks a remote.
    Pentagon,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RowAction {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<ButtonVariant>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableView {
    pub id: String,
    pub columns: Vec<TableColumn>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableColumn {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<Align>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormView {
    pub id: String,
    pub fields: Vec<Field>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Field {
    Input(InputField),
    Select(SelectField),
    Checkbox(CheckboxField),
    Textarea(TextareaField),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputField {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<InputKind>,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectField {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub value: String,
    pub options: Vec<SelectOption>,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckboxField {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub checked: bool,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextareaField {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ButtonNode {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<ButtonVariant>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabsView {
    pub id: String,
    pub tabs: Vec<TabView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabView {
    pub id: String,
    pub label: String,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BadgeNode {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressNode {
    pub value: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogNode {
    pub id: String,
    pub lines: Vec<String>,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub follow: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalNode {
    pub terminal: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyValueNode {
    pub items: Vec<KeyValueItem>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyValueItem {
    pub key: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub mono: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmptyNode {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Box<Node>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_label: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Justify {
    Start,
    Center,
    End,
    Between,
    Around,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    Neutral,
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Danger,
    Ghost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputKind {
    Text,
    Password,
    Number,
    Path,
}

/// One node in a plugin view.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Node {
    Column(Container),
    Row(Container),
    Grid(Grid),
    Heading {
        text: String,
        level: u8,
    },
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<Tone>,
        #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
        mono: bool,
    },
    Markdown {
        text: String,
    },
    Code {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
    },
    Divider,
    Spacer,
    Section(Section),
    List(ListView),
    Table(TableView),
    Form(FormView),
    Button(ButtonNode),
    Tabs(TabsView),
    Badge(BadgeNode),
    Progress(ProgressNode),
    Log(LogNode),
    Terminal(TerminalNode),
    KeyValue(KeyValueNode),
    Empty(EmptyNode),
}

/// A UI event sent from the host to the plugin that owns the pane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum ViewEvent {
    Button {
        pane: String,
        element: String,
    },
    Input {
        pane: String,
        element: String,
        value: String,
    },
    Select {
        pane: String,
        element: String,
        value: String,
    },
    Checkbox {
        pane: String,
        element: String,
        checked: bool,
    },
    ListSelect {
        pane: String,
        element: String,
        item: String,
    },
    ListAction {
        pane: String,
        element: String,
        item: String,
        action: String,
    },
    TableSelect {
        pane: String,
        element: String,
        row: usize,
        column: String,
    },
    FormSubmit {
        pane: String,
        form: String,
        values: BTreeMap<String, Value>,
    },
    TabSelect {
        pane: String,
        element: String,
        tab: String,
    },
}

/// Validation limits enforced before a view reaches the renderer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewLimits {
    pub max_depth: usize,
    pub max_nodes: usize,
    pub max_string_bytes: usize,
    pub max_total_bytes: usize,
    pub max_id_bytes: usize,
}

impl Default for ViewLimits {
    fn default() -> Self {
        Self {
            max_depth: 64,
            max_nodes: 10_000,
            max_string_bytes: 256 * 1024,
            max_total_bytes: 8 * 1024 * 1024,
            max_id_bytes: 128,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ViewError {
    #[error("view nesting exceeds {0} levels")]
    TooDeep(usize),
    #[error("view has more than {0} nodes")]
    TooManyNodes(usize),
    #[error("view string exceeds {limit} bytes")]
    StringTooLong { limit: usize },
    #[error("view exceeds {limit} bytes in total")]
    TooLarge { limit: usize },
    #[error("duplicate element id `{0}`")]
    DuplicateId(String),
    #[error("element id is empty")]
    EmptyId,
    #[error("element id `{id}` exceeds {limit} bytes")]
    IdTooLong { id: String, limit: usize },
    #[error("element id `{0}` contains a control character")]
    IdControl(String),
    #[error("heading level {0} is outside 1..=4")]
    InvalidHeading(u8),
    #[error("grid columns {0} is outside 1..=12")]
    InvalidGrid(u8),
    #[error("table row {row} has {actual} cells; {expected} columns declared")]
    InvalidTable {
        row: usize,
        actual: usize,
        expected: usize,
    },
    #[error("table column width {0} is zero")]
    InvalidColumnWidth(u16),
    #[error("selected/active value `{0}` does not match an item")]
    UnknownSelection(String),
    #[error("progress value {0} is outside its range")]
    InvalidProgress(f32),
    #[error("terminal id is empty")]
    EmptyTerminal,
}

#[derive(Default)]
struct State {
    nodes: usize,
    total: usize,
    ids: HashSet<String>,
}

/// Validate a view with the default limits.
pub fn validate_view(view: &Node) -> Result<(), ViewError> {
    validate_with(view, ViewLimits::default())
}

/// Validate a view with explicit limits.
pub fn validate_with(view: &Node, limits: ViewLimits) -> Result<(), ViewError> {
    let mut state = State::default();
    walk(view, 0, &mut state, &limits)
}

fn check_string(text: &str, state: &mut State, limits: &ViewLimits) -> Result<(), ViewError> {
    if text.len() > limits.max_string_bytes {
        return Err(ViewError::StringTooLong {
            limit: limits.max_string_bytes,
        });
    }
    state.total = state.total.saturating_add(text.len());
    if state.total > limits.max_total_bytes {
        return Err(ViewError::TooLarge {
            limit: limits.max_total_bytes,
        });
    }
    Ok(())
}

fn check_optional(
    text: &Option<String>,
    state: &mut State,
    limits: &ViewLimits,
) -> Result<(), ViewError> {
    if let Some(text) = text {
        check_string(text, state, limits)?;
    }
    Ok(())
}

fn check_id(id: &str, state: &mut State, limits: &ViewLimits) -> Result<(), ViewError> {
    if id.is_empty() {
        return Err(ViewError::EmptyId);
    }
    if id.len() > limits.max_id_bytes {
        return Err(ViewError::IdTooLong {
            id: id.to_owned(),
            limit: limits.max_id_bytes,
        });
    }
    if id.chars().any(char::is_control) {
        return Err(ViewError::IdControl(id.to_owned()));
    }
    check_string(id, state, limits)?;
    if !state.ids.insert(id.to_owned()) {
        return Err(ViewError::DuplicateId(id.to_owned()));
    }
    Ok(())
}

fn walk(
    node: &Node,
    depth: usize,
    state: &mut State,
    limits: &ViewLimits,
) -> Result<(), ViewError> {
    if depth > limits.max_depth {
        return Err(ViewError::TooDeep(limits.max_depth));
    }
    state.nodes = state.nodes.saturating_add(1);
    if state.nodes > limits.max_nodes {
        return Err(ViewError::TooManyNodes(limits.max_nodes));
    }
    match node {
        Node::Column(container) | Node::Row(container) => {
            for child in &container.children {
                walk(child, depth + 1, state, limits)?;
            }
        }
        Node::Grid(grid) => {
            if !(1..=12).contains(&grid.columns) {
                return Err(ViewError::InvalidGrid(grid.columns));
            }
            for child in &grid.children {
                walk(child, depth + 1, state, limits)?;
            }
        }
        Node::Heading { text, level } => {
            if !(1..=4).contains(level) {
                return Err(ViewError::InvalidHeading(*level));
            }
            check_string(text, state, limits)?;
        }
        Node::Text { text, .. } => check_string(text, state, limits)?,
        Node::Markdown { text } => check_string(text, state, limits)?,
        Node::Code { text, language } => {
            check_string(text, state, limits)?;
            check_optional(language, state, limits)?;
        }
        Node::Divider | Node::Spacer => {}
        Node::Section(section) => {
            if let Some(id) = &section.id {
                check_id(id, state, limits)?;
            }
            check_string(&section.title, state, limits)?;
            for child in &section.children {
                walk(child, depth + 1, state, limits)?;
            }
        }
        Node::List(list) => {
            check_id(&list.id, state, limits)?;
            let mut item_ids = HashSet::new();
            for item in &list.items {
                check_id(&item.id, state, limits)?;
                item_ids.insert(item.id.as_str());
                check_string(&item.title, state, limits)?;
                check_optional(&item.subtitle, state, limits)?;
                check_optional(&item.icon, state, limits)?;
                check_optional(&item.badge, state, limits)?;
                for action in &item.actions {
                    check_id(&action.id, state, limits)?;
                    check_string(&action.label, state, limits)?;
                    check_optional(&action.icon, state, limits)?;
                }
            }
            if let Some(selected) = &list.selected {
                check_string(selected, state, limits)?;
                if !item_ids.contains(selected.as_str()) {
                    return Err(ViewError::UnknownSelection(selected.clone()));
                }
            }
        }
        Node::Table(table) => {
            check_id(&table.id, state, limits)?;
            for column in &table.columns {
                check_id(&column.id, state, limits)?;
                check_string(&column.title, state, limits)?;
                if column.width == Some(0) {
                    return Err(ViewError::InvalidColumnWidth(0));
                }
            }
            for (index, row) in table.rows.iter().enumerate() {
                if row.len() != table.columns.len() {
                    return Err(ViewError::InvalidTable {
                        row: index,
                        actual: row.len(),
                        expected: table.columns.len(),
                    });
                }
                for cell in row {
                    check_string(cell, state, limits)?;
                }
            }
        }
        Node::Form(form) => {
            check_id(&form.id, state, limits)?;
            if let Some(submit) = &form.submit {
                check_string(submit, state, limits)?;
            }
            for field in &form.fields {
                match field {
                    Field::Input(input) => {
                        check_id(&input.id, state, limits)?;
                        check_optional(&input.label, state, limits)?;
                        check_string(&input.value, state, limits)?;
                        check_optional(&input.placeholder, state, limits)?;
                    }
                    Field::Select(select) => {
                        check_id(&select.id, state, limits)?;
                        check_optional(&select.label, state, limits)?;
                        check_string(&select.value, state, limits)?;
                        let mut values = HashSet::new();
                        for option in &select.options {
                            check_string(&option.value, state, limits)?;
                            check_string(&option.label, state, limits)?;
                            values.insert(option.value.as_str());
                        }
                        if !values.contains(select.value.as_str()) {
                            return Err(ViewError::UnknownSelection(select.value.clone()));
                        }
                    }
                    Field::Checkbox(checkbox) => {
                        check_id(&checkbox.id, state, limits)?;
                        check_string(&checkbox.label, state, limits)?;
                    }
                    Field::Textarea(textarea) => {
                        check_id(&textarea.id, state, limits)?;
                        check_optional(&textarea.label, state, limits)?;
                        check_string(&textarea.value, state, limits)?;
                        check_optional(&textarea.placeholder, state, limits)?;
                    }
                }
            }
        }
        Node::Button(button) => {
            check_id(&button.id, state, limits)?;
            check_string(&button.label, state, limits)?;
            check_optional(&button.icon, state, limits)?;
        }
        Node::Tabs(tabs) => {
            check_id(&tabs.id, state, limits)?;
            let mut tab_ids = HashSet::new();
            for tab in &tabs.tabs {
                check_id(&tab.id, state, limits)?;
                tab_ids.insert(tab.id.as_str());
                check_string(&tab.label, state, limits)?;
                for child in &tab.children {
                    walk(child, depth + 1, state, limits)?;
                }
            }
            if let Some(active) = &tabs.active {
                check_string(active, state, limits)?;
                if !tab_ids.contains(active.as_str()) {
                    return Err(ViewError::UnknownSelection(active.clone()));
                }
            }
        }
        Node::Badge(badge) => check_string(&badge.text, state, limits)?,
        Node::Progress(progress) => {
            let max = progress.max.unwrap_or(1.0);
            if !progress.value.is_finite()
                || !max.is_finite()
                || max <= 0.0
                || progress.value < 0.0
                || progress.value > max
            {
                return Err(ViewError::InvalidProgress(progress.value));
            }
            check_optional(&progress.label, state, limits)?;
        }
        Node::Log(log) => {
            check_id(&log.id, state, limits)?;
            for line in &log.lines {
                check_string(line, state, limits)?;
            }
        }
        Node::Terminal(terminal) => {
            if terminal.terminal.trim().is_empty() {
                return Err(ViewError::EmptyTerminal);
            }
            check_string(&terminal.terminal, state, limits)?;
        }
        Node::KeyValue(key_value) => {
            for item in &key_value.items {
                check_string(&item.key, state, limits)?;
                check_string(&item.value, state, limits)?;
            }
        }
        Node::Empty(empty) => {
            check_string(&empty.title, state, limits)?;
            check_optional(&empty.description, state, limits)?;
            check_optional(&empty.action_label, state, limits)?;
            if let Some(action) = &empty.action {
                walk(action, depth + 1, state, limits)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Node {
        Node::Column(Container {
            gap: Some(10.0),
            align: None,
            justify: None,
            scroll: false,
            children: vec![
                Node::Heading {
                    text: "Listeners".to_owned(),
                    level: 2,
                },
                Node::List(ListView {
                    id: "listeners".to_owned(),
                    items: vec![ListItem {
                        id: "l1".to_owned(),
                        title: "0.0.0.0:4444".to_owned(),
                        subtitle: Some("2 connections".to_owned()),
                        icon: Some("radio".to_owned()),
                        badge: Some("listening".to_owned()),
                        status: Some(Tone::Success),
                        mark: None,
                        actions: vec![RowAction {
                            id: "stop".to_owned(),
                            label: "Stop".to_owned(),
                            icon: None,
                            variant: Some(ButtonVariant::Danger),
                        }],
                    }],
                    selected: Some("l1".to_owned()),
                }),
                Node::Button(ButtonNode {
                    id: "new".to_owned(),
                    label: "New listener".to_owned(),
                    variant: Some(ButtonVariant::Primary),
                    icon: None,
                    disabled: false,
                }),
            ],
        })
    }

    #[test]
    fn round_trips_the_sample() {
        let json = serde_json::to_value(sample()).expect("serialize");
        assert_eq!(json["type"], "column");
        assert_eq!(json["children"][1]["type"], "list");
        assert_eq!(json["children"][1]["selected"], "l1");
        let parsed: Node = serde_json::from_value(json).expect("deserialize");
        validate_view(&parsed).expect("valid");
    }

    #[test]
    fn rejects_duplicate_ids() {
        let view = Node::Column(Container {
            gap: None,
            align: None,
            justify: None,
            scroll: false,
            children: vec![
                Node::Button(ButtonNode {
                    id: "same".to_owned(),
                    label: "One".to_owned(),
                    variant: None,
                    icon: None,
                    disabled: false,
                }),
                Node::Button(ButtonNode {
                    id: "same".to_owned(),
                    label: "Two".to_owned(),
                    variant: None,
                    icon: None,
                    disabled: false,
                }),
            ],
        });
        assert!(matches!(
            validate_view(&view),
            Err(ViewError::DuplicateId(id)) if id == "same"
        ));
    }

    #[test]
    fn rejects_deep_views() {
        let mut view = Node::Spacer;
        for _ in 0..70 {
            view = Node::Column(Container {
                gap: None,
                align: None,
                justify: None,
                scroll: false,
                children: vec![view],
            });
        }
        assert!(matches!(validate_view(&view), Err(ViewError::TooDeep(_))));
    }

    #[test]
    fn rejects_oversized_strings() {
        let limits = ViewLimits {
            max_string_bytes: 4,
            ..ViewLimits::default()
        };
        let view = Node::Text {
            text: "too long".to_owned(),
            tone: None,
            mono: false,
        };
        assert!(matches!(
            validate_with(&view, limits),
            Err(ViewError::StringTooLong { .. })
        ));
    }

    #[test]
    fn rejects_mismatched_table_rows() {
        let view = Node::Table(TableView {
            id: "t".to_owned(),
            columns: vec![TableColumn {
                id: "a".to_owned(),
                title: "A".to_owned(),
                width: None,
                align: None,
            }],
            rows: vec![vec!["a".to_owned(), "b".to_owned()]],
        });
        assert!(matches!(
            validate_view(&view),
            Err(ViewError::InvalidTable { .. })
        ));
    }

    #[test]
    fn rejects_unknown_list_selection() {
        let view = Node::List(ListView {
            id: "l".to_owned(),
            items: vec![],
            selected: Some("missing".to_owned()),
        });
        assert!(matches!(
            validate_view(&view),
            Err(ViewError::UnknownSelection(_))
        ));
    }

    #[test]
    fn rejects_bad_progress() {
        let view = Node::Progress(ProgressNode {
            value: 2.0,
            max: Some(1.0),
            label: None,
        });
        assert!(matches!(
            validate_view(&view),
            Err(ViewError::InvalidProgress(_))
        ));
    }

    #[test]
    fn events_round_trip() {
        let event = ViewEvent::FormSubmit {
            pane: "p1".to_owned(),
            form: "new-listener".to_owned(),
            values: BTreeMap::from([("bind".to_owned(), Value::String("0.0.0.0:4444".to_owned()))]),
        };
        let json = serde_json::to_value(&event).expect("serialize");
        assert_eq!(json["kind"], "form_submit");
        assert_eq!(json["form"], "new-listener");
        let parsed: ViewEvent = serde_json::from_value(json).expect("deserialize");
        assert_eq!(parsed, event);
    }
}
