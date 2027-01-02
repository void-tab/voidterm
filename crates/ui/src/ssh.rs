//! SSH remotes: the validated remote catalog, its store, SSH config discovery, the
//! git-remote heuristic, and the commands that open SSH connections.
//!
//! Authentication, known hosts, `ProxyJump`, and every other SSH behaviour stay in the
//! system `ssh` client. Remotes come from `~/.ssh/config` and from the app's stored
//! `remotes.toml`; a stored remote whose host names a config alias without overriding
//! connection fields overrides that entry's name and visibility. A stored remote with
//! connection fields is a separate entry with a stable ULID identity.
//!
//! The model keeps connection fields as an argv array, never a shell string: stored
//! host, user, identity, proxy, and extra arguments are validated before they can reach
//! `ssh`, and options that would replace the control socket or terminal mode are refused.

use std::{
    collections::BTreeSet,
    env, fmt, fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::LazyLock,
};

use serde::{Deserialize, Serialize};

use crate::settings::data_dir;

/// The remotes file inside the app's data directory.
pub(crate) const REMOTES_FILE: &str = "remotes.toml";
/// The remote-projects file inside the app's data directory.
pub(crate) const REMOTE_PROJECTS_FILE: &str = "remote-projects.toml";
/// The version of the remotes file this build understands.
pub(crate) const REMOTES_VERSION: u32 = 1;
/// The providers whose SSH hosts are normally Git remotes rather than interactive hosts.
const GIT_PROVIDERS: &[&str] = &[
    "github.com",
    "gitlab.com",
    "bitbucket.org",
    "codeberg.org",
    "git.sr.ht",
];

/// A remote's stable local identity: `ssh-config:<alias>` for a discovered host, a ULID
/// for a stored one.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RemoteId(String);

impl RemoteId {
    /// The identity of a host discovered in `~/.ssh/config`.
    pub(crate) fn ssh_config(alias: &str) -> Self {
        Self(format!("ssh-config:{alias}"))
    }

    /// The identity of a stored remote.
    pub(crate) fn stored(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// A fresh stored remote id.
    pub(crate) fn new_stored() -> Self {
        Self(ulid::Ulid::generate().to_string())
    }

    /// The id as it is stored.
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RemoteId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Where a remote entry came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RemoteSource {
    /// A concrete `Host` alias from `~/.ssh/config`.
    SshConfig { alias: String },
    /// A user-stored remote from `remotes.toml`.
    Stored,
}

/// The SSH destination and explicit connection fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SshTarget {
    /// The destination OpenSSH receives (a config alias or a stored host).
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
    pub proxy_jump: Option<String>,
}

/// Why a discovered host is hidden by default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HiddenReason {
    /// The host looks like a Git remote.
    GitRemote,
}

impl HiddenReason {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::GitRemote => "Git remote",
        }
    }
}

/// One remote in the effective catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Remote {
    pub id: RemoteId,
    pub name: String,
    pub source: RemoteSource,
    pub ssh: SshTarget,
    /// Extra validated SSH arguments, inserted before `-S`.
    pub ssh_args: Vec<String>,
    /// Manual visibility override; `None` uses the heuristic.
    pub hidden: Option<bool>,
    /// The heuristic's reason for hiding a discovered host.
    pub hidden_reason: Option<HiddenReason>,
}

impl Remote {
    /// A discovered remote synthesized for a host, for tests and fallback lookups.
    pub(crate) fn ssh_config(alias: &str) -> Self {
        Self {
            id: RemoteId::ssh_config(alias),
            name: alias.to_owned(),
            source: RemoteSource::SshConfig {
                alias: alias.to_owned(),
            },
            ssh: SshTarget {
                host: alias.to_owned(),
                ..SshTarget::default()
            },
            ssh_args: Vec::new(),
            hidden: None,
            hidden_reason: None,
        }
    }

    /// The destination string shown and passed to OpenSSH.
    pub(crate) fn alias(&self) -> &str {
        &self.ssh.host
    }

    /// The display name.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// Whether this remote came from the stored file.
    pub(crate) fn is_stored(&self) -> bool {
        matches!(self.source, RemoteSource::Stored)
    }

    /// Whether the remote is hidden in the menu.
    pub(crate) fn is_hidden(&self) -> bool {
        self.hidden.unwrap_or(self.hidden_reason.is_some())
    }
}

/// One stored remote in `remotes.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StoredRemote {
    pub id: String,
    pub name: String,
    pub host: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_jump: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ssh_args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
}

