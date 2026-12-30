//! The plugin contribution contract.
//!
//! A plugin registers commands, menu items, sidebar sections and items, status items, pane types,
//! and settings pages. Every contribution carries stable string IDs so the host, the command
//! palette, keybindings, and the plugin registry route through one namespace. The host validates
//! a contribution before it becomes visible; plugin commands must live below `<plugin-id>.`.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::manifest::PluginId;
use crate::view::{self, Tone, ViewError};

/// Maximum bytes in a command ID or a contribution ID.
pub const MAX_ID_BYTES: usize = 128;

/// Menu order bounds; contributions outside the range are rejected.
pub const MENU_ORDER_MIN: i32 = -1000;
pub const MENU_ORDER_MAX: i32 = 1000;

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn is_allowed_id_char(character: char) -> bool {
    character.is_ascii_lowercase()
        || character.is_ascii_digit()
        || matches!(character, '.' | '_' | ':' | '-')
}

/// An error from [`CommandId::new`].
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CommandIdError {
    #[error("command id is empty")]
    Empty,
    #[error("command id is {0} bytes; the limit is 128")]
    TooLong(usize),
    #[error("command id contains a control character")]
    Control,
    #[error("command id contains whitespace")]
    Whitespace,
    #[error("command id contains invalid character `{0}`")]
    InvalidChar(char),
}

/// A stable command ID.
///
/// Core commands use `core.*`; plugin commands must use `<plugin-id>.*` and are checked with
/// [`CommandId::is_in_namespace`]. IDs are lowercase ASCII with digits and `.`, `_`, `:`, `-`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CommandId(String);

impl CommandId {
    pub fn new(value: impl Into<String>) -> Result<Self, CommandIdError> {
        let value = value.into();
        if value.is_empty() {
            return Err(CommandIdError::Empty);
        }
        if value.len() > MAX_ID_BYTES {
            return Err(CommandIdError::TooLong(value.len()));
        }
        for character in value.chars() {
            if character.is_control() {
                return Err(CommandIdError::Control);
            }
            if character.is_whitespace() {
                return Err(CommandIdError::Whitespace);
            }
            if !is_allowed_id_char(character) {
                return Err(CommandIdError::InvalidChar(character));
            }
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this command belongs to `plugin_id`'s namespace (`<plugin_id>.<rest>`).
    pub fn is_in_namespace(&self, plugin_id: impl AsRef<str>) -> bool {
        let Some(rest) = self.0.strip_prefix(plugin_id.as_ref()) else {
            return false;
        };
        rest.starts_with('.') && rest.len() > 1
    }
}

impl fmt::Display for CommandId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl AsRef<str> for CommandId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Serialize for CommandId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for CommandId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

/// A command a plugin offers to the palette, menus, and keybindings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandContribution {
    pub id: CommandId,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub default_keys: Vec<String>,
}

/// Where a menu contribution appears.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MenuTarget {
    Global,
    SidebarSpace,
    SidebarSection,
    Tab,
    TerminalPane,
    Document,
    Status,
}

/// An open terminal attached to the invoking context.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalContext {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<String>,
}

/// The pointer position and surface that opened a context menu.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuContext {
    pub target: MenuTarget,
    pub x: f32,
    pub y: f32,
}

/// The context passed to a command handler.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_space: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<TerminalContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu: Option<MenuContext>,
    #[serde(default)]
    pub args: Value,
}

/// A JSON predicate over a [`CommandContext`].
///
/// The supported subset is `selection` and `terminal` booleans, `space`, `tab`, `project`, and
/// `wire` string equality, and the combinators `all` (array), `any` (array), and `not` (object).
/// Several keys in one object are ANDed. Unknown predicates do not match.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Predicate(pub Value);

impl Predicate {
    pub fn matches(&self, context: &CommandContext) -> bool {
        predicate_matches(&self.0, context)
    }
}

