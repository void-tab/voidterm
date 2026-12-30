//! Declared capabilities and filesystem scope expansion.
//!
//! A capability gates a host API call. It is not an OS sandbox: the plugin process still runs as
//! the user. The approval dialog and audit log are the v1 boundary.

use std::{
    io,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// The terminal access a plugin requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TerminalCapability {
    Read,
    Write,
    Subscribe,
}

/// `terminal = ["read", "write", "subscribe"]` in the manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TerminalCapabilities(pub Vec<TerminalCapability>);

impl TerminalCapabilities {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, capability: TerminalCapability) -> bool {
        self.0.contains(&capability)
    }
}

/// Filesystem roots a future sandbox will enforce. Direct file I/O is not gated in v1.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesystemCapabilities {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read: Vec<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub write: Vec<PathBuf>,
}

impl FilesystemCapabilities {
    pub fn is_empty(&self) -> bool {
        self.read.is_empty() && self.write.is_empty()
    }
}

/// The complete capability set declared in `plugin.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    #[serde(default, skip_serializing_if = "TerminalCapabilities::is_empty")]
    pub terminal: TerminalCapabilities,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub listeners: bool,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub transfers: bool,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub process: bool,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub network: bool,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub http: bool,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub tools: bool,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub notes: bool,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub clipboard: bool,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub storage: bool,
    #[serde(default, skip_serializing_if = "crate::serde_helpers::is_false")]
    pub variables: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filesystem: Option<FilesystemCapabilities>,
    /// Event names the plugin may subscribe to. An empty list grants no event subscriptions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<String>,
}

/// One capability, for checks, approval UI, and audit records.
///
/// The declaration order is the canonical order: a grant, an approval, and an audit record
/// all name capabilities the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    TerminalRead,
    TerminalWrite,
    TerminalSubscribe,
    Listeners,
    Transfers,
    Process,
    Network,
    Http,
    Tools,
    Notes,
    Clipboard,
    Storage,
    Variables,
    Events,
    FilesystemRead,
    FilesystemWrite,
}

/// Every capability, in the canonical order.
const ALL: [Capability; 16] = [
    Capability::TerminalRead,
    Capability::TerminalWrite,
    Capability::TerminalSubscribe,
    Capability::Listeners,
    Capability::Transfers,
    Capability::Process,
    Capability::Network,
    Capability::Http,
    Capability::Tools,
    Capability::Notes,
    Capability::Clipboard,
    Capability::Storage,
    Capability::Variables,
    Capability::Events,
    Capability::FilesystemRead,
    Capability::FilesystemWrite,
];

impl Capability {
    /// Stable identifier used in audit records and error payloads.
    pub fn id(self) -> &'static str {
        match self {
            Self::TerminalRead => "terminal.read",
            Self::TerminalWrite => "terminal.write",
            Self::TerminalSubscribe => "terminal.subscribe",
            Self::Listeners => "listeners",
            Self::Transfers => "transfers",
            Self::Process => "process",
            Self::Network => "network",
            Self::Http => "http",
            Self::Tools => "tools",
            Self::Notes => "notes",
            Self::Clipboard => "clipboard",
            Self::Storage => "storage",
            Self::Variables => "variables",
            Self::Events => "events",
            Self::FilesystemRead => "filesystem.read",
            Self::FilesystemWrite => "filesystem.write",
        }
    }

    /// Plain-language meaning for the approval dialog.
    pub fn description(self) -> &'static str {
        match self {
            Self::TerminalRead => "see terminal contents, cwd, title, and selections",
            Self::TerminalWrite => "type into terminals and create sessions",
            Self::TerminalSubscribe => "receive live terminal output and command events",
            Self::Listeners => "open listeners and manage accepted connections",
            Self::Transfers => "upload and download files through a session",
            Self::Process => "run local programs as your user",
            Self::Network => "make outbound network requests",
            Self::Http => "serve files over HTTP on a local bind",
            Self::Tools => "download and manage manifest-declared tools",
            Self::Notes => "write findings and notes into project Markdown",
            Self::Clipboard => "read or replace the clipboard",
            Self::Storage => "persist plugin state",
            Self::Variables => "read and write the project's variables",
            Self::Events => "subscribe to lifecycle and terminal events",
            Self::FilesystemRead => "read from declared filesystem roots (future sandbox)",
            Self::FilesystemWrite => "write to declared filesystem roots (future sandbox)",
        }
    }

    /// The capability with this stable id, if there is one.
    pub fn from_id(id: &str) -> Option<Capability> {
        ALL.into_iter().find(|capability| capability.id() == id)
    }
}