impl StoredRemote {
    /// Validate every connection field before it can reach SSH or the store.
    pub(crate) fn validate(&self) -> Result<(), String> {
        validate_id(&self.id, "Remote id")?;
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Enter a name for the remote.".to_owned());
        }
        if name.chars().any(char::is_control) {
            return Err("The remote name contains a control character.".to_owned());
        }
        validate_host_like(&self.host, "Host")?;
        if let Some(user) = &self.user {
            validate_host_like(user, "User")?;
        }
        if let Some(port) = self.port
            && port == 0
        {
            return Err("Port must be between 1 and 65535.".to_owned());
        }
        if let Some(identity) = &self.identity_file {
            validate_path_field(identity, "Identity file")?;
        }
        if let Some(proxy) = &self.proxy_jump {
            validate_host_like(proxy, "ProxyJump")?;
        }
        validate_ssh_args(&self.ssh_args)?;
        Ok(())
    }

    /// Convert to the effective catalog representation.
    pub(crate) fn to_remote(&self) -> Remote {
        Remote {
            id: RemoteId::stored(self.id.clone()),
            name: self.name.clone(),
            source: RemoteSource::Stored,
            ssh: SshTarget {
                host: self.host.clone(),
                user: self.user.clone(),
                port: self.port,
                identity_file: self.identity_file.clone(),
                proxy_jump: self.proxy_jump.clone(),
            },
            ssh_args: self.ssh_args.clone(),
            hidden: self.hidden,
            hidden_reason: None,
        }
    }
}

/// Manual visibility overrides for `~/.ssh/config` aliases.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SshConfigOverrides {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown: Vec<String>,
}

/// The contents of `remotes.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RemotesStore {
    pub remotes: Vec<StoredRemote>,
    pub ssh_config: SshConfigOverrides,
}

#[derive(Serialize, Deserialize)]
struct RemotesFile {
    #[serde(default = "default_remotes_version")]
    version: u32,
    #[serde(default)]
    remotes: Vec<StoredRemote>,
    #[serde(default)]
    ssh_config: SshConfigOverrides,
}

fn default_remotes_version() -> u32 {
    REMOTES_VERSION
}

impl RemotesStore {
    /// Parse the store text.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let file: RemotesFile = toml::from_str(text).map_err(|error| error.to_string())?;
        if file.version != REMOTES_VERSION {
            return Err(format!(
                "unsupported remotes file version {} (expected {REMOTES_VERSION})",
                file.version
            ));
        }
        let store = Self {
            remotes: file.remotes,
            ssh_config: file.ssh_config,
        };
        store.validate()?;
        Ok(store)
    }

    /// Read the store from `path`; a missing file is an empty store.
    pub(crate) fn load_from(path: &Path) -> Result<Self, String> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("Could not read {}: {error}", path.display())),
        }
    }

    /// Validate the whole store, including duplicate ids.
    pub(crate) fn validate(&self) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        for remote in &self.remotes {
            remote.validate()?;
            if !ids.insert(remote.id.as_str()) {
                return Err(format!("Duplicate remote id {}", remote.id));
            }
        }
        for alias in self
            .ssh_config
            .hidden
            .iter()
            .chain(self.ssh_config.shown.iter())
        {
            validate_host_like(alias, "SSH config alias")?;
        }
        Ok(())
    }

    /// Validate and write the store atomically with private permissions.
    pub(crate) fn save_to(&self, path: &Path) -> Result<(), String> {
        self.validate()?;
        let file = RemotesFile {
            version: REMOTES_VERSION,
            remotes: self.remotes.clone(),
            ssh_config: self.ssh_config.clone(),
        };
        let text = toml::to_string(&file).map_err(|error| error.to_string())?;
        plugin::install::write_atomic_private(path, text.as_bytes())
            .map_err(|error| format!("Could not save {}: {error}", path.display()))
    }

    /// Find a stored remote by id.
    pub(crate) fn stored(&self, id: &RemoteId) -> Option<&StoredRemote> {
        self.remotes.iter().find(|remote| remote.id == id.as_str())
    }

    /// Insert or replace a stored remote and save.
    pub(crate) fn upsert(&mut self, remote: StoredRemote, path: &Path) -> Result<(), String> {
        remote.validate()?;
        if let Some(existing) = self
            .remotes
            .iter_mut()
            .find(|candidate| candidate.id == remote.id)
        {
            *existing = remote;
        } else {
            self.remotes.push(remote);
        }
        self.save_to(path)
    }

    /// Remove a stored remote and save.
    pub(crate) fn remove(&mut self, id: &RemoteId, path: &Path) -> Result<(), String> {
        let before = self.remotes.len();
        self.remotes.retain(|remote| remote.id != id.as_str());
        if self.remotes.len() == before {
            return Ok(());
        }
        self.save_to(path)
    }

    /// Set a discovered alias's manual visibility override and save.
    ///
    /// `hidden` meaning effective visibility: `Some(true)` hides, `Some(false)` shows,
    /// and `None` returns to the heuristic.
    pub(crate) fn set_ssh_config_hidden(
        &mut self,
        alias: &str,
        hidden: Option<bool>,
        path: &Path,
    ) -> Result<(), String> {
        validate_host_like(alias, "SSH config alias")?;
        self.ssh_config
            .hidden
            .retain(|candidate| !candidate.eq_ignore_ascii_case(alias));
        self.ssh_config
            .shown
            .retain(|candidate| !candidate.eq_ignore_ascii_case(alias));
        if let Some(hidden) = hidden {
            if hidden {
                self.ssh_config.hidden.push(alias.to_owned());
            } else {
                self.ssh_config.shown.push(alias.to_owned());
            }
        }
        self.save_to(path)
    }
}

