//! Core-owned project variables: the kinds a value can hold and the shape a plugin
//! declares.
//!
//! Variables belong to the project, not to a plugin: the user edits them in Settings and
//! plugins read and write them through the `vars/*` methods. A plugin declares a variable
//! with a kind, and optionally with the list of values the user may pick from.

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

/// The kind of value a variable holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VariableKind {
    /// Text. The default kind.
    #[default]
    String,
    /// A whole number.
    Integer,
    /// A number with a fraction.
    Float,
    /// A yes-or-no value.
    Boolean,
}

impl VariableKind {
    /// Every kind, in the order the settings page offers them.
    pub const ALL: [Self; 4] = [Self::String, Self::Integer, Self::Float, Self::Boolean];

    /// The name a plugin writes in `type`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Integer => "integer",
            Self::Float => "float",
            Self::Boolean => "boolean",
        }
    }

    /// Read the kind a plugin named.
    ///
    /// `number` is not a kind: a plugin that wants a fraction says `float`.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "string" | "text" => Some(Self::String),
            "integer" | "int" => Some(Self::Integer),
            "float" | "double" => Some(Self::Float),
            "boolean" | "bool" => Some(Self::Boolean),
            _ => None,
        }
    }

    /// The value a variable of this kind holds before anything is set.
    pub fn empty_value(self) -> VariableValue {
        match self {
            Self::String => VariableValue::String(String::new()),
            Self::Integer => VariableValue::Integer(0),
            Self::Float => VariableValue::Float(0.0),
            Self::Boolean => VariableValue::Boolean(false),
        }
    }
}

/// A variable's value.
#[derive(Clone, Debug, PartialEq)]
pub enum VariableValue {
    /// Text.
    String(String),
    /// A whole number.
    Integer(i64),
    /// A number with a fraction.
    Float(f64),
    /// A yes-or-no value.
    Boolean(bool),
}

impl VariableValue {
    /// The kind the value fits.
    pub fn kind(&self) -> VariableKind {
        match self {
            Self::String(_) => VariableKind::String,
            Self::Integer(_) => VariableKind::Integer,
            Self::Float(_) => VariableKind::Float,
            Self::Boolean(_) => VariableKind::Boolean,
        }
    }

    /// The value as text, for an editor that shows one.
    pub fn to_text(&self) -> String {
        match self {
            Self::String(text) => text.clone(),
            Self::Integer(number) => number.to_string(),
            Self::Float(number) => number.to_string(),
            Self::Boolean(flag) => flag.to_string(),
        }
    }

    /// The value as JSON, for the plugin protocol.
    pub fn to_json(&self) -> Json {
        match self {
            Self::String(text) => Json::String(text.clone()),
            Self::Integer(number) => Json::Number((*number).into()),
            Self::Float(number) => serde_json::Number::from_f64(*number)
                .map(Json::Number)
                .unwrap_or(Json::Null),
            Self::Boolean(flag) => Json::Bool(*flag),
        }
    }

    /// Read a value of `kind` out of JSON.
    ///
    /// A whole number is read as a float when the variable is a float; a float is never
    /// read as a whole number, because the fraction would be lost.
    pub fn from_json(kind: VariableKind, value: &Json) -> Result<Self, VariableError> {
        match kind {
            VariableKind::String => match value {
                Json::String(text) => Ok(Self::String(text.clone())),
                _ => Err(VariableError::TypeMismatch {
                    expected: kind,
                    given: json_kind(value),
                }),
            },
            VariableKind::Integer => match value {
                Json::Number(number) => {
                    number
                        .as_i64()
                        .map(Self::Integer)
                        .ok_or(VariableError::TypeMismatch {
                            expected: kind,
                            given: json_kind(value),
                        })
                }
                _ => Err(VariableError::TypeMismatch {
                    expected: kind,
                    given: json_kind(value),
                }),
            },
            VariableKind::Float => match value {
                Json::Number(number) => {
                    number
                        .as_f64()
                        .map(Self::Float)
                        .ok_or(VariableError::TypeMismatch {
                            expected: kind,
                            given: json_kind(value),
                        })
                }
                _ => Err(VariableError::TypeMismatch {
                    expected: kind,
                    given: json_kind(value),
                }),
            },
            VariableKind::Boolean => match value {
                Json::Bool(flag) => Ok(Self::Boolean(*flag)),
                _ => Err(VariableError::TypeMismatch {
                    expected: kind,
                    given: json_kind(value),
                }),
            },
        }
    }