/// The capabilities a user granted to a plugin: a subset of what the plugin declared.
///
/// The grant names capabilities by their stable id (`terminal.read`), the id the audit log
/// and the JSON-RPC denial use, so one capability has one name in every record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapabilityGrant {
    granted: Vec<Capability>,
}

impl CapabilityGrant {
    /// A grant of exactly these capabilities, in the canonical order.
    pub fn new(capabilities: impl IntoIterator<Item = Capability>) -> Self {
        let mut granted: Vec<Capability> = capabilities.into_iter().collect();
        granted.sort();
        granted.dedup();
        Self { granted }
    }

    /// A grant of every capability `capabilities` declares.
    pub fn all(capabilities: &Capabilities) -> Self {
        Self::new(capabilities.requested())
    }

    /// The granted capabilities, in the canonical order.
    pub fn capabilities(&self) -> &[Capability] {
        &self.granted
    }

    /// Is `capability` granted?
    pub fn contains(&self, capability: Capability) -> bool {
        self.granted.contains(&capability)
    }

    /// Does the grant allow nothing at all?
    pub fn is_empty(&self) -> bool {
        self.granted.is_empty()
    }

    /// The stable ids of the granted capabilities, in the canonical order.
    pub fn ids(&self) -> Vec<&'static str> {
        let mut ids = Vec::new();
        for capability in &self.granted {
            ids.push(capability.id());
        }
        ids
    }

    /// Does the grant allow this terminal access?
    fn allows_terminal(&self, capability: TerminalCapability) -> bool {
        match capability {
            TerminalCapability::Read => self.contains(Capability::TerminalRead),
            TerminalCapability::Write => self.contains(Capability::TerminalWrite),
            TerminalCapability::Subscribe => self.contains(Capability::TerminalSubscribe),
        }
    }
}

impl Serialize for CapabilityGrant {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.ids().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CapabilityGrant {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let ids = Vec::<String>::deserialize(deserializer)?;
        let mut granted = Vec::with_capacity(ids.len());
        for id in ids {
            let capability = Capability::from_id(&id).ok_or_else(|| {
                <D::Error as serde::de::Error>::custom(format!("unknown capability `{id}`"))
            })?;
            granted.push(capability);
        }
        Ok(Self::new(granted))
    }
}

/// A denied host API call.
#[derive(Clone, Debug, thiserror::Error)]
#[error("plugin lacks capability `{capability}`")]
pub struct CapabilityDenied {
    pub capability: &'static str,
}

impl Capabilities {
    /// Does the set grant `capability`?
    pub fn allows(&self, capability: Capability) -> bool {
        match capability {
            Capability::TerminalRead => self.terminal.contains(TerminalCapability::Read),
            Capability::TerminalWrite => self.terminal.contains(TerminalCapability::Write),
            Capability::TerminalSubscribe => self.terminal.contains(TerminalCapability::Subscribe),
            Capability::Listeners => self.listeners,
            Capability::Transfers => self.transfers,
            Capability::Process => self.process,
            Capability::Network => self.network,
            Capability::Http => self.http,
            Capability::Tools => self.tools,
            Capability::Notes => self.notes,
            Capability::Clipboard => self.clipboard,
            Capability::Storage => self.storage,
            Capability::Variables => self.variables,
            Capability::Events => !self.events.is_empty(),
            Capability::FilesystemRead => self
                .filesystem
                .as_ref()
                .is_some_and(|filesystem| !filesystem.read.is_empty()),
            Capability::FilesystemWrite => self
                .filesystem
                .as_ref()
                .is_some_and(|filesystem| !filesystem.write.is_empty()),
        }
    }

    /// Require a capability, or return the denial used in the JSON-RPC error.
    pub fn require(&self, capability: Capability) -> Result<(), CapabilityDenied> {
        if self.allows(capability) {
            Ok(())
        } else {
            Err(CapabilityDenied {
                capability: capability.id(),
            })
        }
    }

    /// Does the set grant every one of `capabilities`?
    pub fn allows_all(&self, capabilities: &[Capability]) -> bool {
        for capability in capabilities {
            if !self.allows(*capability) {
                return false;
            }
        }
        true
    }

    /// The effective grant: the declared capabilities the user granted.
    ///
    /// A grant narrows a declaration, it never widens one: a capability the plugin did
    /// not declare stays denied. A declared scope — the event names, the filesystem roots
    /// — survives only when the capability covering it is granted.
    pub fn granted(&self, grant: &CapabilityGrant) -> Capabilities {
        Capabilities {
            terminal: self.granted_terminal(grant),
            listeners: self.listeners && grant.contains(Capability::Listeners),
            transfers: self.transfers && grant.contains(Capability::Transfers),
            process: self.process && grant.contains(Capability::Process),
            network: self.network && grant.contains(Capability::Network),
            http: self.http && grant.contains(Capability::Http),
            tools: self.tools && grant.contains(Capability::Tools),
            notes: self.notes && grant.contains(Capability::Notes),
            clipboard: self.clipboard && grant.contains(Capability::Clipboard),
            storage: self.storage && grant.contains(Capability::Storage),
            variables: self.variables && grant.contains(Capability::Variables),
            filesystem: self.granted_filesystem(grant),
            events: self.granted_events(grant),
        }
    }