/// One remembered remote project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct RemoteProjectRecord {
    pub id: String,
    pub remote_id: String,
    pub root: String,
    pub name: String,
    #[serde(default)]
    pub last_opened: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RemoteProjectsStore {
    pub projects: Vec<RemoteProjectRecord>,
}

#[derive(Serialize, Deserialize)]
struct RemoteProjectsFile {
    #[serde(default = "default_remotes_version")]
    version: u32,
    #[serde(default)]
    projects: Vec<RemoteProjectRecord>,
}

/// `$XDG_DATA_HOME/voidterm/remote-projects.toml`.
pub(crate) fn remote_projects_path() -> PathBuf {
    data_dir().join(REMOTE_PROJECTS_FILE)
}

impl RemoteProjectsStore {
    pub(crate) fn load_from(path: &Path) -> Result<Self, String> {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(format!("Could not read {}: {error}", path.display())),
        }
    }

    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let file: RemoteProjectsFile = toml::from_str(text).map_err(|error| error.to_string())?;
        if file.version != REMOTES_VERSION {
            return Err(format!(
                "unsupported remote-projects version {} (expected {REMOTES_VERSION})",
                file.version
            ));
        }
        for project in &file.projects {
            if project.id.trim().is_empty()
                || project.remote_id.trim().is_empty()
                || project.root.trim().is_empty()
                || project.name.trim().is_empty()
                || project
                    .root
                    .chars()
                    .chain(project.name.chars())
                    .any(char::is_control)
            {
                return Err("a remote project record is invalid".to_owned());
            }
        }
        Ok(Self {
            projects: file.projects,
        })
    }

    pub(crate) fn save_to(&self, path: &Path) -> Result<(), String> {
        let file = RemoteProjectsFile {
            version: REMOTES_VERSION,
            projects: self.projects.clone(),
        };
        let text = toml::to_string(&file).map_err(|error| error.to_string())?;
        plugin::install::write_atomic_private(path, text.as_bytes())
            .map_err(|error| format!("Could not save {}: {error}", path.display()))
    }

    /// Remember a remote folder, replacing an existing record for the same host/root.
    pub(crate) fn remember(
        &mut self,
        remote_id: &RemoteId,
        root: &str,
        name: &str,
    ) -> &RemoteProjectRecord {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_secs())
            .unwrap_or(0);
        if let Some(index) = self
            .projects
            .iter()
            .position(|project| project.remote_id == remote_id.as_str() && project.root == root)
        {
            let project = &mut self.projects[index];
            project.name = name.to_owned();
            project.last_opened = now;
            self.projects.swap(0, index);
            &self.projects[0]
        } else {
            self.projects.insert(
                0,
                RemoteProjectRecord {
                    id: ulid::Ulid::generate().to_string(),
                    remote_id: remote_id.as_str().to_owned(),
                    root: root.to_owned(),
                    name: name.to_owned(),
                    last_opened: now,
                },
            );
            &self.projects[0]
        }
    }

    /// Remove the record for one remote folder. Returns whether a record was removed.
    pub(crate) fn remove(&mut self, remote_id: &str, root: &str) -> bool {
        let before = self.projects.len();
        self.projects
            .retain(|project| !(project.remote_id == remote_id && project.root == root));
        self.projects.len() != before
    }

    /// Recent projects on one host, newest first.
    pub(crate) fn recent_for(
        &self,
        remote_id: &RemoteId,
        limit: usize,
    ) -> Vec<RemoteProjectRecord> {
        let mut matches: Vec<RemoteProjectRecord> = self
            .projects
            .iter()
            .filter(|project| project.remote_id == remote_id.as_str())
            .cloned()
            .collect();
        // Stable sort: records remembered in the same second keep most-recent-first
        // order from `remember`.
        matches.sort_by(|a, b| b.last_opened.cmp(&a.last_opened));
        matches.truncate(limit);
        matches
    }
}

/// The outcome of loading the remotes file and the SSH config.
pub(crate) struct Catalog {
    pub remotes: Vec<Remote>,
    pub store: RemotesStore,
    pub error: Option<String>,
}

/// `$XDG_DATA_HOME/voidterm/remotes.toml`.
pub(crate) fn store_path() -> PathBuf {
    data_dir().join(REMOTES_FILE)
}

/// The SSH config file the hosts come from.
pub(crate) fn config_path() -> PathBuf {
    let mut path = home_dir();
    path.push(".ssh");
    path.push("config");
    path
}

/// The user's home directory, or an empty path when the environment does not name one.
fn home_dir() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Read the store and SSH config, merge them, and return the effective catalog.
pub(crate) fn load_catalog(store_path: &Path, config_path: &Path) -> Catalog {
    let mut error = None;
    let store = match RemotesStore::load_from(store_path) {
        Ok(store) => store,
        Err(problem) => {
            error = Some(problem);
            RemotesStore::default()
        }
    };
    let config = match fs::read_to_string(config_path) {
        Ok(text) => text,
        Err(failure) if failure.kind() == io::ErrorKind::NotFound => String::new(),
        Err(failure) => {
            if error.is_none() {
                error = Some(format!(
                    "Could not read {}: {failure}",
                    config_path.display()
                ));
            }
            String::new()
        }
    };
    let remotes = build_catalog(&store, &config);
    Catalog {
        remotes,
        store,
        error,
    }
}