    /// The kind a JSON value fits, for a variable that does not exist yet.
    ///
    /// A whole number is an integer; a number with a fraction is a float.
    pub fn kind_of_json(value: &Json) -> Option<VariableKind> {
        match value {
            Json::String(_) => Some(VariableKind::String),
            Json::Bool(_) => Some(VariableKind::Boolean),
            Json::Number(number) if number.is_f64() => Some(VariableKind::Float),
            Json::Number(_) => Some(VariableKind::Integer),
            _ => None,
        }
    }

    /// The name of the JSON type of a value, for an error message.
    pub fn kind_name(value: &Json) -> &'static str {
        json_kind(value)
    }
}

/// The name of the JSON type of a value, for an error message.
fn json_kind(value: &Json) -> &'static str {
    match value {
        Json::Null => "null",
        Json::Bool(_) => "a boolean",
        Json::Number(number) if number.is_f64() => "a float",
        Json::Number(_) => "an integer",
        Json::String(_) => "a string",
        Json::Array(_) => "a list",
        Json::Object(_) => "an object",
    }
}

/// What a plugin declares about a variable.
///
/// The declaration says how the variable behaves: its kind, the values it may hold when
/// the user picks from a list, and the text that explains it. The value itself is not part
/// of the declaration: the user owns it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariableDeclaration {
    /// The name the variable is known by.
    pub name: String,
    /// The kind of value it holds.
    #[serde(rename = "type", alias = "kind", default)]
    pub kind: VariableKind,
    /// The values the user may pick from. Empty means any value of the kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// The name the settings page shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The line the settings page explains the variable with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl VariableDeclaration {
    /// A declaration of a variable of `kind`.
    pub fn new(name: impl Into<String>, kind: VariableKind) -> Self {
        Self {
            name: name.into(),
            kind,
            ..Self::default()
        }
    }

    /// A declaration of a variable the user picks from a list.
    pub fn with_options(
        name: impl Into<String>,
        kind: VariableKind,
        options: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        let mut declaration = Self::new(name, kind);
        declaration.options = options.into_iter().map(Into::into).collect();
        declaration
    }

    /// Check the declaration: the name has to be usable, and the options have to fit.
    pub fn validate(&self) -> Result<(), VariableError> {
        if !is_valid_name(&self.name) {
            return Err(VariableError::InvalidName(self.name.clone()));
        }
        if self.kind == VariableKind::Boolean && !self.options.is_empty() {
            return Err(VariableError::BooleanWithOptions(self.name.clone()));
        }
        Ok(())
    }
}

/// Whether a name is one a variable may carry.
///
/// A name starts with a letter or an underscore and continues with letters, digits, and
/// underscores, so it can be used in a template and in a shell.
pub fn is_valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    chars.all(|char| char.is_ascii_alphanumeric() || char == '_')
}