    /// The terminal access the grant keeps.
    fn granted_terminal(&self, grant: &CapabilityGrant) -> TerminalCapabilities {
        let mut terminal = Vec::new();
        for capability in &self.terminal.0 {
            if grant.allows_terminal(*capability) {
                terminal.push(*capability);
            }
        }
        TerminalCapabilities(terminal)
    }

    /// The filesystem roots the grant keeps.
    fn granted_filesystem(&self, grant: &CapabilityGrant) -> Option<FilesystemCapabilities> {
        let scope = self.filesystem.as_ref()?;
        let read = if grant.contains(Capability::FilesystemRead) {
            scope.read.clone()
        } else {
            Vec::new()
        };
        let write = if grant.contains(Capability::FilesystemWrite) {
            scope.write.clone()
        } else {
            Vec::new()
        };
        if read.is_empty() && write.is_empty() {
            return None;
        }
        Some(FilesystemCapabilities { read, write })
    }

    /// The event names the grant keeps.
    fn granted_events(&self, grant: &CapabilityGrant) -> Vec<String> {
        if grant.contains(Capability::Events) {
            self.events.clone()
        } else {
            Vec::new()
        }
    }

    /// Every granted capability, in a stable order, for approval and audit.
    pub fn requested(&self) -> Vec<Capability> {
        ALL.into_iter()
            .filter(|capability| self.allows(*capability))
            .collect()
    }
}

/// The roots used to expand `${project}`, `${plugin.dir}`, `${plugin.data}`, `${tools}`, and
/// `${home}` in a filesystem scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeContext {
    pub project: Option<PathBuf>,
    pub plugin_dir: PathBuf,
    pub plugin_data: PathBuf,
    pub tools: PathBuf,
    pub home: PathBuf,
}