/// One concrete `Host` alias and the block's HostName/User values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SshConfigHost {
    pub alias: String,
    pub hostname: Option<String>,
    pub user: Option<String>,
}

/// Parse one concrete `Host` alias for the effective catalog.
pub(crate) fn parse_ssh_config(text: &str) -> Vec<SshConfigHost> {
    let mut hosts = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut hostname: Option<String> = None;
    let mut user: Option<String> = None;

    let flush = |hosts: &mut Vec<SshConfigHost>,
                 current: &mut Vec<String>,
                 hostname: &Option<String>,
                 user: &Option<String>| {
        for alias in current.drain(..) {
            hosts.push(SshConfigHost {
                alias,
                hostname: hostname.clone(),
                user: user.clone(),
            });
        }
    };

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let without_comment = trimmed
            .split_once(" #")
            .map(|(before, _)| before.trim())
            .unwrap_or(trimmed);
        let mut tokens = tokenize_config_value(without_comment);
        if tokens.len() >= 2 && tokens[1] == "=" {
            tokens.remove(1);
        }
        let Some(first) = tokens.first() else {
            continue;
        };
        let (keyword, inline_value) = match first.split_once('=') {
            Some((keyword, value)) => (keyword, Some(value.to_owned())),
            None => (first.as_str(), None),
        };
        if keyword.eq_ignore_ascii_case("host") {
            flush(&mut hosts, &mut current, &hostname, &user);
            hostname = None;
            user = None;
            let values: Vec<&str> = if let Some(inline) = inline_value.as_deref() {
                std::iter::once(inline)
                    .chain(tokens.iter().skip(1).map(String::as_str))
                    .collect()
            } else {
                tokens.iter().skip(1).map(String::as_str).collect()
            };
            for alias in values {
                let alias = unquote(alias);
                if concrete_alias(alias) {
                    current.push(alias.to_owned());
                }
            }
        } else if keyword.eq_ignore_ascii_case("match") {
            flush(&mut hosts, &mut current, &hostname, &user);
            hostname = None;
            user = None;
        } else if keyword.eq_ignore_ascii_case("hostname")
            && let Some(value) = directive_value(inline_value.as_deref(), &tokens)
        {
            hostname = Some(unquote(&value).to_owned());
        } else if keyword.eq_ignore_ascii_case("user")
            && let Some(value) = directive_value(inline_value.as_deref(), &tokens)
        {
            user = Some(unquote(&value).to_owned());
        }
    }
    flush(&mut hosts, &mut current, &hostname, &user);
    hosts
}

fn directive_value(inline: Option<&str>, tokens: &[String]) -> Option<String> {
    if let Some(inline) = inline {
        return Some(inline.to_owned());
    }
    tokens.get(1).cloned()
}