/// Why a variable could not be read or written.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VariableError {
    /// The name is not one a variable may carry.
    #[error("`{0}` is not a variable name")]
    InvalidName(String),
    /// The value is not of the variable's kind.
    #[error("the value is {given}, not {expected}", expected = expected.as_str())]
    TypeMismatch {
        /// The kind the variable holds.
        expected: VariableKind,
        /// What the value was.
        given: &'static str,
    },
    /// The value is not one of the options the variable offers.
    #[error("`{value}` is not one of the options")]
    NotAnOption {
        /// The name of the variable.
        name: String,
        /// The value that was refused.
        value: String,
    },
    /// A yes-or-no variable cannot offer a list.
    #[error("`{0}` is a yes-or-no variable and cannot offer a list")]
    BooleanWithOptions(String),
    /// The kind a plugin named is not one.
    #[error("`{0}` is not a variable type")]
    UnknownKind(String),
    /// The variable does not exist.
    #[error("`{0}` is not a variable")]
    UnknownVariable(String),
    /// The variables could not be read or written.
    #[error("{0}")]
    Io(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_grammar() {
        for name in ["lhost", "_x", "l_port", "a1"] {
            assert!(is_valid_name(name), "{name} should be a name");
        }
        for name in ["", "1x", "a-b", "a b", "a.b"] {
            assert!(!is_valid_name(name), "{name} should not be a name");
        }
    }

    #[test]
    fn kinds_read_from_the_names_plugins_write() {
        assert_eq!(VariableKind::parse("string"), Some(VariableKind::String));
        assert_eq!(VariableKind::parse("integer"), Some(VariableKind::Integer));
        assert_eq!(VariableKind::parse("float"), Some(VariableKind::Float));
        assert_eq!(VariableKind::parse("boolean"), Some(VariableKind::Boolean));
        assert_eq!(VariableKind::parse("number"), None);
    }

    #[test]
    fn a_declaration_reads_the_type_field() {
        let declaration: VariableDeclaration =
            serde_json::from_str(r#"{"name":"wire","type":"string","options":["cooked","raw"]}"#)
                .expect("declaration");
        assert_eq!(declaration.kind, VariableKind::String);
        assert_eq!(declaration.options, ["cooked", "raw"]);
        assert!(declaration.validate().is_ok());
    }

    #[test]
    fn a_declaration_without_a_type_is_text() {
        let declaration: VariableDeclaration =
            serde_json::from_str(r#"{"name":"lhost"}"#).expect("declaration");
        assert_eq!(declaration.kind, VariableKind::String);
    }

    #[test]
    fn a_declaration_with_a_bad_name_is_refused() {
        let declaration = VariableDeclaration::new("a-b", VariableKind::String);
        assert!(matches!(
            declaration.validate(),
            Err(VariableError::InvalidName(_))
        ));
    }

    #[test]
    fn a_yes_or_no_variable_cannot_offer_a_list() {
        let declaration =
            VariableDeclaration::with_options("flag", VariableKind::Boolean, ["yes", "no"]);
        assert!(matches!(
            declaration.validate(),
            Err(VariableError::BooleanWithOptions(_))
        ));
    }

    #[test]
    fn values_are_read_at_their_kind() {
        let text = VariableValue::from_json(VariableKind::String, &serde_json::json!("x"))
            .expect("string");
        assert_eq!(text, VariableValue::String("x".to_owned()));
        let number = VariableValue::from_json(VariableKind::Integer, &serde_json::json!(5))
            .expect("integer");
        assert_eq!(number, VariableValue::Integer(5));
        let fraction =
            VariableValue::from_json(VariableKind::Float, &serde_json::json!(5.5)).expect("float");
        assert_eq!(fraction, VariableValue::Float(5.5));
        let flag = VariableValue::from_json(VariableKind::Boolean, &serde_json::json!(true))
            .expect("boolean");
        assert_eq!(flag, VariableValue::Boolean(true));
    }

    #[test]
    fn a_float_reads_a_whole_number() {
        let value =
            VariableValue::from_json(VariableKind::Float, &serde_json::json!(5)).expect("float");
        assert_eq!(value, VariableValue::Float(5.0));
    }

    #[test]
    fn a_whole_number_refuses_a_fraction() {
        let error = VariableValue::from_json(VariableKind::Integer, &serde_json::json!(5.5))
            .expect_err("integer");
        assert!(matches!(error, VariableError::TypeMismatch { .. }));
    }

    #[test]
    fn a_value_of_the_wrong_kind_is_refused() {
        let error = VariableValue::from_json(VariableKind::Integer, &serde_json::json!("five"))
            .expect_err("integer");
        assert!(matches!(error, VariableError::TypeMismatch { .. }));
    }

    #[test]
    fn the_kind_of_a_json_value_is_guessed() {
        assert_eq!(
            VariableValue::kind_of_json(&serde_json::json!("x")),
            Some(VariableKind::String)
        );
        assert_eq!(
            VariableValue::kind_of_json(&serde_json::json!(5)),
            Some(VariableKind::Integer)
        );
        assert_eq!(
            VariableValue::kind_of_json(&serde_json::json!(5.5)),
            Some(VariableKind::Float)
        );
        assert_eq!(
            VariableValue::kind_of_json(&serde_json::json!(true)),
            Some(VariableKind::Boolean)
        );
        assert_eq!(VariableValue::kind_of_json(&serde_json::json!(null)), None);
    }
}