/// A bad filesystem scope.
#[derive(Debug, thiserror::Error)]
pub enum ScopeError {
    #[error("unknown scope variable in `{0}`")]
    UnknownVariable(String),
    #[error("scope `{0}` uses ${{project}} but no project is open")]
    NoProject(String),
    #[error("scope `{0}` must be absolute or start with a known variable")]
    Relative(String),
    #[error("scope `{0}` contains a parent-directory component")]
    ParentDir(String),
    #[error("could not resolve `{path}`: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// Expand a declared scope to an absolute path. Unknown variables and `..` are errors.
pub fn expand_scope(scope: &Path, context: &ScopeContext) -> Result<PathBuf, ScopeError> {
    let raw = scope.to_string_lossy();
    if raw.is_empty() {
        return Err(ScopeError::Relative(raw.into_owned()));
    }
    if raw.starts_with("${") {
        let (root, remainder) = match_scope(&raw, context)?;
        check_components(root, &raw)?;
        if !remainder.is_empty() && !remainder.starts_with('/') {
            return Err(ScopeError::Relative(raw.into_owned()));
        }
        let relative = remainder.trim_start_matches('/');
        check_components(Path::new(relative), &raw)?;
        return Ok(if relative.is_empty() {
            root.clone()
        } else {
            root.join(relative)
        });
    }
    let path = Path::new(raw.as_ref());
    if !path.is_absolute() {
        return Err(ScopeError::Relative(raw.into_owned()));
    }
    check_components(path, &raw)?;
    Ok(path.to_path_buf())
}

fn match_scope<'a, 'b>(
    raw: &'a str,
    context: &'b ScopeContext,
) -> Result<(&'b PathBuf, &'a str), ScopeError> {
    if let Some(remainder) = raw.strip_prefix("${project}") {
        let root = context
            .project
            .as_ref()
            .ok_or_else(|| ScopeError::NoProject(raw.to_owned()))?;
        return Ok((root, remainder));
    }
    let roots: [(&str, &PathBuf); 4] = [
        ("${plugin.dir}", &context.plugin_dir),
        ("${plugin.data}", &context.plugin_data),
        ("${tools}", &context.tools),
        ("${home}", &context.home),
    ];
    for (variable, root) in roots {
        if let Some(remainder) = raw.strip_prefix(variable) {
            return Ok((root, remainder));
        }
    }
    Err(ScopeError::UnknownVariable(raw.to_owned()))
}

fn check_components(path: &Path, raw: &str) -> Result<(), ScopeError> {
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            return Err(ScopeError::ParentDir(raw.to_owned()));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> ScopeContext {
        ScopeContext {
            project: Some(PathBuf::from("/projects/acme")),
            plugin_dir: PathBuf::from("/plugins/pentest"),
            plugin_data: PathBuf::from("/data/pentest"),
            tools: PathBuf::from("/data/tools"),
            home: PathBuf::from("/home/tester"),
        }
    }

    #[test]
    fn terminal_capabilities_parse_from_an_array() {
        let capabilities: Capabilities = toml::from_str(
            r#"terminal = ["read", "write", "subscribe"]
listeners = true"#,
        )
        .expect("parse");
        assert!(capabilities.allows(Capability::TerminalRead));
        assert!(capabilities.allows(Capability::TerminalWrite));
        assert!(capabilities.allows(Capability::TerminalSubscribe));
        assert!(capabilities.allows(Capability::Listeners));
        assert!(!capabilities.allows(Capability::Process));
    }

    #[test]
    fn the_variables_capability_is_granted_on_its_own() {
        let capabilities: Capabilities = toml::from_str("variables = true").expect("parse");
        assert!(capabilities.allows(Capability::Variables));
        assert_eq!(capabilities.requested(), vec![Capability::Variables]);
    }

    #[test]
    fn unknown_capability_is_rejected() {
        let error = toml::from_str::<Capabilities>("teleport = true").expect_err("unknown");
        assert!(error.to_string().contains("teleport"));
    }

    #[test]
    fn requested_lists_only_grants_in_order() {
        let capabilities = Capabilities {
            terminal: TerminalCapabilities(vec![TerminalCapability::Read]),
            listeners: true,
            storage: true,
            ..Capabilities::default()
        };
        assert_eq!(
            capabilities.requested(),
            vec![
                Capability::TerminalRead,
                Capability::Listeners,
                Capability::Storage
            ]
        );
    }

    #[test]
    fn a_grant_narrows_the_declaration() {
        let declared = Capabilities {
            listeners: true,
            process: true,
            ..Capabilities::default()
        };
        let granted = declared.granted(&CapabilityGrant::new([Capability::Listeners]));
        assert!(granted.allows(Capability::Listeners));
        assert!(!granted.allows(Capability::Process));
    }

    #[test]
    fn a_grant_cannot_widen_the_declaration() {
        let declared = Capabilities {
            listeners: true,
            ..Capabilities::default()
        };
        let grant = CapabilityGrant::new([Capability::Listeners, Capability::Process]);
        let granted = declared.granted(&grant);
        assert!(granted.allows(Capability::Listeners));
        assert!(!granted.allows(Capability::Process));
    }

    #[test]
    fn a_grant_keeps_the_declared_scope_of_a_granted_capability() {
        let scope = FilesystemCapabilities {
            read: vec![PathBuf::from("/tmp/reports")],
            ..FilesystemCapabilities::default()
        };
        let declared = Capabilities {
            filesystem: Some(scope),
            events: vec!["output.line".to_owned()],
            ..Capabilities::default()
        };
        let granted = declared.granted(&CapabilityGrant::new([Capability::Events]));
        assert_eq!(granted.events, vec!["output.line".to_owned()]);
        assert!(granted.allows(Capability::Events));
        assert!(!granted.allows(Capability::FilesystemRead));
    }

    #[test]
    fn a_grant_round_trips_through_its_stable_ids() {
        let grant = CapabilityGrant::new([Capability::TerminalRead, Capability::Process]);
        let json = serde_json::to_string(&grant).expect("serialize");
        assert_eq!(json, r#"["terminal.read","process"]"#);
        let parsed: CapabilityGrant = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed, grant);
        assert!(serde_json::from_str::<CapabilityGrant>(r#"["teleport"]"#).is_err());
    }

    #[test]
    fn expands_known_variables() {
        let context = context();
        assert_eq!(
            expand_scope(Path::new("${project}/artifacts"), &context).expect("expand"),
            PathBuf::from("/projects/acme/artifacts")
        );
        assert_eq!(
            expand_scope(Path::new("${plugin.data}/cache"), &context).expect("expand"),
            PathBuf::from("/data/pentest/cache")
        );
        assert_eq!(
            expand_scope(Path::new("${tools}"), &context).expect("expand"),
            PathBuf::from("/data/tools")
        );
    }

    #[test]
    fn rejects_unknown_variable_and_parent_dir() {
        let context = context();
        assert!(matches!(
            expand_scope(Path::new("${nope}/x"), &context),
            Err(ScopeError::UnknownVariable(_))
        ));
        assert!(matches!(
            expand_scope(Path::new("${project}/../etc"), &context),
            Err(ScopeError::ParentDir(_))
        ));
        assert!(matches!(
            expand_scope(Path::new("relative/path"), &context),
            Err(ScopeError::Relative(_))
        ));
    }
}