fn tokenize_config_value(line: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in line.chars() {
        match quote {
            Some(active) if ch == active => quote = None,
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            None => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn unquote(value: &str) -> &str {
    if value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')))
    {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

fn concrete_alias(alias: &str) -> bool {
    !alias.is_empty()
        && !alias.starts_with('!')
        && !alias.starts_with('-')
        && !alias.contains('*')
        && !alias.contains('?')
}

/// The heuristic that marks Git-oriented hosts.
///
/// Computed case-insensitively from the block's `User`, and from the alias and
/// `HostName` against the built-in provider list (exact or subdomain matches, plus
/// `gitlab.*` / `github.*`).
pub(crate) fn git_remote_reason(
    alias: &str,
    hostname: Option<&str>,
    user: Option<&str>,
) -> Option<HiddenReason> {
    if user.is_some_and(|user| user.eq_ignore_ascii_case("git")) {
        return Some(HiddenReason::GitRemote);
    }
    for value in std::iter::once(alias).chain(hostname) {
        let value = value.trim().to_ascii_lowercase();
        if value.is_empty() {
            continue;
        }
        if GIT_PROVIDERS
            .iter()
            .any(|provider| value == *provider || value.ends_with(&format!(".{provider}")))
        {
            return Some(HiddenReason::GitRemote);
        }
        if value.starts_with("gitlab.") || value.starts_with("github.") {
            return Some(HiddenReason::GitRemote);
        }
    }
    None
}

/// Build the effective catalog from the store and the SSH config text.
pub(crate) fn build_catalog(store: &RemotesStore, config_text: &str) -> Vec<Remote> {
    let discovered = parse_ssh_config(config_text);
    let mut consumed_stored = BTreeSet::new();
    let mut remotes = Vec::new();
    for host in discovered {
        let matching_stored = store.remotes.iter().find(|stored| {
            stored.host == host.alias
                && stored.user.is_none()
                && stored.port.is_none()
                && stored.identity_file.is_none()
                && stored.proxy_jump.is_none()
                && stored.ssh_args.is_empty()
                && stored.validate().is_ok()
        });
        let mut name = host.alias.clone();
        let mut stored_hidden = None;
        if let Some(stored) = matching_stored {
            consumed_stored.insert(stored.id.clone());
            name = stored.name.clone();
            // A stored remote overrides the discovered entry's visibility; stored
            // remotes are never auto-hidden unless the record itself says so.
            stored_hidden = Some(stored.hidden.unwrap_or(false));
        }
        let manual = if alias_in(&store.ssh_config.hidden, &host.alias) {
            Some(true)
        } else if alias_in(&store.ssh_config.shown, &host.alias) {
            Some(false)
        } else {
            stored_hidden
        };
        let reason = git_remote_reason(&host.alias, host.hostname.as_deref(), host.user.as_deref());
        remotes.push(Remote {
            id: RemoteId::ssh_config(&host.alias),
            name,
            source: RemoteSource::SshConfig {
                alias: host.alias.clone(),
            },
            ssh: SshTarget {
                host: host.alias,
                user: host.user,
                ..SshTarget::default()
            },
            ssh_args: Vec::new(),
            hidden: manual,
            hidden_reason: reason,
        });
    }
    for stored in &store.remotes {
        if consumed_stored.contains(&stored.id) || stored.validate().is_err() {
            continue;
        }
        remotes.push(stored.to_remote());
    }
    remotes
}

fn alias_in(list: &[String], alias: &str) -> bool {
    list.iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(alias))
}

fn validate_id(value: &str, label: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{label} is empty."));
    }
    if value.len() > 128 || value.chars().any(char::is_control) {
        return Err(format!("{label} is not valid."));
    }
    Ok(())
}

/// Validate a single SSH destination-like field: no leading dash, no whitespace or
/// control characters.
pub(crate) fn validate_host_like(value: &str, label: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!("{label} is required."));
    }
    if value.starts_with('-') {
        return Err(format!("{label} must not start with '-'."));
    }
    if value
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(format!(
            "{label} must not contain spaces or control characters."
        ));
    }
    Ok(())
}

fn validate_path_field(value: &str, label: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(format!("{label} must not be empty."));
    }
    if value.starts_with('-') {
        return Err(format!("{label} must not start with '-'."));
    }
    if value
        .chars()
        .any(|ch| ch.is_whitespace() || ch.is_control())
    {
        return Err(format!(
            "{label} must not contain spaces or control characters."
        ));
    }
    Ok(())
}

/// Validate extra SSH arguments, refusing options that break the control-socket or
/// terminal-mode design.
pub(crate) fn validate_ssh_args(args: &[String]) -> Result<(), String> {
    let reserved_short = ["-S", "-O", "-T", "-t", "-N"];
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        if argument.is_empty() {
            return Err("SSH arguments must not be empty.".to_owned());
        }
        if argument
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
        {
            return Err("SSH arguments must not contain spaces or control characters.".to_owned());
        }
        if reserved_short.iter().any(|reserved| {
            argument == reserved
                || (argument.starts_with(reserved) && argument.len() > reserved.len())
        }) {
            return Err(format!("SSH argument {argument} is reserved."));
        }
        if argument == "-o" {
            if let Some(option) = args.get(index + 1) {
                let key = option
                    .split(['=', ' '])
                    .next()
                    .unwrap_or(option)
                    .to_ascii_lowercase();
                if key == "controlmaster" || key == "controlpath" {
                    return Err(format!(
                        "SSH option {option} is reserved for the control socket."
                    ));
                }
                index += 1;
            } else {
                return Err("SSH argument -o needs an option.".to_owned());
            }
        } else if let Some(option) = argument.strip_prefix("-o") {
            let key = option
                .split('=')
                .next()
                .unwrap_or(option)
                .to_ascii_lowercase();
            if key == "controlmaster" || key == "controlpath" {
                return Err(format!(
                    "SSH option {argument} is reserved for the control socket."
                ));
            }
        }
        index += 1;
    }
    Ok(())
}

/// The base arguments every SSH invocation for `remote` carries, before mode flags.
pub(crate) fn ssh_option_args(remote: &Remote) -> Result<Vec<String>, String> {
    if let RemoteSource::Stored = remote.source {
        StoredRemote {
            id: remote.id.as_str().to_owned(),
            name: remote.name.clone(),
            host: remote.ssh.host.clone(),
            user: remote.ssh.user.clone(),
            port: remote.ssh.port,
            identity_file: remote.ssh.identity_file.clone(),
            proxy_jump: remote.ssh.proxy_jump.clone(),
            ssh_args: remote.ssh_args.clone(),
            hidden: remote.hidden,
        }
        .validate()?;
    }
    let mut args = Vec::new();
    if let Some(user) = &remote.ssh.user {
        args.push("-l".to_owned());
        args.push(user.clone());
    }
    if let Some(port) = remote.ssh.port {
        args.push("-p".to_owned());
        args.push(port.to_string());
    }
    if let Some(identity) = &remote.ssh.identity_file {
        args.push("-i".to_owned());
        args.push(
            crate::settings::expand_tilde(Path::new(identity))
                .to_string_lossy()
                .into_owned(),
        );
    }
    if let Some(proxy) = &remote.ssh.proxy_jump {
        args.push("-J".to_owned());
        args.push(proxy.clone());
    }
    args.extend(remote.ssh_args.iter().cloned());
    Ok(args)
}

