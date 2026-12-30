//! One variable: what it is, what the settings page shows for it, and whether it fits.

use plugin::variables::{VariableError, VariableKind, VariableValue};

/// One variable: what it is, and what it holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Variable {
    /// The name the variable is known by.
    pub name: String,
    /// The kind of value it holds.
    pub kind: VariableKind,
    /// The values the user may pick from. Empty means any value of the kind.
    pub options: Vec<String>,
    /// The plugin that declared the variable, when one did.
    pub owner: Option<String>,
    /// The name the settings page shows.
    pub label: Option<String>,
    /// The line the settings page explains the variable with.
    pub description: Option<String>,
    /// The value the variable holds.
    pub value: VariableValue,
}

impl Variable {
    /// The name the settings page shows: the plugin's label, or the variable's name.
    pub fn title(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }

    /// The line the settings page explains the variable with.
    pub fn note(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Whether the variable is edited by typing its value.
    ///
    /// A variable that offers a list is picked from that list, and a yes-or-no variable
    /// is switched on and off.
    pub fn takes_text(&self) -> bool {
        self.options.is_empty() && !matches!(self.kind, VariableKind::Boolean)
    }
}

/// Check that a value fits the variable it is written to.
pub(super) fn check_value(variable: &Variable, value: &VariableValue) -> Result<(), VariableError> {
    if variable.options.is_empty() {
        return Ok(());
    }
    let text = value.to_text();
    if text.is_empty() || variable.options.iter().any(|option| option == &text) {
        return Ok(());
    }
    Err(VariableError::NotAnOption {
        name: variable.name.clone(),
        value: text,
    })
}
