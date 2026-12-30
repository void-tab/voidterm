//! The variables' file: the `vars.toml` format, its atomic write, and its repository ignore.

use std::{collections::BTreeMap, fs, io, path::Path};

use fsutil::{AtomicOptions, write_atomic};
use plugin::variables::{VariableError, VariableKind, VariableValue};
use tracing::warn;

use super::model::Variable;

/// The file the variables live in, inside the project's `.voidterm/` folder.
pub(super) const VARIABLES_FILE: &str = "vars.toml";
/// The file that keeps the variables out of the project's repository.
const GITIGNORE_FILE: &str = ".gitignore";

/// Read the variables from a file. A file that cannot be read leaves the store empty.
pub(super) fn read_variables(path: &Path) -> BTreeMap<String, Variable> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return BTreeMap::new(),
        Err(error) => {
            warn!(%error, path = %path.display(), "variables: could not read the file");
            return BTreeMap::new();
        }
    };
    match toml::from_str::<toml::Table>(&text) {
        Ok(table) => parse_variables(&table),
        Err(error) => {
            warn!(%error, path = %path.display(), "variables: the file could not be read");
            BTreeMap::new()
        }
    }
}

/// Read the variables out of a parsed file.
fn parse_variables(table: &toml::Table) -> BTreeMap<String, Variable> {
    let mut variables = BTreeMap::new();
    for (name, entry) in table {
        let Some(entry) = entry.as_table() else {
            continue;
        };
        let kind = entry
            .get("type")
            .and_then(toml::Value::as_str)
            .and_then(VariableKind::parse)
            .unwrap_or_default();
        let options = entry
            .get("options")
            .and_then(toml::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let value = entry
            .get("value")
            .and_then(|raw| value_from_toml(kind, raw))
            .unwrap_or_else(|| kind.empty_value());
        variables.insert(
            name.clone(),
            Variable {
                name: name.clone(),
                kind,
                options,
                owner: entry
                    .get("owner")
                    .and_then(toml::Value::as_str)
                    .map(str::to_owned),
                label: entry
                    .get("label")
                    .and_then(toml::Value::as_str)
                    .map(str::to_owned),
                description: entry
                    .get("description")
                    .and_then(toml::Value::as_str)
                    .map(str::to_owned),
                value,
            },
        );
    }
    variables
}

/// Write the variables as a file.
pub(super) fn render(variables: &BTreeMap<String, Variable>) -> String {
    let mut table = toml::map::Map::new();
    for (name, variable) in variables {
        let mut entry = toml::map::Map::new();
        entry.insert(
            "type".into(),
            toml::Value::String(variable.kind.as_str().into()),
        );
        entry.insert("value".into(), value_to_toml(&variable.value));
        if !variable.options.is_empty() {
            entry.insert(
                "options".into(),
                toml::Value::Array(
                    variable
                        .options
                        .iter()
                        .map(|option| toml::Value::String(option.clone()))
                        .collect(),
                ),
            );
        }
        if let Some(owner) = &variable.owner {
            entry.insert("owner".into(), toml::Value::String(owner.clone()));
        }
        if let Some(label) = &variable.label {
            entry.insert("label".into(), toml::Value::String(label.clone()));
        }
        if let Some(description) = &variable.description {
            entry.insert(
                "description".into(),
                toml::Value::String(description.clone()),
            );
        }
        table.insert(name.clone(), toml::Value::Table(entry));
    }
    toml::to_string(&toml::Value::Table(table)).unwrap_or_default()
}

/// A value as the file holds it.
fn value_to_toml(value: &VariableValue) -> toml::Value {
    match value {
        VariableValue::String(text) => toml::Value::String(text.clone()),
        VariableValue::Integer(number) => toml::Value::Integer(*number),
        VariableValue::Float(number) => toml::Value::Float(*number),
        VariableValue::Boolean(flag) => toml::Value::Boolean(*flag),
    }
}

/// Read a value of `kind` out of the file.
fn value_from_toml(kind: VariableKind, raw: &toml::Value) -> Option<VariableValue> {
    match kind {
        VariableKind::String => raw
            .as_str()
            .map(|text| VariableValue::String(text.to_owned())),
        VariableKind::Integer => raw.as_integer().map(VariableValue::Integer).or_else(|| {
            raw.as_float()
                .map(|number| VariableValue::Integer(number as i64))
        }),
        VariableKind::Float => raw.as_float().map(VariableValue::Float).or_else(|| {
            raw.as_integer()
                .map(|number| VariableValue::Float(number as f64))
        }),
        VariableKind::Boolean => raw.as_bool().map(VariableValue::Boolean),
    }
}

/// Write the file, so a half-written one never replaces the last good copy.
///
/// The write is atomic: the text lands in a temporary file that takes the file's place
/// in one step, so a reader never sees half a file.
pub(super) fn write_variables(path: &Path, text: &str) -> Result<(), VariableError> {
    let Some(parent) = path.parent() else {
        return Err(VariableError::Io(path.display().to_string()));
    };
    if !parent.is_dir() {
        fs::create_dir_all(parent)
            .map_err(|error| VariableError::Io(format!("{}: {error}", parent.display())))?;
    }
    // The file may hold credentials: only the user may read it.
    let options = AtomicOptions::new()
        .create_parents()
        .private_file()
        .sync_all();
    write_atomic(path, text.as_bytes(), &options)
        .map_err(|error| VariableError::Io(format!("{}: {error}", path.display())))
}

/// Keep the variables out of the project's repository.
///
/// The file may hold credentials, so it is written to `.voidterm/.gitignore` the first time
/// it is saved.
pub(super) fn exclude_from_repository(path: &Path) -> Result<(), VariableError> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    let gitignore = parent.join(GITIGNORE_FILE);
    let current = fs::read_to_string(&gitignore).unwrap_or_default();
    if current.lines().any(|line| line.trim() == VARIABLES_FILE) {
        return Ok(());
    }
    let mut text = current;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(VARIABLES_FILE);
    text.push('\n');
    fs::write(&gitignore, text)
        .map_err(|error| VariableError::Io(format!("{}: {error}", gitignore.display())))
}