/// The command for one direct remote terminal tab.
///
/// `first` creates the ControlMaster; after that the socket exists and later tabs only
/// open a muxed channel. `-tt` forces a remote PTY; keepalive options make a dead
/// connection visible instead of hanging.
pub(crate) fn remote_command(
    program: &str,
    remote: &Remote,
    socket: &Path,
    first: bool,
) -> Result<Command, String> {
    let mut command = Command::new(program);
    command.args(ssh_terminal_argv(remote, socket, first)?);
    Ok(command)
}

/// The argv `remote_command` passes to `ssh`, exposed for tests and callers that need to
/// inspect it.
pub(crate) fn ssh_terminal_argv(
    remote: &Remote,
    socket: &Path,
    first: bool,
) -> Result<Vec<String>, String> {
    let mut args = vec!["-tt".to_owned()];
    args.extend(ssh_option_args(remote)?);
    args.push("-S".to_owned());
    args.push(socket.to_string_lossy().into_owned());
    if first {
        args.push("-o".to_owned());
        args.push("ControlMaster=auto".to_owned());
        args.push("-o".to_owned());
        args.push("ControlPersist=600".to_owned());
    } else {
        args.push("-o".to_owned());
        args.push("ControlMaster=no".to_owned());
    }
    args.push("-o".to_owned());
    args.push("ServerAliveInterval=15".to_owned());
    args.push("-o".to_owned());
    args.push("ServerAliveCountMax=3".to_owned());
    args.push(remote.ssh.host.clone());
    Ok(args)
}

/// The control socket a remote's master uses for this app process.
///
/// The path is per process and keyed by the remote's stable id, so two stored remotes
/// sharing a host alias do not collide and a crashed process's socket is never mistaken
/// for a live one. The directory is owner-only; a failure to create it is logged and
/// left for `ssh` to report.
pub(crate) fn control_socket(id: &RemoteId) -> PathBuf {
    let base = runtime_dir();
    if let Err(error) = plugin::install::private_dir(&base) {
        tracing::warn!(%error, path = %base.display(), "ssh: could not create control directory");
    }
    control_socket_in(&base, id.as_str(), std::process::id())
}

/// A private fallback directory with an unpredictable suffix, created once per process so
/// every tab for a remote shares the same control master socket.
static FALLBACK_RUNTIME: LazyLock<PathBuf> = LazyLock::new(|| {
    env::temp_dir()
        .join(format!(
            "voidterm-{}-{}",
            std::process::id(),
            ulid::Ulid::generate()
        ))
        .join("ssh")
});

fn runtime_dir() -> PathBuf {
    match env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir).join("voidterm").join("ssh"),
        _ => FALLBACK_RUNTIME.clone(),
    }
}

fn control_socket_in(base: &Path, key: &str, pid: u32) -> PathBuf {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hash::hash(key, &mut hasher);
    let hash = std::hash::Hasher::finish(&hasher);
    base.join(format!("ssh-{pid}-{hash:016x}.sock"))
}

/// The target and socket needed to end a control master.
#[derive(Clone, Debug)]
pub(crate) struct ControlSocket {
    pub target: String,
    pub socket: PathBuf,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    #[test]
    fn parses_alias_blocks_with_hostname_and_user() {
        let config = "\
Host web-01 web-01.internal
    HostName web-01.example.test
    User kali
Host db
    HostName db.example.com
    User deploy
Host *.wild !excluded
    User ignored
Host github.com
    User git
";
        let hosts = parse_ssh_config(config);
        assert_eq!(
            hosts,
            vec![
                SshConfigHost {
                    alias: "web-01".into(),
                    hostname: Some("web-01.example.test".into()),
                    user: Some("kali".into()),
                },
                SshConfigHost {
                    alias: "web-01.internal".into(),
                    hostname: Some("web-01.example.test".into()),
                    user: Some("kali".into()),
                },
                SshConfigHost {
                    alias: "db".into(),
                    hostname: Some("db.example.com".into()),
                    user: Some("deploy".into()),
                },
                SshConfigHost {
                    alias: "github.com".into(),
                    hostname: None,
                    user: Some("git".into()),
                },
            ]
        );
    }

    #[test]
    fn git_heuristic_matches_users_providers_subdomains_and_gitlab_stars() {
        assert_eq!(
            git_remote_reason("work", Some("example.com"), Some("Git")),
            Some(HiddenReason::GitRemote)
        );
        assert_eq!(
            git_remote_reason("github.com", None, None),
            Some(HiddenReason::GitRemote)
        );
        assert_eq!(
            git_remote_reason("code", Some("gitlab.example.org"), None),
            Some(HiddenReason::GitRemote)
        );
        assert_eq!(
            git_remote_reason("gh", Some("api.github.com"), None),
            Some(HiddenReason::GitRemote)
        );
        assert_eq!(
            git_remote_reason("box", Some("build.example.com"), Some("deploy")),
            None
        );
    }