fn predicate_matches(value: &Value, context: &CommandContext) -> bool {
    let Value::Object(entries) = value else {
        return false;
    };
    entries.iter().all(|(name, value)| match name.as_str() {
        "selection" => expect_bool(
            value,
            context
                .terminal
                .as_ref()
                .and_then(|terminal| terminal.selection.as_ref())
                .is_some(),
        ),
        "terminal" => expect_bool(value, context.terminal.is_some()),
        "space" => expect_string(value, context.active_space.as_deref()),
        "tab" => expect_string(value, context.active_tab.as_deref()),
        "project" => expect_string(value, context.project.as_deref()),
        "wire" => expect_string(value, context.args.get("wire").and_then(Value::as_str)),
        "all" => value
            .as_array()
            .is_some_and(|items| items.iter().all(|item| predicate_matches(item, context))),
        "any" => value
            .as_array()
            .is_some_and(|items| items.iter().any(|item| predicate_matches(item, context))),
        "not" => value.is_object() && !predicate_matches(value, context),
        _ => false,
    })
}

fn expect_bool(value: &Value, actual: bool) -> bool {
    value.as_bool().is_some_and(|expected| expected == actual)
}

fn expect_string(value: &Value, actual: Option<&str>) -> bool {
    let Some(expected) = value.as_str() else {
        return false;
    };
    actual == Some(expected)
}

/// A context-menu entry added to a target surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuContribution {
    pub id: String,
    pub target: MenuTarget,
    pub command: CommandId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub group: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub order: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<Predicate>,
}

/// A sidebar section contributed by a plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarSection {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub order: i32,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub collapsible: bool,
}

/// A sidebar item button or menu action.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarAction {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub command: CommandId,
}

/// A sidebar entry inside a section.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarItem {
    pub id: String,
    pub section: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<Tone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<SidebarAction>,
}

/// The status bar slot an item occupies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusAlign {
    #[default]
    Left,
    Right,
}

/// A status bar item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusItem {
    pub id: String,
    #[serde(default)]
    pub align: StatusAlign,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandId>,
}

/// A pane type a plugin can open.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneType {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub singleton: bool,
    /// A command the host offers as a `+` next to the pane's title.
    ///
    /// The command runs in the plugin, which answers by repainting the pane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub add_command: Option<CommandId>,
}

/// A settings page rendered by the host from a view tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPage {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub view: crate::view::Node,
}

/// Anything a plugin registers with the host.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Contribution {
    Command(CommandContribution),
    Menu(MenuContribution),
    SidebarSection(SidebarSection),
    SidebarItem(SidebarItem),
    StatusItem(StatusItem),
    PaneType(PaneType),
    SettingsPage(SettingsPage),
}

