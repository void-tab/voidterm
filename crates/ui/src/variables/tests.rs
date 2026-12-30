//! The variables' tests: declaring, setting, persisting, and reloading them.

use std::fs;

use plugin::variables::{VariableDeclaration, VariableError, VariableKind, VariableValue};

use super::*;

/// A store over a temporary project.
fn store() -> (tempfile::TempDir, VariableStore) {
    let dir = tempfile::tempdir().expect("temp dir");
    fs::create_dir_all(dir.path().join(".voidterm")).expect("metadata dir");
    let store = VariableStore::open(Some(dir.path()));
    (dir, store)
}

#[test]
fn a_declared_variable_starts_empty() {
    let (_dir, store) = store();
    let declaration = VariableDeclaration::new("lhost", VariableKind::String);
    let variable = store
        .define(&declaration, Some("dev.voidterm.pentest"))
        .expect("define");
    assert_eq!(variable.kind, VariableKind::String);
    assert_eq!(variable.value, VariableValue::String(String::new()));
    assert_eq!(variable.owner.as_deref(), Some("dev.voidterm.pentest"));
}

#[test]
fn a_declared_variable_keeps_its_value() {
    let (_dir, store) = store();
    let declaration = VariableDeclaration::new("lhost", VariableKind::String);
    store.define(&declaration, None).expect("define");
    store
        .set("lhost", VariableValue::String("10.0.0.1".to_owned()))
        .expect("set");
    let variable = store.define(&declaration, None).expect("define again");
    assert_eq!(variable.value, VariableValue::String("10.0.0.1".to_owned()));
}

#[test]
fn a_new_kind_empties_the_value() {
    let (_dir, store) = store();
    store
        .define(
            &VariableDeclaration::new("rows", VariableKind::String),
            None,
        )
        .expect("define");
    store
        .set("rows", VariableValue::String("40".to_owned()))
        .expect("set");
    let variable = store
        .define(
            &VariableDeclaration::new("rows", VariableKind::Integer),
            None,
        )
        .expect("define again");
    assert_eq!(variable.value, VariableValue::Integer(0));
}

#[test]
fn options_are_kept() {
    let (_dir, store) = store();
    let declaration =
        VariableDeclaration::with_options("wire", VariableKind::String, ["cooked", "raw"]);
    let variable = store.define(&declaration, None).expect("define");
    assert_eq!(variable.options, ["cooked", "raw"]);
    store
        .set("wire", VariableValue::String("raw".to_owned()))
        .expect("set");
}

#[test]
fn a_value_outside_the_options_is_refused() {
    let (_dir, store) = store();
    let declaration =
        VariableDeclaration::with_options("wire", VariableKind::String, ["cooked", "raw"]);
    store.define(&declaration, None).expect("define");
    let error = store
        .set("wire", VariableValue::String("other".to_owned()))
        .expect_err("set");
    assert!(matches!(error, VariableError::NotAnOption { .. }));
}

#[test]
fn an_option_that_is_gone_empties_the_value() {
    let (_dir, store) = store();
    store
        .define(
            &VariableDeclaration::with_options("wire", VariableKind::String, ["cooked", "raw"]),
            None,
        )
        .expect("define");
    store
        .set("wire", VariableValue::String("raw".to_owned()))
        .expect("set");
    let variable = store
        .define(
            &VariableDeclaration::with_options("wire", VariableKind::String, ["cooked"]),
            None,
        )
        .expect("define again");
    assert_eq!(variable.value, VariableValue::String(String::new()));
}

#[test]
fn a_value_of_another_kind_is_refused() {
    let (_dir, store) = store();
    store
        .define(
            &VariableDeclaration::new("rows", VariableKind::Integer),
            None,
        )
        .expect("define");
    let error = store
        .set_json("rows", &serde_json::json!("forty"), None)
        .expect_err("set");
    assert!(matches!(error, VariableError::TypeMismatch { .. }));
}

#[test]
fn a_whole_number_is_read_as_a_float() {
    let (_dir, store) = store();
    store
        .define(
            &VariableDeclaration::new("ratio", VariableKind::Float),
            None,
        )
        .expect("define");
    let variable = store
        .set_json("ratio", &serde_json::json!(2), None)
        .expect("set");
    assert_eq!(variable.value, VariableValue::Float(2.0));
}

#[test]
fn a_new_variable_is_created_from_its_value() {
    let (_dir, store) = store();
    let variable = store
        .set_json(
            "lport",
            &serde_json::json!(4444),
            Some("dev.voidterm.pentest"),
        )
        .expect("set");
    assert_eq!(variable.kind, VariableKind::Integer);
    assert_eq!(variable.value, VariableValue::Integer(4444));
    assert_eq!(variable.owner.as_deref(), Some("dev.voidterm.pentest"));
}

#[test]
fn the_file_holds_the_variables() {
    let (dir, store) = store();
    store
        .define(
            &VariableDeclaration::new("lhost", VariableKind::String),
            None,
        )
        .expect("define");
    store
        .set("lhost", VariableValue::String("10.0.0.1".to_owned()))
        .expect("set");
    let path = dir.path().join(".voidterm").join("vars.toml");
    let text = fs::read_to_string(&path).expect("read");
    assert!(text.contains("lhost"), "{text}");
    assert!(text.contains("10.0.0.1"), "{text}");
}

#[test]
fn the_variables_come_back_when_the_project_opens() {
    let (dir, store) = store();
    store
        .define(
            &VariableDeclaration::with_options("wire", VariableKind::String, ["cooked", "raw"]),
            Some("dev.voidterm.pentest"),
        )
        .expect("define");
    store
        .set("wire", VariableValue::String("raw".to_owned()))
        .expect("set");

    let reopened = VariableStore::open(Some(dir.path()));
    let variable = reopened.get("wire").expect("wire");
    assert_eq!(variable.kind, VariableKind::String);
    assert_eq!(variable.options, ["cooked", "raw"]);
    assert_eq!(variable.value, VariableValue::String("raw".to_owned()));
    assert_eq!(variable.owner.as_deref(), Some("dev.voidterm.pentest"));
}

#[test]
fn a_variable_that_is_gone_is_gone() {
    let (_dir, store) = store();
    store
        .define(
            &VariableDeclaration::new("lhost", VariableKind::String),
            None,
        )
        .expect("define");
    assert!(store.remove("lhost"));
    assert!(!store.remove("lhost"));
    assert!(store.get("lhost").is_none());
}

#[test]
fn the_variables_are_kept_out_of_the_repository() {
    let (dir, store) = store();
    store
        .define(
            &VariableDeclaration::new("lhost", VariableKind::String),
            None,
        )
        .expect("define");
    let gitignore =
        fs::read_to_string(dir.path().join(".voidterm").join(".gitignore")).expect("gitignore");
    assert!(gitignore.contains("vars.toml"), "{gitignore}");
}

#[test]
fn a_window_without_a_project_keeps_its_variables_in_memory() {
    let store = VariableStore::open(None);
    store
        .define(
            &VariableDeclaration::new("lhost", VariableKind::String),
            None,
        )
        .expect("define");
    assert!(store.path().is_none());
    assert_eq!(store.list().len(), 1);
}