    #[test]
    fn manual_overrides_win_and_stored_remote_without_overrides_merges() {
        let config = "\
Host box
    HostName build.example.com
    User deploy
Host github.com
    User git
";
        let store = RemotesStore {
            remotes: vec![
                StoredRemote {
                    id: "01ARZ3NDEKTSV4RRFFQ69G5FAV".into(),
                    name: "Build box".into(),
                    host: "box".into(),
                    ..blank_stored()
                },
                StoredRemote {
                    id: "01ARZ3NDEKTSV4RRFFQ69G5FAW".into(),
                    name: "GitHub work".into(),
                    host: "github.com".into(),
                    user: Some("alice".into()),
                    ..blank_stored()
                },
            ],
            ssh_config: SshConfigOverrides {
                hidden: vec!["box".into()],
                shown: vec!["github.com".into()],
            },
        };
        let catalog = build_catalog(&store, config);
        assert_eq!(
            catalog.len(),
            3,
            "both non-merging entries stay in the catalog"
        );
        let box_entry = catalog
            .iter()
            .find(|remote| remote.id == RemoteId::ssh_config("box"))
            .expect("box");
        assert_eq!(box_entry.name, "Build box");
        assert_eq!(box_entry.hidden, Some(true));
        assert!(box_entry.is_hidden());
        let github = catalog
            .iter()
            .find(|remote| remote.id == RemoteId::ssh_config("github.com"))
            .expect("github");
        assert_eq!(github.hidden, Some(false));
        assert!(!github.is_hidden());
        assert_eq!(github.hidden_reason, Some(HiddenReason::GitRemote));
        assert!(
            catalog
                .iter()
                .any(|remote| remote.name == "GitHub work" && remote.is_stored())
        );
        assert!(
            catalog
                .iter()
                .any(|remote| remote.name == "Build box" && !remote.is_stored())
        );
        assert!(
            !catalog
                .iter()
                .any(|remote| remote.name == "Build box" && remote.is_stored()),
            "the merging stored entry must not be listed twice"
        );
    }

    #[test]
    fn a_stored_merge_shows_a_heuristic_hidden_host_unless_it_says_hidden() {
        let config = "Host github.com\n    User git\n";
        let visible = RemotesStore {
            remotes: vec![StoredRemote {
                id: "01ARZ3NDEKTSV4RRFFQ69G5FAV".into(),
                name: "Work GitHub".into(),
                host: "github.com".into(),
                ..blank_stored()
            }],
            ssh_config: SshConfigOverrides::default(),
        };
        let catalog = build_catalog(&visible, config);
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog[0].name, "Work GitHub");
        assert!(!catalog[0].is_hidden());
        assert_eq!(catalog[0].hidden_reason, Some(HiddenReason::GitRemote));