/// A rejected contribution.
#[derive(Debug, thiserror::Error)]
pub enum ContributionError {
    #[error("{kind} id is empty")]
    EmptyId { kind: &'static str },
    #[error("{kind} id `{id}` is {len} bytes; the limit is 128")]
    IdTooLong {
        kind: &'static str,
        id: String,
        len: usize,
    },
    #[error("{kind} id `{id}` must start with a lowercase letter or digit")]
    IdStart { kind: &'static str, id: String },
    #[error("{kind} id `{id}` contains a control character")]
    IdControl { kind: &'static str, id: String },
    #[error("{kind} id `{id}` contains whitespace")]
    IdWhitespace { kind: &'static str, id: String },
    #[error("{kind} id `{id}` contains invalid character `{character}`")]
    IdInvalidChar {
        kind: &'static str,
        id: String,
        character: char,
    },
    #[error("{kind} `{id}` has an empty title")]
    EmptyTitle { kind: &'static str, id: String },
    #[error("menu item `{id}` has an empty label")]
    EmptyMenuLabel { id: String },
    #[error("menu item `{id}` has an empty group")]
    EmptyMenuGroup { id: String },
    #[error("sidebar action `{id}` has an empty label")]
    EmptyActionLabel { id: String },
    #[error("status item `{id}` has empty text")]
    EmptyStatusText { id: String },
    #[error("menu item `{id}` has order {order}, outside -1000..=1000")]
    MenuOrderOutOfRange { id: String, order: i32 },
    #[error("command `{command}` has an unsafe default key `{key}`: {reason}")]
    InvalidDefaultKey {
        command: String,
        key: String,
        reason: &'static str,
    },
    #[error("command `{command}` is outside plugin `{plugin}` namespace")]
    CommandOutsideNamespace { command: String, plugin: String },
    #[error("command `{command}` is invalid: {source}")]
    InvalidCommandId {
        command: String,
        #[source]
        source: CommandIdError,
    },
    #[error("settings page `{id}` has an invalid view: {source}")]
    InvalidView {
        id: String,
        #[source]
        source: ViewError,
    },
}

impl Contribution {
    /// Validate the contribution for `plugin`.
    pub fn validate(&self, plugin: &PluginId) -> Result<(), ContributionError> {
        match self {
            Self::Command(command) => validate_command(command, plugin),
            Self::Menu(menu) => validate_menu(menu, plugin),
            Self::SidebarSection(section) => validate_sidebar_section(section),
            Self::SidebarItem(item) => validate_sidebar_item(item, plugin),
            Self::StatusItem(item) => validate_status_item(item, plugin),
            Self::PaneType(pane) => validate_pane_type(pane, plugin),
            Self::SettingsPage(page) => validate_settings_page(page),
        }
    }
}

fn validate_command(
    command: &CommandContribution,
    plugin: &PluginId,
) -> Result<(), ContributionError> {
    validate_command_namespace(&command.id, plugin)?;
    check_title("command", command.id.as_ref(), &command.title)?;
    for key in &command.default_keys {
        validate_default_key(key).map_err(|reason| ContributionError::InvalidDefaultKey {
            command: command.id.to_string(),
            key: key.clone(),
            reason,
        })?;
    }
    Ok(())
}

/// Validate one plugin-supplied key chord.
///
/// A plugin key must contain an explicit non-shift modifier (Ctrl, Alt, or the platform
/// modifier) and a key token, so a plugin cannot bind bare printable keys globally and
/// intercept terminal or editor input.
pub fn validate_default_key(raw: &str) -> Result<(), &'static str> {
    let chord = raw.trim();
    if chord.is_empty() {
        return Err("empty key chord");
    }
    if chord
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err("key chord contains whitespace or a control character");
    }
    let mut has_modifier = false;
    let mut has_key = false;
    for part in chord.split(['+', '-']) {
        let part = part.trim().to_ascii_lowercase();
        if part.is_empty() {
            return Err("malformed key chord");
        }
        match part.as_str() {
            "ctrl" | "control" | "alt" | "option" | "cmd" | "meta" | "super" | "platform"
            | "secondary" | "win" | "command" => has_modifier = true,
            "shift" => {}
            _ => has_key = true,
        }
    }
    if !has_modifier {
        return Err("key chord needs Ctrl, Alt, or the platform modifier");
    }
    if !has_key {
        return Err("key chord has no key");
    }
    Ok(())
}

fn validate_menu(menu: &MenuContribution, plugin: &PluginId) -> Result<(), ContributionError> {
    validate_id("menu", &menu.id)?;
    validate_command_namespace(&menu.command, plugin)?;
    if menu.label.as_deref().is_some_and(str::is_empty) {
        return Err(ContributionError::EmptyMenuLabel {
            id: menu.id.clone(),
        });
    }
    if menu.group.is_empty() {
        return Err(ContributionError::EmptyMenuGroup {
            id: menu.id.clone(),
        });
    }
    if !(MENU_ORDER_MIN..=MENU_ORDER_MAX).contains(&menu.order) {
        return Err(ContributionError::MenuOrderOutOfRange {
            id: menu.id.clone(),
            order: menu.order,
        });
    }
    Ok(())
}

fn validate_sidebar_section(section: &SidebarSection) -> Result<(), ContributionError> {
    validate_id("sidebar section", &section.id)?;
    check_title("sidebar section", &section.id, &section.title)
}

fn validate_sidebar_item(item: &SidebarItem, plugin: &PluginId) -> Result<(), ContributionError> {
    validate_id("sidebar item", &item.id)?;
    validate_id("sidebar section", &item.section)?;
    check_title("sidebar item", &item.id, &item.title)?;
    if let Some(command) = &item.command {
        validate_command_namespace(command, plugin)?;
    }
    for action in &item.actions {
        validate_id("sidebar action", &action.id)?;
        if action.label.is_empty() {
            return Err(ContributionError::EmptyActionLabel {
                id: action.id.clone(),
            });
        }
        validate_command_namespace(&action.command, plugin)?;
    }
    Ok(())
}

fn validate_status_item(item: &StatusItem, plugin: &PluginId) -> Result<(), ContributionError> {
    validate_id("status item", &item.id)?;
    if item.text.is_empty() {
        return Err(ContributionError::EmptyStatusText {
            id: item.id.clone(),
        });
    }
    if let Some(command) = &item.command {
        validate_command_namespace(command, plugin)?;
    }
    Ok(())
}

fn validate_pane_type(pane: &PaneType, plugin: &PluginId) -> Result<(), ContributionError> {
    validate_id("pane type", &pane.id)?;
    check_title("pane type", &pane.id, &pane.title)?;
    if let Some(command) = &pane.add_command {
        validate_command_namespace(command, plugin)?;
    }
    Ok(())
}

fn validate_settings_page(page: &SettingsPage) -> Result<(), ContributionError> {
    validate_id("settings page", &page.id)?;
    check_title("settings page", &page.id, &page.title)?;
    view::validate_view(&page.view).map_err(|source| ContributionError::InvalidView {
        id: page.id.clone(),
        source,
    })
}

fn validate_command_namespace(
    command: &CommandId,
    plugin: &PluginId,
) -> Result<(), ContributionError> {
    if command.is_in_namespace(plugin.as_str()) {
        Ok(())
    } else {
        Err(ContributionError::CommandOutsideNamespace {
            command: command.to_string(),
            plugin: plugin.to_string(),
        })
    }
}

fn check_title(kind: &'static str, id: &str, title: &str) -> Result<(), ContributionError> {
    if title.is_empty() {
        return Err(ContributionError::EmptyTitle {
            kind,
            id: id.to_owned(),
        });
    }
    Ok(())
}

fn validate_id(kind: &'static str, id: &str) -> Result<(), ContributionError> {
    if id.is_empty() {
        return Err(ContributionError::EmptyId { kind });
    }
    if id.len() > MAX_ID_BYTES {
        return Err(ContributionError::IdTooLong {
            kind,
            id: id.to_owned(),
            len: id.len(),
        });
    }
    let mut characters = id.chars();
    let Some(first) = characters.next() else {
        return Err(ContributionError::EmptyId { kind });
    };
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return Err(ContributionError::IdStart {
            kind,
            id: id.to_owned(),
        });
    }
    for character in id.chars() {
        if character.is_control() {
            return Err(ContributionError::IdControl {
                kind,
                id: id.to_owned(),
            });
        }
        if character.is_whitespace() {
            return Err(ContributionError::IdWhitespace {
                kind,
                id: id.to_owned(),
            });
        }
        if !is_allowed_id_char(character) {
            return Err(ContributionError::IdInvalidChar {
                kind,
                id: id.to_owned(),
                character,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Node;

    fn plugin() -> PluginId {
        PluginId::new("dev.voidterm.pentest").expect("plugin id")
    }

    fn command() -> CommandId {
        CommandId::new("dev.voidterm.pentest.listen").expect("command id")
    }

    #[test]
    fn command_id_accepts_valid_ids() {
        assert_eq!(command().as_str(), "dev.voidterm.pentest.listen");
        assert!(CommandId::new("core:tab.close").is_ok());
        assert!(CommandId::new("a_b-c.d").is_ok());
    }

    #[test]
    fn command_id_rejects_invalid_ids() {
        assert_eq!(CommandId::new(""), Err(CommandIdError::Empty));
        assert!(matches!(
            CommandId::new("a".repeat(MAX_ID_BYTES + 1)),
            Err(CommandIdError::TooLong(_))
        ));
        assert_eq!(
            CommandId::new("Core.Tab"),
            Err(CommandIdError::InvalidChar('C'))
        );
        assert_eq!(CommandId::new("core tab"), Err(CommandIdError::Whitespace));
        assert_eq!(CommandId::new("core\ttab"), Err(CommandIdError::Control));
        assert_eq!(
            CommandId::new("core/tab"),
            Err(CommandIdError::InvalidChar('/'))
        );
    }

    #[test]
    fn command_id_serde_validates() {
        let encoded = serde_json::to_string(&command()).expect("serialize");
        assert_eq!(encoded, "\"dev.voidterm.pentest.listen\"");
        let decoded: CommandId = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded, command());
        assert!(serde_json::from_str::<CommandId>("\"\"").is_err());
        assert!(serde_json::from_str::<CommandId>("\"Bad\"").is_err());
    }

    #[test]
    fn command_namespace_is_enforced() {
        assert!(command().is_in_namespace("dev.voidterm.pentest"));
        assert!(command().is_in_namespace("dev.voidterm"));
        assert!(!command().is_in_namespace("dev.voidterm.pentestx"));
        let bare = CommandId::new("dev.voidterm.pentest").expect("command id");
        assert!(!bare.is_in_namespace("dev.voidterm.pentest"));
    }

    fn context() -> CommandContext {
        CommandContext {
            project: Some("acme".to_owned()),
            active_space: Some("enumeration".to_owned()),
            active_tab: Some("t2".to_owned()),
            terminal: Some(TerminalContext {
                id: "s1".to_owned(),
                selection: Some("id".to_owned()),
            }),
            menu: Some(MenuContext {
                target: MenuTarget::TerminalPane,
                x: 10.0,
                y: 20.0,
            }),
            args: serde_json::json!({ "wire": "cooked" }),
        }
    }

    #[test]
    fn predicate_matches_leaf_conditions() {
        let context = context();
        assert!(Predicate(serde_json::json!({ "selection": true })).matches(&context));
        assert!(Predicate(serde_json::json!({ "terminal": true })).matches(&context));
        assert!(Predicate(serde_json::json!({ "space": "enumeration" })).matches(&context));
        assert!(Predicate(serde_json::json!({ "tab": "t2" })).matches(&context));
        assert!(Predicate(serde_json::json!({ "project": "acme" })).matches(&context));
        assert!(Predicate(serde_json::json!({ "wire": "cooked" })).matches(&context));

        assert!(!Predicate(serde_json::json!({ "space": "other" })).matches(&context));
        assert!(!Predicate(serde_json::json!({ "selection": false })).matches(&context));
        assert!(!Predicate(serde_json::json!({ "wire": "raw" })).matches(&context));
        assert!(!Predicate(serde_json::json!({ "terminal": "yes" })).matches(&context));
    }

    #[test]
    fn predicate_combines_and_rejects_unknown() {
        let context = context();
        let combined = Predicate(serde_json::json!({
            "all": [
                { "terminal": true },
                { "any": [{ "space": "other" }, { "tab": "t2" }] },
                { "not": { "project": "other" } }
            ]
        }));
        assert!(combined.matches(&context));

        let failing = Predicate(serde_json::json!({
            "all": [{ "terminal": true }, { "project": "other" }]
        }));
        assert!(!failing.matches(&context));

        assert!(!Predicate(serde_json::json!({ "bogus": true })).matches(&context));
        assert!(!Predicate(serde_json::json!({ "all": "nope" })).matches(&context));
        assert!(!Predicate(serde_json::json!("terminal")).matches(&context));
    }

    #[test]
    fn sidebar_contributions_validate() {
        let section = SidebarSection {
            id: "pentest".to_owned(),
            title: "Pentest".to_owned(),
            icon: Some("shield".to_owned()),
            order: 10,
            collapsible: true,
        };
        assert!(
            Contribution::SidebarSection(section.clone())
                .validate(&plugin())
                .is_ok()
        );

        let empty = SidebarSection {
            id: String::new(),
            ..section.clone()
        };
        assert!(matches!(
            Contribution::SidebarSection(empty).validate(&plugin()),
            Err(ContributionError::EmptyId { .. })
        ));

        let bad_start = SidebarSection {
            id: "-pentest".to_owned(),
            ..section.clone()
        };
        assert!(matches!(
            Contribution::SidebarSection(bad_start).validate(&plugin()),
            Err(ContributionError::IdStart { .. })
        ));

        let item = SidebarItem {
            id: "listeners".to_owned(),
            section: "pentest".to_owned(),
            title: "Listeners".to_owned(),
            subtitle: None,
            icon: None,
            badge: Some("2".to_owned()),
            status: Some(Tone::Success),
            command: Some(command()),
            actions: vec![SidebarAction {
                id: "stop".to_owned(),
                label: "Stop".to_owned(),
                icon: None,
                command: command(),
            }],
        };
        assert!(
            Contribution::SidebarItem(item.clone())
                .validate(&plugin())
                .is_ok()
        );

        let empty_action = SidebarItem {
            actions: vec![SidebarAction {
                id: "stop".to_owned(),
                label: String::new(),
                icon: None,
                command: command(),
            }],
            ..item
        };
        assert!(matches!(
            Contribution::SidebarItem(empty_action).validate(&plugin()),
            Err(ContributionError::EmptyActionLabel { .. })
        ));
    }

    fn menu() -> MenuContribution {
        MenuContribution {
            id: "menu.listen".to_owned(),
            target: MenuTarget::TerminalPane,
            command: command(),
            label: Some("Start listener".to_owned()),
            icon: None,
            group: "plugin".to_owned(),
            order: 5,
            when: Some(Predicate(serde_json::json!({ "terminal": true }))),
        }
    }

    #[test]
    fn menu_contributions_validate() {
        assert!(Contribution::Menu(menu()).validate(&plugin()).is_ok());

        let bad_order = MenuContribution {
            order: MENU_ORDER_MAX + 1,
            ..menu()
        };
        assert!(matches!(
            Contribution::Menu(bad_order).validate(&plugin()),
            Err(ContributionError::MenuOrderOutOfRange { .. })
        ));

        let empty_group = MenuContribution {
            group: String::new(),
            ..menu()
        };
        assert!(matches!(
            Contribution::Menu(empty_group).validate(&plugin()),
            Err(ContributionError::EmptyMenuGroup { .. })
        ));

        let foreign = MenuContribution {
            command: CommandId::new("other.plugin.listen").expect("command id"),
            ..menu()
        };
        assert!(matches!(
            Contribution::Menu(foreign).validate(&plugin()),
            Err(ContributionError::CommandOutsideNamespace { .. })
        ));

        let empty_label = MenuContribution {
            label: Some(String::new()),
            ..menu()
        };
        assert!(matches!(
            Contribution::Menu(empty_label).validate(&plugin()),
            Err(ContributionError::EmptyMenuLabel { .. })
        ));
    }

    #[test]
    fn command_contributions_validate() {
        let contribution = CommandContribution {
            id: command(),
            title: "Start listener".to_owned(),
            description: Some("Opens a listener".to_owned()),
            category: Some("Pentest".to_owned()),
            icon: None,
            default_keys: vec!["ctrl+shift+l".to_owned()],
        };
        assert!(
            Contribution::Command(contribution.clone())
                .validate(&plugin())
                .is_ok()
        );

        let empty_title = CommandContribution {
            title: String::new(),
            ..contribution.clone()
        };
        assert!(matches!(
            Contribution::Command(empty_title).validate(&plugin()),
            Err(ContributionError::EmptyTitle { .. })
        ));

        for key in ["a", "enter", " ", "shift+a", "shift+1", "ctrl+", "a+b"] {
            let unsafe_key = CommandContribution {
                default_keys: vec![key.to_owned()],
                ..contribution.clone()
            };
            assert!(
                matches!(
                    Contribution::Command(unsafe_key).validate(&plugin()),
                    Err(ContributionError::InvalidDefaultKey { .. })
                ),
                "unsafe key accepted: {key:?}"
            );
        }
        for key in ["ctrl+shift+l", "alt+space", "cmd+k", "ctrl+a"] {
            let safe_key = CommandContribution {
                default_keys: vec![key.to_owned()],
                ..contribution.clone()
            };
            assert!(
                Contribution::Command(safe_key).validate(&plugin()).is_ok(),
                "safe key rejected: {key:?}"
            );
        }
    }

    #[test]
    fn settings_page_view_is_validated() {
        let page = SettingsPage {
            id: "settings".to_owned(),
            title: "Pentest settings".to_owned(),
            icon: None,
            view: Node::Heading {
                text: "Pentest".to_owned(),
                level: 9,
            },
        };
        assert!(matches!(
            Contribution::SettingsPage(page).validate(&plugin()),
            Err(ContributionError::InvalidView { .. })
        ));

        let valid = SettingsPage {
            id: "settings".to_owned(),
            title: "Pentest settings".to_owned(),
            icon: None,
            view: Node::Divider,
        };
        assert!(
            Contribution::SettingsPage(valid)
                .validate(&plugin())
                .is_ok()
        );
    }
}