        let mut hidden_store = visible.clone();
        hidden_store.remotes[0].hidden = Some(true);
        let hidden = build_catalog(&hidden_store, config);
        assert!(hidden[0].is_hidden());
    }

    #[test]
    fn stored_remote_with_connection_override_is_listed_separately() {
        let config = "Host box\n    HostName build.example.com\n";
        let store = RemotesStore {
            remotes: vec![StoredRemote {
                id: "01ARZ3NDEKTSV4RRFFQ69G5FAV".into(),
                name: "Build box user".into(),
                host: "box".into(),
                user: Some("deploy".into()),
                ..blank_stored()
            }],
            ssh_config: SshConfigOverrides::default(),
        };
        let catalog = build_catalog(&store, config);
        assert_eq!(catalog.len(), 2);
        assert!(catalog.iter().any(|remote| remote.is_stored()));
        assert!(
            catalog
                .iter()
                .any(|remote| remote.id == RemoteId::ssh_config("box"))
        );
    }

    #[test]
    fn store_round_trips_privately_and_rejects_reserved_ssh_args() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("data/remotes.toml");
        let store = RemotesStore {
            remotes: vec![StoredRemote {
                id: "01ARZ3NDEKTSV4RRFFQ69G5FAV".into(),
                name: "build-box".into(),
                host: "build.example.com".into(),
                user: Some("deploy".into()),
                port: Some(2222),
                identity_file: Some("~/.ssh/build".into()),
                proxy_jump: Some("bastion".into()),
                ssh_args: vec!["-o".into(), "StrictHostKeyChecking=yes".into()],
                hidden: Some(false),
            }],
            ssh_config: SshConfigOverrides {
                hidden: vec!["github.com".into()],
                shown: vec!["gitlab-work".into()],
            },
        };
        store.save_to(&path).expect("save");
        let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let loaded = RemotesStore::load_from(&path).expect("load");
        assert_eq!(loaded, store);

        let mut bad = store.clone();
        bad.remotes[0].ssh_args = vec!["-S".into()];
        assert!(bad.validate().is_err());
        bad.remotes[0].ssh_args = vec!["-o".into(), "ControlMaster=yes".into()];
        assert!(bad.validate().is_err());
        bad.remotes[0].ssh_args = vec!["-T".into()];
        assert!(bad.validate().is_err());
        bad.remotes[0].host = "-oProxyCommand=bad".into();
        assert!(bad.validate().is_err());
        bad.remotes[0].host = "bad host".into();
        assert!(bad.validate().is_err());
        bad.remotes[0].host = "good".into();
        bad.remotes[0].port = Some(0);
        assert!(bad.validate().is_err());
    }

    #[test]
    fn ssh_argv_includes_validated_fields_and_control_options() {
        let remote = StoredRemote {
            id: "01ARZ3NDEKTSV4RRFFQ69G5FAV".into(),
            name: "build-box".into(),
            host: "build.example.com".into(),
            user: Some("deploy".into()),
            port: Some(2222),
            identity_file: Some("~/.ssh/build".into()),
            proxy_jump: Some("bastion".into()),
            ssh_args: vec!["-o".into(), "ForwardAgent=yes".into()],
            hidden: None,
        }
        .to_remote();
        let socket = Path::new("/tmp/control.sock");
        let args = ssh_terminal_argv(&remote, socket, true).expect("argv");
        let joined = args.join(" ");
        let identity = crate::settings::expand_tilde(Path::new("~/.ssh/build"));
        assert!(
            joined.starts_with(&format!(
                "-tt -l deploy -p 2222 -i {} -J bastion -o ForwardAgent=yes",
                identity.display()
            )),
            "{joined}"
        );
        assert!(joined.contains("-o ControlMaster=auto"));
        assert!(joined.contains("-o ControlPersist=600"));
        assert!(joined.contains("-S /tmp/control.sock"));
        assert!(joined.ends_with(" build.example.com"));
        let warm = ssh_terminal_argv(&remote, socket, false).expect("warm argv");
        assert!(warm.join(" ").contains("ControlMaster=no"));
        assert!(!warm.join(" ").contains("ControlPersist"));
    }

    #[test]
    fn control_sockets_are_keyed_by_remote_id_not_host_alias() {
        let base = Path::new("/run/user/1000");
        let first = control_socket_in(base, RemoteId::ssh_config("box").as_str(), 42);
        let second = control_socket_in(
            base,
            RemoteId::stored("01ARZ3NDEKTSV4RRFFQ69G5FAV").as_str(),
            42,
        );
        let again = control_socket_in(base, RemoteId::ssh_config("box").as_str(), 42);
        assert_eq!(first, again);
        assert_ne!(first, second);
        let other_pid = control_socket_in(base, RemoteId::ssh_config("box").as_str(), 43);
        assert_ne!(first, other_pid);
    }

    #[test]
    fn remote_projects_store_round_trips_and_lists_recent_by_host() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("remote-projects.toml");
        let mut store = RemoteProjectsStore::default();
        let host = RemoteId::ssh_config("box");
        let other = RemoteId::ssh_config("other");
        store.remember(&host, "/srv/app", "app");
        store.remember(&other, "/srv/other", "other");
        store.remember(&host, "/srv/next", "next");
        store.save_to(&path).expect("save");
        let mode = fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let loaded = RemoteProjectsStore::load_from(&path).expect("load");
        let recent = loaded.recent_for(&host, 6);
        assert_eq!(recent.len(), 2);
        assert!(
            recent
                .iter()
                .any(|project| project.root == "/srv/app" && project.name == "app")
        );
        assert!(
            recent
                .iter()
                .any(|project| project.root == "/srv/next" && project.name == "next")
        );
        assert_eq!(loaded.recent_for(&other, 6).len(), 1);
        let again =
            RemoteProjectsStore::parse(&fs::read_to_string(&path).expect("text")).expect("parse");
        assert_eq!(again, loaded);
        // Remembering the same root updates its name instead of duplicating it.
        let mut store = loaded;
        store.remember(&host, "/srv/app", "renamed");
        assert_eq!(
            store
                .projects
                .iter()
                .filter(|project| project.remote_id == host.as_str() && project.root == "/srv/app")
                .count(),
            1
        );
        assert_eq!(store.recent_for(&host, 6)[0].name, "renamed");
    }

    #[test]
    fn invalid_store_versions_and_fields_are_reported() {
        assert!(RemotesStore::parse("version = 2\n").is_err());
        let error = RemotesStore::parse(
            "version = 1\n[[remotes]]\nid = \"x\"\nname = \"bad\"\nhost = \"-oProxyCommand=x\"\n",
        )
        .expect_err("bad host must be refused");
        assert!(error.contains("Host"), "{error}");
    }

    fn blank_stored() -> StoredRemote {
        StoredRemote {
            id: String::new(),
            name: String::new(),
            host: String::new(),
            user: None,
            port: None,
            identity_file: None,
            proxy_jump: None,
            ssh_args: Vec::new(),
            hidden: None,
        }
    }
}
